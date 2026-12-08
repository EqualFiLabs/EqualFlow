// SPDX-License-Identifier: MIT
pragma solidity ^0.8.24;

import {IEntryPoint} from "../../contracts/interfaces/IEntryPoint.sol";
import {HybridTransferAuthorization} from "../../contracts/hybrid/HybridTransferAuthorization.sol";

/// @notice Local account with the unpacked v0.6 validation ABI.
contract HybridTransferAccount is HybridTransferAuthorization {
    constructor(address ep, address signer, bytes32 publicKey) HybridTransferAuthorization(ep, signer, publicKey) {}

    /// @notice Validate both signatures over the v0.6 EntryPoint digest and pay any missing prefund.
    function validateUserOp(IEntryPoint.UserOperation calldata op, bytes32 digest, uint256 missingAccountFunds)
        external returns (uint256)
    {
        return validateAndPrefund(op.signature, digest, missingAccountFunds);
    }
}
