use std::collections::BTreeSet;

use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::{
    Adapter, Address, AllowanceImpact, AllowanceRequirement, AtomicityPolicy, Bytes32, Call,
    Candidate, Deployment, ENTRY_POINT_V08, Effect, Error, ErrorCode, MAX_ALLOWANCE_OBSERVATIONS,
    MAX_USER_OPERATION_BYTES, Plan, PlanBody, PlanRequest, PlanStep, SCHEMA_VERSION, SizedEnvelope,
    Snapshot, SnapshotProvenance, Uint256,
    abi::{APPROVE, address_amount_call, measure_envelope},
};

pub const COMMITMENT_DOMAIN: &str = "EqualFlow/Core/Plan/v1";
const EIP7702_FACTORY: Address = Address::new([
    0x77, 0x02, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
]);

pub fn plan<A: Adapter>(
    adapter: &A,
    request: PlanRequest<A::Intent>,
) -> Result<Plan<A::Intent>, Error> {
    if request.schema_version != SCHEMA_VERSION {
        return Err(Error::new(
            ErrorCode::UnsupportedVersion,
            format!("supported request schema version is {SCHEMA_VERSION}"),
        ));
    }
    validate_snapshot(&request.snapshot)?;

    let requested_limit = request.policy.max_user_operation_bytes;
    if requested_limit == Some(0) {
        return Err(Error::new(
            ErrorCode::InvalidPolicy,
            "size ceiling must be positive",
        ));
    }
    let limit = requested_limit.map_or(MAX_USER_OPERATION_BYTES, |limit| {
        limit.min(MAX_USER_OPERATION_BYTES as u32) as usize
    });

    let candidate = adapter.prepare(&request.intent, &request.snapshot)?;
    validate_candidate(&candidate, request.snapshot.sender)?;
    let mut allowance = candidate
        .allowance
        .map(|requirement| {
            assess_allowance(
                &request.snapshot,
                requirement,
                request.policy.allow_exact_approval,
            )
        })
        .transpose()?;
    let steps = if let Some(impact) = &mut allowance
        && let Some(approval) = impact.proposed_approval
    {
        plan_approval_and_action(
            &request.snapshot,
            request.policy.atomicity,
            candidate,
            impact,
            approval,
            limit,
        )?
    } else {
        let envelope = measure_envelope(&request.snapshot, &candidate.calls, true, limit)?;
        vec![initial_step(
            candidate.calls,
            candidate.expected_effects,
            envelope,
        )]
    };

    let body = PlanBody {
        request,
        adapter: adapter.identity(),
        snapshot_provenance: SnapshotProvenance::CallerSupplied,
        user_operation_limit_bytes: limit,
        steps,
        allowance,
    };
    let commitment = commitment(&body)?;
    Ok(Plan {
        plan: body,
        commitment,
    })
}

/// Rebuild a saved plan with the registered adapter and compare all fields.
pub fn inspect<A: Adapter>(adapter: &A, saved: &Plan<A::Intent>) -> Result<(), Error>
where
    A::Intent: Clone + Eq,
{
    let rebuilt = plan(adapter, saved.plan.request.clone())?;
    if rebuilt != *saved {
        return Err(Error::new(
            ErrorCode::InconsistentPlan,
            "saved plan differs from the result of rebuilding its request",
        ));
    }
    Ok(())
}

fn validate_snapshot(snapshot: &Snapshot) -> Result<(), Error> {
    if snapshot.chain_id == Uint256::ZERO
        || snapshot.block_hash == Bytes32::ZERO
        || snapshot.sender == Address::ZERO
    {
        return Err(Error::new(
            ErrorCode::InvalidSnapshot,
            "chain ID, pinned block hash and sender must be nonzero",
        ));
    }
    if snapshot.entry_point.address != ENTRY_POINT_V08 {
        return Err(Error::new(
            ErrorCode::InvalidSnapshot,
            "EntryPoint must use the canonical v0.8 address",
        ));
    }
    if snapshot.proof.proof_bytes != snapshot.proof.kind.proof_bytes() {
        return Err(Error::new(
            ErrorCode::InvalidSnapshot,
            "declared proof length does not match the selected proof profile",
        ));
    }
    if snapshot.proof.tag != snapshot.proof.kind.tag() {
        return Err(Error::new(
            ErrorCode::InvalidSnapshot,
            "declared tag does not match the selected proof profile",
        ));
    }
    if let Deployment::Counterfactual { factory, .. } = snapshot.deployment
        && (factory == Address::ZERO || factory == EIP7702_FACTORY)
    {
        return Err(Error::new(
            ErrorCode::InvalidSnapshot,
            "unsupported account factory address",
        ));
    }
    let paymaster = &snapshot.paymaster_and_data.0;
    if !paymaster.is_empty()
        && (paymaster.len() < 52 || paymaster[..20].iter().all(|byte| *byte == 0))
    {
        return Err(Error::new(
            ErrorCode::InvalidSnapshot,
            "paymaster data requires a nonzero paymaster address and both 16-byte gas fields",
        ));
    }

    if snapshot.allowances.len() > MAX_ALLOWANCE_OBSERVATIONS {
        return Err(Error::new(
            ErrorCode::InvalidSnapshot,
            format!("snapshot allows at most {MAX_ALLOWANCE_OBSERVATIONS} allowance observations"),
        ));
    }

    let mut seen = BTreeSet::new();
    for allowance in &snapshot.allowances {
        if allowance.token == Address::ZERO
            || allowance.spender == Address::ZERO
            || !seen.insert((allowance.token, allowance.spender))
        {
            return Err(Error::new(
                ErrorCode::InvalidSnapshot,
                "allowance observations must have unique, nonzero token and spender addresses",
            ));
        }
    }
    Ok(())
}

fn validate_candidate(candidate: &Candidate, sender: Address) -> Result<(), Error> {
    if candidate.calls.is_empty()
        || candidate
            .calls
            .iter()
            .any(|call| call.target == Address::ZERO)
    {
        return Err(Error::new(
            ErrorCode::InvalidCandidate,
            "adapter must supply action calls with nonzero targets",
        ));
    }
    if candidate
        .calls
        .iter()
        .any(|call| call.data.0.starts_with(&APPROVE))
        || candidate
            .expected_effects
            .iter()
            .any(|effect| matches!(effect, Effect::Approve { .. }))
    {
        return Err(Error::new(
            ErrorCode::InvalidCandidate,
            "adapter must describe its allowance requirement for Core to plan approval",
        ));
    }
    if candidate.expected_effects.is_empty() {
        return Err(Error::new(
            ErrorCode::InvalidCandidate,
            "adapter must describe its expected effects",
        ));
    }
    let mut spends = candidate
        .expected_effects
        .iter()
        .filter_map(|effect| match *effect {
            Effect::Spend {
                token,
                owner,
                spender,
                maximum,
            } => Some((token, owner, spender, maximum)),
            _ => None,
        });
    let required = candidate.allowance.map(|allowance| {
        (
            allowance.token,
            sender,
            allowance.spender,
            allowance.maximum,
        )
    });
    if spends.next() != required || spends.next().is_some() {
        return Err(Error::new(
            ErrorCode::InvalidCandidate,
            "spend effects must match the allowance requirement and snapshot sender",
        ));
    }
    Ok(())
}

fn assess_allowance(
    snapshot: &Snapshot,
    requirement: AllowanceRequirement,
    allow_exact_approval: bool,
) -> Result<AllowanceImpact, Error> {
    if requirement.token == Address::ZERO
        || requirement.spender == Address::ZERO
        || requirement.maximum == Uint256::ZERO
    {
        return Err(Error::new(
            ErrorCode::InvalidCandidate,
            "allowance requirement must have a nonzero token, spender and amount",
        ));
    }

    let current = snapshot
        .allowances
        .iter()
        .find(|record| record.token == requirement.token && record.spender == requirement.spender)
        .ok_or_else(|| {
            Error::new(
                ErrorCode::MissingAllowanceObservation,
                "the pinned snapshot must contain the required token and spender allowance",
            )
        })?
        .amount;

    let proposed_approval = if current >= requirement.maximum {
        None
    } else {
        if current != Uint256::ZERO {
            return Err(Error::new(
                ErrorCode::ApprovalTransitionUnsupported,
                "an insufficient nonzero allowance requires a separately authorized reset",
            ));
        }
        if requirement.maximum == Uint256::MAX {
            return Err(Error::new(
                ErrorCode::ApprovalTransitionUnsupported,
                "the allowance requirement would create an unlimited approval",
            ));
        }
        if !allow_exact_approval {
            return Err(Error::new(
                ErrorCode::ApprovalRequired,
                "exact approval requires consent",
            ));
        }
        Some(requirement.maximum)
    };

    Ok(AllowanceImpact {
        token: requirement.token,
        spender: requirement.spender,
        maximum_spend: requirement.maximum,
        observed_allowance: current,
        proposed_approval,
        possible_remaining_allowance: proposed_approval.unwrap_or(current),
        approval_can_remain_after_approval_step: false,
    })
}

fn plan_approval_and_action(
    snapshot: &Snapshot,
    atomicity: AtomicityPolicy,
    candidate: Candidate,
    allowance: &mut AllowanceImpact,
    amount: Uint256,
    limit: usize,
) -> Result<Vec<PlanStep>, Error> {
    let approval_call = Call {
        target: allowance.token,
        value: Uint256::ZERO,
        data: address_amount_call(APPROVE, allowance.spender, amount),
    };
    let approval_effect = Effect::Approve {
        token: allowance.token,
        owner: snapshot.sender,
        spender: allowance.spender,
        amount,
    };

    let batch_calls = [std::slice::from_ref(&approval_call), &candidate.calls].concat();
    let batch = measure_envelope(snapshot, &batch_calls, true, limit);
    let batch_error = match batch {
        Ok(envelope) => {
            let mut effects = vec![approval_effect];
            effects.extend(candidate.expected_effects);
            return Ok(vec![initial_step(batch_calls, effects, envelope)]);
        }
        Err(error) => error,
    };

    if candidate.requires_atomic || atomicity == AtomicityPolicy::RequireAtomic {
        if batch_error.code == ErrorCode::AccountCapabilityMissing {
            return Err(Error::new(
                ErrorCode::AtomicityRequired,
                "atomic approval and action require account batch support",
            ));
        }
        return Err(batch_error);
    }

    let approval = measure_envelope(snapshot, std::slice::from_ref(&approval_call), true, limit)?;
    let action = measure_envelope(snapshot, &candidate.calls, false, limit)?;
    allowance.approval_can_remain_after_approval_step = true;
    Ok(vec![
        initial_step(vec![approval_call], vec![approval_effect], approval),
        PlanStep::RefreshRequired {
            id: 2,
            depends_on: 1,
            calls: candidate.calls,
            expected_effects: candidate.expected_effects,
            modeled_repeat_user_operation_bytes: action.packed_user_operation_bytes,
        },
    ])
}

fn initial_step(
    calls: Vec<Call>,
    expected_effects: Vec<Effect>,
    envelope: SizedEnvelope,
) -> PlanStep {
    PlanStep::Planned {
        id: 1,
        calls,
        expected_effects,
        envelope,
    }
}

fn commitment<I: Serialize>(body: &PlanBody<I>) -> Result<Bytes32, Error> {
    let mut canonical = serde_json::to_value(body)
        .map_err(|error| Error::new(ErrorCode::Serialization, error.to_string()))?;
    canonical.sort_all_objects();
    let bytes = serde_json::to_vec(&canonical)
        .map_err(|error| Error::new(ErrorCode::Serialization, error.to_string()))?;

    let mut hash = Sha256::new();
    hash.update(COMMITMENT_DOMAIN.as_bytes());
    hash.update([0]);
    hash.update(bytes);
    Ok(Bytes32::new(hash.finalize().into()))
}
