// SPDX-License-Identifier: MIT
pragma solidity ^0.8.24;

import {HybridTransferAccountV09} from "../../contracts/hybrid/HybridTransferAccountV09.sol";

/// @notice Strict admission control: an unstaked account reads NUMBER during validation.
contract BlockNumberPolicyAccount is HybridTransferAccountV09 {
    error GenesisBlock();

    constructor(address ep, address signer, bytes32 publicKey) HybridTransferAccountV09(ep, signer, publicKey) {}

    /// @notice Once past genesis, perform the same dual-signature validation as the regular account.
    function validateUserOp(PackedUserOperation calldata op, bytes32 digest, uint256 missingAccountFunds)
        public override returns (uint256)
    {
        if (block.number == 0) revert GenesisBlock();
        return super.validateUserOp(op, digest, missingAccountFunds);
    }
}
