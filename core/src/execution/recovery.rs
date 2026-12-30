use serde::{Deserialize, Serialize};

use crate::{
    Address, Bytes32, Deployment, ENTRY_POINT_V08, Error, ErrorCode, HexBytes, ProofKind, Uint256,
};

use super::wire::{address_word, keccak, selector};

const LOCAL_CHAIN_ID: u64 = 31_337;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Block {
    pub number: Uint256,
    pub hash: Bytes32,
    pub timestamp: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContractIdentity {
    pub address: Address,
    pub runtime_keccak: Bytes32,
}

/// Trusted, build-derived identity of one disposable deployment. Never take
/// this manifest from an intent or an untrusted JSON-RPC discovery result.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReleaseManifest {
    pub id: String,
    pub chain_id: Uint256,
    pub genesis: Bytes32,
    pub profile: ProofKind,
    pub entry_point: ContractIdentity,
    pub sender_creator: ContractIdentity,
    pub factory: ContractIdentity,
    pub implementation: ContractIdentity,
    pub verifier: ContractIdentity,
    pub proxy_runtime_keccak: Bytes32,
    pub proxy_creation_code: HexBytes,
}

impl ReleaseManifest {
    pub const ETHLABS_5646: &str = "ethlabs-5646-v08-local-v1";
    pub const ETHLABS_6772: &str = "ethlabs-6772-v08-local-v1";

    pub(super) fn validate(&self) -> Result<(), Error> {
        let qualified = matches!(
            (self.id.as_str(), self.profile),
            (Self::ETHLABS_5646, ProofKind::LeanSphincs5646)
                | (Self::ETHLABS_6772, ProofKind::LeanSphincs6772)
        );
        if self.chain_id != LOCAL_CHAIN_ID.into()
            || self.entry_point.address != ENTRY_POINT_V08
            || self.genesis == Bytes32::ZERO
            || !qualified
            || self.proxy_creation_code.0.is_empty()
            || self.proxy_runtime_keccak == Bytes32::ZERO
        {
            return Err(Error::new(
                ErrorCode::UnsupportedExecution,
                "release is outside the qualified account profile",
            ));
        }
        for contract in [
            self.entry_point,
            self.sender_creator,
            self.factory,
            self.implementation,
            self.verifier,
        ] {
            if contract.address == Address::ZERO || contract.runtime_keccak == Bytes32::ZERO {
                return Err(identity_error(
                    "release contains an empty contract identity",
                ));
            }
        }
        Ok(())
    }
}

/// The original public key and salt are immutable recovery inputs, even when
/// the active signer has been rotated. Seed material stays inside the signer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecoveryDescriptor {
    pub initial_key: HexBytes,
    pub salt: Uint256,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccountState {
    pub sender: Address,
    pub block: Block,
    pub nonce: Uint256,
    pub deployment: Deployment,
    pub active_key: HexBytes,
    pub balance: Uint256,
    pub deposit: Uint256,
}

impl RecoveryDescriptor {
    pub fn derive_sender(&self, manifest: &ReleaseManifest) -> Result<Address, Error> {
        manifest.validate()?;
        let keys = key_words(&self.initial_key, manifest.profile)?;
        let init = [
            &selector("initialize(bytes32,bytes32,address)")[..],
            &keys[0],
            &keys[1],
            &[0; 32],
        ]
        .concat();
        // abi.encode(address implementation, bytes initializer), appended to
        // the exact metadata-bearing ERC1967Proxy creation code.
        let mut constructor = [
            address_word(manifest.implementation.address),
            Uint256::from(64u64).to_be_bytes(),
            Uint256::from(init.len() as u64).to_be_bytes(),
        ]
        .concat();
        constructor.extend(init);
        constructor.resize(constructor.len().next_multiple_of(32), 0);
        let init_hash = keccak([manifest.proxy_creation_code.0.as_slice(), &constructor].concat());
        let derivation = keccak(
            [
                &[0xff][..],
                manifest.factory.address.as_bytes(),
                &self.salt.to_be_bytes(),
                init_hash.as_bytes(),
            ]
            .concat(),
        );
        Ok(Address::new(
            derivation.as_bytes()[12..].try_into().unwrap(),
        ))
    }

    pub(super) fn factory_input(
        &self,
        signature: &str,
        profile: ProofKind,
    ) -> Result<HexBytes, Error> {
        let keys = key_words(&self.initial_key, profile)?;
        Ok(HexBytes(
            [
                &selector(signature)[..],
                &keys[0],
                &keys[1],
                &[0; 32],
                &self.salt.to_be_bytes(),
            ]
            .concat(),
        ))
    }

    pub(super) fn deployment(&self, manifest: &ReleaseManifest) -> Result<Deployment, Error> {
        Ok(Deployment::Counterfactual {
            factory: manifest.factory.address,
            factory_data: self.factory_input(
                "createAccount(bytes32,bytes32,address,uint256)",
                manifest.profile,
            )?,
        })
    }
}

pub(super) fn key_width(profile: ProofKind) -> usize {
    match profile {
        ProofKind::LeanSphincs5646 => 18,
        ProofKind::LeanSphincs6772 | ProofKind::LeanSphincs6772Model => 20,
    }
}

pub(super) fn key_words(key: &HexBytes, profile: ProofKind) -> Result<[[u8; 32]; 2], Error> {
    let half = key_width(profile);
    if key.0.len() != half * 2 || key.0[..12].iter().all(|byte| *byte == 0) {
        return Err(identity_error("invalid account public key"));
    }
    let mut words = [[0; 32]; 2];
    words[0][..half].copy_from_slice(&key.0[..half]);
    words[1][..half].copy_from_slice(&key.0[half..]);
    Ok(words)
}

pub(super) fn identity_error(message: &str) -> Error {
    Error::new(ErrorCode::AccountIdentity, message)
}
