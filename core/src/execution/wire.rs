use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha3::{Digest, Keccak256};

use crate::{Address, Bytes32, Error, ErrorCode, HexBytes, Uint256, abi::encode_user_operation};

pub fn keccak(data: impl AsRef<[u8]>) -> Bytes32 {
    Bytes32::new(Keccak256::digest(data).into())
}

pub(super) fn selector(signature: &str) -> [u8; 4] {
    keccak(signature).as_bytes()[..4].try_into().unwrap()
}

pub(super) fn address_word(address: Address) -> [u8; 32] {
    let mut bytes = [0; 32];
    bytes[12..].copy_from_slice(address.as_bytes());
    bytes
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GasLimits {
    pub verification: u64,
    pub call: u64,
    pub pre_verification: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FeePrices {
    pub max_fee: u64,
    pub max_priority_fee: u64,
}

/// All EntryPoint v0.8 fields for a self-funded operation. The signature is
/// a profile dummy during estimation and a verified proof after signing.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Operation {
    pub sender: Address,
    pub nonce: Uint256,
    pub init_code: HexBytes,
    pub call_data: HexBytes,
    pub gas: GasLimits,
    pub prices: FeePrices,
    pub signature: HexBytes,
}

impl Operation {
    fn gas_words(&self) -> [[u8; 32]; 3] {
        let mut words = [
            [0; 32],
            Uint256::from(self.gas.pre_verification).to_be_bytes(),
            [0; 32],
        ];
        words[0][8..16].copy_from_slice(&self.gas.verification.to_be_bytes());
        words[0][24..].copy_from_slice(&self.gas.call.to_be_bytes());
        words[2][8..16].copy_from_slice(&self.prices.max_priority_fee.to_be_bytes());
        words[2][24..].copy_from_slice(&self.prices.max_fee.to_be_bytes());
        words
    }

    pub fn packed(&self) -> Vec<u8> {
        encode_user_operation(
            self.sender,
            self.nonce,
            &self.init_code.0,
            &self.call_data.0,
            &self.gas_words(),
            &[],
            &self.signature.0,
        )
    }

    /// EIP-712 digest for the v0.8 EntryPoint, excluding the signature.
    /// EIP-7702 is outside this backend's account profile.
    pub fn digest(&self, chain_id: Uint256, entry_point: Address) -> Bytes32 {
        let [limits, pre_verification, fees] = self.gas_words();
        let type_hash = keccak(
            "PackedUserOperation(address sender,uint256 nonce,bytes initCode,bytes callData,bytes32 accountGasLimits,uint256 preVerificationGas,bytes32 gasFees,bytes paymasterAndData)",
        );
        let typed = keccak(
            [
                *type_hash.as_bytes(),
                address_word(self.sender),
                self.nonce.to_be_bytes(),
                *keccak(&self.init_code.0).as_bytes(),
                *keccak(&self.call_data.0).as_bytes(),
                limits,
                pre_verification,
                fees,
                *keccak([]).as_bytes(),
            ]
            .concat(),
        );
        let domain = keccak([
            *keccak("EIP712Domain(string name,string version,uint256 chainId,address verifyingContract)").as_bytes(),
            *keccak("ERC4337").as_bytes(),
            *keccak("1").as_bytes(),
            chain_id.to_be_bytes(),
            address_word(entry_point),
        ].concat());
        keccak([&[0x19, 0x01][..], domain.as_bytes(), typed.as_bytes()].concat())
    }

    pub(super) fn rpc_fields(&self) -> Value {
        let mut value = json!({
            "sender": self.sender,
            "nonce": quantity(self.nonce),
            "callData": self.call_data,
            "verificationGasLimit": format!("{:#x}", self.gas.verification),
            "callGasLimit": format!("{:#x}", self.gas.call),
            "preVerificationGas": format!("{:#x}", self.gas.pre_verification),
            "maxFeePerGas": format!("{:#x}", self.prices.max_fee),
            "maxPriorityFeePerGas": format!("{:#x}", self.prices.max_priority_fee),
            "signature": self.signature,
        });
        if let Some((factory, data)) = self.init_code.0.split_at_checked(20) {
            value["factory"] = json!(HexBytes(factory.to_vec()));
            value["factoryData"] = json!(HexBytes(data.to_vec()));
        }
        value
    }

    pub(super) fn max_fee(&self) -> Result<Uint256, Error> {
        let gas = u128::from(self.gas.verification)
            + u128::from(self.gas.call)
            + u128::from(self.gas.pre_verification);
        gas.checked_mul(u128::from(self.prices.max_fee))
            .map(Uint256::from_u128)
            .ok_or_else(|| Error::new(ErrorCode::ExecutionPolicy, "maximum gas cost overflow"))
    }
}

pub(super) fn quantity(value: Uint256) -> String {
    let encoded = hex::encode(value.to_be_bytes());
    let digits = encoded.trim_start_matches('0');
    format!("0x{}", if digits.is_empty() { "0" } else { digits })
}
