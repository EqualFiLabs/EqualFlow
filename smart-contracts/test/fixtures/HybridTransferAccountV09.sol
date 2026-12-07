// SPDX-License-Identifier: MIT
pragma solidity ^0.8.24;

import {HybridTransferAuthorization} from "./HybridTransferAuthorization.sol";

/// @notice Local account with the packed v0.9 validation ABI.
contract HybridTransferAccountV09 is HybridTransferAuthorization {
    struct PackedUserOperation {
        address sender;
        uint256 nonce;
        bytes initCode;
        bytes callData;
        bytes32 accountGasLimits;
        uint256 preVerificationGas;
        bytes32 gasFees;
        bytes paymasterAndData;
        bytes signature;
    }

    constructor(address ep, address signer, bytes32 publicKey) HybridTransferAuthorization(ep, signer, publicKey) {}

    /// @notice Validate both signatures over the EntryPoint's EIP-712 digest and pay any missing prefund.
    function validateUserOp(PackedUserOperation calldata op, bytes32 digest, uint256 missingAccountFunds)
        public virtual returns (uint256)
    {
        return validateAndPrefund(op.signature, digest, missingAccountFunds);
    }
}
