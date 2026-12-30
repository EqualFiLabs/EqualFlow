//! EntryPoint v0.8 execution on the disposable account profile. The host owns
//! the release pins, authorization policy, signer custody and RPC transport.

mod journal;
mod recovery;
mod rpc;
mod wire;

pub use journal::{ExecutionRecord, Journal, Phase};
pub use recovery::{AccountState, Block, ContractIdentity, RecoveryDescriptor, ReleaseManifest};
pub use rpc::{Rpc, V08};
pub use wire::{FeePrices, GasLimits, Operation, keccak};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{
    AccountCapabilities, Asset, Bytes32, Call, Deployment, Effect, Error, ErrorCode, HexBytes,
    MAX_USER_OPERATION_BYTES, Plan, PlanStep, ProofKind, TransferAdapter, TransferIntent, Uint256,
    abi::{encode_calls, measure_envelope},
    inspect,
};

use self::{
    journal::journal_error,
    recovery::{identity_error, key_words},
    wire::selector,
};

const REVIEW_DOMAIN: &[u8] = b"EqualFlow execution authorization v1\0";
const VALIDATION_LIMIT: u64 = 500_000;
const VALIDATION_SLACK: u64 = 140_000;
const GAS_SLACK: u64 = 4_000;

/// A trusted custody provider. The supplied identifier is stable across
/// restarts and is also the EntryPoint digest signed by the provider.
pub trait Signer {
    fn public_key(&self) -> Result<HexBytes, Error>;
    fn sign_once(&mut self, profile: ProofKind, operation: Bytes32) -> Result<HexBytes, Error>;
    fn recovered_proof(
        &self,
        _profile: ProofKind,
        _operation: Bytes32,
    ) -> Result<Option<HexBytes>, Error> {
        Ok(None)
    }
    fn verify(
        &self,
        profile: ProofKind,
        public_key: &HexBytes,
        operation: Bytes32,
        proof: &[u8],
    ) -> Result<bool, Error>;
}

/// Trusted host budget and freshness limits. These are independent of any
/// limits supplied by a planner caller. Token code hashes opt specific ERC-20
/// implementations into the supported exact-transfer semantics.
#[derive(Clone, Debug)]
pub struct ExecutionPolicy {
    pub max_user_operation_bytes: usize,
    pub max_fee_per_gas: u64,
    pub max_total_fee: Uint256,
    pub max_native_exposure: Uint256,
    pub max_snapshot_age_seconds: u64,
    pub max_authorization_seconds: u64,
    pub confirmations: u64,
    pub tokens: Vec<ContractIdentity>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    Transfer { effect: Effect },
    RotateOwner { next_key: HexBytes },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Review {
    pub manifest: ReleaseManifest,
    pub recovery: RecoveryDescriptor,
    pub account: AccountState,
    pub plan_commitment: Bytes32,
    pub step_id: u32,
    pub operation: Operation,
    pub operation_hash: Bytes32,
    pub action: Action,
    pub call: Call,
    pub gas_quote: GasLimits,
    pub max_total_fee: Uint256,
    pub max_native_exposure: Uint256,
    pub expires_at: u64,
    pub confirmations: u64,
    pub authorization_digest: Bytes32,
}

/// A one-operation grant from an independent trusted host. Applications can
/// show the review and return the digest after an owner approves it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Authorization {
    pub review_digest: Bytes32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settlement {
    pub transaction_hash: Bytes32,
    pub block: Block,
    pub nonce: Uint256,
    pub succeeded: bool,
    pub actual_gas_used: Uint256,
    pub actual_gas_cost: Uint256,
    pub confirmed_action: Option<Action>,
}

/// Trusted adapter to the node and bundler. Core independently finalizes the
/// operation and owns all authorization, custody, retry and journal decisions.
/// Implementations must read canonical chain data and must never sign.
pub trait Backend {
    fn account(
        &self,
        manifest: &ReleaseManifest,
        recovery: &RecoveryDescriptor,
    ) -> Result<AccountState, Error>;
    fn block(&self, number: Uint256) -> Result<Option<Block>, Error>;
    fn check_prices(&self, block: &Block, prices: FeePrices) -> Result<(), Error>;
    fn estimate(
        &self,
        manifest: &ReleaseManifest,
        operation: &Operation,
    ) -> Result<GasLimits, Error>;
    fn simulate(
        &self,
        manifest: &ReleaseManifest,
        account: &AccountState,
        operation: &Operation,
        call: &Call,
        action: &Action,
    ) -> Result<(), Error>;
    fn entry_point_digest(
        &self,
        manifest: &ReleaseManifest,
        block: &Block,
        operation: &Operation,
    ) -> Result<Bytes32, Error>;
    fn check_token(&self, block: &Block, token: ContractIdentity) -> Result<(), Error>;
    fn submit(&self, manifest: &ReleaseManifest, operation: &Operation) -> Result<Bytes32, Error>;
    fn pending(&self, review: &Review, operation: &Operation) -> Result<bool, Error>;
    fn settlement(&self, review: &Review) -> Result<Option<Settlement>, Error>;
}

pub struct Executor<'a, B> {
    backend: &'a B,
    manifest: &'a ReleaseManifest,
    policy: &'a ExecutionPolicy,
}

impl<'a, B: Backend> Executor<'a, B> {
    pub fn new(
        backend: &'a B,
        manifest: &'a ReleaseManifest,
        policy: &'a ExecutionPolicy,
    ) -> Result<Self, Error> {
        manifest.validate()?;
        if policy.max_user_operation_bytes == 0
            || policy.confirmations == 0
            || policy.max_authorization_seconds == 0
        {
            return Err(policy_error(
                "operation limit, validity window and confirmation threshold must be positive",
            ));
        }
        Ok(Self {
            backend,
            manifest,
            policy,
        })
    }

    pub fn recover(
        &self,
        recovery: &RecoveryDescriptor,
        signer: &impl Signer,
    ) -> Result<AccountState, Error> {
        let state = self.backend.account(self.manifest, recovery)?;
        if state.sender != recovery.derive_sender(self.manifest)?
            || signer.public_key()? != state.active_key
        {
            return Err(identity_error(
                "signer does not control the recovered account",
            ));
        }
        Ok(state)
    }

    pub fn prepare_transfer(
        &self,
        plan: &Plan<TransferIntent>,
        recovery: &RecoveryDescriptor,
        prices: FeePrices,
        expires_at: u64,
    ) -> Result<Review, Error> {
        inspect(&TransferAdapter, plan)?;
        let snapshot = &plan.plan.request.snapshot;
        let account = self.backend.account(self.manifest, recovery)?;
        let [
            PlanStep::Planned {
                id,
                calls,
                expected_effects,
                envelope,
            },
        ] = plan.plan.steps.as_slice()
        else {
            return Err(unsupported(
                "execution requires one finalized transfer step",
            ));
        };
        let ([call], [effect]) = (calls.as_slice(), expected_effects.as_slice()) else {
            return Err(unsupported("execution supports a single exact transfer"));
        };
        let original = self
            .backend
            .block(snapshot.block_number)?
            .ok_or_else(|| identity_error("plan block unavailable"))?;
        if snapshot.chain_id != self.manifest.chain_id
            || snapshot.entry_point.address != self.manifest.entry_point.address
            || snapshot.proof.kind != self.manifest.profile
            || snapshot.sender != account.sender
            || snapshot.nonce != account.nonce
            || snapshot.deployment != account.deployment
            || snapshot.account != capabilities()
            || !snapshot.paymaster_and_data.0.is_empty()
            || plan.plan.allowance.is_some()
            || !snapshot.allowances.is_empty()
            || snapshot.block_hash != original.hash
            || original.number > account.block.number
            || account
                .block
                .timestamp
                .checked_sub(original.timestamp)
                .is_none_or(|age| age > self.policy.max_snapshot_age_seconds)
        {
            return Err(identity_error(
                "plan does not match the verified account, nonce, release or canonical state",
            ));
        }
        let limit = plan.plan.user_operation_limit_bytes.min(self.limit());
        self.finalize(
            Draft {
                recovery,
                account,
                plan_commitment: plan.commitment,
                step_id: *id,
                call: call.clone(),
                action: Action::Transfer {
                    effect: effect.clone(),
                },
                init_code: envelope.init_code.clone(),
                call_data: envelope.call_data.clone(),
                limit,
            },
            prices,
            expires_at,
        )
    }

    /// Prepare the pinned account's self-call to rotate its active public key.
    /// The operation must be independently approved by the current owner.
    pub fn prepare_rotation(
        &self,
        recovery: &RecoveryDescriptor,
        next_key: HexBytes,
        prices: FeePrices,
        expires_at: u64,
    ) -> Result<Review, Error> {
        let account = self.backend.account(self.manifest, recovery)?;
        if !matches!(account.deployment, Deployment::Deployed {}) || next_key == account.active_key
        {
            return Err(identity_error(
                "rotation requires a deployed account and a different owner key",
            ));
        }
        let words = key_words(&next_key, self.manifest.profile)?;
        let call = Call {
            target: account.sender,
            value: Uint256::ZERO,
            data: HexBytes(
                [
                    &selector("rotateOwnerKey(bytes32,bytes32)")[..],
                    &words[0],
                    &words[1],
                ]
                .concat(),
            ),
        };
        let draft_state = crate::Snapshot {
            chain_id: self.manifest.chain_id,
            block_number: account.block.number,
            block_hash: account.block.hash,
            entry_point: crate::EntryPoint {
                version: crate::EntryPointVersion::V08,
                address: self.manifest.entry_point.address,
            },
            sender: account.sender,
            nonce: account.nonce,
            deployment: account.deployment.clone(),
            account: capabilities(),
            proof: crate::ProofProfile {
                kind: self.manifest.profile,
                proof_bytes: self.manifest.profile.proof_bytes(),
                tag: self.manifest.profile.tag(),
            },
            paymaster_and_data: HexBytes::default(),
            allowances: vec![],
        };
        let envelope = measure_envelope(
            &draft_state,
            std::slice::from_ref(&call),
            true,
            self.limit(),
        )?;
        self.finalize(
            Draft {
                recovery,
                account,
                plan_commitment: Bytes32::ZERO,
                step_id: 1,
                call,
                action: Action::RotateOwner { next_key },
                init_code: envelope.init_code,
                call_data: envelope.call_data,
                limit: self.limit(),
            },
            prices,
            expires_at,
        )
    }

    fn finalize(
        &self,
        draft: Draft<'_>,
        prices: FeePrices,
        expires_at: u64,
    ) -> Result<Review, Error> {
        let mut dummy = vec![0xff; usize::from(self.manifest.profile.proof_bytes()) + 1];
        dummy[0] = self.manifest.profile.tag();
        let mut operation = Operation {
            sender: draft.account.sender,
            nonce: draft.account.nonce,
            init_code: draft.init_code,
            call_data: draft.call_data,
            gas: GasLimits::default(),
            prices,
            signature: HexBytes(dummy),
        };
        let size = operation.packed().len();
        if size > draft.limit {
            return Err(Error::too_large(size, draft.limit));
        }
        self.verify_action(&draft.account, &draft.call, &draft.action)?;
        self.verify_validity(&draft.account.block, prices, expires_at)?;
        let gas_quote = self.backend.estimate(self.manifest, &operation)?;
        operation.gas = gas_with_slack(gas_quote)?;
        let (max_total_fee, max_native_exposure) =
            self.verify_budget(&draft.account, &operation, &draft.call)?;
        let operation_hash =
            self.verify_simulation(&draft.account, &operation, &draft.call, &draft.action)?;
        let mut review = Review {
            manifest: self.manifest.clone(),
            recovery: draft.recovery.clone(),
            account: draft.account,
            plan_commitment: draft.plan_commitment,
            step_id: draft.step_id,
            operation,
            operation_hash,
            action: draft.action,
            call: draft.call,
            gas_quote,
            max_total_fee,
            max_native_exposure,
            expires_at,
            confirmations: self.policy.confirmations,
            authorization_digest: Bytes32::ZERO,
        };
        review.authorization_digest = review_digest(&review)?;
        Ok(review)
    }

    /// Consume an independently obtained grant. The review is passed by
    /// reference so the host can first present it and authorize its digest.
    /// An ambiguous signer response leaves a durable reservation and spends
    /// one signing request. It never triggers an automatic second request.
    pub fn sign(
        &self,
        journal: &mut Journal,
        signer: &mut impl Signer,
        review: &Review,
        grant: Authorization,
    ) -> Result<Bytes32, Error> {
        if review.manifest != *self.manifest
            || review_digest(review)? != review.authorization_digest
            || grant.review_digest != review.authorization_digest
        {
            return Err(Error::new(
                ErrorCode::InvalidAuthorization,
                "authorization does not match the finalized review",
            ));
        }
        validate_review(review)?;
        // Previously confirmed records are checked for canonicality before the
        // next nonce can be reserved, even after a process restart.
        for id in journal.account_ids(self.manifest.genesis, review.operation.sender) {
            self.reconcile(journal, id)?;
        }
        let current = self.recover(&review.recovery, signer)?;
        if current.sender != review.account.sender
            || current.active_key != review.account.active_key
            || current.deployment != review.account.deployment
            || current.nonce != review.operation.nonce
            || self
                .backend
                .block(review.account.block.number)?
                .is_none_or(|block| block.hash != review.account.block.hash)
        {
            return Err(identity_error(
                "reviewed account state changed before signing",
            ));
        }
        self.verify_validity(&current.block, review.operation.prices, review.expires_at)?;
        self.verify_action(&current, &review.call, &review.action)?;
        if self.verify_budget(&current, &review.operation, &review.call)?
            != (review.max_total_fee, review.max_native_exposure)
        {
            return Err(authorization_error(
                "maximum exposure disclosure does not match the operation",
            ));
        }
        let hash =
            self.verify_simulation(&current, &review.operation, &review.call, &review.action)?;
        if hash != review.operation_hash || review.operation.packed().len() > self.limit() {
            return Err(Error::new(
                ErrorCode::InvalidAuthorization,
                "operation changed after review",
            ));
        }
        journal.reserve(review)?;
        let proof = signer.sign_once(self.manifest.profile, hash)?;
        if proof.0.len() != usize::from(self.manifest.profile.proof_bytes())
            || !signer.verify(self.manifest.profile, &current.active_key, hash, &proof.0)?
        {
            return Err(Error::new(
                ErrorCode::Signing,
                "signer returned an invalid proof",
            ));
        }
        let signature = HexBytes([&[self.manifest.profile.tag()], proof.0.as_slice()].concat());
        let id = review.id();
        journal.write_signed(id, signature)?;
        Ok(id)
    }

    /// Resolve an interrupted signer only by looking up its original proof.
    /// An unavailable result leaves the reservation and request count intact.
    pub fn recover_signing(
        &self,
        journal: &mut Journal,
        signer: &impl Signer,
        id: Bytes32,
    ) -> Result<Phase, Error> {
        let record = journal.record(id).cloned().ok_or_else(missing)?;
        let review = &record.review;
        if review.manifest != *self.manifest || signer.public_key()? != review.account.active_key {
            return Err(identity_error(
                "signer does not match the interrupted reservation",
            ));
        }
        if record.phase != Phase::SigningReserved {
            return Ok(record.phase);
        }
        let Some(proof) = signer.recovered_proof(self.manifest.profile, review.operation_hash)?
        else {
            return Ok(Phase::SigningReserved);
        };
        if proof.0.len() != usize::from(self.manifest.profile.proof_bytes())
            || !signer.verify(
                self.manifest.profile,
                &review.account.active_key,
                review.operation_hash,
                &proof.0,
            )?
        {
            return Err(Error::new(
                ErrorCode::Signing,
                "recovered proof does not match the interrupted request",
            ));
        }
        journal.write_signed(
            id,
            HexBytes([&[self.manifest.profile.tag()], proof.0.as_slice()].concat()),
        )?;
        Ok(Phase::Signed)
    }

    /// Reconcile before every send, including a retry with identical stored bytes.
    pub fn submit(&self, journal: &mut Journal, id: Bytes32) -> Result<Phase, Error> {
        let phase = self.reconcile(journal, id)?;
        if !matches!(phase, Phase::Signed | Phase::SendUnknown | Phase::Submitted) {
            return Ok(phase);
        }
        let record = journal.record(id).cloned().ok_or_else(missing)?;
        let operation = signed_operation(&record)?;
        if self.backend.pending(&record.review, &operation)? {
            journal.status(id, Phase::Submitted, None)?;
            return Ok(Phase::Submitted);
        }
        self.check_submission(&record.review)?;
        journal.status(id, Phase::SendUnknown, None)?;
        if self.backend.submit(self.manifest, &operation)? != record.review.operation_hash {
            return Err(Error::new(
                ErrorCode::Submission,
                "bundler returned a different operation hash",
            ));
        }
        journal.status(id, Phase::Submitted, None)?;
        Ok(Phase::Submitted)
    }

    pub fn reconcile(&self, journal: &mut Journal, id: Bytes32) -> Result<Phase, Error> {
        let record = journal.record(id).cloned().ok_or_else(missing)?;
        let review = &record.review;
        if review.manifest != *self.manifest {
            return Err(identity_error(
                "journal release differs from the executor release",
            ));
        }
        let current = self.backend.account(self.manifest, &review.recovery)?;
        if let Some(settlement) = &record.settlement
            && self
                .backend
                .block(settlement.block.number)?
                .is_none_or(|actual| actual.hash != settlement.block.hash)
        {
            journal.status(id, Phase::Reorganized, None)?;
            return Ok(Phase::Reorganized);
        }
        if record.phase == Phase::SigningReserved {
            return Ok(record.phase);
        }
        let settlement = match self.backend.settlement(review) {
            Ok(settlement) => settlement,
            Err(error) if error.code == ErrorCode::Settlement => {
                journal.status(id, Phase::Disputed, None)?;
                return Err(error);
            }
            Err(error) => return Err(error),
        };
        let Some(settlement) = settlement.or(record.settlement.clone()) else {
            if current.nonce != review.operation.nonce && record.phase != Phase::Reorganized {
                journal.status(id, Phase::NonceConflict, None)?;
                return Ok(Phase::NonceConflict);
            }
            return Ok(record.phase);
        };
        let canonical = self
            .backend
            .block(settlement.block.number)?
            .is_some_and(|block| block.hash == settlement.block.hash);
        if !canonical {
            journal.status(id, Phase::Reorganized, None)?;
            return Ok(Phase::Reorganized);
        }
        if current.block.number < settlement.block.number {
            return Ok(Phase::Included);
        }
        if settlement.nonce != review.operation.nonce
            || settlement.actual_gas_used == Uint256::ZERO
            || settlement.actual_gas_cost > review.max_total_fee
            || current.nonce <= review.operation.nonce
            || settlement.succeeded != settlement.confirmed_action.is_some()
            || settlement
                .confirmed_action
                .as_ref()
                .is_some_and(|action| *action != review.action)
        {
            journal.status(id, Phase::Disputed, Some(settlement))?;
            return Ok(Phase::Disputed);
        }
        let confirmations = settlement
            .block
            .number
            .checked_add((review.confirmations.max(self.policy.confirmations) - 1).into());
        let phase = if confirmations.is_none_or(|required| current.block.number < required) {
            Phase::Included
        } else if settlement.succeeded {
            Phase::Settled
        } else {
            Phase::Reverted
        };
        if record.phase != phase || record.settlement.as_ref() != Some(&settlement) {
            journal.status(id, phase, Some(settlement))?;
        }
        Ok(phase)
    }

    fn check_submission(&self, review: &Review) -> Result<(), Error> {
        let account = self.backend.account(self.manifest, &review.recovery)?;
        if account.active_key != review.account.active_key
            || account.nonce != review.operation.nonce
            || account.deployment != review.account.deployment
            || self
                .backend
                .block(review.account.block.number)?
                .is_none_or(|block| block.hash != review.account.block.hash)
        {
            return Err(identity_error(
                "submission no longer matches the authorized account state",
            ));
        }
        validate_review(review)?;
        if review.operation.packed().len() > self.limit() {
            return Err(Error::too_large(
                review.operation.packed().len(),
                self.limit(),
            ));
        }
        self.verify_validity(&account.block, review.operation.prices, review.expires_at)?;
        self.verify_action(&account, &review.call, &review.action)?;
        self.verify_budget(&account, &review.operation, &review.call)?;
        self.verify_simulation(&account, &review.operation, &review.call, &review.action)?;
        Ok(())
    }

    fn verify_validity(&self, block: &Block, prices: FeePrices, expiry: u64) -> Result<(), Error> {
        if prices.max_fee == 0
            || prices.max_fee > self.policy.max_fee_per_gas
            || prices.max_priority_fee > prices.max_fee
            || expiry <= block.timestamp
            || expiry - block.timestamp > self.policy.max_authorization_seconds
        {
            return Err(policy_error(
                "fee prices or validity window exceed trusted policy",
            ));
        }
        self.backend.check_prices(block, prices)
    }

    fn verify_budget(
        &self,
        account: &AccountState,
        operation: &Operation,
        call: &Call,
    ) -> Result<(Uint256, Uint256), Error> {
        let maximum_fee = operation.max_fee()?;
        let maximum_exposure = maximum_fee
            .checked_add(call.value)
            .ok_or_else(|| policy_error("maximum exposure overflow"))?;
        let funding = account
            .balance
            .checked_add(account.deposit)
            .ok_or_else(|| policy_error("funding overflow"))?;
        if maximum_fee > self.policy.max_total_fee
            || maximum_exposure > self.policy.max_native_exposure
            || account.balance < call.value
            || funding < maximum_exposure
        {
            return Err(policy_error(
                "operation exceeds the fee cap, exposure cap or verified funding",
            ));
        }
        Ok((maximum_fee, maximum_exposure))
    }

    fn verify_simulation(
        &self,
        account: &AccountState,
        operation: &Operation,
        call: &Call,
        action: &Action,
    ) -> Result<Bytes32, Error> {
        let hash = operation.digest(self.manifest.chain_id, self.manifest.entry_point.address);
        if self
            .backend
            .entry_point_digest(self.manifest, &account.block, operation)?
            != hash
        {
            return Err(identity_error(
                "local EIP-712 digest disagrees with the verified EntryPoint",
            ));
        }
        self.backend
            .simulate(self.manifest, account, operation, call, action)?;
        Ok(hash)
    }

    fn verify_action(
        &self,
        account: &AccountState,
        call: &Call,
        action: &Action,
    ) -> Result<(), Error> {
        match action {
            Action::Transfer {
                effect:
                    Effect::Transfer {
                        asset: Asset::Erc20 { token },
                        to,
                        ..
                    },
            } => {
                if *to == account.sender {
                    return Err(unsupported(
                        "exact transfer settlement requires a distinct recipient",
                    ));
                }
                let identity = self
                    .policy
                    .tokens
                    .iter()
                    .find(|identity| identity.address == *token)
                    .ok_or_else(|| policy_error("ERC-20 token is not enabled by trusted policy"))?;
                self.backend.check_token(&account.block, *identity)
            }
            Action::Transfer {
                effect:
                    Effect::Transfer {
                        asset: Asset::Native {},
                        ..
                    },
            } if call.target == account.sender => Err(unsupported(
                "exact transfer settlement requires a distinct recipient",
            )),
            Action::Transfer {
                effect: Effect::Transfer { .. },
            }
            | Action::RotateOwner { .. } => Ok(()),
            _ => Err(unsupported("execution does not support this effect")),
        }
    }

    fn limit(&self) -> usize {
        self.policy
            .max_user_operation_bytes
            .min(MAX_USER_OPERATION_BYTES)
    }
}

struct Draft<'a> {
    recovery: &'a RecoveryDescriptor,
    account: AccountState,
    plan_commitment: Bytes32,
    step_id: u32,
    call: Call,
    action: Action,
    init_code: HexBytes,
    call_data: HexBytes,
    limit: usize,
}

fn gas_with_slack(quote: GasLimits) -> Result<GasLimits, Error> {
    if quote.verification == 0 || quote.call == 0 || quote.pre_verification == 0 {
        return Err(Error::new(
            ErrorCode::Simulation,
            "bundler returned zero gas for a required field",
        ));
    }
    let pad = |value: u64| {
        value
            .checked_add(GAS_SLACK)
            .ok_or_else(|| policy_error("gas quote overflow"))
    };
    let verification = pad(quote.verification)?;
    if verification >= VALIDATION_LIMIT {
        return Err(policy_error(
            "bundler verification quote exceeds the profile limit",
        ));
    }
    Ok(GasLimits {
        verification: (verification + VALIDATION_SLACK).min(VALIDATION_LIMIT - 1),
        call: pad(quote.call)?,
        pre_verification: pad(quote.pre_verification)?,
    })
}

fn capabilities() -> AccountCapabilities {
    AccountCapabilities {
        execute: true,
        execute_batch: true,
    }
}

impl Review {
    /// Journal identity additionally binds the genesis hash because separate
    /// disposable chains can have identical EntryPoint EIP-712 domains.
    pub fn id(&self) -> Bytes32 {
        keccak(
            [
                self.manifest.genesis.as_bytes().as_slice(),
                self.operation_hash.as_bytes(),
            ]
            .concat(),
        )
    }
}

fn validate_review(review: &Review) -> Result<(), Error> {
    let expected_call = match &review.action {
        Action::Transfer {
            effect:
                Effect::Transfer {
                    asset,
                    from,
                    to,
                    amount,
                },
        } if *from == review.account.sender
            && *to != crate::Address::ZERO
            && *amount != Uint256::ZERO =>
        {
            match asset {
                Asset::Native {} => Call {
                    target: *to,
                    value: *amount,
                    data: HexBytes::default(),
                },
                Asset::Erc20 { token } => Call {
                    target: *token,
                    value: Uint256::ZERO,
                    data: crate::abi::address_amount_call(crate::abi::TRANSFER, *to, *amount),
                },
            }
        }
        Action::RotateOwner { next_key }
            if matches!(review.account.deployment, Deployment::Deployed {})
                && *next_key != review.account.active_key =>
        {
            let words = key_words(next_key, review.manifest.profile)?;
            Call {
                target: review.account.sender,
                value: Uint256::ZERO,
                data: HexBytes(
                    [
                        &selector("rotateOwnerKey(bytes32,bytes32)")[..],
                        &words[0],
                        &words[1],
                    ]
                    .concat(),
                ),
            }
        }
        _ => {
            return Err(authorization_error(
                "reviewed action is not valid for this account",
            ));
        }
    };
    let (_, call_bytes) = encode_calls(std::slice::from_ref(&expected_call), capabilities())?;
    let mut dummy = vec![0xff; usize::from(review.manifest.profile.proof_bytes()) + 1];
    dummy[0] = review.manifest.profile.tag();
    let init = match review.account.deployment {
        Deployment::Deployed {} => Vec::new(),
        Deployment::Counterfactual { .. } => {
            let Deployment::Counterfactual {
                factory,
                factory_data,
            } = review.recovery.deployment(&review.manifest)?
            else {
                unreachable!()
            };
            if review.account.deployment
                != (Deployment::Counterfactual {
                    factory,
                    factory_data: factory_data.clone(),
                })
                || review.account.active_key != review.recovery.initial_key
            {
                return Err(authorization_error(
                    "reviewed factory or initial owner is inconsistent",
                ));
            }
            [factory.as_bytes().as_slice(), &factory_data.0].concat()
        }
    };
    key_words(&review.account.active_key, review.manifest.profile)?;
    let operation = &review.operation;
    if review.account.sender != review.recovery.derive_sender(&review.manifest)?
        || review.call != expected_call
        || operation.call_data.0 != call_bytes
        || operation.init_code.0 != init
        || operation.sender != review.account.sender
        || operation.nonce != review.account.nonce
        || operation.signature.0 != dummy
        || review.confirmations == 0
        || operation.gas != gas_with_slack(review.gas_quote)?
        || operation.max_fee()? != review.max_total_fee
        || review.max_total_fee.checked_add(expected_call.value) != Some(review.max_native_exposure)
        || operation.digest(
            review.manifest.chain_id,
            review.manifest.entry_point.address,
        ) != review.operation_hash
    {
        return Err(authorization_error(
            "displayed action, costs or review identity do not match the exact operation",
        ));
    }
    Ok(())
}

fn authorization_error(message: &str) -> Error {
    Error::new(ErrorCode::InvalidAuthorization, message)
}

fn review_digest(review: &Review) -> Result<Bytes32, Error> {
    let mut content = review.clone();
    content.authorization_digest = Bytes32::ZERO;
    let encoded = serde_json::to_vec(&content).map_err(|_| {
        Error::new(
            ErrorCode::Serialization,
            "could not encode authorization review",
        )
    })?;
    Ok(Bytes32::new(
        Sha256::new()
            .chain_update(REVIEW_DOMAIN)
            .chain_update(encoded)
            .finalize()
            .into(),
    ))
}

fn signed_operation(record: &ExecutionRecord) -> Result<Operation, Error> {
    validate_review(&record.review)?;
    let mut operation = record.review.operation.clone();
    operation.signature = record
        .signature
        .clone()
        .ok_or_else(|| journal_error("operation has no durable signature"))?;
    Ok(operation)
}

fn missing() -> Error {
    journal_error("operation is absent from the journal")
}
fn unsupported(message: &str) -> Error {
    Error::new(ErrorCode::UnsupportedExecution, message)
}
fn policy_error(message: &str) -> Error {
    Error::new(ErrorCode::ExecutionPolicy, message)
}

#[cfg(test)]
mod tests;
