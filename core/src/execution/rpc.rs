use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::{
    Address, Asset, Bytes32, Call, Deployment, Effect, Error, ErrorCode, HexBytes, Uint256,
};

use super::{
    AccountState, Action, Backend, Block, ContractIdentity, FeePrices, GasLimits, Operation,
    RecoveryDescriptor, ReleaseManifest, Review, Settlement,
    recovery::{identity_error, key_words},
    wire::{address_word, keccak, quantity, selector},
};

const PROXY_SLOT: &str = "0x360894a13ba1a3210667c828492db98dca3e2076cc3735a920a3ca505d382bbc";
const PACKED: &str = "(address,uint256,bytes,bytes,bytes32,uint256,bytes32,bytes,bytes)";
const INNER: &str = "innerHandleOp(bytes,((address,uint256,uint256,uint256,uint256,uint256,uint256,address,uint256,uint256),bytes32,uint256,uint256,uint256),bytes)";

/// RPC transport for a trusted local node or bundler. The application supplies
/// the client, request timeouts, and loopback restriction.
pub trait Rpc {
    fn request(&self, method: &str, params: Value) -> Result<Value, Error>;
}

pub struct V08<C, B> {
    chain: C,
    bundler: B,
}

impl<C: Rpc, B: Rpc> V08<C, B> {
    pub fn new(chain: C, bundler: B) -> Self {
        Self { chain, bundler }
    }

    fn eth_call(&self, block: &Block, to: Address, data: HexBytes) -> Result<HexBytes, Error> {
        decode(self.chain.request(
            "eth_call",
            json!([{"to": to, "data": data}, block_ref(block)]),
        )?)
    }

    fn code(&self, block: &Block, address: Address) -> Result<HexBytes, Error> {
        decode(
            self.chain
                .request("eth_getCode", json!([address, block_ref(block)]))?,
        )
    }

    fn linkage(
        &self,
        block: &Block,
        contract: Address,
        method: &str,
        expected: Address,
    ) -> Result<(), Error> {
        let actual = self.eth_call(block, contract, HexBytes(selector(method).to_vec()))?;
        if actual.0 != address_word(expected) {
            return Err(identity_error(
                "verified account contract linkage does not match release",
            ));
        }
        Ok(())
    }

    fn head(&self) -> Result<Block, Error> {
        read_block(
            self.chain
                .request("eth_getBlockByNumber", json!(["latest", false]))?,
        )
    }

    fn verify_release(&self, block: &Block, release: &ReleaseManifest) -> Result<(), Error> {
        release.validate()?;
        let chain_id = parse_qty(&self.chain.request("eth_chainId", json!([]))?)?;
        let genesis = self
            .block(Uint256::ZERO)?
            .ok_or_else(|| identity_error("genesis block unavailable"))?;
        if chain_id != release.chain_id || genesis.hash != release.genesis {
            return Err(identity_error(
                "node chain id or genesis differs from release",
            ));
        }
        for contract in [
            release.entry_point,
            release.sender_creator,
            release.factory,
            release.implementation,
            release.verifier,
        ] {
            self.check_token(block, contract)?;
        }
        self.linkage(
            block,
            release.entry_point.address,
            "senderCreator()",
            release.sender_creator.address,
        )?;
        self.linkage(
            block,
            release.sender_creator.address,
            "entryPoint()",
            release.entry_point.address,
        )?;
        self.linkage(
            block,
            release.factory.address,
            "senderCreator()",
            release.sender_creator.address,
        )?;
        self.linkage(
            block,
            release.factory.address,
            "accountImplementation()",
            release.implementation.address,
        )?;
        self.linkage(
            block,
            release.implementation.address,
            "entryPoint()",
            release.entry_point.address,
        )?;
        self.linkage(
            block,
            release.implementation.address,
            "proofVerifier()",
            release.verifier.address,
        )
    }

    fn verify_bundler(&self, manifest: &ReleaseManifest) -> Result<(), Error> {
        let chain = parse_qty(&self.bundler.request("eth_chainId", json!([]))?)?;
        let supported: Vec<Address> = decode(
            self.bundler
                .request("eth_supportedEntryPoints", json!([]))?,
        )?;
        if chain != manifest.chain_id || !supported.contains(&manifest.entry_point.address) {
            return Err(identity_error(
                "bundler reports the wrong chain or EntryPoint",
            ));
        }
        Ok(())
    }

    fn confirm_effect(
        &self,
        review: &Review,
        block: &Block,
        tx_hash: Bytes32,
    ) -> Result<(), Error> {
        let trace = self.chain.request(
            "debug_traceTransaction",
            json!([tx_hash, {
                "tracer": "callTracer", "tracerConfig": {"withLog": true},
            }]),
        )?;
        let entry_point = review.manifest.entry_point.address;
        let frame = find_frame(&trace, |frame| {
            let Ok(input) = field::<HexBytes>(frame, "input") else {
                return false;
            };
            frame_matches(frame, entry_point, entry_point)
                && input.0.starts_with(&selector(INNER))
                && input.0.get(4 + 11 * 32..4 + 12 * 32) == Some(review.operation_hash.as_bytes())
        })?;
        let sender = review.operation.sender;
        let attempt = find_frame(frame, |frame| {
            frame_matches(frame, entry_point, sender)
                && field::<HexBytes>(frame, "input").as_ref() == Ok(&review.operation.call_data)
        })?;
        let action = find_frame(attempt, |frame| {
            frame_matches(frame, sender, review.call.target)
                && field::<HexBytes>(frame, "input").as_ref() == Ok(&review.call.data)
        })?;
        if attempt.get("error").is_some()
            || action.get("error").is_some()
            || parse_qty(&action["value"])? != review.call.value
        {
            return Err(settlement_error(
                "operation execution trace contradicts its transfer or rotation",
            ));
        }
        match &review.action {
            Action::Transfer {
                effect:
                    Effect::Transfer {
                        asset: Asset::Native {},
                        ..
                    },
            } => Ok(()),
            Action::Transfer {
                effect:
                    Effect::Transfer {
                        asset: Asset::Erc20 { token },
                        from,
                        to,
                        amount,
                    },
            } => {
                let output: HexBytes = field(action, "output")?;
                if output.0 != Uint256::from(1u64).to_be_bytes() {
                    return Err(settlement_error(
                        "ERC-20 transfer did not return explicit true",
                    ));
                }
                let topics = [
                    keccak("Transfer(address,address,uint256)"),
                    Bytes32::new(address_word(*from)),
                    Bytes32::new(address_word(*to)),
                ];
                matching_log(action, *token, &topics, &amount.to_be_bytes())?;
                self.confirm_token_balances(block, *token, *from, *to, *amount)
            }
            Action::RotateOwner { next_key } => {
                let words = key_words(next_key, review.manifest.profile)?;
                matching_log(
                    action,
                    sender,
                    &[keccak("OwnerKeyRotated(bytes32,bytes32)")],
                    &words.concat(),
                )?;
                let result =
                    self.eth_call(block, sender, HexBytes(selector("owner()").to_vec()))?;
                if result.0 != words.concat() {
                    return Err(settlement_error(
                        "active owner did not match the authorized rotation at inclusion",
                    ));
                }
                Ok(())
            }
            _ => Err(settlement_error("unsupported settlement action")),
        }
    }

    fn confirm_token_balances(
        &self,
        block: &Block,
        token: Address,
        from: Address,
        to: Address,
        amount: Uint256,
    ) -> Result<(), Error> {
        let inclusion = self
            .chain
            .request("eth_getBlockByHash", json!([block.hash, false]))?;
        let parent_hash: Bytes32 = field(&inclusion, "parentHash")?;
        let parent = read_block(
            self.chain
                .request("eth_getBlockByHash", json!([parent_hash, false]))?,
        )?;
        let read_balance = |at: &Block, owner: Address| {
            let result = self.eth_call(
                at,
                token,
                static_call("balanceOf(address)", &[address_word(owner)]),
            )?;
            abi_qty(&result.0)
        };
        let previous_sender = read_balance(&parent, from)?;
        let previous_recipient = read_balance(&parent, to)?;
        let current_sender = read_balance(block, from)?;
        let current_recipient = read_balance(block, to)?;
        if current_sender.checked_add(amount) != Some(previous_sender)
            || previous_recipient.checked_add(amount) != Some(current_recipient)
        {
            return Err(settlement_error(
                "ERC-20 sender and recipient balances do not reconcile with the exact amount",
            ));
        }
        Ok(())
    }

    fn chain_event(&self, review: &Review) -> Result<Option<Value>, Error> {
        let logs = self.chain.request(
            "eth_getLogs",
            json!([{
                "address": review.manifest.entry_point.address,
                "topics": user_op_topics(review),
                "fromBlock": quantity(review.account.block.number),
                "toBlock": "latest",
            }]),
        )?;
        match array(&logs)? {
            [] => Ok(None),
            [event] => Ok(Some(event.clone())),
            _ => Err(settlement_error(
                "multiple canonical UserOperation events matched the operation",
            )),
        }
    }
}

impl<C: Rpc, B: Rpc> Backend for V08<C, B> {
    fn account(
        &self,
        manifest: &ReleaseManifest,
        recovery: &RecoveryDescriptor,
    ) -> Result<AccountState, Error> {
        let block = self.head()?;
        self.verify_release(&block, manifest)?;
        let sender = recovery.derive_sender(manifest)?;
        let factory_address = self.eth_call(
            &block,
            manifest.factory.address,
            recovery.factory_input(
                "getAddress(bytes32,bytes32,address,uint256)",
                manifest.profile,
            )?,
        )?;
        if factory_address.0 != address_word(sender) {
            return Err(identity_error(
                "counterfactual derivation differs from the pinned factory",
            ));
        }
        let nonce = self.eth_call(
            &block,
            manifest.entry_point.address,
            static_call(
                "getNonce(address,uint192)",
                &[address_word(sender), [0; 32]],
            ),
        )?;
        let deposit = self.eth_call(
            &block,
            manifest.entry_point.address,
            static_call("balanceOf(address)", &[address_word(sender)]),
        )?;
        let balance = parse_qty(
            &self
                .chain
                .request("eth_getBalance", json!([sender, block_ref(&block)]))?,
        )?;
        let code = self.code(&block, sender)?;
        let mut active_key = recovery.initial_key.clone();
        let deployment = if code.0.is_empty() {
            recovery.deployment(manifest)?
        } else {
            let implementation: HexBytes = decode(self.chain.request(
                "eth_getStorageAt",
                json!([sender, PROXY_SLOT, block_ref(&block)]),
            )?)?;
            if keccak(&code.0) != manifest.proxy_runtime_keccak
                || implementation.0 != address_word(manifest.implementation.address)
            {
                return Err(identity_error(
                    "deployed proxy runtime or implementation does not match release",
                ));
            }
            let owner = self.eth_call(&block, sender, HexBytes(selector("owner()").to_vec()))?;
            let half = key_width(manifest);
            let bytes = owner.0;
            if bytes.len() != 64 {
                return Err(identity_error("deployed owner key has an invalid width"));
            }
            active_key = HexBytes([&bytes[..half], &bytes[32..32 + half]].concat());
            if bytes != key_words(&active_key, manifest.profile)?.concat()
                || self
                    .eth_call(&block, sender, HexBytes(selector("recoveryKey()").to_vec()))?
                    .0
                    != [0; 32]
            {
                return Err(identity_error(
                    "deployed account owner or recovery key does not match profile",
                ));
            }
            Deployment::Deployed {}
        };
        Ok(AccountState {
            sender,
            block,
            nonce: abi_qty(&nonce.0)?,
            deployment,
            active_key,
            balance,
            deposit: abi_qty(&deposit.0)?,
        })
    }

    fn block(&self, number: Uint256) -> Result<Option<Block>, Error> {
        let block = self
            .chain
            .request("eth_getBlockByNumber", json!([quantity(number), false]))?;
        if block.is_null() {
            Ok(None)
        } else {
            read_block(block).map(Some)
        }
    }

    fn check_prices(&self, block: &Block, prices: FeePrices) -> Result<(), Error> {
        let header = self
            .chain
            .request("eth_getBlockByHash", json!([block.hash, false]))?;
        if parse_qty(&header["baseFeePerGas"])? > Uint256::from(prices.max_fee) {
            return Err(Error::new(
                ErrorCode::ExecutionPolicy,
                "maximum fee is below the current block base fee",
            ));
        }
        Ok(())
    }

    fn estimate(
        &self,
        manifest: &ReleaseManifest,
        operation: &Operation,
    ) -> Result<GasLimits, Error> {
        self.verify_bundler(manifest)?;
        let mut request = operation.rpc_fields();
        // The gas fields are optional for estimation. Omitting them lets the
        // bundler choose its configured starting ceilings.
        let fields = request.as_object_mut().unwrap();
        for field in ["verificationGasLimit", "callGasLimit", "preVerificationGas"] {
            fields.remove(field);
        }
        let gas = self.bundler.request(
            "eth_estimateUserOperationGas",
            json!([request, manifest.entry_point.address]),
        )?;
        Ok(GasLimits {
            verification: parse_u64(&gas["verificationGasLimit"])?,
            call: parse_u64(&gas["callGasLimit"])?,
            pre_verification: parse_u64(&gas["preVerificationGas"])?,
        })
    }

    fn simulate(
        &self,
        manifest: &ReleaseManifest,
        account: &AccountState,
        operation: &Operation,
        call: &Call,
        action: &Action,
    ) -> Result<(), Error> {
        // Simulate the actual account wrapper. On a first operation, a
        // preceding simulated call executes SenderCreator's real creation path.
        let entry_point = manifest.entry_point.address;
        let mut calls = Vec::new();
        if !operation.init_code.0.is_empty() {
            calls.push(json!({"from": entry_point, "to": manifest.sender_creator.address,
                "input": dynamic_call("createSender(bytes)", &operation.init_code.0), "gas": "0x100000"}));
        }
        calls.push(
            json!({"from": entry_point, "to": account.sender, "input": operation.call_data,
            "gas": format!("{:#x}", operation.gas.call.saturating_add(100_000))}),
        );
        if matches!(
            action,
            Action::Transfer {
                effect: Effect::Transfer {
                    asset: Asset::Erc20 { .. },
                    ..
                }
            }
        ) {
            // The inherited execute wrapper does not bubble ERC-20 return data.
            // Read the direct call's return separately at the exact parent block.
            let output: HexBytes = decode(self.chain.request(
                "eth_call",
                json!([{
                "from": account.sender, "to": call.target, "data": call.data,
            }, block_ref(&account.block)]),
            )?)?;
            if output.0 != Uint256::from(1u64).to_be_bytes() {
                return Err(Error::new(
                    ErrorCode::Simulation,
                    "token did not return explicit true",
                ));
            }
        }
        let result = self.chain.request(
            "eth_simulateV1",
            json!([{
            "blockStateCalls": [{"calls": calls}], "validation": false,
        }, block_ref(&account.block)]),
        )?;
        let results = array(&result[0]["calls"])?;
        if results.len() != calls.len() || results.iter().any(|result| result["status"] != "0x1") {
            return Err(Error::new(
                ErrorCode::Simulation,
                "simulated account action reverted or returned incomplete results",
            ));
        }
        if !operation.init_code.0.is_empty() {
            let result: HexBytes = field(&results[0], "returnData")?;
            if result.0 != address_word(account.sender) {
                return Err(Error::new(
                    ErrorCode::Simulation,
                    "simulated SenderCreator returned a different account",
                ));
            }
        }
        Ok(())
    }

    fn entry_point_digest(
        &self,
        manifest: &ReleaseManifest,
        block: &Block,
        operation: &Operation,
    ) -> Result<Bytes32, Error> {
        let mut call = selector(&format!("getUserOpHash({PACKED})")).to_vec();
        call.extend(operation.packed());
        let digest = self.eth_call(block, manifest.entry_point.address, HexBytes(call))?;
        digest
            .0
            .try_into()
            .map(Bytes32::new)
            .map_err(|_| identity_error("EntryPoint returned an invalid digest"))
    }

    fn check_token(&self, block: &Block, token: ContractIdentity) -> Result<(), Error> {
        let code = self.code(block, token.address)?;
        if code.0.is_empty() || keccak(code.0) != token.runtime_keccak {
            return Err(identity_error(
                "contract runtime does not match the trusted pin",
            ));
        }
        Ok(())
    }

    fn submit(&self, manifest: &ReleaseManifest, operation: &Operation) -> Result<Bytes32, Error> {
        self.verify_bundler(manifest)?;
        decode(self.bundler.request(
            "eth_sendUserOperation",
            json!([operation.rpc_fields(), manifest.entry_point.address]),
        )?)
    }

    fn pending(&self, review: &Review, operation: &Operation) -> Result<bool, Error> {
        self.verify_bundler(&review.manifest)?;
        let found = self
            .bundler
            .request("eth_getUserOperationByHash", json!([review.operation_hash]))?;
        if found.is_null() {
            return Ok(false);
        }
        if field::<Address>(&found, "entryPoint")? != review.manifest.entry_point.address
            || !matches_operation(&operation.rpc_fields(), &found["userOperation"])
        {
            return Err(Error::new(
                ErrorCode::Submission,
                "bundler pending operation does not match the durable signed bytes",
            ));
        }
        Ok(true)
    }

    fn settlement(&self, review: &Review) -> Result<Option<Settlement>, Error> {
        // The canonical EntryPoint event is independently discoverable even
        // if the bundler loses its mempool or prunes the result after restart.
        let Some(event) = self.chain_event(review)? else {
            return Ok(None);
        };
        let tx_hash = field(&event, "transactionHash")?;
        let block = self
            .block(parse_qty(&event["blockNumber"])?)?
            .ok_or_else(|| settlement_error("event block unavailable"))?;
        if field::<Bytes32>(&event, "blockHash")? != block.hash || event["removed"] == true {
            return Err(settlement_error(
                "EntryPoint event is not in the canonical block",
            ));
        }
        let receipt = self
            .chain
            .request("eth_getTransactionReceipt", json!([tx_hash]))?;
        if field::<Address>(&receipt, "to")? != review.manifest.entry_point.address
            || field::<Bytes32>(&receipt, "transactionHash")? != tx_hash
            || field::<Bytes32>(&receipt, "blockHash")? != block.hash
            || receipt["status"] != "0x1"
            || !array(&receipt["logs"])?.iter().any(|log| log == &event)
        {
            return Err(settlement_error(
                "canonical transaction receipt does not corroborate the EntryPoint event",
            ));
        }
        let topics = user_op_topics(review);
        if field::<Address>(&event, "address")? != review.manifest.entry_point.address
            || field::<Vec<Bytes32>>(&event, "topics")? != topics
        {
            return Err(settlement_error(
                "EntryPoint event does not match sender and operation hash",
            ));
        }
        let bytes: HexBytes = field(&event, "data")?;
        let [nonce, succeeded, cost, used] = bytes.0.as_chunks::<32>().0 else {
            return Err(settlement_error(
                "unexpected UserOperation event data width",
            ));
        };
        if bytes.0.len() != 128 {
            return Err(settlement_error("unexpected trailing event bytes"));
        }
        let nonce = Uint256::from_be_bytes(*nonce);
        let succeeded = match Uint256::from_be_bytes(*succeeded) {
            Uint256::ZERO => false,
            value if value == Uint256::from(1u64) => true,
            _ => return Err(settlement_error("malformed execution result")),
        };
        let actual_gas_cost = Uint256::from_be_bytes(*cost);
        let actual_gas_used = Uint256::from_be_bytes(*used);
        let reported = self.bundler.request(
            "eth_getUserOperationReceipt",
            json!([review.operation_hash]),
        );
        if let Ok(reported) = reported
            && !reported.is_null()
            && (field::<Bytes32>(&reported, "userOpHash")? != review.operation_hash
                || field::<Address>(&reported, "entryPoint")?
                    != review.manifest.entry_point.address
                || field::<Address>(&reported, "sender")? != review.operation.sender
                || parse_qty(&reported["nonce"])? != nonce
                || reported["success"] != succeeded
                || parse_qty(&reported["actualGasCost"])? != actual_gas_cost
                || parse_qty(&reported["actualGasUsed"])? != actual_gas_used
                || field::<Bytes32>(&reported["receipt"], "transactionHash")? != tx_hash
                || field::<Bytes32>(&reported["receipt"], "blockHash")? != block.hash)
        {
            return Err(settlement_error(
                "bundler receipt disagrees with canonical chain data",
            ));
        }
        let confirmed_action = if succeeded {
            self.confirm_effect(review, &block, tx_hash)?;
            Some(review.action.clone())
        } else {
            None
        };
        Ok(Some(Settlement {
            transaction_hash: tx_hash,
            block,
            nonce,
            succeeded,
            actual_gas_cost,
            actual_gas_used,
            confirmed_action,
        }))
    }
}

fn read_block(block: Value) -> Result<Block, Error> {
    Ok(Block {
        number: parse_qty(&block["number"])?,
        hash: field(&block, "hash")?,
        timestamp: parse_u64(&block["timestamp"])?,
    })
}

fn block_ref(block: &Block) -> Value {
    json!({"blockHash": block.hash, "requireCanonical": true})
}

fn static_call(method: &str, words: &[[u8; 32]]) -> HexBytes {
    HexBytes([&selector(method)[..], &words.concat()].concat())
}

fn dynamic_call(method: &str, bytes: &[u8]) -> HexBytes {
    let mut words = [
        Uint256::from(32u64).to_be_bytes(),
        Uint256::from(bytes.len() as u64).to_be_bytes(),
    ]
    .concat();
    words.extend(bytes);
    words.resize(words.len().next_multiple_of(32), 0);
    HexBytes([&selector(method)[..], &words].concat())
}

fn user_op_topics(review: &Review) -> [Bytes32; 4] {
    [
        keccak("UserOperationEvent(bytes32,address,address,uint256,bool,uint256,uint256)"),
        review.operation_hash,
        Bytes32::new(address_word(review.operation.sender)),
        Bytes32::ZERO,
    ]
}

fn find_frame(frame: &Value, check: impl Fn(&Value) -> bool) -> Result<&Value, Error> {
    fn search<'a>(
        frame: &'a Value,
        check: &impl Fn(&Value) -> bool,
        found: &mut Option<&'a Value>,
    ) -> Result<(), Error> {
        if check(frame) {
            if found.replace(frame).is_some() {
                return Err(settlement_error("ambiguous execution trace frame"));
            }
            return Ok(());
        }
        if let Some(calls) = frame["calls"].as_array() {
            for call in calls {
                search(call, check, found)?;
            }
        }
        Ok(())
    }
    let mut found = None;
    search(frame, &check, &mut found)?;
    found.ok_or_else(|| settlement_error("matching execution trace frame was unavailable"))
}

fn frame_matches(frame: &Value, from: Address, to: Address) -> bool {
    field::<Address>(frame, "from") == Ok(from)
        && field::<Address>(frame, "to") == Ok(to)
        && frame["type"] == "CALL"
}

fn matching_log(
    frame: &Value,
    address: Address,
    topics: &[Bytes32],
    data: &[u8],
) -> Result<(), Error> {
    fn count(frame: &Value, address: Address, topics: &[Bytes32], data: &[u8]) -> usize {
        if frame.get("error").is_some() {
            return 0;
        }
        let direct = frame["logs"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|log| {
                field::<Address>(log, "address") == Ok(address)
                    && field::<Vec<Bytes32>>(log, "topics").is_ok_and(|actual| actual == topics)
                    && field::<HexBytes>(log, "data").is_ok_and(|actual| actual.0 == data)
            })
            .count();
        direct
            + frame["calls"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|nested| count(nested, address, topics, data))
                .sum::<usize>()
    }
    if count(frame, address, topics, data) != 1 {
        return Err(settlement_error(
            "matching effect event missing or ambiguous",
        ));
    }
    Ok(())
}

fn matches_operation(expected: &Value, actual: &Value) -> bool {
    if actual.as_object().is_none() {
        return false;
    }
    for (key, value) in expected.as_object().unwrap() {
        let Some(actual) = actual[key].as_str() else {
            return false;
        };
        if !value.as_str().unwrap().eq_ignore_ascii_case(actual) {
            return false;
        }
    }
    [
        "factory",
        "factoryData",
        "paymaster",
        "paymasterData",
        "paymasterVerificationGasLimit",
        "paymasterPostOpGasLimit",
        "eip7702Auth",
    ]
    .iter()
    .all(|key| !expected[key].is_null() || actual[key].is_null())
}

fn key_width(manifest: &ReleaseManifest) -> usize {
    super::recovery::key_width(manifest.profile)
}

fn field<T: DeserializeOwned>(value: &Value, key: &str) -> Result<T, Error> {
    decode(value[key].clone())
}
fn decode<T: DeserializeOwned>(value: Value) -> Result<T, Error> {
    serde_json::from_value(value)
        .map_err(|_| settlement_error("RPC field did not match the expected schema"))
}
fn array(value: &Value) -> Result<&[Value], Error> {
    value
        .as_array()
        .map(Vec::as_slice)
        .ok_or_else(|| settlement_error("RPC array missing"))
}

fn abi_qty(bytes: &[u8]) -> Result<Uint256, Error> {
    bytes
        .try_into()
        .map(Uint256::from_be_bytes)
        .map_err(|_| settlement_error("ABI quantity must have one word"))
}

fn parse_qty(value: &Value) -> Result<Uint256, Error> {
    let digits = value
        .as_str()
        .and_then(|value| value.strip_prefix("0x"))
        .filter(|digits| {
            !digits.is_empty() && digits.len() <= 64 && (*digits == "0" || !digits.starts_with('0'))
        })
        .ok_or_else(|| settlement_error("invalid RPC quantity"))?;
    let mut word = [0; 32];
    hex::decode_to_slice(format!("{digits:0>64}"), &mut word)
        .map_err(|_| settlement_error("invalid RPC quantity digits"))?;
    Ok(Uint256::from_be_bytes(word))
}

fn parse_u64(value: &Value) -> Result<u64, Error> {
    let word = parse_qty(value)?.to_be_bytes();
    if word[..24] != [0; 24] {
        return Err(settlement_error("RPC quantity exceeds u64"));
    }
    Ok(u64::from_be_bytes(word[24..].try_into().unwrap()))
}

fn settlement_error(message: &str) -> Error {
    Error::new(ErrorCode::Settlement, message)
}
