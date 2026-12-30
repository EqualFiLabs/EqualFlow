use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use super::{
    BlockPin, Loan, Market, StaticsAction, StaticsAdapter, StaticsIntent, Trade, WalletPath,
    abi::hash,
};
use crate::{
    Address, Bytes32, Error, ErrorCode, HexBytes, ObservedAllowance, Plan, PlanStep, Uint256,
    inspect,
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptLog {
    pub emitter: Address,
    pub topics: Vec<Bytes32>,
    pub data: HexBytes,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WalletBalances {
    pub wallet: Address,
    pub shares: Uint256,
    pub locked_shares: Uint256,
    pub quote: Uint256,
    pub constituents: Vec<Uint256>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SettlementState {
    pub wallets: Vec<WalletBalances>,
    pub allowances: Vec<ObservedAllowance>,
    pub outstanding_principal: Vec<Uint256>,
    pub loan: Option<Loan>,
}

/// Evidence scoped to one verified account execution frame. The host resolves
/// receipt canonicality, nonce and the UserOperation identity before passing
/// the exact executed wrapper, ordered logs and operation-boundary state here.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExecutionEvidence {
    pub block: BlockPin,
    pub account: Address,
    pub nonce: Uint256,
    pub calldata: HexBytes,
    pub succeeded: bool,
    pub logs: Vec<ReceiptLog>,
    pub before: SettlementState,
    pub after: SettlementState,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StaticsSettlement {
    pub block: BlockPin,
    pub action_confirmed: bool,
    pub recovery_required: bool,
    pub surviving_allowances: Vec<ObservedAllowance>,
    pub actual_quote_amount: Option<Uint256>,
    pub loan: Option<Loan>,
    pub reward_payouts: Vec<Uint256>,
}

/// Confirm only the submitted planned step. A split approval may leave an
/// allowance and pending action. Re-read, replan and return to authorization.
pub fn reconcile(
    adapter: &StaticsAdapter,
    plan: &Plan<StaticsIntent>,
    evidence: &ExecutionEvidence,
) -> Result<StaticsSettlement, Error> {
    inspect(adapter, plan)?;
    let request = &plan.plan.request;
    let intent = &request.intent;
    let market = &intent.market;
    let payer = request.snapshot.sender;
    let [PlanStep::Planned { envelope, .. }, ..] = &plan.plan.steps[..] else {
        return Err(dispute("no ready planned step"));
    };
    if evidence.block.chain_id != market.chain_id
        || evidence.block.number < intent.facts.block.number
        || evidence.block.hash == Bytes32::ZERO
        || (evidence.block.number == intent.facts.block.number
            && (evidence.block.hash != intent.facts.block.hash
                || evidence.block.timestamp != intent.facts.block.timestamp))
        || evidence.block.timestamp < intent.facts.block.timestamp
        || evidence.account != payer
        || evidence.nonce != request.snapshot.nonce
        || evidence.calldata != envelope.call_data
    {
        return Err(dispute(
            "execution evidence does not match the planned chain, account, nonce or call",
        ));
    }
    let book = Books {
        market,
        payer,
        evidence,
    };
    book.validate()?;
    if !evidence.succeeded && (evidence.before != evidence.after || !evidence.logs.is_empty()) {
        return Err(dispute(
            "reverted execution changed financial state or emitted surviving action logs",
        ));
    }
    let provisional = plan.plan.steps.len() > 1;
    let confirmed = evidence.succeeded && !provisional;
    let mut surviving_allowances = Vec::new();
    let planned_pairs: BTreeSet<_> = plan
        .plan
        .allowances()
        .map(|impact| (impact.token, impact.spender))
        .collect();
    let observed_pairs: BTreeSet<_> = evidence
        .before
        .allowances
        .iter()
        .map(|observed| (observed.token, observed.spender))
        .collect();
    if observed_pairs
        != evidence
            .after
            .allowances
            .iter()
            .map(|observed| (observed.token, observed.spender))
            .collect()
    {
        return Err(dispute(
            "before and after must observe the same allowance pairs",
        ));
    }
    for &(token, spender) in observed_pairs.difference(&planned_pairs) {
        if allowance(&evidence.before, token, spender)?
            != allowance(&evidence.after, token, spender)?
        {
            return Err(dispute("execution changed an undeclared allowance"));
        }
    }
    for impact in plan.plan.allowances() {
        let before = allowance(&evidence.before, impact.token, impact.spender)?;
        let after = allowance(&evidence.after, impact.token, impact.spender)?;
        if before != impact.observed_allowance {
            return Err(dispute(
                "pre-execution allowance differs from the reviewed transition",
            ));
        }
        let initial = if evidence.succeeded {
            if let Some(approved) = impact.proposed_approval {
                book.event(
                    impact.token,
                    "Approval(address,address,uint256)",
                    &[address(payer), address(impact.spender)],
                    &approved.to_be_bytes(),
                )?;
                approved
            } else {
                before
            }
        } else {
            before
        };
        let expected = if confirmed {
            let spent = book.decrease(payer, impact.token)?;
            let remaining = if initial == Uint256::MAX {
                Some(initial)
            } else {
                initial.checked_sub(spent)
            };
            if spent > impact.maximum_spend || remaining != Some(after) {
                return Err(dispute(
                    "token debit and allowance do not match the reviewed spender limit",
                ));
            }
            after
        } else {
            initial
        };
        if after != expected {
            return Err(dispute(
                "allowance transition differs from the reviewed bounds",
            ));
        }
        if after != Uint256::ZERO {
            surviving_allowances.push(ObservedAllowance {
                token: impact.token,
                spender: impact.spender,
                amount: after,
            });
        }
    }
    if !confirmed
        && (evidence.before.wallets != evidence.after.wallets
            || evidence.before.loan != evidence.after.loan
            || evidence.before.outstanding_principal != evidence.after.outstanding_principal)
    {
        return Err(dispute(
            "approval step changed product balances or liabilities",
        ));
    }
    let mut result = StaticsSettlement {
        block: evidence.block,
        action_confirmed: confirmed,
        recovery_required: !confirmed,
        surviving_allowances,
        actual_quote_amount: None,
        loan: evidence.after.loan.clone(),
        reward_payouts: vec![],
    };
    if confirmed {
        book.check_wallet_changes(&intent.action, plan.plan.steps.first().unwrap())?;
        book.confirm(
            &intent.action,
            &mut result,
            intent.facts.loan_duration,
            intent.facts.impaired_mask,
        )?;
    }
    Ok(result)
}

struct Books<'a> {
    market: &'a Market,
    payer: Address,
    evidence: &'a ExecutionEvidence,
}

impl Books<'_> {
    fn validate(&self) -> Result<(), Error> {
        for state in [&self.evidence.before, &self.evidence.after] {
            wallet(state, self.payer)?;
            let mut accounts = BTreeSet::new();
            let mut allowances = BTreeSet::new();
            if state.outstanding_principal.len() != self.market.constituents.len()
                || state.wallets.is_empty()
                || !state.wallets.iter().all(|wallet| {
                    wallet.wallet != Address::ZERO
                        && accounts.insert(wallet.wallet)
                        && wallet.constituents.len() == self.market.constituents.len()
                        && wallet.locked_shares <= wallet.shares
                })
                || !state
                    .allowances
                    .iter()
                    .all(|a| allowances.insert((a.token, a.spender)))
            {
                return Err(dispute("incomplete or ambiguous settlement state"));
            }
        }
        let wallets = |state: &SettlementState| {
            state
                .wallets
                .iter()
                .map(|wallet| wallet.wallet)
                .collect::<BTreeSet<_>>()
        };
        if wallets(&self.evidence.before) != wallets(&self.evidence.after) {
            return Err(dispute("before and after must observe the same wallets"));
        }
        if let Some(position) = self
            .market
            .constituents
            .iter()
            .position(|asset| *asset == self.market.quote_token)
            && [&self.evidence.before, &self.evidence.after]
                .into_iter()
                .any(|state| {
                    state
                        .wallets
                        .iter()
                        .any(|wallet| wallet.quote != wallet.constituents[position])
                })
        {
            return Err(dispute(
                "quote and constituent evidence disagree for the same token",
            ));
        }
        Ok(())
    }

    fn increase(&self, wallet: Address, asset: Address) -> Result<Uint256, Error> {
        let (before, after) = self.balances(wallet, asset)?;
        after
            .checked_sub(before)
            .ok_or_else(|| dispute("expected token receipt, observed debit"))
    }

    fn decrease(&self, wallet: Address, asset: Address) -> Result<Uint256, Error> {
        let (before, after) = self.balances(wallet, asset)?;
        before
            .checked_sub(after)
            .ok_or_else(|| dispute("expected token debit, observed receipt"))
    }

    fn balances(&self, owner: Address, token: Address) -> Result<(Uint256, Uint256), Error> {
        let read = |state| {
            let wallet = wallet(state, owner)?;
            if token == self.market.basket_token {
                Ok(wallet.shares)
            } else if token == self.market.quote_token {
                Ok(wallet.quote)
            } else {
                let position = self
                    .market
                    .constituents
                    .iter()
                    .position(|&currency| currency == token)
                    .ok_or_else(|| dispute("settlement token is outside the reviewed basket"))?;
                Ok(wallet.constituents[position])
            }
        };
        Ok((read(&self.evidence.before)?, read(&self.evidence.after)?))
    }

    fn event(
        &self,
        emitter: Address,
        signature: &str,
        topics: &[Bytes32],
        data: &[u8],
    ) -> Result<(), Error> {
        let first = hash(signature);
        let mut matching = self.evidence.logs.iter().filter(|log| {
            log.emitter == emitter
                && log.topics.first() == Some(&first)
                && log.topics.get(1..) == Some(topics)
                && (signature != "Approval(address,address,uint256)" || log.data.0 == data)
        });
        if matching.next().is_none_or(|log| log.data.0 != data) || matching.next().is_some() {
            return Err(dispute(format!(
                "missing, inconsistent or ambiguous {signature} event"
            )));
        }
        Ok(())
    }
}

impl Books<'_> {
    fn confirm(
        &self,
        action: &StaticsAction,
        result: &mut StaticsSettlement,
        loan_duration: u64,
        impaired: u16,
    ) -> Result<(), Error> {
        let m = self.market;
        let payer = self.payer;
        let before = &self.evidence.before;
        let after = &self.evidence.after;
        if !matches!(
            action,
            StaticsAction::Extend { .. }
                | StaticsAction::Convert {
                    trade: Trade::Borrow { .. } | Trade::Extend { .. } | Trade::Repay { .. },
                    ..
                }
        ) && (before.loan != after.loan
            || before.outstanding_principal != after.outstanding_principal)
        {
            return Err(dispute("wallet action unexpectedly changed credit state"));
        }
        match action {
            StaticsAction::Claim {
                mask,
                expected_payouts,
            } => {
                for (index, (token, &expected)) in
                    m.reward_tokens().zip(expected_payouts).enumerate()
                {
                    let actual = self.increase(payer, token)?;
                    if (mask & (1 << index) != 0 && actual < expected)
                        || (mask & (1 << index) == 0 && actual != Uint256::ZERO)
                    {
                        return Err(dispute(
                            "reward receipt does not match the reviewed mask and amounts",
                        ));
                    }
                    if actual != Uint256::ZERO {
                        self.event(
                            m.diamond,
                            "BasketHolderRewardClaimed(uint256,address,address,uint256)",
                            &[word(m.basket_id), address(token), address(payer)],
                            &actual.to_be_bytes(),
                        )?;
                    }
                    result.reward_payouts.push(actual);
                }
            }
            StaticsAction::Mint {
                shares,
                receiver,
                maximums,
            } => {
                for (&asset, &maximum) in m.constituents.iter().zip(maximums) {
                    let spent = self.decrease(payer, asset)?;
                    if spent > maximum {
                        return Err(dispute(
                            "mint debit exceeds the reviewed constituent maximum",
                        ));
                    }
                    self.check_transfer_net(asset, payer, spent, false)?;
                }
                self.exact_increase(*receiver, m.basket_token, *shares)?;
                self.basket_event("BasketMinted", payer, *receiver, *shares)?;
            }
            StaticsAction::Redeem {
                shares,
                receiver,
                minimums,
                accept_impairment,
            } => {
                self.exact_decrease(payer, m.basket_token, *shares)?;
                self.basket_event("BasketRedeemed", payer, *receiver, *shares)?;
                if *accept_impairment {
                    self.basket_event("BasketImpairedRedeemed", payer, *receiver, *shares)?;
                }
                for (i, (&asset, &min)) in m.constituents.iter().zip(minimums).enumerate() {
                    let actual = self.increase(*receiver, asset)?;
                    if actual < min || (impaired & (1 << i) != 0 && actual != Uint256::ZERO) {
                        return Err(dispute(
                            "redemption receipt violates the constituent minimum or impairment",
                        ));
                    }
                }
            }
            StaticsAction::Extend {
                loan,
                gross_amounts,
            } => {
                self.check_extension(loan, loan_duration)?;
                for (&asset, &amount) in m.constituents.iter().zip(gross_amounts) {
                    self.exact_decrease(payer, asset, amount)?;
                }
            }
            StaticsAction::Convert { trade, quote } => {
                if self.evidence.block.timestamp > quote.deadline {
                    return Err(dispute("execution occurred after the reviewed deadline"));
                }
                let actual = match trade {
                    Trade::Buy {
                        shares,
                        receiver,
                        execution,
                    } => {
                        self.exact_increase(*receiver, m.basket_token, *shares)?;
                        let (converter, destination) = match execution {
                            WalletPath::Zap => (m.zap, *receiver),
                            WalletPath::Router => (m.pool_key.hooks, m.pool_manager),
                        };
                        self.basket_event("BasketMinted", converter, destination, *shares)?;
                        self.decrease(payer, m.quote_token)?
                    }
                    Trade::Sell {
                        shares,
                        receiver,
                        execution,
                    } => {
                        self.exact_decrease(payer, m.basket_token, *shares)?;
                        let converter = match execution {
                            WalletPath::Zap => m.zap,
                            WalletPath::Router => m.pool_key.hooks,
                        };
                        self.basket_event("BasketRedeemed", converter, converter, *shares)?;
                        self.increase(*receiver, m.quote_token)?
                    }
                    Trade::Borrow { shares, terms } => {
                        let loan = after
                            .loan
                            .as_ref()
                            .ok_or_else(|| dispute("originated loan is missing"))?;
                        let mut expected = terms.clone();
                        expected.maturity = self
                            .evidence
                            .block
                            .timestamp
                            .checked_add(loan_duration)
                            .ok_or_else(|| dispute("originated loan maturity overflow"))?;
                        if before.loan.is_some() || loan.terms != expected {
                            return Err(dispute(
                                "originated loan differs from the reviewed principal or terms",
                            ));
                        }
                        self.check_principal(&terms.principals, true)?;
                        self.check_lock(terms.borrower, terms.collateral, true)?;
                        self.exact_decrease(payer, m.basket_token, terms.fee_shares)?;
                        self.event(m.diamond, "LoanOriginated(uint256,address,uint256,address,uint256,uint256,uint256,uint256,uint256,uint40)",
                            &[word(loan.id), address(payer), word(m.basket_id)],
                            &encode_words([address(payer), word(*shares), word(terms.fee_shares), word(terms.collateral),
                                word(terms.debt_shares), word(terms.penalty_shares), word(expected.maturity.into())]))?;
                        let amount = self.increase(payer, m.quote_token)?;
                        self.credit_event("LoanBorrowedToQuote", loan.id, amount)?;
                        amount
                    }
                    Trade::Extend { loan } => {
                        self.check_extension(loan, loan_duration)?;
                        for (&asset, leg) in m.constituents.iter().zip(&quote.input.legs) {
                            let amount = leg.constituent_amount;
                            self.event(
                                m.diamond,
                                "LoanExtensionFeePaid(uint256,address,uint256,uint256)",
                                &[word(loan.id), address(asset)],
                                &encode_words([word(amount), word(amount)]),
                            )?;
                        }
                        let amount = self.decrease(payer, m.quote_token)?;
                        self.credit_event("LoanExtendedWithQuote", loan.id, amount)?;
                        amount
                    }
                    Trade::Repay { loan, .. } => {
                        if before.loan.as_ref() != Some(loan) || after.loan.is_some() {
                            return Err(dispute("repaid loan did not close"));
                        }
                        self.check_principal(&loan.terms.principals, false)?;
                        self.check_lock(loan.terms.borrower, loan.terms.collateral, false)?;
                        self.exact_decrease(loan.terms.borrower, m.basket_token, Uint256::ZERO)?;
                        self.event(
                            m.diamond,
                            "LoanRepaid(uint256,address,address)",
                            &[word(loan.id), address(loan.terms.borrower), address(payer)],
                            &[],
                        )?;
                        for (index, (&asset, &principal)) in m
                            .constituents
                            .iter()
                            .zip(&loan.terms.principals)
                            .enumerate()
                        {
                            if impaired & (1 << index) != 0 {
                                self.event(m.diamond, "LoanImpairedPrincipalWrittenOff(uint256,uint256,address,uint256)",
                                    &[word(loan.id), word(m.basket_id), address(asset)], &principal.to_be_bytes())?;
                            }
                        }
                        let amount = self.decrease(payer, m.quote_token)?;
                        self.credit_event("LoanRepaidWithQuote", loan.id, amount)?;
                        amount
                    }
                };
                let buying = trade.conversion().buying();
                if (buying && actual > quote.limit) || (!buying && actual < quote.limit) {
                    return Err(dispute(
                        "settled quote amount violates the reviewed aggregate limit",
                    ));
                }
                let receipt_wallet = match trade {
                    Trade::Sell { receiver, .. } => *receiver,
                    _ => payer,
                };
                self.check_transfer_net(m.quote_token, receipt_wallet, actual, !buying)?;
                result.actual_quote_amount = Some(actual);
            }
        }
        Ok(())
    }

    fn check_wallet_changes(&self, action: &StaticsAction, step: &PlanStep) -> Result<(), Error> {
        let PlanStep::Planned {
            expected_effects, ..
        } = step
        else {
            return Err(dispute("cannot reconcile a provisional step"));
        };
        let mut allowed_balance_changes = BTreeSet::new();
        let mut allowed_lock_changes = BTreeSet::new();
        for effect in expected_effects {
            match *effect {
                crate::Effect::Receive {
                    token, recipient, ..
                } => {
                    allowed_balance_changes.insert((recipient, token));
                }
                crate::Effect::Debit { token, owner, .. }
                | crate::Effect::Spend { token, owner, .. } => {
                    allowed_balance_changes.insert((owner, token));
                }
                crate::Effect::ShareLock { owner, .. } => {
                    allowed_lock_changes.insert(owner);
                }
                _ => {}
            }
        }
        match action {
            StaticsAction::Claim { mask, .. } => {
                for (i, token) in self.market.reward_tokens().enumerate() {
                    if mask & (1 << i) != 0 {
                        allowed_balance_changes.insert((self.payer, token));
                    }
                }
            }
            StaticsAction::Redeem { receiver, .. } => {
                for &token in &self.market.constituents {
                    allowed_balance_changes.insert((*receiver, token));
                }
            }
            _ => {}
        }
        for before in &self.evidence.before.wallets {
            let owner = before.wallet;
            let after = wallet(&self.evidence.after, owner)?;
            if before.locked_shares != after.locked_shares && !allowed_lock_changes.contains(&owner)
            {
                return Err(dispute(
                    "execution changed an unrelated wallet's share lock",
                ));
            }
            for token in self
                .market
                .reward_tokens()
                .chain(std::iter::once(self.market.quote_token))
            {
                let (previous, current) = self.balances(owner, token)?;
                if previous != current && !allowed_balance_changes.contains(&(owner, token)) {
                    return Err(dispute("execution changed an undeclared wallet balance"));
                }
            }
        }
        Ok(())
    }

    fn exact_increase(
        &self,
        wallet: Address,
        token: Address,
        amount: Uint256,
    ) -> Result<(), Error> {
        if self.increase(wallet, token)? != amount {
            return Err(dispute(
                "token received differs from the planned exact amount",
            ));
        }
        self.check_transfer_net(token, wallet, amount, true)
    }

    fn exact_decrease(
        &self,
        wallet: Address,
        token: Address,
        amount: Uint256,
    ) -> Result<(), Error> {
        if self.decrease(wallet, token)? != amount {
            return Err(dispute(
                "token debited differs from the planned exact amount",
            ));
        }
        self.check_transfer_net(token, wallet, amount, false)
    }

    fn basket_event(
        &self,
        name: &str,
        owner: Address,
        receiver: Address,
        shares: Uint256,
    ) -> Result<(), Error> {
        self.event(
            self.market.diamond,
            &format!("{name}(uint256,address,address,uint256)"),
            &[
                word(self.market.basket_id),
                address(owner),
                address(receiver),
            ],
            &shares.to_be_bytes(),
        )
    }

    fn credit_event(&self, name: &str, id: Uint256, amount: Uint256) -> Result<(), Error> {
        self.event(
            self.market.diamond,
            &format!("{name}(uint256,bytes32,address,address,uint256)"),
            &[word(id), self.market.pool_id, address(self.payer)],
            &encode_words([address(self.market.quote_token), word(amount)]),
        )
    }

    fn check_extension(&self, loan: &Loan, duration: u64) -> Result<(), Error> {
        let mut expected = loan.clone();
        expected.terms.maturity = expected
            .terms
            .maturity
            .checked_add(duration)
            .ok_or_else(|| dispute("extended maturity overflow"))?;
        if self.evidence.before.loan.as_ref() != Some(loan)
            || self.evidence.after.loan.as_ref() != Some(&expected)
            || self.evidence.before.outstanding_principal
                != self.evidence.after.outstanding_principal
            || wallet(&self.evidence.before, loan.terms.borrower)?.locked_shares
                != wallet(&self.evidence.after, loan.terms.borrower)?.locked_shares
        {
            return Err(dispute(
                "extension did not preserve collateral and advance maturity by one term",
            ));
        }
        self.event(
            self.market.diamond,
            "LoanExtended(uint256,uint40)",
            &[word(loan.id)],
            &Uint256::from(expected.terms.maturity).to_be_bytes(),
        )
    }

    fn check_principal(&self, principals: &[Uint256], added: bool) -> Result<(), Error> {
        let pairs = self
            .evidence
            .before
            .outstanding_principal
            .iter()
            .zip(&self.evidence.after.outstanding_principal);
        for ((before, after), &principal) in pairs.zip(principals) {
            let (smaller, larger) = if added {
                (*before, *after)
            } else {
                (*after, *before)
            };
            if smaller.checked_add(principal) != Some(larger) {
                return Err(dispute(
                    "constituent principal changed by an unexpected amount",
                ));
            }
        }
        Ok(())
    }

    fn check_lock(&self, owner: Address, collateral: Uint256, added: bool) -> Result<(), Error> {
        let before = wallet(&self.evidence.before, owner)?.locked_shares;
        let after = wallet(&self.evidence.after, owner)?.locked_shares;
        let (smaller, larger) = if added {
            (before, after)
        } else {
            (after, before)
        };
        if smaller.checked_add(collateral) != Some(larger) {
            return Err(dispute(
                "wallet credit lock does not match the loan collateral",
            ));
        }
        Ok(())
    }

    fn check_transfer_net(
        &self,
        token: Address,
        owner: Address,
        amount: Uint256,
        credit: bool,
    ) -> Result<(), Error> {
        let transfer = hash("Transfer(address,address,uint256)");
        let owner = address(owner);
        let mut received = Uint256::ZERO;
        let mut sent = Uint256::ZERO;
        for log in &self.evidence.logs {
            if log.emitter != token || log.topics.first() != Some(&transfer) {
                continue;
            }
            let [_, from, to] = log.topics.as_slice() else {
                return Err(dispute("invalid token transfer event topics"));
            };
            let data = Uint256::from_be_bytes(
                log.data
                    .0
                    .as_slice()
                    .try_into()
                    .map_err(|_| dispute("invalid transfer event amount"))?,
            );
            if *from == owner {
                sent = sent
                    .checked_add(data)
                    .ok_or_else(|| dispute("transfer total overflow"))?;
            }
            if *to == owner {
                received = received
                    .checked_add(data)
                    .ok_or_else(|| dispute("transfer total overflow"))?;
            }
        }
        let (smaller, larger) = if credit {
            (sent, received)
        } else {
            (received, sent)
        };
        if smaller.checked_add(amount) != Some(larger) {
            return Err(dispute(
                "token transfer events do not match the reconciled balances",
            ));
        }
        Ok(())
    }
}

fn wallet(state: &SettlementState, owner: Address) -> Result<&WalletBalances, Error> {
    state
        .wallets
        .iter()
        .find(|wallet| wallet.wallet == owner)
        .ok_or_else(|| dispute("wallet balance evidence is missing"))
}

fn allowance(state: &SettlementState, token: Address, spender: Address) -> Result<Uint256, Error> {
    state
        .allowances
        .iter()
        .find(|a| a.token == token && a.spender == spender)
        .map(|a| a.amount)
        .ok_or_else(|| dispute("missing allowance evidence"))
}

fn word(amount: Uint256) -> Bytes32 {
    Bytes32::new(amount.to_be_bytes())
}

fn address(owner: Address) -> Bytes32 {
    let mut word = [0; 32];
    word[12..].copy_from_slice(owner.as_bytes());
    Bytes32::new(word)
}

fn encode_words<const N: usize>(values: [Bytes32; N]) -> Vec<u8> {
    values.iter().flat_map(|value| *value.as_bytes()).collect()
}

fn dispute(message: impl Into<String>) -> Error {
    Error::new(ErrorCode::Settlement, message)
}
