//! Deterministic Statics planning. A trusted host pins market identities and
//! supplies canonical observations. The adapter holds no spending authority.

mod abi;
mod quote;
mod settlement;

pub use abi::{
    Conversion, ConversionRequest, MAX_CONSTITUENTS, PoolKey, Route, ShareAction, claim_calldata,
    conversion_calldata, extend_calldata, hash_routes, pack_amounts, reward_mask, router_calldata,
    share_calldata, unpack_amounts,
};
pub use quote::{QuoteInput, QuoteLeg, QuoteSource, ReviewedQuote};
pub use settlement::*;

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::{
    Adapter, AdapterIdentity, Address, AllowanceRequirement, Bytes32, Call, Candidate, Effect,
    Error, ErrorCode, HexBytes, Plan, PlanStep, SizedEnvelope, Snapshot, Uint256, inspect,
};
use abi::{validate_count, validate_reward_mask};

pub const SDK_REVISION: &str = "20f9624be4f4db45adf1b201269604fc406ec99b";
pub const CONTRACT_REVISION: &str = "e7b3cab09d9653a6de4c3b321a3e1562e40d230f";
const MAX_MATURITY: u64 = (1 << 40) - 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BlockPin {
    pub chain_id: Uint256,
    pub number: Uint256,
    pub hash: Bytes32,
    pub timestamp: u64,
}

impl BlockPin {
    fn matches(self, snapshot: &Snapshot) -> bool {
        self.chain_id == snapshot.chain_id
            && self.number == snapshot.block_number
            && self.hash == snapshot.block_hash
            && self.hash != Bytes32::ZERO
    }
}

/// Protocol identities selected by the host from its verified deployment.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Market {
    pub chain_id: Uint256,
    pub diamond: Address,
    pub basket_id: Uint256,
    pub basket_token: Address,
    pub constituents: Vec<Address>,
    pub quote_token: Address,
    pub pool_manager: Address,
    pub pool_key: PoolKey,
    pub pool_id: Bytes32,
    pub zap: Address,
    pub router: Address,
}

/// Basket and wallet observations from the exact block and account in Snapshot.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Facts {
    pub block: BlockPin,
    pub payer: Address,
    pub spendable_shares: Uint256,
    pub locked_shares: Uint256,
    pub status: BasketStatus,
    pub impaired_mask: u16,
    pub market_active: bool,
    pub swaps_blocked: bool,
    pub zap_distributor: bool,
    pub mint_paused: bool,
    pub redeem_paused: bool,
    pub borrow_paused: bool,
    pub extend_paused: bool,
    pub buy_preset: Option<Bytes32>,
    pub sell_preset: Option<Bytes32>,
    pub loan_duration: u64,
    pub loan: Option<Loan>,
    /// Additional basket tokens or disabled currencies found during route review.
    pub unsupported_route_currencies: Vec<Address>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BasketStatus {
    Active,
    Quarantined,
    ExitOnly,
    Pending,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LoanTerms {
    pub borrower: Address,
    pub basket_id: Uint256,
    pub collateral: Uint256,
    pub fee_shares: Uint256,
    pub debt_shares: Uint256,
    pub penalty_shares: Uint256,
    pub maturity: u64,
    pub principals: Vec<Uint256>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Loan {
    pub id: Uint256,
    pub terms: LoanTerms,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WalletPath {
    Zap,
    Router,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Trade {
    Buy {
        shares: Uint256,
        receiver: Address,
        execution: WalletPath,
    },
    Sell {
        shares: Uint256,
        receiver: Address,
        execution: WalletPath,
    },
    Borrow {
        shares: Uint256,
        terms: LoanTerms,
    },
    Extend {
        loan: Loan,
    },
    Repay {
        loan: Loan,
        accept_impairment: bool,
    },
}

impl Trade {
    pub fn conversion(&self) -> Conversion {
        match self {
            Self::Buy { .. } => Conversion::Buy,
            Self::Sell { .. } => Conversion::Sell,
            Self::Borrow { .. } => Conversion::Borrow,
            Self::Extend { .. } => Conversion::Extend,
            Self::Repay { .. } => Conversion::Repay,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum StaticsAction {
    Mint {
        shares: Uint256,
        receiver: Address,
        maximums: Vec<Uint256>,
    },
    Redeem {
        shares: Uint256,
        receiver: Address,
        minimums: Vec<Uint256>,
        accept_impairment: bool,
    },
    Claim {
        mask: u32,
        expected_payouts: Vec<Uint256>,
    },
    Extend {
        loan: Loan,
        gross_amounts: Vec<Uint256>,
    },
    Convert {
        trade: Trade,
        quote: Box<ReviewedQuote>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StaticsIntent {
    pub market: Market,
    pub facts: Facts,
    pub action: StaticsAction,
}

pub struct StaticsAdapter {
    market: Market,
}

impl StaticsAdapter {
    pub fn new(market: Market) -> Result<Self, Error> {
        validate_count(market.constituents.len())?;
        let fixed = [
            market.diamond,
            market.basket_token,
            market.quote_token,
            market.pool_manager,
            market.pool_key.hooks,
            market.zap,
            market.router,
        ];
        let mut seen = BTreeSet::new();
        if fixed
            .into_iter()
            .any(|address| address == Address::ZERO || !seen.insert(address))
            || market.chain_id == Uint256::ZERO
            || !market
                .pool_key
                .matches_pair(market.quote_token, market.basket_token)
            || market.pool_key.id()? != market.pool_id
        {
            return Err(invalid("invalid Statics market identity"));
        }
        seen.remove(&market.quote_token);
        if market
            .constituents
            .iter()
            .any(|&asset| asset == Address::ZERO || !seen.insert(asset))
        {
            return Err(invalid("invalid or repeated constituent token"));
        }
        Ok(Self { market })
    }

    /// Check the independent current observation before simulating and authorizing
    /// a ready step. A provisional step requires a freshly built plan.
    pub fn verify_ready<'a>(
        &self,
        plan: &'a Plan<StaticsIntent>,
        canonical_quote_block: BlockPin,
        current: &Snapshot,
        facts: &Facts,
        max_quote_age_seconds: u64,
    ) -> Result<&'a SizedEnvelope, Error> {
        inspect(self, plan)?;
        crate::planner::validate_snapshot(current)?;
        let [PlanStep::Planned { envelope, .. }, ..] = plan.plan.steps.as_slice() else {
            return Err(invalid("no ready planned step"));
        };
        let snapshot = &plan.plan.request.snapshot;
        let intent = &plan.plan.request.intent;
        if canonical_quote_block != intent.facts.block
            || !facts.block.matches(current)
            || current.chain_id != snapshot.chain_id
            || current.sender != snapshot.sender
            || current.entry_point != snapshot.entry_point
            || current.proof != snapshot.proof
            || current.account != snapshot.account
            || current.deployment != snapshot.deployment
            || current.nonce != snapshot.nonce
            || current.paymaster_and_data != snapshot.paymaster_and_data
            || current.block_number < snapshot.block_number
            || (current.block_number == snapshot.block_number
                && (current.block_hash != snapshot.block_hash
                    || facts.block.timestamp != intent.facts.block.timestamp))
            || facts
                .block
                .timestamp
                .checked_sub(intent.facts.block.timestamp)
                .is_none_or(|age| age > max_quote_age_seconds)
        {
            return Err(Error::new(
                ErrorCode::InvalidSnapshot,
                "canonical quote or account snapshot changed",
            ));
        }
        for impact in plan.plan.allowances() {
            let mut matching = current.allowances.iter().filter(|observed| {
                observed.token == impact.token && observed.spender == impact.spender
            });
            if matching
                .next()
                .is_none_or(|observed| observed.amount != impact.observed_allowance)
                || matching.next().is_some()
            {
                return Err(invalid("allowance changed and requires re-planning"));
            }
        }
        let mut original_facts = intent.facts.clone();
        original_facts.block = facts.block;
        if original_facts != *facts {
            return Err(invalid("Statics state changed and requires a fresh quote"));
        }
        if let StaticsAction::Convert { quote, .. } = &intent.action
            && facts.block.timestamp >= quote.deadline
        {
            return Err(invalid("conversion deadline requires a fresh quote"));
        }
        if let StaticsAction::Extend { loan, .. } = &intent.action {
            facts.extension_maturity(&intent.market, loan)?;
        }
        Ok(envelope)
    }
}

impl Adapter for StaticsAdapter {
    type Intent = StaticsIntent;

    fn identity(&self) -> AdapterIdentity {
        AdapterIdentity {
            name: "statics".into(),
            version: 1,
        }
    }

    fn prepare(&self, intent: &StaticsIntent, snapshot: &Snapshot) -> Result<Candidate, Error> {
        let StaticsIntent {
            market,
            facts,
            action,
        } = intent;
        if market != &self.market
            || snapshot.chain_id != market.chain_id
            || !facts.block.matches(snapshot)
            || facts.payer != snapshot.sender
            || u32::from(facts.impaired_mask) >= 1 << market.constituents.len()
            || facts
                .spendable_shares
                .checked_add(facts.locked_shares)
                .is_none()
        {
            return Err(Error::new(
                ErrorCode::InvalidSnapshot,
                "Statics observations must match the trusted market, payer and block",
            ));
        }
        let mut draft = Draft::new(market, facts.payer);
        let target = match action {
            StaticsAction::Mint {
                shares,
                receiver,
                maximums,
            } => {
                facts.require_healthy()?;
                if facts.mint_paused {
                    return Err(invalid("minting is paused"));
                }
                draft.constituent_spends(maximums)?;
                draft.receive(market.basket_token, *receiver, *shares);
                draft.finish(
                    market.diamond,
                    share_calldata(
                        ShareAction::Mint,
                        market.basket_id,
                        *shares,
                        *receiver,
                        maximums,
                    )?,
                )
            }
            StaticsAction::Redeem {
                shares,
                receiver,
                minimums,
                accept_impairment,
            } => {
                facts.require_spendable(*shares)?;
                check_count(market, minimums)?;
                let impaired = facts.impaired_mask != 0;
                if impaired != *accept_impairment
                    || (impaired
                        && minimums
                            .iter()
                            .enumerate()
                            .any(|(i, amount)| facts.impaired(i) && *amount != Uint256::ZERO))
                    || facts.status == BasketStatus::Pending
                    || (facts.redeem_paused && facts.status != BasketStatus::ExitOnly)
                {
                    return Err(invalid(
                        "redemption requires matching basket status, limits and impairment consent",
                    ));
                }
                draft.debit(market.basket_token, *shares);
                for (&asset, &minimum) in market.constituents.iter().zip(minimums) {
                    draft.receive(asset, *receiver, minimum);
                }
                let method = if impaired {
                    ShareAction::RedeemImpaired
                } else {
                    ShareAction::Redeem
                };
                draft.finish(
                    market.diamond,
                    share_calldata(method, market.basket_id, *shares, *receiver, minimums)?,
                )
            }
            StaticsAction::Claim {
                mask,
                expected_payouts,
            } => {
                validate_reward_mask(*mask, market.constituents.len())?;
                if expected_payouts.len() != market.constituents.len() + 1
                    || expected_payouts
                        .iter()
                        .enumerate()
                        .any(|(i, amount)| mask & (1 << i) == 0 && *amount != Uint256::ZERO)
                    || expected_payouts
                        .iter()
                        .all(|&amount| amount == Uint256::ZERO)
                {
                    return Err(invalid(
                        "reward payouts do not match the selected asset positions",
                    ));
                }
                for (token, payout) in market.reward_tokens().zip(expected_payouts) {
                    draft.receive(token, facts.payer, *payout);
                }
                draft.finish(
                    market.diamond,
                    claim_calldata(market.basket_id, *mask, market.constituents.len())?,
                )
            }
            StaticsAction::Extend {
                loan,
                gross_amounts,
            } => {
                let maturity = facts.extension_maturity(market, loan)?;
                draft.constituent_spends(gross_amounts)?;
                draft.maturity(loan.id, maturity);
                draft.finish(market.diamond, extend_calldata(loan.id, gross_amounts)?)
            }
            StaticsAction::Convert { trade, quote } => {
                prepare_conversion(market, facts, trade, quote, draft)?
            }
        };
        Ok(target)
    }
}

impl Market {
    pub fn reward_tokens(&self) -> impl Iterator<Item = Address> + '_ {
        std::iter::once(self.basket_token).chain(self.constituents.iter().copied())
    }
}

impl Facts {
    fn impaired(&self, index: usize) -> bool {
        self.impaired_mask & (1 << index) != 0
    }

    fn require_healthy(&self) -> Result<(), Error> {
        if self.status != BasketStatus::Active || self.impaired_mask != 0 {
            return Err(invalid("operation requires an active, unimpaired basket"));
        }
        Ok(())
    }

    fn require_spendable(&self, shares: Uint256) -> Result<(), Error> {
        if shares == Uint256::ZERO || shares > self.spendable_shares {
            return Err(invalid(format!(
                "insufficient spendable shares ({} spendable, {} locked)",
                self.spendable_shares, self.locked_shares
            )));
        }
        Ok(())
    }

    fn check_loan(&self, market: &Market, loan: &Loan) -> Result<(), Error> {
        loan.terms.validate(market)?;
        if self.loan.as_ref() != Some(loan) {
            return Err(invalid("loan terms differ from the pinned observation"));
        }
        Ok(())
    }

    fn extension_maturity(&self, market: &Market, loan: &Loan) -> Result<u64, Error> {
        self.require_healthy()?;
        self.check_loan(market, loan)?;
        if self.extend_paused
            || loan.terms.borrower != self.payer
            || self.block.timestamp > loan.terms.maturity
        {
            return Err(invalid(
                "only the borrower can extend an unexpired loan while extensions are enabled",
            ));
        }
        loan.terms
            .maturity
            .checked_add(self.loan_duration)
            .filter(|&maturity| self.loan_duration != 0 && maturity <= MAX_MATURITY)
            .ok_or_else(|| invalid("invalid loan duration or maturity overflow"))
    }
}

impl LoanTerms {
    fn validate(&self, market: &Market) -> Result<(), Error> {
        check_count(market, &self.principals)?;
        if self.borrower == Address::ZERO
            || self.basket_id != market.basket_id
            || self.collateral == Uint256::ZERO
            || self.debt_shares == Uint256::ZERO
            || self.maturity == 0
            || self.maturity > MAX_MATURITY
            || self
                .debt_shares
                .checked_add(self.penalty_shares)
                .is_none_or(|sum| sum > self.collateral)
        {
            return Err(invalid(
                "loan terms do not match the basket or collateral state",
            ));
        }
        Ok(())
    }
}

struct Draft<'a> {
    market: &'a Market,
    payer: Address,
    allowances: Vec<AllowanceRequirement>,
    effects: Vec<Effect>,
}

impl<'a> Draft<'a> {
    fn new(market: &'a Market, payer: Address) -> Self {
        Self {
            market,
            payer,
            allowances: vec![],
            effects: vec![],
        }
    }

    fn spend(&mut self, token: Address, spender: Address, maximum: Uint256) {
        if maximum != Uint256::ZERO {
            self.allowances.push(AllowanceRequirement {
                token,
                spender,
                maximum,
            });
            self.effects.push(Effect::Spend {
                token,
                owner: self.payer,
                spender,
                maximum,
            });
        }
    }

    fn constituent_spends(&mut self, amounts: &[Uint256]) -> Result<(), Error> {
        check_count(self.market, amounts)?;
        for (&token, &amount) in self.market.constituents.iter().zip(amounts) {
            self.spend(token, self.market.diamond, amount);
        }
        Ok(())
    }

    fn receive(&mut self, token: Address, recipient: Address, minimum: Uint256) {
        if minimum != Uint256::ZERO {
            self.effects.push(Effect::Receive {
                token,
                recipient,
                minimum,
            });
        }
    }

    fn debit(&mut self, token: Address, amount: Uint256) {
        if amount != Uint256::ZERO {
            self.effects.push(Effect::Debit {
                token,
                owner: self.payer,
                amount,
            });
        }
    }

    fn lock(&mut self, terms: &LoanTerms, release: bool) {
        self.effects.push(Effect::ShareLock {
            token: self.market.basket_token,
            owner: terms.borrower,
            shares: terms.collateral,
            release,
        });
    }

    fn maturity(&mut self, loan_id: Uint256, maturity: u64) {
        self.effects.push(Effect::LoanMaturity {
            lender: self.market.diamond,
            loan_id,
            maturity,
        });
    }

    fn finish(self, target: Address, data: HexBytes) -> Candidate {
        Candidate {
            calls: vec![Call {
                target,
                value: Uint256::ZERO,
                data,
            }],
            expected_effects: self.effects,
            allowances: self.allowances,
            requires_atomic: false,
        }
    }
}

fn prepare_conversion(
    market: &Market,
    facts: &Facts,
    trade: &Trade,
    quote: &ReviewedQuote,
    mut draft: Draft<'_>,
) -> Result<Candidate, Error> {
    if !facts.market_active || facts.swaps_blocked {
        return Err(invalid("conversion market is unavailable"));
    }
    let kind = trade.conversion();
    if (kind == Conversion::Buy && facts.mint_paused)
        || (kind == Conversion::Sell && facts.redeem_paused)
    {
        return Err(invalid("basket minting or redemption is paused"));
    }
    if kind == Conversion::Repay {
        if facts.status == BasketStatus::Pending {
            return Err(invalid("repayment requires an existing basket"));
        }
    } else {
        facts.require_healthy()?;
    }
    quote.validate(market, facts, trade)?;
    let request = quote.contract_request()?;
    let count = market.constituents.len();
    let (target, amount, receiver) = match *trade {
        Trade::Buy {
            shares,
            receiver,
            execution,
        }
        | Trade::Sell {
            shares,
            receiver,
            execution,
        } => {
            let buying = kind == Conversion::Buy;
            if receiver == Address::ZERO
                || receiver == market.zap
                || receiver == market.pool_manager
                || (execution == WalletPath::Router && receiver != facts.payer)
            {
                return Err(invalid(
                    "invalid conversion receiver for the selected execution path",
                ));
            }
            if !buying {
                facts.require_spendable(shares)?;
                if execution == WalletPath::Zap && !facts.zap_distributor {
                    return Err(invalid("conversion zap is not a basket distributor"));
                }
                draft.receive(market.quote_token, receiver, quote.limit);
            } else {
                draft.receive(market.basket_token, receiver, shares);
            }
            if execution == WalletPath::Router {
                if buying {
                    draft.spend(market.quote_token, market.router, quote.limit);
                } else {
                    draft.spend(market.basket_token, market.diamond, shares);
                }
                let data = router_calldata(
                    buying,
                    market.pool_key,
                    market.quote_token,
                    shares,
                    &request,
                    count,
                )?;
                return Ok(draft.finish(market.router, data));
            }
            if buying {
                draft.spend(market.quote_token, market.zap, quote.limit);
            } else {
                draft.spend(market.basket_token, market.zap, shares);
            }
            (market.zap, shares, Some(receiver))
        }
        Trade::Borrow { shares, ref terms } => {
            terms.validate(market)?;
            facts.require_spendable(shares)?;
            if facts.borrow_paused
                || terms.borrower != facts.payer
                || terms.collateral.checked_add(terms.fee_shares) != Some(shares)
                || facts.block.timestamp.checked_add(facts.loan_duration) != Some(terms.maturity)
            {
                return Err(invalid("borrow quote does not match current credit terms"));
            }
            draft.receive(market.quote_token, facts.payer, quote.limit);
            draft.debit(market.basket_token, terms.fee_shares);
            draft.lock(terms, false);
            (market.diamond, shares, None)
        }
        Trade::Extend { ref loan } => {
            let maturity = facts.extension_maturity(market, loan)?;
            draft.spend(market.quote_token, market.zap, quote.limit);
            draft.maturity(loan.id, maturity);
            (market.diamond, loan.id, None)
        }
        Trade::Repay {
            ref loan,
            accept_impairment,
        } => {
            facts.check_loan(market, loan)?;
            if accept_impairment != (facts.impaired_mask != 0) {
                return Err(invalid("repayment requires matching impairment consent"));
            }
            if loan.terms.borrower == facts.payer && loan.terms.collateral > facts.locked_shares {
                return Err(invalid("loan collateral exceeds the observed wallet lock"));
            }
            draft.spend(market.quote_token, market.zap, quote.limit);
            draft.lock(&loan.terms, true);
            (market.diamond, loan.id, None)
        }
    };
    Ok(draft.finish(
        target,
        conversion_calldata(kind, market.pool_id, amount, receiver, &request, count)?,
    ))
}

fn check_count<T>(market: &Market, values: &[T]) -> Result<(), Error> {
    if values.len() != market.constituents.len() {
        return Err(invalid("amount vector must match basket constituents"));
    }
    Ok(())
}

fn invalid(message: impl Into<String>) -> Error {
    Error::new(ErrorCode::InvalidIntent, message)
}
