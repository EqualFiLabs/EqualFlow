use equalflow_core::*;
use serde::Serialize;
use serde_json::{Value, json};

const NATIVE: &str = include_str!("../examples/native-transfer.json");
const ERC20: &str = include_str!("../examples/erc20-transfer.json");
const MAX_AMOUNT: &str =
    "115792089237316195423570985008687907853269984665640564039457584007913129639935";

fn native() -> PlanRequest<TransferIntent> {
    serde_json::from_str(NATIVE).unwrap()
}

fn erc20() -> PlanRequest<TransferIntent> {
    serde_json::from_str(ERC20).unwrap()
}

fn first_envelope<I>(plan: &Plan<I>) -> &SizedEnvelope {
    let PlanStep::Planned { envelope, .. } = &plan.plan.steps[0] else {
        panic!("first step must be planned");
    };
    envelope
}

#[test]
fn transfer_calldata_matches_independent_abi_vectors() {
    for (request, expected_call, operation_bytes, signature_bytes) in [
        (
            native(),
            include_str!("fixtures/native-execute.hex"),
            6_304,
            5_647,
        ),
        (
            erc20(),
            include_str!("fixtures/erc20-execute.hex"),
            7_488,
            6_773,
        ),
    ] {
        let result = plan(&TransferAdapter, request).unwrap();
        inspect(&TransferAdapter, &result).unwrap();
        assert!(result.plan.allowance.is_none());
        let [
            PlanStep::Planned {
                calls,
                expected_effects,
                envelope,
                ..
            },
        ] = result.plan.steps.as_slice()
        else {
            panic!("reference transfer must plan exactly one step");
        };
        assert_eq!(envelope.wrapper, Wrapper::Execute);
        assert_eq!(envelope.packed_user_operation_bytes, operation_bytes);
        assert_eq!(envelope.signature_bytes, signature_bytes);
        assert_eq!(
            envelope.call_data.0,
            hex::decode(expected_call.trim().strip_prefix("0x").unwrap()).unwrap()
        );
        assert_eq!(calls.len(), 1);
        assert!(matches!(
            expected_effects.as_slice(),
            [Effect::Transfer { .. }]
        ));
    }
}

#[test]
fn size_includes_factory_and_enforces_the_boundary() {
    let mut request = erc20();
    let Deployment::Counterfactual { factory, .. } = native().snapshot.deployment else {
        panic!("expected a counterfactual fixture");
    };
    request.snapshot.deployment = Deployment::Counterfactual {
        factory,
        factory_data: HexBytes(vec![0x22; 684]),
    };
    let at_cap = plan(&TransferAdapter, request.clone()).unwrap();
    let envelope = first_envelope(&at_cap);
    assert_eq!(
        envelope.packed_user_operation_bytes,
        MAX_USER_OPERATION_BYTES
    );
    assert_eq!(&envelope.init_code.0[..20], factory.as_bytes());
    assert_eq!(&envelope.init_code.0[20..], &[0x22; 684]);

    request.policy.max_user_operation_bytes = Some(8_191);
    let too_large = plan(&TransferAdapter, request.clone()).unwrap_err();
    assert_eq!(too_large.code, ErrorCode::OperationTooLarge);
    assert_eq!(
        too_large.size_limit.unwrap(),
        SizeLimit {
            actual_bytes: 8_192,
            limit_bytes: 8_191
        }
    );

    request.policy.max_user_operation_bytes = Some(9_000);
    let Deployment::Counterfactual { factory_data, .. } = &mut request.snapshot.deployment else {
        unreachable!();
    };
    factory_data.0.push(0x23);
    let too_large = plan(&TransferAdapter, request).unwrap_err();
    assert_eq!(
        too_large.size_limit.unwrap(),
        SizeLimit {
            actual_bytes: 8_224,
            limit_bytes: 8_192
        }
    );
}

#[test]
fn paymaster_padding_and_repeat_account_are_counted() {
    let mut input = native();
    let first = plan(&TransferAdapter, input.clone()).unwrap();
    input.snapshot.deployment = Deployment::Deployed {};
    let repeat = plan(&TransferAdapter, input.clone()).unwrap();
    assert_eq!(
        first_envelope(&first).packed_user_operation_bytes,
        first_envelope(&repeat).packed_user_operation_bytes + 32
    );
    assert!(first_envelope(&repeat).init_code.0.is_empty());

    for (bytes, expected_delta) in [(52, 64), (64, 64), (65, 96)] {
        input.snapshot.paymaster_and_data = HexBytes(vec![0x77; bytes]);
        let sponsored = plan(&TransferAdapter, input.clone()).unwrap();
        assert_eq!(
            first_envelope(&sponsored).packed_user_operation_bytes,
            first_envelope(&repeat).packed_user_operation_bytes + expected_delta
        );
    }
}

#[test]
fn rejects_invalid_pinned_facts_and_policy() {
    let mut input = erc20();
    input.schema_version = 2;
    assert_eq!(
        plan(&TransferAdapter, input).unwrap_err().code,
        ErrorCode::UnsupportedVersion
    );

    let mut input = erc20();
    input.snapshot.entry_point.address = Address::ZERO;
    assert_eq!(
        plan(&TransferAdapter, input).unwrap_err().code,
        ErrorCode::InvalidSnapshot
    );

    let mut input = erc20();
    input.snapshot.proof.proof_bytes = ProofKind::LeanSphincs5646.proof_bytes();
    assert_eq!(
        plan(&TransferAdapter, input).unwrap_err().code,
        ErrorCode::InvalidSnapshot
    );

    for mut input in [native(), erc20()] {
        input.snapshot.proof.tag = 1;
        assert_eq!(
            plan(&TransferAdapter, input).unwrap_err().code,
            ErrorCode::InvalidSnapshot
        );
    }

    let mut input = erc20();
    input.snapshot.block_hash = Bytes32::ZERO;
    assert_eq!(
        plan(&TransferAdapter, input).unwrap_err().code,
        ErrorCode::InvalidSnapshot
    );

    let mut input = native();
    input.snapshot.deployment = Deployment::Counterfactual {
        factory: "0x7702000000000000000000000000000000000000"
            .parse()
            .unwrap(),
        factory_data: HexBytes::default(),
    };
    assert_eq!(
        plan(&TransferAdapter, input).unwrap_err().code,
        ErrorCode::InvalidSnapshot
    );

    for invalid in [vec![0x11; 51], vec![0; 52]] {
        let mut input = erc20();
        input.snapshot.paymaster_and_data = HexBytes(invalid);
        assert_eq!(
            plan(&TransferAdapter, input).unwrap_err().code,
            ErrorCode::InvalidSnapshot
        );
    }

    let mut input = erc20();
    input.policy.max_user_operation_bytes = Some(0);
    assert_eq!(
        plan(&TransferAdapter, input).unwrap_err().code,
        ErrorCode::InvalidPolicy
    );

    let mut input = erc20();
    input.snapshot.account = AccountCapabilities {
        execute: false,
        execute_batch: false,
    };
    assert_eq!(
        plan(&TransferAdapter, input).unwrap_err().code,
        ErrorCode::AccountCapabilityMissing
    );

    let mut input = erc20();
    input.snapshot.account.execute = false;
    let result = plan(&TransferAdapter, input).unwrap();
    assert_eq!(first_envelope(&result).wrapper, Wrapper::ExecuteBatch);
}

#[test]
fn quantities_are_full_width_and_strictly_parsed() {
    assert_eq!(MAX_AMOUNT.parse::<Uint256>().unwrap(), Uint256::MAX);
    let mut input: Value = serde_json::from_str(ERC20).unwrap();
    input["intent"]["amount"] = json!(MAX_AMOUNT);
    let parsed: PlanRequest<TransferIntent> = serde_json::from_value(input.clone()).unwrap();
    let result = plan(&TransferAdapter, parsed).unwrap();
    let PlanStep::Planned { calls, .. } = &result.plan.steps[0] else {
        unreachable!()
    };
    assert_eq!(&calls[0].data.0[36..], &Uint256::MAX.to_be_bytes());

    for invalid in [
        json!(1),
        json!("01"),
        json!("1e9"),
        json!("+1"),
        json!("-1"),
        json!("1 "),
        json!("0x01"),
        json!("115792089237316195423570985008687907853269984665640564039457584007913129639936"),
    ] {
        input["intent"]["amount"] = invalid;
        assert!(serde_json::from_value::<PlanRequest<TransferIntent>>(input.clone()).is_err());
    }
    input["intent"]["amount"] = json!("0");
    let parsed = serde_json::from_value(input).unwrap();
    assert_eq!(
        plan(&TransferAdapter, parsed).unwrap_err().code,
        ErrorCode::InvalidIntent
    );
}

#[test]
fn rejects_unknown_or_duplicate_fields_in_nested_schema() {
    let original: Value = serde_json::from_str(ERC20).unwrap();
    for (pointer, key, extra) in [
        (
            "/snapshot/deployment",
            "factory",
            json!("0x1111111111111111111111111111111111111111"),
        ),
        ("/snapshot/deployment", "factory_data", json!("0x12")),
        ("/snapshot/entry_point", "revision", json!(1)),
        ("/snapshot/proof", "extra", json!(1)),
        ("/snapshot/account", "unrecognized", json!(false)),
        ("/policy", "ignore_limit", json!(true)),
        (
            "/intent",
            "spender",
            json!("0x1111111111111111111111111111111111111111"),
        ),
    ] {
        let mut input = original.clone();
        input
            .pointer_mut(pointer)
            .unwrap()
            .as_object_mut()
            .unwrap()
            .insert(key.to_owned(), extra);
        assert!(
            serde_json::from_value::<PlanRequest<TransferIntent>>(input).is_err(),
            "{pointer}/{key}"
        );
    }
    let duplicate = ERC20.replace(
        r#""state": "deployed""#,
        r#""state": "deployed", "state": "deployed""#,
    );
    assert!(serde_json::from_str::<PlanRequest<TransferIntent>>(&duplicate).is_err());
    let duplicate_amount = ERC20.replace(
        r#""amount": "9007199254740993""#,
        r#""amount": "1", "amount": "2""#,
    );
    assert!(serde_json::from_str::<PlanRequest<TransferIntent>>(&duplicate_amount).is_err());

    for bad_recipient in ["0x2", "0x222222222222222222222222222222222222222z"] {
        let mut input = original.clone();
        input["intent"]["recipient"] = json!(bad_recipient);
        assert!(serde_json::from_value::<PlanRequest<TransferIntent>>(input).is_err());
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
struct SpendIntent {
    token: Address,
    spender: Address,
    amount: Uint256,
    require_atomic: bool,
}

struct SpendingAdapter;

impl Adapter for SpendingAdapter {
    type Intent = SpendIntent;

    fn identity(&self) -> AdapterIdentity {
        AdapterIdentity {
            name: "test_spender".to_owned(),
            version: 1,
        }
    }

    fn prepare(&self, intent: &SpendIntent, snapshot: &Snapshot) -> Result<Candidate, Error> {
        Ok(Candidate {
            calls: vec![Call {
                target: intent.spender,
                value: Uint256::ZERO,
                data: HexBytes(vec![0x11; 33]),
            }],
            expected_effects: vec![Effect::Spend {
                token: intent.token,
                owner: snapshot.sender,
                spender: intent.spender,
                maximum: intent.amount,
            }],
            allowances: vec![AllowanceRequirement {
                token: intent.token,
                spender: intent.spender,
                maximum: intent.amount,
            }],
            requires_atomic: intent.require_atomic,
        })
    }
}

fn spending_request(allowance: Uint256) -> PlanRequest<SpendIntent> {
    let mut transfer = native();
    let intent = SpendIntent {
        token: Address::new([0x33; 20]),
        spender: Address::new([0x55; 20]),
        amount: 100.into(),
        require_atomic: false,
    };
    transfer.snapshot.allowances = vec![ObservedAllowance {
        token: intent.token,
        spender: intent.spender,
        amount: allowance,
    }];
    transfer.policy.allow_exact_approval = true;
    PlanRequest {
        schema_version: transfer.schema_version,
        snapshot: transfer.snapshot,
        policy: transfer.policy,
        intent,
    }
}

#[test]
fn third_adapter_reuses_allowance_or_batches_exact_approval() {
    let existing = plan(&SpendingAdapter, spending_request(200.into())).unwrap();
    inspect(&SpendingAdapter, &existing).unwrap();
    let impact = existing.plan.allowance.unwrap();
    assert_eq!(impact.proposed_approval, None);
    assert_eq!(impact.possible_remaining_allowance, 200.into());

    let request = spending_request(Uint256::ZERO);
    let batched = plan(&SpendingAdapter, request).unwrap();
    inspect(&SpendingAdapter, &batched).unwrap();
    let [
        PlanStep::Planned {
            calls,
            expected_effects,
            envelope,
            ..
        },
    ] = batched.plan.steps.as_slice()
    else {
        panic!("expected one batch");
    };
    assert_eq!(envelope.wrapper, Wrapper::ExecuteBatch);
    assert_eq!(calls.len(), 2);
    assert_eq!(&calls[0].data.0[..4], &[0x09, 0x5e, 0xa7, 0xb3]);
    assert_eq!(
        &calls[0].data.0[16..36],
        batched.plan.request.intent.spender.as_bytes()
    );
    assert_eq!(&calls[0].data.0[36..], &Uint256::from(100).to_be_bytes());
    assert!(matches!(
        expected_effects.as_slice(),
        [Effect::Approve { .. }, Effect::Spend { .. }]
    ));
    let impact = batched.plan.allowance.unwrap();
    assert_eq!(impact.proposed_approval, Some(100.into()));
    assert_eq!(impact.possible_remaining_allowance, 100.into());
    assert!(!impact.approval_can_remain_after_approval_step);
}

#[test]
fn explicit_split_preflights_both_steps_and_preserves_dependency() {
    let mut request = spending_request(Uint256::ZERO);
    request.policy.max_user_operation_bytes = Some(6_400);
    let error = plan(&SpendingAdapter, request.clone()).unwrap_err();
    assert_eq!(error.code, ErrorCode::OperationTooLarge);

    request.policy.atomicity = AtomicityPolicy::AllowDependentSteps;
    let split = plan(&SpendingAdapter, request.clone()).unwrap();
    inspect(&SpendingAdapter, &split).unwrap();
    let [
        PlanStep::Planned { id, envelope, .. },
        PlanStep::RefreshRequired {
            id: later,
            depends_on,
            modeled_repeat_user_operation_bytes,
            ..
        },
    ] = split.plan.steps.as_slice()
    else {
        panic!("expected two dependent steps")
    };
    assert_eq!((*id, *later, *depends_on), (1, 2, 1));
    assert_eq!(envelope.packed_user_operation_bytes, 6_400);
    assert_eq!(*modeled_repeat_user_operation_bytes, 6_336);
    assert!(
        split
            .plan
            .allowance
            .unwrap()
            .approval_can_remain_after_approval_step
    );

    request.intent.require_atomic = true;
    assert_eq!(
        plan(&SpendingAdapter, request).unwrap_err().code,
        ErrorCode::OperationTooLarge
    );
}

#[test]
fn rejects_disallowed_or_unobserved_approval_changes() {
    let mut request = spending_request(10.into());
    assert_eq!(
        plan(&SpendingAdapter, request.clone()).unwrap_err().code,
        ErrorCode::ApprovalTransitionUnsupported
    );
    request.snapshot.allowances[0].amount = Uint256::ZERO;
    request.intent.amount = Uint256::MAX;
    assert_eq!(
        plan(&SpendingAdapter, request.clone()).unwrap_err().code,
        ErrorCode::ApprovalTransitionUnsupported
    );

    request.intent.amount = 100.into();
    request.policy.allow_exact_approval = false;
    assert_eq!(
        plan(&SpendingAdapter, request.clone()).unwrap_err().code,
        ErrorCode::ApprovalRequired
    );
    request.policy.allow_exact_approval = true;
    request.snapshot.account.execute_batch = false;
    assert_eq!(
        plan(&SpendingAdapter, request.clone()).unwrap_err().code,
        ErrorCode::AtomicityRequired
    );

    request.policy.atomicity = AtomicityPolicy::AllowDependentSteps;
    assert_eq!(
        plan(&SpendingAdapter, request.clone())
            .unwrap()
            .plan
            .steps
            .len(),
        2
    );

    request
        .snapshot
        .allowances
        .push(request.snapshot.allowances[0]);
    assert_eq!(
        plan(&SpendingAdapter, request.clone()).unwrap_err().code,
        ErrorCode::InvalidSnapshot
    );
    request.snapshot.allowances.clear();
    assert_eq!(
        plan(&SpendingAdapter, request).unwrap_err().code,
        ErrorCode::MissingAllowanceObservation
    );
}

#[test]
fn sizes_interop_native_first_and_repeat_envelopes() {
    let mut request = native();
    let Deployment::Counterfactual { factory_data, .. } = &mut request.snapshot.deployment else {
        unreachable!();
    };
    factory_data.0 = vec![0x12; 132];

    let first = plan(&TransferAdapter, request.clone()).unwrap();
    assert_eq!(first_envelope(&first).init_code.0.len(), 152);
    assert_eq!(first_envelope(&first).packed_user_operation_bytes, 6_432);

    request.snapshot.deployment = Deployment::Deployed {};
    let repeat = plan(&TransferAdapter, request).unwrap();
    assert_eq!(first_envelope(&repeat).packed_user_operation_bytes, 6_272);
}

struct CandidateAdapter(Candidate);

impl Adapter for CandidateAdapter {
    type Intent = SpendIntent;

    fn identity(&self) -> AdapterIdentity {
        AdapterIdentity {
            name: "candidate_test".to_owned(),
            version: 1,
        }
    }

    fn prepare(&self, _: &SpendIntent, _: &Snapshot) -> Result<Candidate, Error> {
        Ok(self.0.clone())
    }
}

#[test]
fn rejects_missing_contradictory_or_undeclared_candidate_effects() {
    let request = spending_request(Uint256::ZERO);
    let original = SpendingAdapter
        .prepare(&request.intent, &request.snapshot)
        .unwrap();
    let allowance = original.allowances[0];
    let unrelated = Address::new([0x99; 20]);

    let mut empty = original.clone();
    empty.expected_effects.clear();
    let mut unstated_spend = original.clone();
    unstated_spend.expected_effects = vec![Effect::Transfer {
        asset: Asset::Native {},
        from: request.snapshot.sender,
        to: request.intent.spender,
        amount: request.intent.amount,
    }];
    let mut undeclared_spend = original.clone();
    undeclared_spend.allowances.clear();
    let mut duplicate_spend = original.clone();
    duplicate_spend
        .expected_effects
        .push(original.expected_effects[0].clone());
    let mut duplicate_requirement = duplicate_spend.clone();
    duplicate_requirement.allowances.push(allowance);
    for candidate in [
        empty,
        unstated_spend,
        undeclared_spend,
        duplicate_spend,
        duplicate_requirement,
    ] {
        assert_eq!(
            plan(&CandidateAdapter(candidate), request.clone())
                .unwrap_err()
                .code,
            ErrorCode::InvalidCandidate
        );
    }

    for (token, owner, spender, maximum) in [
        (
            unrelated,
            request.snapshot.sender,
            allowance.spender,
            allowance.maximum,
        ),
        (
            allowance.token,
            unrelated,
            allowance.spender,
            allowance.maximum,
        ),
        (
            allowance.token,
            request.snapshot.sender,
            unrelated,
            allowance.maximum,
        ),
        (
            allowance.token,
            request.snapshot.sender,
            allowance.spender,
            101.into(),
        ),
    ] {
        let mut candidate = original.clone();
        candidate.expected_effects = vec![Effect::Spend {
            token,
            owner,
            spender,
            maximum,
        }];
        assert_eq!(
            plan(&CandidateAdapter(candidate), request.clone())
                .unwrap_err()
                .code,
            ErrorCode::InvalidCandidate
        );
    }

    let mut injected_approval_effect = original.clone();
    injected_approval_effect
        .expected_effects
        .push(Effect::Approve {
            token: allowance.token,
            owner: request.snapshot.sender,
            spender: allowance.spender,
            amount: Uint256::MAX,
        });
    let mut injected_approval_call = original;
    let mut approval_data = vec![0x09, 0x5e, 0xa7, 0xb3];
    approval_data.extend([0; 12]);
    approval_data.extend(allowance.spender.as_bytes());
    approval_data.extend(Uint256::MAX.to_be_bytes());
    injected_approval_call.calls.push(Call {
        target: allowance.token,
        value: Uint256::ZERO,
        data: HexBytes(approval_data),
    });

    for candidate in [injected_approval_effect, injected_approval_call] {
        assert_eq!(
            plan(&CandidateAdapter(candidate), request.clone())
                .unwrap_err()
                .code,
            ErrorCode::InvalidCandidate
        );
    }
}
