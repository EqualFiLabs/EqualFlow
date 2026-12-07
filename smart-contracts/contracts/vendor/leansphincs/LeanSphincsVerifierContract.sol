// SPDX-License-Identifier: MIT
pragma solidity ^0.8.24;

import {LeanSphincsVerifier} from "./LeanSphincsVerifier.sol";

/// @title LeanSphincsVerifierContract
/// @notice Stateless singleton verifier contract exposing `LeanSphincsVerifier` over external calls.
contract LeanSphincsVerifierContract {
    function verify(bytes32 pubKey, bytes32 message, bytes calldata sig) external pure returns (bool) {
        return LeanSphincsVerifier.verify(pubKey, message, sig);
    }

    function verifyRaw(bytes calldata pubKey, bytes calldata message, bytes calldata sig) external pure returns (bool) {
        return LeanSphincsVerifier.verifyRaw(pubKey, message, sig);
    }
}
