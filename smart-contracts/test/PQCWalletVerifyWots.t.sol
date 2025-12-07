// SPDX-License-Identifier: MIT
pragma solidity ^0.8.24;

import "forge-std/Test.sol";
import {PQCWallet} from "../contracts/PQCWallet.sol";
import {IEntryPoint} from "../contracts/interfaces/IEntryPoint.sol";
import {WOTS} from "../contracts/libs/WOTS.sol";

/// @notice Test wrapper that exposes verifyWots as a public function for testing
contract PQCWalletTestWrapper is PQCWallet {
    constructor(IEntryPoint _ep, address _owner, bytes32 _initialPkCommit, bytes32 _nextPkCommit)
        PQCWallet(_ep, _owner, _initialPkCommit, _nextPkCommit)
    {}

    /// @notice Public wrapper for testing the internal verifyWots function
    function verifyWotsPublic(bytes32 msgHash, bytes calldata sig, bytes32 pkCommit)
        external
        pure
        returns (bool)
    {
        return verifyWots(msgHash, sig, pkCommit);
    }
}

contract DummyEntryPointForVerifyWots is IEntryPoint {
    function getUserOpHash(UserOperation calldata) external pure returns (bytes32) {
        return bytes32(0);
    }

    function depositTo(address) external payable {}

    function balanceOf(address) external pure returns (uint256) {
        return 0;
    }

    function withdrawTo(address payable, uint256) external {}
}

/// @title Property-Based Tests for verifyWots function
contract PQCWalletVerifyWotsTest is Test {
    using WOTS for bytes32;

    PQCWalletTestWrapper wallet;
    DummyEntryPointForVerifyWots ep;

    function setUp() public {
        ep = new DummyEntryPointForVerifyWots();
        wallet = new PQCWalletTestWrapper(
            IEntryPoint(address(ep)), address(this), bytes32(uint256(1)), bytes32(uint256(2))
        );
    }

    /// @notice Helper to pack WOTS signature and public key into calldata format
    function _packWotsSigAndPk(bytes32[67] memory wotsSig, bytes32[67] memory wotsPk)
        internal
        pure
        returns (bytes memory)
    {
        bytes memory packed;
        for (uint256 i = 0; i < WOTS.L; i++) {
            packed = bytes.concat(packed, wotsSig[i]);
        }
        for (uint256 i = 0; i < WOTS.L; i++) {
            packed = bytes.concat(packed, wotsPk[i]);
        }
        return packed;
    }

    /// **Feature: wots-gas-isolation, Property 1: verifyWots Equivalence**
    /// **Validates: Requirements 1.4**
    /// @notice Property test: verifyWots returns true for all valid WOTS signatures
    /// forge-config: default.fuzz.runs = 256
    function testProperty_verifyWots_ValidSignatures(bytes32 msgHash, bytes32 seed) public view {
        // Generate valid WOTS key pair and signature
        (bytes32[67] memory secretKey, bytes32[67] memory publicKey) = WOTS.keygen(seed);
        bytes32[67] memory signature = WOTS.sign(msgHash, secretKey);
        bytes32 commitment = WOTS.commitPK(publicKey);

        // Pack signature and public key
        bytes memory sigAndPk = _packWotsSigAndPk(signature, publicKey);

        // Verify that verifyWots returns true for valid signature
        bool result = wallet.verifyWotsPublic(msgHash, sigAndPk, commitment);
        assertTrue(result, "verifyWots should return true for valid signature");
    }

    /// **Feature: wots-gas-isolation, Property 2: verifyWots Error Handling**
    /// **Validates: Requirements 1.5**
    /// @notice Property test: verifyWots returns false for wrong commitments without reverting
    /// forge-config: default.fuzz.runs = 256
    function testProperty_verifyWots_WrongCommitment(bytes32 msgHash, bytes32 seed, bytes32 wrongCommit)
        public
        view
    {
        // Generate valid WOTS key pair and signature
        (bytes32[67] memory secretKey, bytes32[67] memory publicKey) = WOTS.keygen(seed);
        bytes32[67] memory signature = WOTS.sign(msgHash, secretKey);
        bytes32 correctCommitment = WOTS.commitPK(publicKey);

        // Ensure wrong commitment is actually different
        vm.assume(wrongCommit != correctCommitment);

        // Pack signature and public key
        bytes memory sigAndPk = _packWotsSigAndPk(signature, publicKey);

        // Verify that verifyWots returns false for wrong commitment (no revert)
        bool result = wallet.verifyWotsPublic(msgHash, sigAndPk, wrongCommit);
        assertFalse(result, "verifyWots should return false for wrong commitment");
    }

    /// **Feature: wots-gas-isolation, Property 2: verifyWots Error Handling**
    /// **Validates: Requirements 1.5**
    /// @notice Property test: verifyWots returns false for corrupted signatures without reverting
    /// forge-config: default.fuzz.runs = 256
    function testProperty_verifyWots_CorruptedSignature(bytes32 msgHash, bytes32 seed, uint256 corruptIndex)
        public
        view
    {
        // Generate valid WOTS key pair and signature
        (bytes32[67] memory secretKey, bytes32[67] memory publicKey) = WOTS.keygen(seed);
        bytes32[67] memory signature = WOTS.sign(msgHash, secretKey);
        bytes32 commitment = WOTS.commitPK(publicKey);

        // Corrupt a random byte in the signature
        corruptIndex = bound(corruptIndex, 0, 66);
        signature[corruptIndex] = bytes32(uint256(signature[corruptIndex]) ^ 1);

        // Pack corrupted signature and public key
        bytes memory sigAndPk = _packWotsSigAndPk(signature, publicKey);

        // Verify that verifyWots returns false for corrupted signature (no revert)
        bool result = wallet.verifyWotsPublic(msgHash, sigAndPk, commitment);
        assertFalse(result, "verifyWots should return false for corrupted signature");
    }

    /// **Feature: wots-gas-isolation, Property 2: verifyWots Error Handling**
    /// **Validates: Requirements 1.5**
    /// @notice Property test: verifyWots returns false for corrupted public keys without reverting
    /// forge-config: default.fuzz.runs = 256
    function testProperty_verifyWots_CorruptedPublicKey(bytes32 msgHash, bytes32 seed, uint256 corruptIndex)
        public
        view
    {
        // Generate valid WOTS key pair and signature
        (bytes32[67] memory secretKey, bytes32[67] memory publicKey) = WOTS.keygen(seed);
        bytes32[67] memory signature = WOTS.sign(msgHash, secretKey);
        bytes32 commitment = WOTS.commitPK(publicKey);

        // Corrupt a random byte in the public key
        corruptIndex = bound(corruptIndex, 0, 66);
        publicKey[corruptIndex] = bytes32(uint256(publicKey[corruptIndex]) ^ 1);

        // Pack signature and corrupted public key
        bytes memory sigAndPk = _packWotsSigAndPk(signature, publicKey);

        // Verify that verifyWots returns false for corrupted public key (no revert)
        bool result = wallet.verifyWotsPublic(msgHash, sigAndPk, commitment);
        assertFalse(result, "verifyWots should return false for corrupted public key");
    }

    /// **Feature: wots-gas-isolation, Property 2: verifyWots Error Handling**
    /// **Validates: Requirements 1.5**
    /// @notice Property test: verifyWots returns false for insufficient data without reverting
    /// forge-config: default.fuzz.runs = 256
    function testProperty_verifyWots_InsufficientData(bytes32 msgHash, bytes32 commitment, uint256 dataLen)
        public
        view
    {
        // Test with data shorter than required (4288 bytes)
        dataLen = bound(dataLen, 0, 4287);

        bytes memory shortData = new bytes(dataLen);

        // Verify that verifyWots returns false for insufficient data (no revert)
        bool result = wallet.verifyWotsPublic(msgHash, shortData, commitment);
        assertFalse(result, "verifyWots should return false for insufficient data");
    }
}
