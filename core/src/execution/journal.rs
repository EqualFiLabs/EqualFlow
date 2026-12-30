use std::{
    fs::{self, DirBuilder, File, OpenOptions},
    io::{self, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::{Address, Bytes32, Error, ErrorCode, HexBytes, ProofKind};

use super::{Review, Settlement, wire::keccak};

const VERSION: u32 = 1;
const CHECKSUM_DOMAIN: &[u8] = b"EqualFlow signing journal v1\0";
const STATE_FILE: &str = "execution.json";
const TEMP_FILE: &str = "execution.next";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    SigningReserved,
    Signed,
    SendUnknown,
    Submitted,
    Included,
    Settled,
    Reverted,
    Disputed,
    NonceConflict,
    Reorganized,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExecutionRecord {
    pub review: Review,
    pub phase: Phase,
    pub settlement: Option<Settlement>,
    // The public API exports state and settlement. The serialized journal also
    // contains the exact signed bytes needed for replay.
    pub(super) signature: Option<HexBytes>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct KeyUsage {
    key_id: Bytes32,
    profile: ProofKind,
    requests: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct State {
    version: u32,
    keys: Vec<KeyUsage>,
    operations: Vec<ExecutionRecord>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StateEnvelope {
    state: State,
    checksum: Bytes32,
}

fn checksum(state: &State) -> Result<Bytes32, Error> {
    let bytes =
        serde_json::to_vec(state).map_err(|_| journal_error("journal serialization failed"))?;
    Ok(keccak([CHECKSUM_DOMAIN, &bytes].concat()))
}

/// Exclusive owner of a durable local signing ledger. All writers sharing a
/// key must use the same ledger. On restart the caller must open the existing
/// ledger, and restore its latest state alongside any seed backup.
pub struct Journal {
    root: PathBuf,
    directory: File,
    state: State,
    healthy: bool,
}

impl Journal {
    /// Explicit one-time setup. An existing directory is never reinitialized.
    pub fn create(path: &Path) -> Result<Self, Error> {
        DirBuilder::new()
            .mode(0o700)
            .create(path)
            .map_err(storage_error)?;
        File::open(
            path.parent()
                .filter(|parent| !parent.as_os_str().is_empty())
                .unwrap_or(Path::new(".")),
        )
        .and_then(|file| file.sync_all())
        .map_err(storage_error)?;
        let directory = lock_private_directory(path)?;
        let mut journal = Self {
            root: path.into(),
            directory,
            state: State {
                version: VERSION,
                keys: Vec::new(),
                operations: Vec::new(),
            },
            healthy: true,
        };
        journal.persist(journal.state.clone())?;
        Ok(journal)
    }

    /// Reopen an existing journal under an exclusive filesystem lock.
    pub fn open(path: &Path) -> Result<Self, Error> {
        let directory = lock_private_directory(path)?;
        let state_path = path.join(STATE_FILE);
        let metadata = state_path.symlink_metadata().map_err(storage_error)?;
        if !metadata.is_file() || metadata.permissions().mode() & 0o077 != 0 {
            return Err(journal_error(
                "journal state must be a private regular file",
            ));
        }
        let stored: StateEnvelope =
            serde_json::from_reader(File::open(state_path).map_err(storage_error)?)
                .map_err(|_| journal_error("journal state is missing or invalid"))?;
        let state = stored.state;
        if checksum(&state)? != stored.checksum {
            return Err(journal_error("journal checksum mismatch"));
        }
        if state.version != VERSION {
            return Err(journal_error("journal version is unsupported"));
        }
        validate_state(&state)?;
        Ok(Self {
            root: path.into(),
            directory,
            state,
            healthy: true,
        })
    }

    /// Enroll a key with the number of requests already consumed. The trusted
    /// custody host obtains that count from the existing signer ledger. Zero
    /// is suitable only for a newly generated key.
    pub fn enroll_key(
        &mut self,
        profile: ProofKind,
        public_key: &HexBytes,
        consumed_requests: u64,
    ) -> Result<(), Error> {
        let maximum = request_limit(profile)?;
        let key_id = keccak(&public_key.0);
        super::recovery::key_words(public_key, profile)?;
        if consumed_requests > maximum || self.state.keys.iter().any(|key| key.key_id == key_id) {
            return Err(journal_error(
                "key already enrolled or imported usage exceeds the profile limit",
            ));
        }
        let mut next = self.state.clone();
        next.keys.push(KeyUsage {
            key_id,
            profile,
            requests: consumed_requests,
        });
        self.persist(next)
    }

    pub fn signing_requests(&self, public_key: &HexBytes) -> Option<u64> {
        let id = keccak(&public_key.0);
        self.state
            .keys
            .iter()
            .find(|key| key.key_id == id)
            .map(|key| key.requests)
    }

    pub fn record(&self, id: Bytes32) -> Option<&ExecutionRecord> {
        self.state
            .operations
            .iter()
            .find(|record| record.review.id() == id)
    }

    pub(super) fn reserve(&mut self, review: &Review) -> Result<(), Error> {
        if self.state.operations.iter().any(|record| {
            let previous = &record.review;
            previous.manifest.genesis == review.manifest.genesis
                && previous.operation.sender == review.operation.sender
                && (previous.operation.nonce == review.operation.nonce
                    || matches!(
                        record.phase,
                        Phase::SigningReserved
                            | Phase::Signed
                            | Phase::SendUnknown
                            | Phase::Submitted
                            | Phase::Included
                            | Phase::Disputed
                            | Phase::NonceConflict
                            | Phase::Reorganized
                    ))
        }) {
            return Err(Error::new(
                ErrorCode::ReservationConflict,
                "an existing operation requires reconciliation or already reserved this nonce",
            ));
        }
        let mut next = self.state.clone();
        let key_id = keccak(&review.account.active_key.0);
        let profile = review.manifest.profile;
        let key = next
            .keys
            .iter_mut()
            .find(|key| key.key_id == key_id && key.profile == profile)
            .ok_or_else(|| {
                journal_error("active key is absent from the canonical signing ledger")
            })?;
        if key.requests >= request_limit(profile)? {
            return Err(journal_error("profile signing-request budget exhausted"));
        }
        key.requests += 1;
        next.operations.push(ExecutionRecord {
            review: review.clone(),
            phase: Phase::SigningReserved,
            settlement: None,
            signature: None,
        });
        self.persist(next)
    }

    pub(super) fn write_signed(&mut self, id: Bytes32, signature: HexBytes) -> Result<(), Error> {
        self.update(id, |record| {
            record.signature = Some(signature);
            record.phase = Phase::Signed;
        })
    }

    pub(super) fn status(
        &mut self,
        id: Bytes32,
        phase: Phase,
        settlement: Option<Settlement>,
    ) -> Result<(), Error> {
        self.update(id, |record| {
            record.phase = phase;
            record.settlement = settlement;
        })
    }

    fn update(
        &mut self,
        id: Bytes32,
        update: impl FnOnce(&mut ExecutionRecord),
    ) -> Result<(), Error> {
        let mut next = self.state.clone();
        let record = next
            .operations
            .iter_mut()
            .find(|record| record.review.id() == id)
            .ok_or_else(|| journal_error("operation is absent from the journal"))?;
        update(record);
        self.persist(next)
    }

    fn persist(&mut self, next: State) -> Result<(), Error> {
        if !self.healthy {
            return Err(journal_error(
                "journal requires reopen after a failed write",
            ));
        }
        // Keep this instance unusable on any failed write, including a failed
        // directory sync after the new file has already replaced the old one.
        self.healthy = false;
        let staging = self.root.join(TEMP_FILE);
        match fs::remove_file(&staging) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(storage_error(error)),
        }
        let mut file = OpenOptions::new()
            .mode(0o600)
            .write(true)
            .create_new(true)
            .open(&staging)
            .map_err(storage_error)?;
        let stored = StateEnvelope {
            checksum: checksum(&next)?,
            state: next,
        };
        serde_json::to_writer(&mut file, &stored)
            .map_err(|_| journal_error("journal serialization failed"))?;
        file.flush()
            .and_then(|()| file.sync_all())
            .map_err(storage_error)?;
        fs::rename(staging, self.root.join(STATE_FILE)).map_err(storage_error)?;
        self.directory.sync_all().map_err(storage_error)?;
        self.state = stored.state;
        self.healthy = true;
        Ok(())
    }

    pub(super) fn account_ids(&self, genesis: Bytes32, sender: Address) -> Vec<Bytes32> {
        self.state
            .operations
            .iter()
            .filter(|record| {
                record.review.manifest.genesis == genesis
                    && record.review.operation.sender == sender
            })
            .map(|record| record.review.id())
            .collect()
    }
}

fn lock_private_directory(path: &Path) -> Result<File, Error> {
    let metadata = path.symlink_metadata().map_err(storage_error)?;
    if !metadata.is_dir() || metadata.permissions().mode() & 0o077 != 0 {
        return Err(journal_error(
            "journal directory must be private and cannot be a symlink",
        ));
    }
    let file = File::open(path).map_err(storage_error)?;
    file.try_lock()
        .map_err(|_| journal_error("unable to acquire the exclusive signing ledger lock"))?;
    Ok(file)
}

fn storage_error(error: io::Error) -> Error {
    Error::new(
        ErrorCode::Journal,
        format!("journal filesystem error ({})", error.kind()),
    )
}

pub(super) fn journal_error(message: &str) -> Error {
    Error::new(ErrorCode::Journal, message)
}

fn request_limit(profile: ProofKind) -> Result<u64, Error> {
    match profile {
        ProofKind::LeanSphincs5646 => Ok(340_000),
        ProofKind::LeanSphincs6772 => Ok(130_687),
        ProofKind::LeanSphincs6772Model => Err(Error::new(
            ErrorCode::UnsupportedExecution,
            "6772 has no qualified account release",
        )),
    }
}

fn validate_state(state: &State) -> Result<(), Error> {
    for (index, key) in state.keys.iter().enumerate() {
        if state.keys[..index]
            .iter()
            .any(|prior| key.key_id == prior.key_id)
            || key.requests > request_limit(key.profile)?
        {
            return Err(journal_error("invalid key accounting in journal"));
        }
    }
    for (index, record) in state.operations.iter().enumerate() {
        let review = &record.review;
        super::validate_review(review)?;
        if super::review_digest(review)? != review.authorization_digest
            || state.operations[..index].iter().any(|prior| {
                prior.review.id() == review.id()
                    || (prior.review.manifest.genesis == review.manifest.genesis
                        && prior.review.operation.sender == review.operation.sender
                        && prior.review.operation.nonce == review.operation.nonce)
            })
            || record.signature.is_none() != (record.phase == Phase::SigningReserved)
            || record.signature.as_ref().is_some_and(|signature| {
                signature.0.len() != usize::from(review.manifest.profile.proof_bytes()) + 1
                    || signature.0[0] != review.manifest.profile.tag()
            })
            || (matches!(
                record.phase,
                Phase::Included | Phase::Settled | Phase::Reverted
            ) && record.settlement.is_none())
            || (matches!(
                record.phase,
                Phase::Signed
                    | Phase::SigningReserved
                    | Phase::SendUnknown
                    | Phase::Submitted
                    | Phase::NonceConflict
                    | Phase::Reorganized
            ) && record.settlement.is_some())
        {
            return Err(journal_error("invalid operation state in journal"));
        }
        let key_id = keccak(&review.account.active_key.0);
        let prior_count = state.operations[..=index]
            .iter()
            .filter(|prior| keccak(&prior.review.account.active_key.0) == key_id)
            .count() as u64;
        if !state.keys.iter().any(|usage| {
            usage.key_id == key_id
                && usage.profile == review.manifest.profile
                && usage.requests >= prior_count
        }) {
            return Err(journal_error(
                "journal operation has no corresponding counted signing reservation",
            ));
        }
    }
    Ok(())
}
