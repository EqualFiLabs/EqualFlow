// SPDX-License-Identifier: MIT
pragma solidity ^0.8.24;

import {LeanSphincsVerifierContract} from "../vendor/leansphincs/LeanSphincsVerifierContract.sol";

import {PqTransferAuthorization} from "./PqTransferAuthorization.sol";

/// @notice leanSPHINCS ETH account for EntryPoint v0.9.
contract PqTransferAccountV09 is PqTransferAuthorization {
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

    constructor(address ep, bytes32 publicKey, LeanSphincsVerifierContract sharedVerifier) PqTransferAuthorization(ep, publicKey, sharedVerifier) {}

    /// @notice Validate the leanSPHINCS signature over the EntryPoint's EIP-712 digest and pay any missing prefund.
    function validateUserOp(PackedUserOperation calldata op, bytes32 digest, uint256 missingAccountFunds)
        public virtual returns (uint256)
    {
        return validateAndPrefund(op.signature, digest, missingAccountFunds);
    }
}
