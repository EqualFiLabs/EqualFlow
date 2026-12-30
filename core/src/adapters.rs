use serde::{Deserialize, Serialize};

use crate::{
    AdapterIdentity, Address, AllowanceRequirement, Asset, Call, Effect, Error, ErrorCode,
    HexBytes, Snapshot, Uint256,
    abi::{TRANSFER, address_amount_call},
};

/// A trusted, deterministic adapter. For a given identity and revision its
/// serialized intent and preparation must be stable. Use exact integer or
/// byte-string values for quantities. The adapter receives only pinned input.
pub trait Adapter {
    type Intent: Serialize;

    fn identity(&self) -> AdapterIdentity;

    fn prepare(&self, intent: &Self::Intent, snapshot: &Snapshot) -> Result<Candidate, Error>;
}

/// An adapter's ordered action calls and expected effects. Core may prepend
/// bounded approvals. It keeps the adapter's action calls in a single step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub calls: Vec<Call>,
    pub expected_effects: Vec<Effect>,
    pub allowances: Vec<AllowanceRequirement>,
    pub requires_atomic: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum TransferIntent {
    NativeTransfer {
        recipient: Address,
        amount: Uint256,
    },
    Erc20Transfer {
        token: Address,
        recipient: Address,
        amount: Uint256,
    },
}

/// Reference adapter for native and ERC-20 transfers.
pub struct TransferAdapter;

impl Adapter for TransferAdapter {
    type Intent = TransferIntent;

    fn identity(&self) -> AdapterIdentity {
        AdapterIdentity {
            name: "transfer".to_owned(),
            version: 1,
        }
    }

    fn prepare(&self, intent: &Self::Intent, snapshot: &Snapshot) -> Result<Candidate, Error> {
        let (asset, recipient, amount) = match *intent {
            TransferIntent::NativeTransfer { recipient, amount } => {
                (Asset::Native {}, recipient, amount)
            }
            TransferIntent::Erc20Transfer {
                token,
                recipient,
                amount,
            } => {
                if token == Address::ZERO {
                    return Err(Error::new(
                        ErrorCode::InvalidIntent,
                        "token must be nonzero",
                    ));
                }
                (Asset::Erc20 { token }, recipient, amount)
            }
        };

        if recipient == Address::ZERO || amount == Uint256::ZERO {
            return Err(Error::new(
                ErrorCode::InvalidIntent,
                "recipient and transfer amount must be nonzero",
            ));
        }

        let call = match asset {
            Asset::Native {} => Call {
                target: recipient,
                value: amount,
                data: HexBytes::default(),
            },
            Asset::Erc20 { token } => Call {
                target: token,
                value: Uint256::ZERO,
                data: address_amount_call(TRANSFER, recipient, amount),
            },
        };
        let effect = Effect::Transfer {
            asset,
            from: snapshot.sender,
            to: recipient,
            amount,
        };
        Ok(Candidate {
            calls: vec![call],
            expected_effects: vec![effect],
            allowances: vec![],
            requires_atomic: false,
        })
    }
}
