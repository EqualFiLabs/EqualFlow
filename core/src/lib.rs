#![forbid(unsafe_code)]

//! EqualFlow planning and verified, locally scoped EVM execution.

mod abi;
mod adapters;
#[cfg(unix)]
pub mod execution;
mod model;
mod planner;
pub mod statics;
mod values;

pub use adapters::{Adapter, Candidate, TransferAdapter, TransferIntent};
pub use model::*;
pub use planner::{COMMITMENT_DOMAIN, inspect, plan};
pub use values::{Address, Bytes32, HexBytes, Uint256};
