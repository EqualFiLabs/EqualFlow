//! Bridge between a nonbroadcast Foundry fork and the Rust planner/reconciler.

use std::{env, error::Error, fs, path::Path};

use equalflow_core::{
    AccountCapabilities, Address, AtomicityPolicy, Bytes32, Deployment, ENTRY_POINT_V08,
    EntryPoint, EntryPointVersion, HexBytes, ObservedAllowance, Plan, PlanRequest, PlanStep,
    Policy, ProofKind, ProofProfile, SCHEMA_VERSION, Snapshot, Uint256, plan,
    statics::{
        BasketStatus, BlockPin, ExecutionEvidence, Facts, Loan, LoanTerms, Market, PoolKey,
        QuoteInput, QuoteLeg, QuoteSource, ReceiptLog, ReviewedQuote, Route, SettlementState,
        StaticsAction, StaticsAdapter, StaticsIntent, Trade, WalletBalances, WalletPath, reconcile,
    },
};
use serde::Deserialize;
use sha2::{Digest, Sha256};

#[derive(Deserialize)]
struct Request {
    kind: String,
    amount: Uint256,
    profile: u16,
    wallet: Address,
    diamond: Address,
    basket: Address,
    zap: Address,
    router: Address,
    hook: Address,
    manager: Address,
    quote: Address,
    assets: Vec<Address>,
    pool: Bytes32,
    preset: Bytes32,
    basket_id: Uint256,
    timestamp: u64,
    duration: u64,
    nonce: u64,
    amounts: Vec<Uint256>,
    quote_legs: Vec<Uint256>,
    state: State,
    borrow_terms: Option<HexBytes>,
}

#[derive(Clone, Deserialize)]
struct State {
    shares: Uint256,
    locked: Uint256,
    quote: Uint256,
    balances: Vec<Uint256>,
    principal: Vec<Uint256>,
    loan: HexBytes,
    basket_allowance: Uint256,
    quote_allowance: Uint256,
}

#[derive(Deserialize)]
struct Report {
    before: State,
    after: State,
    calldata: HexBytes,
    logs: HexBytes,
}

impl State {
    fn decode(
        input: Self,
        market: &Market,
        wallet: Address,
    ) -> Result<SettlementState, Box<dyn Error>> {
        let loan = if input.loan.0.is_empty() {
            None
        } else {
            let position = AbiWords(&input.loan.0).relative(0)?;
            assert_eq!(position.address_array(7)?, market.constituents);
            Some(Loan {
                id: Uint256::ZERO,
                terms: LoanTerms {
                    borrower: position.address(0)?,
                    basket_id: position.amount(1)?,
                    collateral: position.amount(2)?,
                    fee_shares: position.amount(3)?,
                    debt_shares: position.amount(4)?,
                    penalty_shares: position.amount(5)?,
                    maturity: position.index(6)? as u64,
                    principals: position.amount_array(8)?,
                },
            })
        };
        Ok(SettlementState {
            wallets: vec![WalletBalances {
                wallet,
                shares: input.shares,
                locked_shares: input.locked,
                quote: input.quote,
                constituents: input.balances,
            }],
            allowances: vec![
                ObservedAllowance {
                    token: market.basket_token,
                    spender: market.zap,
                    amount: input.basket_allowance,
                },
                ObservedAllowance {
                    token: market.quote_token,
                    spender: market.zap,
                    amount: input.quote_allowance,
                },
            ],
            outstanding_principal: input.principal,
            loan,
        })
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let [mode, input, output] = args.as_slice() else {
        return Err("expected bridge mode, input and output".into());
    };
    if mode == "plan" {
        prepare(Path::new(input), Path::new(output))
    } else if mode == "settle" {
        settle(Path::new(input), Path::new(output))
    } else {
        Err("unknown bridge mode".into())
    }
}

fn prepare(input: &Path, output: &Path) -> Result<(), Box<dyn Error>> {
    let raw = fs::read(input)?;
    let value: Request = serde_json::from_slice(&raw)?;
    let block = BlockPin {
        chain_id: 4_663u64.into(),
        number: (91_275_908 + value.nonce).into(),
        // The Solidity fixture verifies the historical hash independently.
        // Each local overlay state has its own synthetic block identity.
        hash: Bytes32::new(Sha256::digest(&raw).into()),
        timestamp: value.timestamp,
    };
    let market = Market {
        chain_id: block.chain_id,
        diamond: value.diamond,
        basket_id: value.basket_id,
        basket_token: value.basket,
        constituents: value.assets.clone(),
        quote_token: value.quote,
        pool_manager: value.manager,
        pool_key: pair(value.quote, value.basket, 0, 1, value.hook),
        pool_id: value.pool,
        zap: value.zap,
        router: value.router,
    };
    let state = State::decode(value.state.clone(), &market, value.wallet)?;
    let wallet = &state.wallets[0];
    let facts = Facts {
        block,
        payer: value.wallet,
        spendable_shares: wallet
            .shares
            .checked_sub(wallet.locked_shares)
            .ok_or("invalid fork lock")?,
        locked_shares: wallet.locked_shares,
        status: BasketStatus::Active,
        impaired_mask: 0,
        market_active: true,
        swaps_blocked: false,
        zap_distributor: true,
        mint_paused: false,
        redeem_paused: false,
        borrow_paused: false,
        extend_paused: false,
        buy_preset: Some(value.preset),
        sell_preset: Some(value.preset),
        loan_duration: value.duration,
        loan: state.loan.clone(),
        unsupported_route_currencies: vec![],
    };
    let proof = match value.profile {
        5_646 => ProofKind::LeanSphincs5646,
        6_772 => ProofKind::LeanSphincs6772,
        _ => return Err("unexpected proof profile in fork".into()),
    };
    let action = action(&value, block, &state)?;
    let adapter = StaticsAdapter::new(market.clone())?;
    let snapshot = Snapshot {
        chain_id: block.chain_id,
        block_number: block.number,
        block_hash: block.hash,
        entry_point: EntryPoint {
            version: EntryPointVersion::V08,
            address: ENTRY_POINT_V08,
        },
        sender: value.wallet,
        nonce: value.nonce.into(),
        deployment: Deployment::Deployed {},
        account: AccountCapabilities {
            execute: true,
            execute_batch: true,
        },
        proof: ProofProfile {
            kind: proof,
            proof_bytes: proof.proof_bytes(),
            tag: proof.tag(),
        },
        paymaster_and_data: HexBytes::default(),
        allowances: state.allowances,
    };
    let record = plan(
        &adapter,
        PlanRequest {
            schema_version: SCHEMA_VERSION,
            snapshot: snapshot.clone(),
            policy: Policy {
                atomicity: AtomicityPolicy::RequireAtomic,
                allow_exact_approval: true,
                max_user_operation_bytes: None,
            },
            intent: StaticsIntent {
                market,
                facts: facts.clone(),
                action,
            },
        },
    )?;
    adapter.verify_ready(&record, block, &snapshot, &facts, 120)?;
    let [PlanStep::Planned { envelope, .. }] = &record.plan.steps[..] else {
        return Err("expected one ready action".into());
    };
    fs::write(output, serde_json::to_vec(&record)?)?;
    println!("0x{}", hex::encode(&envelope.call_data.0));
    Ok(())
}

fn action(
    value: &Request,
    block: BlockPin,
    state: &SettlementState,
) -> Result<StaticsAction, Box<dyn Error>> {
    if value.kind == "claim" {
        let mask: u32 = value.amount.to_string().parse()?;
        return Ok(StaticsAction::Claim {
            mask,
            expected_payouts: value.amounts.clone(),
        });
    }
    let trade = match value.kind.as_str() {
        "buy" => Trade::Buy {
            shares: value.amount,
            receiver: value.wallet,
            execution: WalletPath::Zap,
        },
        "sell" => Trade::Sell {
            shares: value.amount,
            receiver: value.wallet,
            execution: WalletPath::Zap,
        },
        "borrow" => {
            let raw = value.borrow_terms.as_ref().ok_or("missing borrow quote")?;
            let terms = AbiWords(&raw.0).relative(0)?;
            assert_eq!(terms.address_array(4)?, value.assets);
            let principals = terms.amount_array(5)?;
            assert_eq!(principals, value.amounts);
            Trade::Borrow {
                shares: value.amount,
                terms: LoanTerms {
                    borrower: value.wallet,
                    basket_id: value.basket_id,
                    fee_shares: terms.amount(0)?,
                    collateral: terms.amount(1)?,
                    debt_shares: terms.amount(2)?,
                    penalty_shares: terms.amount(3)?,
                    maturity: block.timestamp + value.duration,
                    principals,
                },
            }
        }
        "extend" => Trade::Extend {
            loan: state.loan.clone().ok_or("missing loan to extend")?,
        },
        "repay" => Trade::Repay {
            loan: state.loan.clone().ok_or("missing loan to repay")?,
            accept_impairment: false,
        },
        _ => return Err("unknown fork action".into()),
    };
    if value.amounts.len() != value.quote_legs.len() || value.assets.len() != value.amounts.len() {
        return Err("fork legs are inconsistent".into());
    }
    let routes = value
        .assets
        .iter()
        .map(|&asset| Route {
            currencies: vec![value.quote, asset],
            pools: vec![pair(value.quote, asset, 3_000, 60, Address::ZERO)],
            hook_data: vec![HexBytes::default()],
        })
        .collect();
    let legs = value
        .amounts
        .iter()
        .zip(&value.quote_legs)
        .map(|(&constituent_amount, &quote_amount)| QuoteLeg {
            constituent_amount,
            quote_amount,
        })
        .collect();
    let quote = ReviewedQuote::new(
        QuoteInput {
            block,
            source: QuoteSource::Preset {
                expected_hash: value.preset,
            },
            routes,
            legs,
            slippage_bps: 100,
        },
        &trade,
    )?;
    Ok(StaticsAction::Convert {
        trade,
        quote: Box::new(quote),
    })
}

fn pair(a: Address, b: Address, fee: u32, tick_spacing: i32, hooks: Address) -> PoolKey {
    PoolKey {
        currency0: a.min(b),
        currency1: a.max(b),
        fee,
        tick_spacing,
        hooks,
    }
}

fn settle(plan: &Path, report: &Path) -> Result<(), Box<dyn Error>> {
    let plan: Plan<StaticsIntent> = serde_json::from_slice(&fs::read(plan)?)?;
    let report: Report = serde_json::from_slice(&fs::read(report)?)?;
    let intent = &plan.plan.request.intent;
    let market = &intent.market;
    let payer = intent.facts.payer;
    let array = AbiWords(&report.logs.0).relative(0)?;
    let log_heads = AbiWords(array.0.get(32..).ok_or("missing log heads")?);
    let mut logs = Vec::new();
    for index in 0..array.index(0)? {
        let log = log_heads.relative(index)?;
        let topics = log.relative(0)?;
        logs.push(ReceiptLog {
            emitter: log.address(2)?,
            topics: (1..=topics.index(0)?)
                .map(|i| topics.word(i).map(Bytes32::new))
                .collect::<Result<_, _>>()?,
            data: HexBytes(log.bytes(1)?.to_vec()),
        });
    }
    let evidence = ExecutionEvidence {
        block: intent.facts.block,
        account: payer,
        nonce: plan.plan.request.snapshot.nonce,
        calldata: report.calldata,
        succeeded: true,
        logs,
        before: State::decode(report.before, market, payer)?,
        after: State::decode(report.after, market, payer)?,
    };
    let adapter = StaticsAdapter::new(market.clone())?;
    let result = reconcile(&adapter, &plan, &evidence)?;
    if let StaticsAction::Convert {
        trade: Trade::Borrow { .. } | Trade::Extend { .. } | Trade::Repay { .. },
        ..
    } = &intent.action
    {
        let mut inconsistent = evidence.clone();
        inconsistent.after.outstanding_principal[0] = inconsistent.after.outstanding_principal[0]
            .checked_add(1u64.into())
            .unwrap();
        assert!(reconcile(&adapter, &plan, &inconsistent).is_err());
        let mut inconsistent = evidence.clone();
        inconsistent
            .logs
            .retain(|log| log.emitter != market.diamond);
        assert!(reconcile(&adapter, &plan, &inconsistent).is_err());
    }
    if !result.action_confirmed || result.recovery_required {
        return Err("fork action did not settle".into());
    }
    if let StaticsAction::Convert { trade, quote } = &intent.action {
        // The quoter reads the same state immediately before executing the exact
        // action. Compare the exact outcome as well as the contractual bounds.
        if result.actual_quote_amount != Some(quote.total) {
            return Err(format!(
                "fork {:?} execution disagreed with its quoter",
                trade.conversion()
            )
            .into());
        }
    }
    println!("0x01");
    Ok(())
}

struct AbiWords<'a>(&'a [u8]);

impl<'a> AbiWords<'a> {
    fn word(&self, index: usize) -> Result<[u8; 32], Box<dyn Error>> {
        let start = index.checked_mul(32).ok_or("ABI index overflow")?;
        let bytes = self
            .0
            .get(start..)
            .and_then(|tail| tail.get(..32))
            .ok_or("ABI word missing")?;
        Ok(bytes.try_into()?)
    }

    fn amount(&self, index: usize) -> Result<Uint256, Box<dyn Error>> {
        Ok(Uint256::from_be_bytes(self.word(index)?))
    }

    fn index(&self, index: usize) -> Result<usize, Box<dyn Error>> {
        Ok(self.amount(index)?.to_string().parse()?)
    }

    fn address(&self, index: usize) -> Result<Address, Box<dyn Error>> {
        let word = self.word(index)?;
        if word[..12] != [0; 12] {
            return Err("invalid ABI address".into());
        }
        Ok(Address::new(word[12..].try_into()?))
    }

    fn relative(&self, index: usize) -> Result<AbiWords<'a>, Box<dyn Error>> {
        Ok(Self(
            self.0
                .get(self.index(index)?..)
                .ok_or("invalid ABI offset")?,
        ))
    }

    fn bytes(&self, index: usize) -> Result<&'a [u8], Box<dyn Error>> {
        let value = self.relative(index)?;
        let size = value.index(0)?;
        value
            .0
            .get(32..)
            .and_then(|tail| tail.get(..size))
            .ok_or_else(|| "ABI bytes missing".into())
    }

    fn amount_array(&self, index: usize) -> Result<Vec<Uint256>, Box<dyn Error>> {
        let values = self.relative(index)?;
        (1..=values.index(0)?).map(|i| values.amount(i)).collect()
    }

    fn address_array(&self, index: usize) -> Result<Vec<Address>, Box<dyn Error>> {
        let values = self.relative(index)?;
        (1..=values.index(0)?).map(|i| values.address(i)).collect()
    }
}
