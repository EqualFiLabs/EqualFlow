use equalflow_core::{
    AccountCapabilities, Address, AtomicityPolicy, Bytes32, Deployment, ENTRY_POINT_V08,
    EntryPoint, EntryPointVersion, ErrorCode, HexBytes, ObservedAllowance, PlanRequest, PlanStep,
    Policy, ProofKind, ProofProfile, SCHEMA_VERSION, Snapshot, Uint256, inspect, plan,
    statics::{
        BasketStatus, BlockPin, Facts, Loan, LoanTerms, Market, PoolKey, QuoteInput, QuoteLeg,
        QuoteSource, ReviewedQuote, Route, StaticsAction, StaticsAdapter, StaticsIntent, Trade,
        WalletPath, hash_routes,
    },
};

fn address(value: u8) -> Address {
    Address::new([value; 20])
}

fn pair(a: Address, b: Address, hooks: Address, fee: u32, tick_spacing: i32) -> PoolKey {
    PoolKey {
        currency0: a.min(b),
        currency1: a.max(b),
        fee,
        tick_spacing,
        hooks,
    }
}

fn market(count: u8) -> Market {
    let quote = address(100);
    let basket = address(101);
    let key = pair(quote, basket, address(102), 0, 1);
    Market {
        chain_id: 4_663u64.into(),
        diamond: address(103),
        basket_id: 17u64.into(),
        basket_token: basket,
        constituents: (1..=count).map(address).collect(),
        quote_token: quote,
        pool_manager: address(104),
        pool_key: key,
        pool_id: key.id().unwrap(),
        zap: address(105),
        router: address(106),
    }
}

fn facts(market: &Market) -> Facts {
    Facts {
        block: BlockPin {
            chain_id: market.chain_id,
            number: 1000u64.into(),
            hash: Bytes32::new([0x17; 32]),
            timestamp: 2000,
        },
        payer: address(107),
        spendable_shares: 1000u64.into(),
        locked_shares: 500u64.into(),
        status: BasketStatus::Active,
        impaired_mask: 0,
        market_active: true,
        swaps_blocked: false,
        zap_distributor: true,
        mint_paused: false,
        redeem_paused: false,
        borrow_paused: false,
        extend_paused: false,
        buy_preset: None,
        sell_preset: None,
        loan_duration: 600,
        loan: None,
        unsupported_route_currencies: vec![],
    }
}

fn request(market: Market, facts: Facts, action: StaticsAction) -> PlanRequest<StaticsIntent> {
    let proof = ProofKind::LeanSphincs6772;
    let allowances = [
        ObservedAllowance {
            token: market.quote_token,
            spender: market.zap,
            amount: Uint256::ZERO,
        },
        ObservedAllowance {
            token: market.basket_token,
            spender: market.zap,
            amount: Uint256::ZERO,
        },
        ObservedAllowance {
            token: market.quote_token,
            spender: market.router,
            amount: Uint256::ZERO,
        },
        ObservedAllowance {
            token: market.basket_token,
            spender: market.diamond,
            amount: Uint256::ZERO,
        },
    ];
    PlanRequest {
        schema_version: SCHEMA_VERSION,
        snapshot: Snapshot {
            chain_id: market.chain_id,
            block_number: facts.block.number,
            block_hash: facts.block.hash,
            entry_point: EntryPoint {
                version: EntryPointVersion::V08,
                address: ENTRY_POINT_V08,
            },
            sender: facts.payer,
            nonce: 0u64.into(),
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
            allowances: allowances.to_vec(),
        },
        policy: Policy {
            atomicity: AtomicityPolicy::RequireAtomic,
            allow_exact_approval: true,
            max_user_operation_bytes: None,
        },
        intent: StaticsIntent {
            market,
            facts,
            action,
        },
    }
}

fn conversion(count: u8, trade: Trade) -> PlanRequest<StaticsIntent> {
    let market = market(count);
    let mut facts = facts(&market);
    let routes: Vec<_> = market
        .constituents
        .iter()
        .map(|&asset| Route {
            currencies: vec![market.quote_token, asset],
            pools: vec![pair(market.quote_token, asset, Address::ZERO, 3000, 60)],
            hook_data: vec![HexBytes::default()],
        })
        .collect();
    let hash = hash_routes(&routes).unwrap();
    facts.buy_preset = Some(hash);
    facts.sell_preset = Some(hash);
    if let Trade::Extend { loan } | Trade::Repay { loan, .. } = &trade {
        facts.loan = Some(loan.clone());
    }
    let legs = vec![
        QuoteLeg {
            constituent_amount: 500u64.into(),
            quote_amount: 0x1_000_001u64.into()
        };
        count.into()
    ];
    let quote = ReviewedQuote::new(
        QuoteInput {
            block: facts.block,
            source: QuoteSource::Preset {
                expected_hash: hash,
            },
            routes,
            legs,
            slippage_bps: 100,
        },
        &trade,
    )
    .unwrap();
    request(
        market,
        facts,
        StaticsAction::Convert {
            trade,
            quote: Box::new(quote),
        },
    )
}

fn buy(count: u8) -> PlanRequest<StaticsIntent> {
    conversion(
        count,
        Trade::Buy {
            shares: 100u64.into(),
            receiver: address(107),
            execution: WalletPath::Zap,
        },
    )
}

fn set_profile(request: &mut PlanRequest<StaticsIntent>, kind: ProofKind) {
    request.snapshot.proof = ProofProfile {
        kind,
        proof_bytes: kind.proof_bytes(),
        tag: kind.tag(),
    };
}

#[test]
fn statics_quotes_reject_stale_missing_and_cross_direction_presets() {
    let request = buy(2);
    let adapter = StaticsAdapter::new(request.intent.market.clone()).unwrap();
    let saved = plan(&adapter, request.clone()).unwrap();
    inspect(&adapter, &saved).unwrap();
    let mut changed = request.clone();
    changed.intent.facts.buy_preset = None;
    assert_eq!(
        plan(&adapter, changed).unwrap_err().code,
        ErrorCode::InvalidIntent
    );
    let mut changed = request.clone();
    changed.intent.facts.buy_preset = Some(Bytes32::new([0xff; 32]));
    assert!(plan(&adapter, changed).is_err());
    let mut changed = request.clone();
    let StaticsAction::Convert { quote, .. } = &mut changed.intent.action else {
        unreachable!()
    };
    quote.input.block.hash = Bytes32::new([0xff; 32]);
    assert!(plan(&adapter, changed).is_err());
    let mut changed = request.clone();
    let StaticsAction::Convert { quote, .. } = &mut changed.intent.action else {
        unreachable!()
    };
    quote.limit = Uint256::ZERO;
    assert!(plan(&adapter, changed).is_err());
    let mut facts = request.intent.facts.clone();
    let mut snapshot = request.snapshot.clone();
    facts.block.hash = Bytes32::new([0xff; 32]);
    snapshot.block_hash = facts.block.hash;
    assert!(
        adapter
            .verify_ready(&saved, request.intent.facts.block, &snapshot, &facts, 120)
            .is_err()
    );
    assert!(
        adapter
            .verify_ready(
                &saved,
                facts.block,
                &request.snapshot,
                &request.intent.facts,
                120
            )
            .is_err()
    );
}

#[test]
fn statics_quotes_check_locked_shares_and_zap_distributor() {
    let request = conversion(
        2,
        Trade::Sell {
            shares: 1001u64.into(),
            receiver: address(107),
            execution: WalletPath::Zap,
        },
    );
    let adapter = StaticsAdapter::new(request.intent.market.clone()).unwrap();
    assert!(
        plan(&adapter, request.clone())
            .unwrap_err()
            .message
            .contains("1000 spendable, 500 locked")
    );
    let mut changed = request;
    if let StaticsAction::Convert {
        trade: Trade::Sell { shares, .. },
        ..
    } = &mut changed.intent.action
    {
        *shares = 1000u64.into();
    }
    changed.intent.facts.zap_distributor = false;
    assert!(plan(&adapter, changed.clone()).is_err());
    changed.intent.facts.zap_distributor = true;
    let saved = plan(&adapter, changed).unwrap();
    let a = saved.plan.allowances().next().unwrap();
    assert_eq!(
        (a.token, a.spender),
        (
            saved.plan.request.intent.market.basket_token,
            saved.plan.request.intent.market.zap
        )
    );
}

#[test]
fn statics_quotes_explicit_impaired_redemption_and_basket_status() {
    let market = market(2);
    let adapter = StaticsAdapter::new(market.clone()).unwrap();
    let mut facts = facts(&market);
    facts.status = BasketStatus::ExitOnly;
    facts.redeem_paused = true;
    facts.impaired_mask = 2;
    let action = StaticsAction::Redeem {
        shares: 20u64.into(),
        receiver: facts.payer,
        minimums: vec![4u64.into(), Uint256::ZERO],
        accept_impairment: false,
    };
    let mut request = request(market, facts, action);
    assert!(plan(&adapter, request.clone()).is_err());
    if let StaticsAction::Redeem {
        accept_impairment, ..
    } = &mut request.intent.action
    {
        *accept_impairment = true;
    }
    assert!(plan(&adapter, request.clone()).is_ok());
    request.intent.facts.status = BasketStatus::Quarantined;
    assert!(plan(&adapter, request.clone()).is_err());
    request.intent.facts.redeem_paused = false;
    assert!(plan(&adapter, request.clone()).is_ok());
    if let StaticsAction::Redeem { minimums, .. } = &mut request.intent.action {
        minimums[1] = 1u64.into();
    }
    assert!(plan(&adapter, request).is_err());
}

#[test]
fn statics_quotes_plan_each_constituent_allowance_without_redundant_approvals() {
    let market = market(3);
    let facts = facts(&market);
    let adapter = StaticsAdapter::new(market.clone()).unwrap();
    let mut request = request(
        market.clone(),
        facts,
        StaticsAction::Mint {
            shares: 100u64.into(),
            receiver: address(107),
            maximums: vec![5u64.into(), 7u64.into(), Uint256::ZERO],
        },
    );
    request.snapshot.allowances.extend([
        ObservedAllowance {
            token: address(1),
            spender: market.diamond,
            amount: Uint256::ZERO,
        },
        ObservedAllowance {
            token: address(2),
            spender: market.diamond,
            amount: 12u64.into(),
        },
    ]);
    let saved = plan(&adapter, request.clone()).unwrap();
    let permissions: Vec<_> = saved.plan.allowances().collect();
    assert_eq!(permissions.len(), 2);
    assert_eq!(permissions[0].proposed_approval, Some(5u64.into()));
    assert_eq!(permissions[1].proposed_approval, None);
    assert!(matches!(&saved.plan.steps[..], [PlanStep::Planned { calls, .. }] if calls.len() == 2));
    request.snapshot.account.execute_batch = false;
    assert_eq!(
        plan(&adapter, request.clone()).unwrap_err().code,
        ErrorCode::AtomicityRequired
    );
    request.policy.atomicity = AtomicityPolicy::AllowDependentSteps;
    assert_eq!(plan(&adapter, request.clone()).unwrap().plan.steps.len(), 2);
    request.intent.facts.mint_paused = true;
    assert!(plan(&adapter, request).is_err());
}

fn loan(market: &Market, maturity: u64, borrower: Address) -> Loan {
    Loan {
        id: Uint256::ZERO,
        terms: LoanTerms {
            borrower,
            basket_id: market.basket_id,
            collateral: 150u64.into(),
            fee_shares: 5u64.into(),
            debt_shares: 110u64.into(),
            penalty_shares: 6u64.into(),
            maturity,
            principals: vec![500u64.into(); market.constituents.len()],
        },
    }
}

#[test]
fn statics_quotes_credit_uses_zap_spender_and_maturity_and_repayment_skips_impaired_legs() {
    let market = market(2);
    let owner = address(107);
    let adapter = StaticsAdapter::new(market.clone()).unwrap();
    let terms = loan(&market, 2025, owner);
    let mut extend = conversion(
        2,
        Trade::Extend {
            loan: terms.clone(),
        },
    );
    let saved = plan(&adapter, extend.clone()).unwrap();
    let StaticsAction::Convert { quote, .. } = &saved.plan.request.intent.action else {
        unreachable!()
    };
    assert_eq!(quote.deadline, 2025);
    let a = saved.plan.allowances().next().unwrap();
    assert_eq!((a.token, a.spender), (market.quote_token, market.zap));
    assert!(
        matches!(&saved.plan.steps[..], [PlanStep::Planned { calls, .. }]
        if calls.last().unwrap().target == market.diamond)
    );

    let mut current = extend.intent.facts.clone();
    current.loan.as_mut().unwrap().terms.maturity += 1;
    assert!(
        adapter
            .verify_ready(
                &saved,
                extend.intent.facts.block,
                &extend.snapshot,
                &current,
                120
            )
            .is_err()
    );
    let mut wrong_owner = terms.clone();
    wrong_owner.terms.borrower = address(255);
    extend.intent.facts.loan = Some(wrong_owner.clone());
    if let StaticsAction::Convert { trade, .. } = &mut extend.intent.action {
        *trade = Trade::Extend { loan: wrong_owner };
    }
    assert!(plan(&adapter, extend).is_err());

    let trade = Trade::Repay {
        loan: terms,
        accept_impairment: true,
    };
    let mut repay = conversion(2, trade.clone());
    repay.intent.facts.impaired_mask = 2;
    repay.intent.facts.status = BasketStatus::ExitOnly;
    assert!(plan(&adapter, repay.clone()).is_err());
    let StaticsAction::Convert { quote, .. } = &mut repay.intent.action else {
        unreachable!()
    };
    let mut input = quote.input.clone();
    input.legs[1] = QuoteLeg {
        constituent_amount: Uint256::ZERO,
        quote_amount: Uint256::ZERO,
    };
    **quote = ReviewedQuote::new(input, &trade).unwrap();
    assert_eq!(quote.route_limits[1], Uint256::ZERO);
    assert!(plan(&adapter, repay).is_ok());
}

#[test]
fn statics_quotes_separate_leg_rounding_and_cap_unadjusted_quote() {
    let request = buy(2);
    let StaticsAction::Convert { trade, quote } = request.intent.action else {
        unreachable!()
    };
    let mut input = quote.input;
    input.legs[0].quote_amount = 101u64.into();
    input.legs[1].quote_amount = 101u64.into();
    let quote = ReviewedQuote::new(input.clone(), &trade).unwrap();
    assert_eq!(quote.limit, 205u64.into());
    assert_eq!(quote.route_limits, vec![103u64.into(); 2]);

    let max_signed: Uint256 = "170141183460469231731687303715884105727".parse().unwrap();
    input.legs[0].quote_amount = max_signed;
    input.legs[1].quote_amount = Uint256::ZERO;
    assert!(ReviewedQuote::new(input.clone(), &trade).unwrap().limit > max_signed);
    input.legs[1].quote_amount = 1u64.into();
    let sell = Trade::Sell {
        shares: 100u64.into(),
        receiver: address(107),
        execution: WalletPath::Zap,
    };
    assert!(ReviewedQuote::new(input, &sell).is_err());
}

#[test]
fn statics_quotes_profile_limits_and_approval_step_requires_refresh() {
    let mut request = buy(16);
    let creation = Deployment::Counterfactual {
        factory: address(108),
        factory_data: HexBytes(vec![42; 132]),
    };
    request.snapshot.deployment = creation.clone();
    let adapter = StaticsAdapter::new(request.intent.market.clone()).unwrap();
    let too_large = plan(&adapter, request.clone()).unwrap_err();
    assert_eq!(too_large.code, ErrorCode::OperationTooLarge);
    let size = too_large.size_limit.unwrap();
    assert_eq!((size.actual_bytes, size.limit_bytes), (8384, 8192));
    request.policy.atomicity = AtomicityPolicy::AllowDependentSteps;
    let split = plan(&adapter, request.clone()).unwrap();
    let [
        PlanStep::Planned {
            calls, envelope, ..
        },
        PlanStep::RefreshRequired {
            depends_on,
            modeled_repeat_user_operation_bytes,
            ..
        },
    ] = &split.plan.steps[..]
    else {
        panic!("expected a provisional buy");
    };
    assert_eq!(*depends_on, 1);
    assert_eq!(*modeled_repeat_user_operation_bytes, 7872);
    assert_eq!(calls.len(), 1);
    assert!(
        split
            .plan
            .allowances()
            .next()
            .unwrap()
            .approval_can_remain_after_approval_step
    );
    assert_eq!(
        adapter
            .verify_ready(
                &split,
                request.intent.facts.block,
                &request.snapshot,
                &request.intent.facts,
                120
            )
            .unwrap(),
        envelope
    );

    let mut deployed = request.clone();
    deployed.snapshot.deployment = Deployment::Deployed {};
    deployed.policy.atomicity = AtomicityPolicy::RequireAtomic;
    assert_eq!(
        plan(&adapter, deployed.clone())
            .unwrap_err()
            .size_limit
            .unwrap()
            .actual_bytes,
        8224
    );
    request.policy.atomicity = AtomicityPolicy::RequireAtomic;
    for (mut request, expected) in [(request, 7264), (deployed, 7104)] {
        set_profile(&mut request, ProofKind::LeanSphincs5646);
        let saved = plan(&adapter, request).unwrap();
        let [PlanStep::Planned { envelope, .. }] = &saved.plan.steps[..] else {
            panic!("expected one ready buy");
        };
        assert_eq!(envelope.packed_user_operation_bytes, expected);
    }

    let mut extend = conversion(
        16,
        Trade::Extend {
            loan: loan(&market(16), 4000, address(107)),
        },
    );
    extend.snapshot.deployment = creation;
    assert_eq!(
        plan(&adapter, extend.clone())
            .unwrap_err()
            .size_limit
            .unwrap()
            .actual_bytes,
        8352
    );
    extend.snapshot.deployment = Deployment::Deployed {};
    let saved = plan(&adapter, extend.clone()).unwrap();
    let [PlanStep::Planned { envelope, .. }] = &saved.plan.steps[..] else {
        panic!("expected one ready extension");
    };
    assert_eq!(envelope.packed_user_operation_bytes, 8192);
    extend.policy.max_user_operation_bytes = Some(8191);
    assert_eq!(
        plan(&adapter, extend).unwrap_err().code,
        ErrorCode::OperationTooLarge
    );
}

#[test]
fn statics_quotes_incomplete_workflow_reports_surviving_allowance_and_requires_new_quote() {
    use equalflow_core::statics::{
        ExecutionEvidence, ReceiptLog, SettlementState, WalletBalances, reconcile,
    };
    use sha3::{Digest, Keccak256};

    let mut request = buy(16);
    request.snapshot.deployment = Deployment::Counterfactual {
        factory: address(108),
        factory_data: HexBytes(vec![42; 132]),
    };
    request.policy.atomicity = AtomicityPolicy::AllowDependentSteps;
    let adapter = StaticsAdapter::new(request.intent.market.clone()).unwrap();
    let saved = plan(&adapter, request.clone()).unwrap();
    let permission = saved.plan.allowances().next().unwrap();
    let approved = permission.proposed_approval.unwrap();
    let [
        PlanStep::Planned { envelope, .. },
        PlanStep::RefreshRequired { .. },
    ] = &saved.plan.steps[..]
    else {
        panic!("expected approval and provisional action");
    };
    let payer = request.snapshot.sender;
    let state = |amount| SettlementState {
        wallets: vec![WalletBalances {
            wallet: payer,
            shares: 1500u64.into(),
            locked_shares: 500u64.into(),
            quote: 5_000_000u64.into(),
            constituents: vec![Uint256::ZERO; 16],
        }],
        allowances: vec![ObservedAllowance {
            token: permission.token,
            spender: permission.spender,
            amount,
        }],
        outstanding_principal: vec![Uint256::ZERO; 16],
        loan: None,
    };
    let address_word = |address: Address| {
        let mut word = [0; 32];
        word[12..].copy_from_slice(address.as_bytes());
        Bytes32::new(word)
    };
    let evidence = ExecutionEvidence {
        block: request.intent.facts.block,
        account: request.snapshot.sender,
        nonce: request.snapshot.nonce,
        calldata: envelope.call_data.clone(),
        succeeded: true,
        logs: vec![ReceiptLog {
            emitter: permission.token,
            topics: vec![
                Bytes32::new(Keccak256::digest("Approval(address,address,uint256)").into()),
                address_word(request.snapshot.sender),
                address_word(permission.spender),
            ],
            data: HexBytes(approved.to_be_bytes().to_vec()),
        }],
        before: state(Uint256::ZERO),
        after: state(approved),
    };
    let status = reconcile(&adapter, &saved, &evidence).unwrap();
    assert!(!status.action_confirmed);
    assert!(status.recovery_required);
    assert_eq!(status.surviving_allowances[0].amount, approved);
    let mut wrong_timestamp = evidence.clone();
    wrong_timestamp.block.timestamp += 1;
    assert!(reconcile(&adapter, &saved, &wrong_timestamp).is_err());
    let mut missing_payer = evidence.clone();
    missing_payer.before.wallets[0].wallet = address(250);
    missing_payer.after.wallets[0].wallet = address(250);
    assert!(reconcile(&adapter, &saved, &missing_payer).is_err());
    let mut forged = evidence.clone();
    forged.logs[0].emitter = address(254);
    assert_eq!(
        reconcile(&adapter, &saved, &forged).unwrap_err().code,
        ErrorCode::Settlement
    );
    let mut forged = evidence.clone();
    forged.after.outstanding_principal[0] = 1u64.into();
    assert!(reconcile(&adapter, &saved, &forged).is_err());
    let mut forged = evidence.clone();
    forged.before.allowances.push(ObservedAllowance {
        token: address(200),
        spender: address(201),
        amount: Uint256::ZERO,
    });
    forged.after.allowances.push(ObservedAllowance {
        token: address(200),
        spender: address(201),
        amount: 1u64.into(),
    });
    assert!(reconcile(&adapter, &saved, &forged).is_err());

    request.snapshot.deployment = Deployment::Deployed {};
    request.snapshot.nonce = 1u64.into();
    request.snapshot.block_number = 1001u64.into();
    request.snapshot.block_hash = Bytes32::new([0x22; 32]);
    request.snapshot.allowances[0].amount = approved;
    request.intent.facts.block.number = request.snapshot.block_number;
    request.intent.facts.block.hash = request.snapshot.block_hash;
    request.intent.facts.block.timestamp += 10;
    assert!(
        adapter
            .verify_ready(
                &saved,
                saved.plan.request.intent.facts.block,
                &request.snapshot,
                &request.intent.facts,
                120
            )
            .is_err()
    );
    assert!(
        plan(&adapter, request.clone()).is_err(),
        "old quote cannot authorize the dependent buy"
    );
    let StaticsAction::Convert { trade, quote } = &mut request.intent.action else {
        unreachable!()
    };
    let mut input = quote.input.clone();
    input.block = request.intent.facts.block;
    **quote = ReviewedQuote::new(input, trade).unwrap();
    let next = plan(&adapter, request).unwrap();
    let [
        PlanStep::Planned {
            calls, envelope, ..
        },
    ] = &next.plan.steps[..]
    else {
        panic!("fresh deployment and approval should permit purchase");
    };
    assert_eq!(calls.len(), 1);
    assert!(
        next.plan
            .allowances()
            .next()
            .unwrap()
            .proposed_approval
            .is_none()
    );
    assert_ne!(next.commitment, saved.commitment);
    let reverted = ExecutionEvidence {
        block: next.plan.request.intent.facts.block,
        account: next.plan.request.snapshot.sender,
        nonce: next.plan.request.snapshot.nonce,
        calldata: envelope.call_data.clone(),
        succeeded: false,
        logs: vec![],
        before: state(approved),
        after: state(approved),
    };
    let status = reconcile(&adapter, &next, &reverted).unwrap();
    assert!(status.recovery_required);
    assert!(!status.action_confirmed);
    assert_eq!(status.surviving_allowances[0].amount, approved);
}

#[test]
fn statics_settlement_reward_requires_matching_event_and_wallet_effect() {
    use equalflow_core::statics::{
        ExecutionEvidence, ReceiptLog, SettlementState, WalletBalances, reconcile,
    };
    use sha3::{Digest, Keccak256};

    let market = market(2);
    let facts = facts(&market);
    let payer = facts.payer;
    let payout: Uint256 = 4u64.into();
    let saved = request(
        market.clone(),
        facts.clone(),
        StaticsAction::Claim {
            mask: 2,
            expected_payouts: vec![Uint256::ZERO, payout, Uint256::ZERO],
        },
    );
    let adapter = StaticsAdapter::new(market.clone()).unwrap();
    let saved = plan(&adapter, saved).unwrap();
    let [PlanStep::Planned { envelope, .. }] = &saved.plan.steps[..] else {
        unreachable!()
    };
    let state = |constituent_balance| SettlementState {
        wallets: vec![WalletBalances {
            wallet: payer,
            shares: 1500u64.into(),
            locked_shares: 500u64.into(),
            quote: Uint256::ZERO,
            constituents: vec![constituent_balance, Uint256::ZERO],
        }],
        allowances: vec![],
        outstanding_principal: vec![Uint256::ZERO; 2],
        loan: None,
    };
    let address_word = |address: Address| {
        let mut word = [0; 32];
        word[12..].copy_from_slice(address.as_bytes());
        Bytes32::new(word)
    };
    let token = market.constituents[0];
    let event = ReceiptLog {
        emitter: market.diamond,
        topics: vec![
            Bytes32::new(
                Keccak256::digest("BasketHolderRewardClaimed(uint256,address,address,uint256)")
                    .into(),
            ),
            Bytes32::new(market.basket_id.to_be_bytes()),
            address_word(token),
            address_word(payer),
        ],
        data: HexBytes(payout.to_be_bytes().to_vec()),
    };
    let evidence = ExecutionEvidence {
        block: facts.block,
        account: payer,
        nonce: saved.plan.request.snapshot.nonce,
        calldata: envelope.call_data.clone(),
        succeeded: true,
        logs: vec![event],
        before: state(7u64.into()),
        after: state(11u64.into()),
    };
    let report = reconcile(&adapter, &saved, &evidence).unwrap();
    assert!(report.action_confirmed);
    assert_eq!(
        report.reward_payouts,
        [Uint256::ZERO, payout, Uint256::ZERO]
    );
    let mut changed = evidence.clone();
    changed.after.wallets[0].locked_shares = 499u64.into();
    assert!(reconcile(&adapter, &saved, &changed).is_err());
    let mut changed = evidence.clone();
    changed.logs[0].data = HexBytes([0; 32].to_vec());
    assert!(reconcile(&adapter, &saved, &changed).is_err());
    let mut changed = evidence;
    changed.after.wallets[0].constituents[0] = 10u64.into();
    assert!(reconcile(&adapter, &saved, &changed).is_err());
}
