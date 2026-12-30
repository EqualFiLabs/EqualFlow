#![forbid(unsafe_code)]

//! Offline EqualFlow planning from block-pinned, caller-supplied data.

mod abi;
mod adapters;
mod model;
mod planner;
mod values;

pub use adapters::{Adapter, Candidate, TransferAdapter, TransferIntent};
pub use model::*;
pub use planner::{COMMITMENT_DOMAIN, inspect, plan};
pub use values::{Address, Bytes32, HexBytes, Uint256};
