use std::{
    cell::{Cell, RefCell},
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

use super::*;
use crate::{
    Address, AtomicityPolicy, ENTRY_POINT_V08, EntryPoint, EntryPointVersion, PlanRequest, Policy,
    ProofProfile, SCHEMA_VERSION, Snapshot, plan,
};

fn pin(byte: u8) -> ContractIdentity {
    ContractIdentity {
        address: Address::new([byte; 20]),
        runtime_keccak: Bytes32::new([byte; 32]),
    }
}

fn fixture() -> (
    ReleaseManifest,
    RecoveryDescriptor,
    MockBackend,
    ExecutionPolicy,
) {
    let manifest = ReleaseManifest {
        id: ReleaseManifest::ETHLABS_5646.into(),
        chain_id: 31337.into(),
        genesis: Bytes32::new([99; 32]),
        profile: ProofKind::LeanSphincs5646,
        entry_point: ContractIdentity {
            address: ENTRY_POINT_V08,
            ..pin(1)
        },
        sender_creator: pin(2),
        factory: pin(3),
        implementation: pin(4),
        verifier: pin(5),
        proxy_runtime_keccak: Bytes32::new([6; 32]),
        proxy_creation_code: HexBytes(vec![0xaa, 0xbb]),
    };
    let recovery = RecoveryDescriptor {
        initial_key: HexBytes(vec![0x33; 36]),
        salt: 7.into(),
    };
    let account = AccountState {
        sender: recovery.derive_sender(&manifest).unwrap(),
        block: test_block(10),
        nonce: Uint256::ZERO,
        deployment: recovery.deployment(&manifest).unwrap(),
        active_key: recovery.initial_key.clone(),
        balance: 10_000_000.into(),
        deposit: Uint256::ZERO,
    };
    let backend = MockBackend {
        account: RefCell::new(account),
        estimates: Cell::new(0),
        sends: RefCell::new(vec![]),
        pending: Cell::new(false),
        lose_send: Cell::new(false),
        reorg: Cell::new(false),
        settlement: RefCell::new(None),
    };
    let policy = ExecutionPolicy {
        max_user_operation_bytes: 8192,
        max_fee_per_gas: 10,
        max_total_fee: 8_000_000.into(),
        max_native_exposure: 9_000_000.into(),
        max_snapshot_age_seconds: 20,
        max_authorization_seconds: 80,
        confirmations: 2,
        tokens: Vec::new(),
    };
    (manifest, recovery, backend, policy)
}

fn test_block(number: u8) -> Block {
    Block {
        number: u64::from(number).into(),
        hash: Bytes32::new([number; 32]),
        timestamp: 100 + u64::from(number),
    }
}

fn plan_transfer(manifest: &ReleaseManifest, account: &AccountState) -> Plan<TransferIntent> {
    plan(
        &TransferAdapter,
        PlanRequest {
            schema_version: SCHEMA_VERSION,
            snapshot: Snapshot {
                chain_id: manifest.chain_id,
                block_number: account.block.number,
                block_hash: account.block.hash,
                entry_point: EntryPoint {
                    version: EntryPointVersion::V08,
                    address: ENTRY_POINT_V08,
                },
                sender: account.sender,
                nonce: account.nonce,
                deployment: account.deployment.clone(),
                account: capabilities(),
                proof: ProofProfile {
                    kind: manifest.profile,
                    proof_bytes: manifest.profile.proof_bytes(),
                    tag: manifest.profile.tag(),
                },
                paymaster_and_data: HexBytes::default(),
                allowances: Vec::new(),
            },
            policy: Policy {
                atomicity: AtomicityPolicy::RequireAtomic,
                allow_exact_approval: false,
                max_user_operation_bytes: None,
            },
            intent: TransferIntent::NativeTransfer {
                recipient: Address::new([44; 20]),
                amount: 100.into(),
            },
        },
    )
    .unwrap()
}

struct MockBackend {
    account: RefCell<AccountState>,
    estimates: Cell<usize>,
    sends: RefCell<Vec<Operation>>,
    pending: Cell<bool>,
    lose_send: Cell<bool>,
    reorg: Cell<bool>,
    settlement: RefCell<Option<Settlement>>,
}

impl Backend for MockBackend {
    fn account(&self, _: &ReleaseManifest, _: &RecoveryDescriptor) -> Result<AccountState, Error> {
        Ok(self.account.borrow().clone())
    }
    fn block(&self, number: Uint256) -> Result<Option<Block>, Error> {
        let mut block = test_block(number.to_be_bytes()[31]);
        if self.reorg.get() && block.number == 11.into() {
            block.hash = Bytes32::new([0xff; 32]);
        }
        Ok(Some(block))
    }
    fn check_prices(&self, _: &Block, _: FeePrices) -> Result<(), Error> {
        Ok(())
    }
    fn estimate(&self, _: &ReleaseManifest, operation: &Operation) -> Result<GasLimits, Error> {
        self.estimates.set(self.estimates.get() + 1);
        assert_eq!(operation.signature.0[0], 0);
        assert!(operation.signature.0[1..].iter().all(|byte| *byte == 0xff));
        Ok(GasLimits {
            verification: 200_000,
            call: 33_000,
            pre_verification: 250_000,
        })
    }
    fn simulate(
        &self,
        _: &ReleaseManifest,
        _: &AccountState,
        _: &Operation,
        _: &Call,
        _: &Action,
    ) -> Result<(), Error> {
        Ok(())
    }
    fn entry_point_digest(
        &self,
        manifest: &ReleaseManifest,
        _: &Block,
        operation: &Operation,
    ) -> Result<Bytes32, Error> {
        Ok(operation.digest(manifest.chain_id, manifest.entry_point.address))
    }
    fn check_token(&self, _: &Block, _: ContractIdentity) -> Result<(), Error> {
        Ok(())
    }
    fn submit(&self, manifest: &ReleaseManifest, operation: &Operation) -> Result<Bytes32, Error> {
        self.sends.borrow_mut().push(operation.clone());
        if self.lose_send.replace(false) {
            return Err(Error::new(ErrorCode::Submission, "response interrupted"));
        }
        Ok(operation.digest(manifest.chain_id, manifest.entry_point.address))
    }
    fn pending(&self, _: &Review, _: &Operation) -> Result<bool, Error> {
        Ok(self.pending.get())
    }
    fn settlement(&self, _: &Review) -> Result<Option<Settlement>, Error> {
        Ok(self.settlement.borrow().clone())
    }
}

struct CountedSigner {
    key: HexBytes,
    requests: usize,
    uncertain: bool,
    invalid: bool,
    last_proof: Option<HexBytes>,
}
impl CountedSigner {
    fn new(key: HexBytes) -> Self {
        Self {
            key,
            requests: 0,
            uncertain: false,
            invalid: false,
            last_proof: None,
        }
    }
}
impl Signer for CountedSigner {
    fn public_key(&self) -> Result<HexBytes, Error> {
        Ok(self.key.clone())
    }
    fn sign_once(&mut self, _: ProofKind, operation: Bytes32) -> Result<HexBytes, Error> {
        self.requests += 1;
        let mut signature = HexBytes(operation.as_bytes().repeat(177)[..5646].to_vec());
        if self.invalid {
            signature.0[0] ^= 1;
        }
        self.last_proof = Some(signature.clone());
        if self.uncertain {
            Err(Error::new(
                ErrorCode::Signing,
                "interrupted signer response",
            ))
        } else {
            Ok(signature)
        }
    }
    fn verify(
        &self,
        _: ProofKind,
        key: &HexBytes,
        operation: Bytes32,
        proof: &[u8],
    ) -> Result<bool, Error> {
        Ok(*key == self.key && proof.len() == 5646 && proof[..32] == *operation.as_bytes())
    }
    fn recovered_proof(&self, _: ProofKind, _: Bytes32) -> Result<Option<HexBytes>, Error> {
        Ok(self.last_proof.clone())
    }
}

struct Directory(PathBuf);
impl Directory {
    fn new() -> Self {
        static INDEX: AtomicU64 = AtomicU64::new(0);
        loop {
            let parent = std::env::temp_dir().join(format!(
                "equalflow-test-{}-{}",
                std::process::id(),
                INDEX.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&parent) {
                Ok(()) => return Self(parent.join("journal")),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("could not allocate test directory: {error}"),
            }
        }
    }
}
impl Drop for Directory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(self.0.parent().unwrap());
    }
}

fn review(
    manifest: &ReleaseManifest,
    recovery: &RecoveryDescriptor,
    backend: &MockBackend,
    engine: &Executor<'_, MockBackend>,
) -> Review {
    let account = backend.account.borrow();
    engine
        .prepare_transfer(
            &plan_transfer(manifest, &account),
            recovery,
            FeePrices {
                max_fee: 10,
                max_priority_fee: 1,
            },
            account.block.timestamp + 30,
        )
        .unwrap()
}

fn grant(review: &Review) -> Authorization {
    Authorization {
        review_digest: review.authorization_digest,
    }
}

#[test]
fn recovery_rejects_mismatched_key_model_and_identity() {
    let (mut manifest, recovery, backend, policy) = fixture();
    let engine = Executor::new(&backend, &manifest, &policy).unwrap();
    let signer = CountedSigner::new(recovery.initial_key.clone());
    assert_eq!(
        engine.recover(&recovery, &signer).unwrap().sender,
        recovery.derive_sender(&manifest).unwrap()
    );
    let mut wrong_recovery = recovery.clone();
    wrong_recovery.salt = 77.into();
    assert_eq!(
        engine.recover(&wrong_recovery, &signer).unwrap_err().code,
        ErrorCode::AccountIdentity
    );
    let rotated = HexBytes(vec![0x82; 36]);
    backend.account.borrow_mut().active_key = rotated.clone();
    backend.account.borrow_mut().deployment = Deployment::Deployed {};
    assert!(
        engine
            .recover(&recovery, &CountedSigner::new(rotated))
            .is_ok()
    );
    assert_eq!(
        engine.recover(&recovery, &signer).unwrap_err().code,
        ErrorCode::AccountIdentity
    );
    manifest.profile = ProofKind::LeanSphincs6772Model;
    assert!(Executor::new(&backend, &manifest, &policy).is_err());
}

#[test]
fn signing_binds_approval_action_gas_expiry_and_cost() {
    let (manifest, recovery, backend, policy) = fixture();
    let engine = Executor::new(&backend, &manifest, &policy).unwrap();
    let mut signer = CountedSigner::new(recovery.initial_key.clone());
    let dir = Directory::new();
    let mut journal = Journal::create(&dir.0).unwrap();
    journal
        .enroll_key(manifest.profile, &signer.key, 0)
        .unwrap();
    let original = review(&manifest, &recovery, &backend, &engine);
    assert_eq!(backend.estimates.get(), 1);
    assert_eq!(signer.requests, 0);
    for tamper in [
        |review: &mut Review| review.operation.call_data.0[4] ^= 1,
        |review: &mut Review| review.operation.gas.call += 1,
        |review: &mut Review| review.max_total_fee = Uint256::ZERO,
        |review: &mut Review| review.operation.init_code.0.clear(),
        |review: &mut Review| review.operation.signature.0[0] ^= 1,
    ] {
        let mut changed = original.clone();
        tamper(&mut changed);
        assert_eq!(
            engine
                .sign(&mut journal, &mut signer, &changed, grant(&original))
                .unwrap_err()
                .code,
            ErrorCode::InvalidAuthorization
        );
        changed.authorization_digest = review_digest(&changed).unwrap();
        assert_eq!(
            engine
                .sign(&mut journal, &mut signer, &changed, grant(&changed))
                .unwrap_err()
                .code,
            ErrorCode::InvalidAuthorization
        );
    }
    let mut expired = original.clone();
    expired.expires_at = expired.account.block.timestamp;
    expired.authorization_digest = review_digest(&expired).unwrap();
    assert_eq!(
        engine
            .sign(&mut journal, &mut signer, &expired, grant(&expired))
            .unwrap_err()
            .code,
        ErrorCode::ExecutionPolicy
    );
    assert_eq!(signer.requests, 0);
    let id = engine
        .sign(&mut journal, &mut signer, &original, grant(&original))
        .unwrap();
    assert_eq!(signer.requests, 1);
    assert_eq!(journal.record(id).unwrap().phase, Phase::Signed);
    let reduced_policy = ExecutionPolicy {
        max_fee_per_gas: 9,
        ..policy
    };
    let tightened = Executor::new(&backend, &manifest, &reduced_policy).unwrap();
    assert_eq!(
        tightened.submit(&mut journal, id).unwrap_err().code,
        ErrorCode::ExecutionPolicy
    );
    assert!(backend.sends.borrow().is_empty());
}

#[test]
fn journal_preserves_ambiguous_signer_reservation_and_recovers_original_proof() {
    let (manifest, recovery, backend, policy) = fixture();
    let engine = Executor::new(&backend, &manifest, &policy).unwrap();
    let mut signer = CountedSigner::new(recovery.initial_key.clone());
    signer.uncertain = true;
    let dir = Directory::new();
    let mut journal = Journal::create(&dir.0).unwrap();
    assert!(Journal::open(&dir.0).is_err());
    assert!(Journal::create(&dir.0).is_err());
    journal
        .enroll_key(manifest.profile, &signer.key, 339_999)
        .unwrap();
    let review = review(&manifest, &recovery, &backend, &engine);
    assert_eq!(
        engine
            .sign(&mut journal, &mut signer, &review, grant(&review))
            .unwrap_err()
            .code,
        ErrorCode::Signing
    );
    drop(journal);
    let mut journal = Journal::open(&dir.0).unwrap();
    assert_eq!(journal.signing_requests(&signer.key), Some(340_000));
    assert_eq!(
        engine
            .sign(&mut journal, &mut signer, &review, grant(&review))
            .unwrap_err()
            .code,
        ErrorCode::ReservationConflict
    );
    assert_eq!(
        engine
            .recover_signing(&mut journal, &signer, review.id())
            .unwrap(),
        Phase::Signed
    );
    assert_eq!(signer.requests, 1);
    assert_eq!(
        engine.submit(&mut journal, review.id()).unwrap(),
        Phase::Submitted
    );
    let mut advanced = backend.account.borrow_mut();
    advanced.nonce = 1.into();
    advanced.block = test_block(12);
    drop(advanced);
    let receipt = Settlement {
        transaction_hash: Bytes32::new([77; 32]),
        block: test_block(11),
        nonce: Uint256::ZERO,
        succeeded: false,
        actual_gas_used: 100.into(),
        actual_gas_cost: 110.into(),
        confirmed_action: None,
    };
    backend.settlement.replace(Some(receipt));
    assert_eq!(
        engine.reconcile(&mut journal, review.id()).unwrap(),
        Phase::Reverted
    );
    let next = engine
        .prepare_transfer(
            &plan_transfer(&manifest, &backend.account.borrow()),
            &recovery,
            FeePrices {
                max_fee: 10,
                max_priority_fee: 1,
            },
            140,
        )
        .unwrap();
    assert_eq!(
        engine
            .sign(&mut journal, &mut signer, &next, grant(&next))
            .unwrap_err()
            .code,
        ErrorCode::Journal
    );
}

#[test]
fn journal_lost_send_retries_identical_bytes_and_blocks_reorg_and_conflict() {
    let (manifest, recovery, backend, policy) = fixture();
    let engine = Executor::new(&backend, &manifest, &policy).unwrap();
    let mut signer = CountedSigner::new(recovery.initial_key.clone());
    let dir = Directory::new();
    let mut journal = Journal::create(&dir.0).unwrap();
    journal
        .enroll_key(manifest.profile, &signer.key, 0)
        .unwrap();
    let review = review(&manifest, &recovery, &backend, &engine);
    let id = engine
        .sign(&mut journal, &mut signer, &review, grant(&review))
        .unwrap();
    backend.lose_send.set(true);
    assert!(engine.submit(&mut journal, id).is_err());
    assert_eq!(journal.record(id).unwrap().phase, Phase::SendUnknown);
    drop(journal);
    let mut journal = Journal::open(&dir.0).unwrap();
    backend.pending.set(true);
    assert_eq!(engine.submit(&mut journal, id).unwrap(), Phase::Submitted);
    assert_eq!(backend.sends.borrow().len(), 1);
    backend.pending.set(false);
    assert_eq!(engine.submit(&mut journal, id).unwrap(), Phase::Submitted);
    assert_eq!(backend.sends.borrow()[0], backend.sends.borrow()[1]);
    assert_eq!(signer.requests, 1);
    backend.account.borrow_mut().nonce = 1.into();
    assert_eq!(
        engine.reconcile(&mut journal, id).unwrap(),
        Phase::NonceConflict
    );
    assert_eq!(
        engine.submit(&mut journal, id).unwrap(),
        Phase::NonceConflict
    );
    backend.account.borrow_mut().block = test_block(11);
    backend.settlement.replace(Some(Settlement {
        transaction_hash: Bytes32::new([77; 32]),
        block: test_block(11),
        nonce: Uint256::ZERO,
        succeeded: true,
        actual_gas_used: 100.into(),
        actual_gas_cost: 110.into(),
        confirmed_action: Some(review.action),
    }));
    assert_eq!(engine.reconcile(&mut journal, id).unwrap(), Phase::Included);
    backend.account.borrow_mut().block = test_block(12);
    assert_eq!(engine.reconcile(&mut journal, id).unwrap(), Phase::Settled);
    backend.reorg.set(true);
    backend.settlement.replace(None);
    assert_eq!(
        engine.reconcile(&mut journal, id).unwrap(),
        Phase::Reorganized
    );
    assert_eq!(engine.submit(&mut journal, id).unwrap(), Phase::Reorganized);
    assert_eq!(backend.sends.borrow().len(), 2);
}

#[test]
fn journal_rejects_valid_json_with_changed_accounting() {
    let (manifest, recovery, _, _) = fixture();
    let dir = Directory::new();
    let mut journal = Journal::create(&dir.0).unwrap();
    journal
        .enroll_key(manifest.profile, &recovery.initial_key, 10)
        .unwrap();
    drop(journal);
    let state = dir.0.join("execution.json");
    let mut data: serde_json::Value = serde_json::from_slice(&fs::read(&state).unwrap()).unwrap();
    data["state"]["keys"][0]["requests"] = serde_json::json!(0);
    fs::write(state, serde_json::to_vec(&data).unwrap()).unwrap();
    assert!(Journal::open(&dir.0).is_err());
}

#[test]
fn signing_eip712_digest_matches_independent_reference() {
    let request: PlanRequest<TransferIntent> =
        serde_json::from_str(include_str!("../../examples/native-transfer.json")).unwrap();
    let sender = request.snapshot.sender;
    let step = plan(&TransferAdapter, request)
        .unwrap()
        .plan
        .steps
        .remove(0);
    let PlanStep::Planned { envelope, .. } = step else {
        panic!("expected transfer step")
    };
    let operation = Operation {
        sender,
        nonce: Uint256::ZERO,
        init_code: envelope.init_code,
        call_data: envelope.call_data,
        gas: GasLimits {
            verification: 490_000,
            call: 36_000,
            pre_verification: 99_000,
        },
        prices: FeePrices {
            max_fee: 5_000_000_000,
            max_priority_fee: 2_000_000_000,
        },
        signature: HexBytes(vec![0xff; envelope.signature_bytes]),
    };
    // Calculated by an independent Python ABI and EIP-712 encoding.
    let expected = "0x61b18fc4167df9a864ab0b8512119383053a42ceb5501eb36790fed2fa57c839"
        .parse()
        .unwrap();
    assert_eq!(operation.digest(31337.into(), ENTRY_POINT_V08), expected);
}

#[test]
fn signing_invalid_proof_is_counted_but_never_persisted_as_signed() {
    let (manifest, recovery, backend, policy) = fixture();
    let engine = Executor::new(&backend, &manifest, &policy).unwrap();
    let mut signer = CountedSigner::new(recovery.initial_key.clone());
    signer.invalid = true;
    let dir = Directory::new();
    let mut journal = Journal::create(&dir.0).unwrap();
    journal
        .enroll_key(manifest.profile, &signer.key, 0)
        .unwrap();
    let review = review(&manifest, &recovery, &backend, &engine);
    assert_eq!(
        engine
            .sign(&mut journal, &mut signer, &review, grant(&review))
            .unwrap_err()
            .code,
        ErrorCode::Signing
    );
    let record = journal.record(review.id()).unwrap();
    assert_eq!(record.phase, Phase::SigningReserved);
    assert!(record.signature.is_none());
    assert_eq!(journal.signing_requests(&signer.key), Some(1));
    assert_eq!(
        engine.submit(&mut journal, review.id()).unwrap(),
        Phase::SigningReserved
    );
    assert!(backend.sends.borrow().is_empty());
}

#[test]
fn journal_canonical_receipt_with_wrong_nonce_and_effect_is_disputed() {
    let (manifest, recovery, backend, policy) = fixture();
    let engine = Executor::new(&backend, &manifest, &policy).unwrap();
    let mut signer = CountedSigner::new(recovery.initial_key.clone());
    let dir = Directory::new();
    let mut journal = Journal::create(&dir.0).unwrap();
    journal
        .enroll_key(manifest.profile, &signer.key, 0)
        .unwrap();
    let approved = review(&manifest, &recovery, &backend, &engine);
    let id = engine
        .sign(&mut journal, &mut signer, &approved, grant(&approved))
        .unwrap();
    assert_eq!(engine.submit(&mut journal, id).unwrap(), Phase::Submitted);
    backend.account.borrow_mut().block = test_block(12);
    backend.account.borrow_mut().nonce = 1.into();
    backend.settlement.replace(Some(Settlement {
        transaction_hash: Bytes32::new([89; 32]),
        block: test_block(11),
        nonce: 1.into(),
        succeeded: true,
        actual_gas_used: 100.into(),
        actual_gas_cost: 110.into(),
        confirmed_action: Some(Action::RotateOwner {
            next_key: HexBytes(vec![0x91; 36]),
        }),
    }));
    assert_eq!(engine.reconcile(&mut journal, id).unwrap(), Phase::Disputed);
    assert_eq!(engine.submit(&mut journal, id).unwrap(), Phase::Disputed);
    let next = review(&manifest, &recovery, &backend, &engine);
    assert_eq!(
        engine
            .sign(&mut journal, &mut signer, &next, grant(&next))
            .unwrap_err()
            .code,
        ErrorCode::ReservationConflict
    );
    assert_eq!(signer.requests, 1);
    assert_eq!(backend.sends.borrow().len(), 1);
}
