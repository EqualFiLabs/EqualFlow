// SPDX-License-Identifier: BUSL-1.1
pragma solidity ^0.8.24;

interface IProverRegistry {
    event ProverUpdated(address indexed prover, bool allowed, uint8 schemeId, bytes pqcPubkey);
    function set(address prover, bool allowed, uint8 schemeId, bytes calldata pqcPubkey) external;
    function isAllowed(address prover, uint8 schemeId) external view returns (bool);
    function get(address prover) external view returns (bool allowed, uint8 schemeId, bytes memory pqcPubkey);
}