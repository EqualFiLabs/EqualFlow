//! Exercised by scripts/core-execution against an isolated loopback fixture.

#![forbid(unsafe_code)]

#[cfg(unix)]
mod local {
    use std::{
        cell::{Cell, RefCell},
        env,
        io::{self, BufRead, Read, Write},
        path::{Path, PathBuf},
        process::{Command, Stdio},
        thread,
        time::Duration,
    };

    use equalflow_core::{
        AccountCapabilities, Address, AtomicityPolicy, EntryPoint, EntryPointVersion, Error,
        ErrorCode, HexBytes, Plan, PlanRequest, Policy, ProofKind, ProofProfile, SCHEMA_VERSION,
        Snapshot, TransferAdapter, TransferIntent, Uint256,
        execution::{
            AccountState, Authorization, ContractIdentity, ExecutionPolicy, Executor, FeePrices,
            Journal, Phase, RecoveryDescriptor, ReleaseManifest, Rpc, Signer, V08, keccak,
        },
        plan,
    };
    use serde::Deserialize;
    use serde_json::{Value, json};
    use zeroize::Zeroizing;

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Fixture {
        chain_port: u16,
        bundler_port: u16,
        signer: PathBuf,
        journal: PathBuf,
        manifest: ReleaseManifest,
        recovery: RecoveryDescriptor,
        recipient: Address,
        receiver: Address,
        deployer: Address,
        token: ContractIdentity,
    }

    struct LocalRpc(u16);
    impl Rpc for LocalRpc {
        fn request(&self, method: &str, params: Value) -> Result<Value, Error> {
            let url = format!("http://127.0.0.1:{}", self.0);
            let mut child = Command::new("curl")
                .args([
                    "-q",
                    "--noproxy",
                    "*",
                    "--proto",
                    "=http",
                    "--max-time",
                    "60",
                    "--silent",
                    "--fail",
                    "--json",
                    "@-",
                    &url,
                ])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|_| error("could not start loopback RPC transport"))?;
            let request = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
            serde_json::to_writer(
                child
                    .stdin
                    .take()
                    .ok_or_else(|| error("RPC input unavailable"))?,
                &request,
            )
            .map_err(|_| error("could not write RPC input"))?;
            let output = child
                .wait_with_output()
                .map_err(|_| error("could not collect RPC response"))?;
            if !output.status.success() {
                return Err(error(&format!("{method}: loopback RPC transport failed")));
            }
            let response: Value = serde_json::from_slice(&output.stdout)
                .map_err(|_| error("RPC returned invalid JSON"))?;
            if let Some(code) = response["error"]["code"].as_i64() {
                let message = response["error"]["message"].as_str().unwrap_or_default();
                let safe = message
                    .split_whitespace()
                    .map(|word| {
                        if word.len() > 42 || word.starts_with("0x") {
                            "[redacted]"
                        } else {
                            word
                        }
                    })
                    .take(24)
                    .collect::<Vec<_>>()
                    .join(" ");
                return Err(error(&format!(
                    "{method} returned RPC code {code} ({safe})"
                )));
            }
            response
                .get("result")
                .cloned()
                .ok_or_else(|| error("RPC result unavailable"))
        }
    }

    struct FixtureBundler<'a> {
        fixture: &'a Fixture,
        force_revert: &'a Cell<bool>,
        original_proof: &'a RefCell<Option<HexBytes>>,
    }

    impl Rpc for FixtureBundler<'_> {
        fn request(&self, method: &str, params: Value) -> Result<Value, Error> {
            if method == "eth_sendUserOperation" {
                if params[0]["nonce"] == "0x0" {
                    let signature = serde_json::from_value(params[0]["signature"].clone())
                        .map_err(|_| error("initial operation has no tagged proof"))?;
                    self.original_proof.replace(Some(signature));
                }
                if self.force_revert.replace(false) {
                    self.close_receiver()?;
                }
            }
            LocalRpc(self.fixture.bundler_port).request(method, params)
        }
    }

    impl FixtureBundler<'_> {
        fn close_receiver(&self) -> Result<(), Error> {
            // Flip the fixture receiver after Core re-simulates and just
            // before Rundler receives the exact signed operation.
            let fixture = self.fixture;
            let chain = LocalRpc(fixture.chain_port);
            let set_open = [keccak("setOpen(bool)").as_bytes()[..4].as_ref(), &[0; 32]].concat();
            let toggle_hash = chain.request(
                "eth_sendTransaction",
                json!([{
                    "from": fixture.deployer, "to": fixture.receiver, "data": HexBytes(set_open),
                }]),
            )?;
            for _ in 0..40 {
                let receipt = chain.request("eth_getTransactionReceipt", json!([toggle_hash]))?;
                if !receipt.is_null() {
                    return check(
                        receipt["status"] == "0x1",
                        "fixture receiver toggle reverted",
                    );
                }
                thread::sleep(Duration::from_millis(250));
            }
            Err(error("fixture receiver toggle did not confirm"))
        }
    }

    struct FixtureSigner<'a> {
        executable: &'a Path,
        seed: Zeroizing<[u8; 32]>,
        key: HexBytes,
        requests: u64,
    }
    impl FixtureSigner<'_> {
        fn run(&self, command: &str, input: &[u8]) -> Result<Vec<u8>, Error> {
            let mut child = Command::new(self.executable)
                .arg(command)
                .env_clear()
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|_| error("could not start pinned fixture signer"))?;
            child
                .stdin
                .take()
                .ok_or_else(|| error("signer input unavailable"))?
                .write_all(input)
                .map_err(|_| error("could not write signer input"))?;
            let output = child
                .wait_with_output()
                .map_err(|_| error("could not collect signer response"))?;
            if !output.status.success() {
                return Err(error("signer returned failure"));
            }
            Ok(output.stdout)
        }
    }
    impl Signer for FixtureSigner<'_> {
        fn public_key(&self) -> Result<HexBytes, Error> {
            Ok(self.key.clone())
        }
        fn sign_once(
            &mut self,
            _: ProofKind,
            operation: equalflow_core::Bytes32,
        ) -> Result<HexBytes, Error> {
            self.requests += 1;
            let mut input = Zeroizing::new([0; 64]);
            input[..32].copy_from_slice(self.seed.as_slice());
            input[32..].copy_from_slice(operation.as_bytes());
            self.run("sign", input.as_slice()).map(HexBytes)
        }
        fn verify(
            &self,
            _: ProofKind,
            public_key: &HexBytes,
            operation: equalflow_core::Bytes32,
            proof: &[u8],
        ) -> Result<bool, Error> {
            Ok(self.run(
                "verify",
                &[public_key.0.as_slice(), operation.as_bytes(), proof].concat(),
            )? == [1])
        }
    }

    fn read_signer<'a>(
        input: &mut impl Read,
        executable: &'a Path,
    ) -> Result<FixtureSigner<'a>, Error> {
        let mut signer = FixtureSigner {
            executable,
            seed: Zeroizing::new([0; 32]),
            key: HexBytes::default(),
            requests: 0,
        };
        input
            .read_exact(signer.seed.as_mut())
            .map_err(|_| error("fixture seed was not supplied on stdin"))?;
        signer.key = HexBytes(signer.run("keygen", signer.seed.as_slice())?);
        Ok(signer)
    }

    fn check(condition: bool, message: &str) -> Result<(), Error> {
        if condition {
            Ok(())
        } else {
            Err(error(message))
        }
    }
    fn error(message: &str) -> Error {
        Error::new(ErrorCode::Io, message)
    }

    type Engine<'a> = Executor<'a, V08<LocalRpc, FixtureBundler<'a>>>;
    fn settle(
        engine: &Engine<'_>,
        journal: &mut Journal,
        id: equalflow_core::Bytes32,
    ) -> Result<Phase, Error> {
        for _ in 0..90 {
            let phase = engine.reconcile(journal, id)?;
            if matches!(
                phase,
                Phase::Settled | Phase::Reverted | Phase::Disputed | Phase::NonceConflict
            ) {
                return Ok(phase);
            }
            thread::sleep(Duration::from_millis(500));
        }
        Err(error("operation did not reach a confirmed terminal phase"))
    }

    fn prepare_plan(
        manifest: &ReleaseManifest,
        state: &AccountState,
        intent: TransferIntent,
    ) -> Result<Plan<TransferIntent>, Error> {
        let profile = manifest.profile;
        plan(
            &TransferAdapter,
            PlanRequest {
                schema_version: SCHEMA_VERSION,
                snapshot: Snapshot {
                    chain_id: manifest.chain_id,
                    block_number: state.block.number,
                    block_hash: state.block.hash,
                    entry_point: EntryPoint {
                        version: EntryPointVersion::V08,
                        address: manifest.entry_point.address,
                    },
                    sender: state.sender,
                    nonce: state.nonce,
                    deployment: state.deployment.clone(),
                    account: AccountCapabilities {
                        execute: true,
                        execute_batch: true,
                    },
                    proof: ProofProfile {
                        kind: profile,
                        tag: profile.tag(),
                        proof_bytes: profile.proof_bytes(),
                    },
                    paymaster_and_data: HexBytes::default(),
                    allowances: Vec::new(),
                },
                policy: Policy {
                    atomicity: AtomicityPolicy::RequireAtomic,
                    allow_exact_approval: false,
                    max_user_operation_bytes: Some(8192),
                },
                intent,
            },
        )
    }

    pub fn run() -> Result<(), Error> {
        check(
            env::args_os().len() == 1,
            "fixture configuration is accepted only on stdin",
        )?;
        let mut input = io::stdin().lock();
        let mut config = String::new();
        input
            .read_line(&mut config)
            .map_err(|_| error("could not read fixture configuration"))?;
        let fixture: Fixture =
            serde_json::from_str(&config).map_err(|_| error("invalid fixture configuration"))?;
        let mut first_key = read_signer(&mut input, &fixture.signer)?;
        let mut next_key = read_signer(&mut input, &fixture.signer)?;
        check(
            first_key.key == fixture.recovery.initial_key,
            "fixture seed failed recovery",
        )?;
        let force_revert = Cell::new(false);
        let original_proof = RefCell::new(None);
        let backend = V08::new(
            LocalRpc(fixture.chain_port),
            FixtureBundler {
                fixture: &fixture,
                force_revert: &force_revert,
                original_proof: &original_proof,
            },
        );
        let policy = ExecutionPolicy {
            max_user_operation_bytes: 8192,
            max_fee_per_gas: 5_000_000_000,
            max_total_fee: 4_000_000_000_000_000u64.into(),
            max_native_exposure: 6_000_000_000_000_000u64.into(),
            max_snapshot_age_seconds: 60,
            max_authorization_seconds: 90,
            confirmations: 2,
            tokens: vec![fixture.token],
        };
        let engine = Executor::new(&backend, &fixture.manifest, &policy)?;
        let mut journal = Journal::create(&fixture.journal)?;
        let profile = fixture.manifest.profile;
        journal.enroll_key(profile, &first_key.key, 0)?;
        journal.enroll_key(profile, &next_key.key, 0)?;
        let prices = FeePrices {
            max_fee: 5_000_000_000,
            max_priority_fee: 2_000_000_000,
        };
        let mut results = Vec::new();
        let next_key_public = next_key.key.clone();
        let mut original = None;
        for nonce in 0..5u64 {
            let signer = if nonce <= 2 {
                &mut first_key
            } else {
                &mut next_key
            };
            let state = engine.recover(&fixture.recovery, signer)?;
            check(state.nonce == nonce.into(), "unexpected recovered nonce")?;
            let expiry = state.block.timestamp + 60;
            let before = signer.requests;
            let review = if nonce == 2 {
                engine.prepare_rotation(
                    &fixture.recovery,
                    next_key_public.clone(),
                    prices,
                    expiry,
                )?
            } else {
                let amount = Uint256::from(1_000_000_000_000_000u64);
                let intent = if nonce == 3 {
                    TransferIntent::Erc20Transfer {
                        token: fixture.token.address,
                        recipient: fixture.recipient,
                        amount,
                    }
                } else {
                    TransferIntent::NativeTransfer {
                        recipient: if nonce == 4 {
                            fixture.receiver
                        } else {
                            fixture.recipient
                        },
                        amount,
                    }
                };
                let plan = prepare_plan(&fixture.manifest, &state, intent)?;
                engine.prepare_transfer(&plan, &fixture.recovery, prices, expiry)?
            };
            check(
                signer.requests == before,
                "estimation consumed a signing request",
            )?;
            let grant = Authorization {
                review_digest: review.authorization_digest,
            };
            let id = engine.sign(&mut journal, signer, &review, grant)?;
            check(
                signer.requests == before + 1,
                "operation was not signed exactly once",
            )?;
            drop(journal);
            journal = Journal::open(&fixture.journal)?;
            if nonce == 4 {
                force_revert.set(true);
            }
            check(
                engine.submit(&mut journal, id)? == Phase::Submitted,
                "submission failed",
            )?;
            let phase = settle(&engine, &mut journal, id)
                .map_err(|err| Error::new(err.code, format!("nonce {nonce}: {}", err.message)))?;
            let expected = if nonce == 4 {
                Phase::Reverted
            } else {
                Phase::Settled
            };
            check(
                phase == expected,
                &format!(
                    "operation nonce {nonce} reached {phase:?}; gas quote {:?}, signed gas {:?}",
                    review.gas_quote, review.operation.gas
                ),
            )?;
            let settlement = journal
                .record(id)
                .and_then(|record| record.settlement.as_ref())
                .ok_or_else(|| error("missing confirmed settlement"))?;
            if nonce == 0 {
                original = Some((review.clone(), settlement.block));
            }
            results.push(json!({
                "nonce": nonce, "submission": "stock-rundler", "phase": phase, "operationHash": review.operation_hash, "packedBytes": review.operation.packed().len(),
                "estimate": review.gas_quote, "signedGas": review.operation.gas, "signingRequests": signer.requests - before,
                "settlement": settlement,
            }));
        }
        let current = engine.recover(&fixture.recovery, &next_key)?;
        check(
            current.nonce == 5.into(),
            "failed execution did not consume its nonce",
        )?;
        let return_false = prepare_plan(
            &fixture.manifest,
            &current,
            TransferIntent::Erc20Transfer {
                token: fixture.token.address,
                recipient: "0x000000000000000000000000000000000000dead"
                    .parse()
                    .unwrap(),
                amount: 1.into(),
            },
        )?;
        let rejected = engine
            .prepare_transfer(
                &return_false,
                &fixture.recovery,
                prices,
                current.block.timestamp + 60,
            )
            .expect_err("token false return was accepted");
        check(
            rejected.code == ErrorCode::Simulation,
            "token false-return preflight gave an unexpected failure",
        )?;
        let (original, inclusion) =
            original.ok_or_else(|| error("missing first confirmed operation"))?;
        let mut operation = original.operation;
        operation.signature = original_proof
            .borrow_mut()
            .take()
            .ok_or_else(|| error("missing first proof"))?;
        let mut validation = keccak("validateUserOp((address,uint256,bytes,bytes,bytes32,uint256,bytes32,bytes,bytes),bytes32,uint256)").as_bytes()[..4].to_vec();
        validation.extend(
            [
                Uint256::from(96u64).to_be_bytes(),
                *original.operation_hash.as_bytes(),
                [0; 32],
            ]
            .concat(),
        );
        validation.extend_from_slice(&operation.packed()[32..]);
        let chain = LocalRpc(fixture.chain_port);
        let call = json!({"from": fixture.manifest.entry_point.address, "to": operation.sender, "data": HexBytes(validation)});
        let before = chain.request(
            "eth_call",
            json!([&call, {"blockHash": inclusion.hash, "requireCanonical": true}]),
        )?;
        let after = chain.request("eth_call", json!([&call, "latest"]))?;
        check(
            before == json!(HexBytes(vec![0; 32]))
                && after == json!(HexBytes(Uint256::from(1u64).to_be_bytes().to_vec())),
            "account validation did not reject the same proof after owner rotation",
        )?;
        let rejected = engine
            .recover(&fixture.recovery, &first_key)
            .expect_err("obsolete key was accepted");
        check(
            rejected.code == ErrorCode::AccountIdentity,
            "obsolete key produced unexpected failure",
        )?;
        check(
            journal.signing_requests(&first_key.key) == Some(3)
                && journal.signing_requests(&next_key.key) == Some(2),
            "signing budgets did not survive reopen and rotation",
        )?;
        println!(
            "{}",
            json!({"operations": results, "obsoleteKeyRejected": true, "obsoleteProofRejectedByAccount": true, "falseReturnRejected": true})
        );
        Ok(())
    }
}

#[cfg(unix)]
fn main() -> std::process::ExitCode {
    match local::run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{:?}: {}", error.code, error.message);
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(not(unix))]
fn main() {}
