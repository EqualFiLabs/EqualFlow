use std::{error, fmt};

use serde::{Deserialize, Serialize};

use crate::{Address, Bytes32, HexBytes, Uint256};

pub const SCHEMA_VERSION: u32 = 1;
pub const MAX_USER_OPERATION_BYTES: usize = 8_192;
pub const MAX_ALLOWANCE_OBSERVATIONS: usize = 256;
pub const ENTRY_POINT_V08: Address = Address::new([
    0x43, 0x37, 0x08, 0x4d, 0x9e, 0x25, 0x5f, 0xf0, 0x70, 0x24, 0x61, 0xcf, 0x88, 0x95, 0xce, 0x9e,
    0x3b, 0x5f, 0xf1, 0x08,
]);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanRequest<I> {
    pub schema_version: u32,
    pub snapshot: Snapshot,
    pub policy: Policy,
    pub intent: I,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    pub chain_id: Uint256,
    pub block_number: Uint256,
    pub block_hash: Bytes32,
    pub entry_point: EntryPoint,
    pub sender: Address,
    pub nonce: Uint256,
    pub deployment: Deployment,
    pub account: AccountCapabilities,
    pub proof: ProofProfile,
    pub paymaster_and_data: HexBytes,
    pub allowances: Vec<ObservedAllowance>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EntryPoint {
    pub version: EntryPointVersion,
    pub address: Address,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum EntryPointVersion {
    #[serde(rename = "0.8")]
    V08,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
pub enum Deployment {
    Deployed {},
    Counterfactual {
        factory: Address,
        factory_data: HexBytes,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccountCapabilities {
    pub execute: bool,
    pub execute_batch: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProofProfile {
    pub kind: ProofKind,
    pub proof_bytes: u16,
    pub tag: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProofKind {
    #[serde(rename = "lean_sphincs_5646")]
    LeanSphincs5646,
    #[serde(rename = "lean_sphincs_6772_model")]
    LeanSphincs6772Model,
    #[serde(rename = "lean_sphincs_6772")]
    LeanSphincs6772,
}

impl ProofKind {
    pub const fn tag(self) -> u8 {
        match self {
            Self::LeanSphincs5646 | Self::LeanSphincs6772Model | Self::LeanSphincs6772 => 0,
        }
    }

    pub const fn proof_bytes(self) -> u16 {
        match self {
            Self::LeanSphincs5646 => 5_646,
            Self::LeanSphincs6772Model | Self::LeanSphincs6772 => 6_772,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    pub atomicity: AtomicityPolicy,
    pub allow_exact_approval: bool,
    pub max_user_operation_bytes: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AtomicityPolicy {
    RequireAtomic,
    AllowDependentSteps,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ObservedAllowance {
    pub token: Address,
    pub spender: Address,
    pub amount: Uint256,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Call {
    pub target: Address,
    pub value: Uint256,
    pub data: HexBytes,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Asset {
    Native {},
    Erc20 { token: Address },
}

/// Adapter-described effects. The planner records these as expectations.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Effect {
    Transfer {
        asset: Asset,
        from: Address,
        to: Address,
        amount: Uint256,
    },
    Spend {
        token: Address,
        owner: Address,
        spender: Address,
        maximum: Uint256,
    },
    Approve {
        token: Address,
        owner: Address,
        spender: Address,
        amount: Uint256,
    },
    Receive {
        token: Address,
        recipient: Address,
        minimum: Uint256,
    },
    Debit {
        token: Address,
        owner: Address,
        amount: Uint256,
    },
    ShareLock {
        token: Address,
        owner: Address,
        shares: Uint256,
        release: bool,
    },
    LoanMaturity {
        lender: Address,
        loan_id: Uint256,
        maturity: u64,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AllowanceRequirement {
    pub token: Address,
    pub spender: Address,
    pub maximum: Uint256,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Plan<I> {
    pub plan: PlanBody<I>,
    pub commitment: Bytes32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanBody<I> {
    pub request: PlanRequest<I>,
    pub adapter: AdapterIdentity,
    pub snapshot_provenance: SnapshotProvenance,
    pub user_operation_limit_bytes: usize,
    pub steps: Vec<PlanStep>,
    pub allowance: Option<AllowanceImpact>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub additional_allowances: Vec<AllowanceImpact>,
}

impl<I> PlanBody<I> {
    pub fn allowances(&self) -> impl Iterator<Item = &AllowanceImpact> {
        self.allowance.iter().chain(&self.additional_allowances)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdapterIdentity {
    pub name: String,
    pub version: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SnapshotProvenance {
    CallerSupplied,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case", deny_unknown_fields)]
pub enum PlanStep {
    Planned {
        id: u32,
        calls: Vec<Call>,
        expected_effects: Vec<Effect>,
        envelope: SizedEnvelope,
    },
    RefreshRequired {
        id: u32,
        depends_on: u32,
        calls: Vec<Call>,
        expected_effects: Vec<Effect>,
        modeled_repeat_user_operation_bytes: usize,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Wrapper {
    Execute,
    ExecuteBatch,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SizedEnvelope {
    pub wrapper: Wrapper,
    pub init_code: HexBytes,
    pub call_data: HexBytes,
    pub signature_bytes: usize,
    pub packed_user_operation_bytes: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AllowanceImpact {
    pub token: Address,
    pub spender: Address,
    pub maximum_spend: Uint256,
    pub observed_allowance: Uint256,
    pub proposed_approval: Option<Uint256>,
    pub possible_remaining_allowance: Uint256,
    pub approval_can_remain_after_approval_step: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    InvalidJson,
    Usage,
    Io,
    UnsupportedVersion,
    InvalidSnapshot,
    InvalidPolicy,
    InvalidIntent,
    InvalidCandidate,
    MissingAllowanceObservation,
    ApprovalRequired,
    ApprovalTransitionUnsupported,
    AccountCapabilityMissing,
    AtomicityRequired,
    OperationTooLarge,
    Serialization,
    InconsistentPlan,
    UnsupportedExecution,
    AccountIdentity,
    ExecutionPolicy,
    InvalidAuthorization,
    Simulation,
    Signing,
    Journal,
    ReservationConflict,
    Submission,
    Settlement,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Error {
    pub code: ErrorCode,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size_limit: Option<SizeLimit>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct SizeLimit {
    pub actual_bytes: usize,
    pub limit_bytes: usize,
}

impl Error {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            size_limit: None,
        }
    }

    pub(crate) fn too_large(actual_bytes: usize, limit_bytes: usize) -> Self {
        Self {
            code: ErrorCode::OperationTooLarge,
            message: format!(
                "packed UserOperation is {actual_bytes} bytes with a {limit_bytes}-byte ceiling"
            ),
            size_limit: Some(SizeLimit {
                actual_bytes,
                limit_bytes,
            }),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl error::Error for Error {}
