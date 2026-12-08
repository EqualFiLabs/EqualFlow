// SPDX-License-Identifier: MIT
pragma solidity ^0.8.24;

import {PqTransferAccountV09} from "../../contracts/pq/PqTransferAccountV09.sol";

/// @notice Strict admission control: an unstaked account reads NUMBER during validation.
contract BlockNumberPolicyAccount is PqTransferAccountV09 {
    error GenesisBlock();

    constructor(address ep, bytes32 publicKey) PqTransferAccountV09(ep, publicKey) {}

    /// @notice Once past genesis, perform the same leanSPHINCS validation as the regular account.
    function validateUserOp(PackedUserOperation calldata op, bytes32 digest, uint256 missingAccountFunds)
        public override returns (uint256)
    {
        if (block.number == 0) revert GenesisBlock();
        return super.validateUserOp(op, digest, missingAccountFunds);
    }
}
