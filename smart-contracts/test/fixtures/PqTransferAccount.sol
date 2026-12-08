// SPDX-License-Identifier: MIT
pragma solidity ^0.8.24;

import {LeanSphincsVerifierContract} from "../../contracts/vendor/leansphincs/LeanSphincsVerifierContract.sol";

import {IEntryPoint} from "../../contracts/interfaces/IEntryPoint.sol";
import {PqTransferAuthorization} from "../../contracts/pq/PqTransferAuthorization.sol";

/// @notice Local account with the unpacked v0.6 validation ABI.
contract PqTransferAccount is PqTransferAuthorization {
    constructor(address ep, bytes32 publicKey, LeanSphincsVerifierContract sharedVerifier) PqTransferAuthorization(ep, publicKey, sharedVerifier) {}

    /// @notice Validate the leanSPHINCS signature over the v0.6 EntryPoint digest and pay any missing prefund.
    function validateUserOp(IEntryPoint.UserOperation calldata op, bytes32 digest, uint256 missingAccountFunds)
        external returns (uint256)
    {
        return validateAndPrefund(op.signature, digest, missingAccountFunds);
    }
}
