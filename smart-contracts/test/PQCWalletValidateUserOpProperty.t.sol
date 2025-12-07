// SPDX-License-Identifier: MIT
pragma solidity ^0.8.24;

import "forge-std/Test.sol";
import {PQCWallet} from "../contracts/PQCWallet.sol";
import {IEntryPoint} from "../contracts/interfaces/IEntryPoint.sol";
import {WOTS} from "../contracts/libs/WOTS.sol";

contract DummyEntryPointForProperty is IEntryPoint {
    mapping(address => uint256) public balances;

    function getUserOpHash(UserOperation calldata userOp) external pure returns (bytes32) {
        return keccak256(abi.encode(userOp.sender, userOp.nonce, keccak256(userOp.callData)));
    }

    function depositTo(address account) external payable {
        balances[account] += msg.value;
    }

    function balanceOf(address account) external view returns (uint256) {
        return balances[account];
    }

    function withdrawTo(address payable, uint256 amount) external {
        balances[msg.sender] -= amount;
    }
}

contract DummyTarget {
    uint256 public value;

    function setValue(uint256 v) external {
        value = v;
    }
}

/// @title Property-Based Tests for validateUserOp refactoring equivalence
contract PQCWalletValidateUserOpPropertyTest is Test {
    using WOTS for bytes32;

    event WOTSCommitmentsUpdated(bytes32 currentCommit, bytes32 nextCommit);

    DummyEntryPointForProperty ep;
    PQCWallet wallet;
    DummyTarget target;

    address owner;
    uint256 ownerPk;
    bytes32[67] secretKey;
    bytes32[67] publicKey;

    function setUp() public {
        ep = new DummyEntryPointForProperty();
        target = new DummyTarget();
        (owner, ownerPk) = makeAddrAndKey("owner");

        bytes32 seed = keccak256("seed");
        (secretKey, publicKey) = WOTS.keygen(seed);
        bytes32 commitment = WOTS.commitPK(publicKey);

        wallet = new PQCWallet(IEntryPoint(address(ep)), owner, commitment, keccak256("nextCommit"));
    }

    /// @notice Helper to pack full signature (ECDSA + WOTS + commitments)
    function _packFullSignature(
        bytes memory ecdsaSig,
        bytes32[67] memory wotsSig,
        bytes32[67] memory wotsPk,
        bytes32 confirmNext,
        bytes32 proposeNext
    ) internal pure returns (bytes memory) {
        bytes memory packed = ecdsaSig;
        for (uint256 i = 0; i < WOTS.L; i++) {
            packed = bytes.concat(packed, wotsSig[i]);
        }
        for (uint256 i = 0; i < WOTS.L; i++) {
            packed = bytes.concat(packed, wotsPk[i]);
        }
        packed = bytes.concat(packed, confirmNext);
        packed = bytes.concat(packed, proposeNext);
        return packed;
    }

    /// **Feature: wots-gas-isolation, Property 3: validateUserOp Refactoring Equivalence**
    /// **Validates: Requirements 4.2, 4.3, 4.4**
    /// @notice Property test: validateUserOp succeeds with valid ECDSA + WOTS signatures
    /// forge-config: default.fuzz.runs = 256
    function testProperty_validateUserOp_ValidSignatures(bytes32 seed) public {
        _setupRotation(seed);
        _testValidSignature(seed);
    }

    function _setupRotation(bytes32 seed) internal {
        // Generate fresh WOTS key pair for this test
        (bytes32[67] memory sk, bytes32[67] memory pk) = WOTS.keygen(seed);
        bytes32 commitment = WOTS.commitPK(pk);

        // Update wallet to use this commitment
        vm.prank(owner);
        wallet.setNextPkCommit(commitment);

        // Execute first transaction to rotate commitment
        IEntryPoint.UserOperation memory setupOp;
        setupOp.sender = address(wallet);
        setupOp.nonce = wallet.nonce();
        bytes memory setupCallData = abi.encodeWithSelector(DummyTarget.setValue.selector, uint256(0));
        setupOp.callData = abi.encodeWithSelector(PQCWallet.execute.selector, address(target), uint256(0), setupCallData);

        bytes32 setupHash = ep.getUserOpHash(setupOp);
        (uint8 v1, bytes32 r1, bytes32 s1) = vm.sign(ownerPk, setupHash);
        bytes memory setupEcdsa = abi.encodePacked(r1, s1, v1);
        bytes32[67] memory setupSig = WOTS.sign(setupHash, secretKey);
        setupOp.signature = _packFullSignature(setupEcdsa, setupSig, publicKey, commitment, keccak256("proposeNext"));

        vm.prank(address(ep));
        uint256 result = wallet.validateUserOp(setupOp, setupHash, 0);
        assertEq(result, 0, "Setup validation should succeed");
    }

    function _testValidSignature(bytes32 seed) internal {
        // Generate key pair
        (bytes32[67] memory sk, bytes32[67] memory pk) = WOTS.keygen(seed);

        // Build operation
        IEntryPoint.UserOperation memory op;
        op.sender = address(wallet);
        op.nonce = wallet.nonce();
        bytes memory callData = abi.encodeWithSelector(DummyTarget.setValue.selector, uint256(42));
        op.callData = abi.encodeWithSelector(PQCWallet.execute.selector, address(target), uint256(0), callData);

        bytes32 userOpHash = ep.getUserOpHash(op);

        // Sign with ECDSA
        (uint8 v, bytes32 r, bytes32 s) = vm.sign(ownerPk, userOpHash);
        bytes memory ecdsaSig = abi.encodePacked(r, s, v);

        // Sign with WOTS
        bytes32[67] memory wotsSig = WOTS.sign(userOpHash, sk);
        bytes32 confirmNext = keccak256("proposeNext");
        bytes32 proposeNext = keccak256(abi.encodePacked("next", seed));

        op.signature = _packFullSignature(ecdsaSig, wotsSig, pk, confirmNext, proposeNext);

        // Record state before validation
        uint256 oldNonce = wallet.nonce();

        // Expect event emission
        vm.expectEmit(false, false, false, true, address(wallet));
        emit WOTSCommitmentsUpdated(confirmNext, proposeNext);

        // Validate
        vm.prank(address(ep));
        uint256 validationResult = wallet.validateUserOp(op, userOpHash, 0);

        // Verify results
        assertEq(validationResult, 0, "Validation should succeed");
        assertEq(wallet.currentPkCommit(), confirmNext, "Current commitment should be rotated");
        assertEq(wallet.nextPkCommit(), proposeNext, "Next commitment should be updated");
        assertEq(wallet.nonce(), oldNonce + 1, "Nonce should be incremented");
    }

    /// **Feature: wots-gas-isolation, Property 3: validateUserOp Refactoring Equivalence**
    /// **Validates: Requirements 4.2, 4.3, 4.4**
    /// @notice Property test: validateUserOp reverts with invalid ECDSA
    /// forge-config: default.fuzz.runs = 256
    function testProperty_validateUserOp_InvalidECDSA(uint256 wrongPk) public {
        // Bound to valid secp256k1 private key range
        wrongPk = bound(wrongPk, 1, 115792089237316195423570985008687907852837564279074904382605163141518161494336);
        
        // Ensure wrong private key is different
        vm.assume(wrongPk != ownerPk);

        IEntryPoint.UserOperation memory op;
        op.sender = address(wallet);
        op.nonce = wallet.nonce();
        bytes memory callData = abi.encodeWithSelector(DummyTarget.setValue.selector, uint256(42));
        op.callData = abi.encodeWithSelector(PQCWallet.execute.selector, address(target), uint256(0), callData);

        bytes32 userOpHash = ep.getUserOpHash(op);

        // Sign with wrong ECDSA key
        (uint8 v, bytes32 r, bytes32 s) = vm.sign(wrongPk, userOpHash);
        bytes memory ecdsaSig = abi.encodePacked(r, s, v);

        // Sign with valid WOTS
        bytes32[67] memory wotsSig = WOTS.sign(userOpHash, secretKey);
        bytes32 confirmNext = keccak256("nextCommit");
        bytes32 proposeNext = keccak256("proposeNext");

        op.signature = _packFullSignature(ecdsaSig, wotsSig, publicKey, confirmNext, proposeNext);

        // Should revert with ECDSA_Invalid
        vm.prank(address(ep));
        vm.expectRevert(PQCWallet.ECDSA_Invalid.selector);
        wallet.validateUserOp(op, userOpHash, 0);
    }

    /// **Feature: wots-gas-isolation, Property 3: validateUserOp Refactoring Equivalence**
    /// **Validates: Requirements 4.2, 4.3, 4.4**
    /// @notice Property test: validateUserOp reverts with invalid WOTS commitment
    /// forge-config: default.fuzz.runs = 256
    function testProperty_validateUserOp_InvalidWOTSCommitment(bytes32 wrongSeed) public {
        // Generate wrong WOTS key pair
        (bytes32[67] memory wrongSk, bytes32[67] memory wrongPk) = WOTS.keygen(wrongSeed);
        bytes32 wrongCommitment = WOTS.commitPK(wrongPk);

        // Ensure it's actually different
        vm.assume(wrongCommitment != wallet.currentPkCommit());

        IEntryPoint.UserOperation memory op;
        op.sender = address(wallet);
        op.nonce = wallet.nonce();
        bytes memory callData = abi.encodeWithSelector(DummyTarget.setValue.selector, uint256(42));
        op.callData = abi.encodeWithSelector(PQCWallet.execute.selector, address(target), uint256(0), callData);

        bytes32 userOpHash = ep.getUserOpHash(op);

        // Sign with valid ECDSA
        (uint8 v, bytes32 r, bytes32 s) = vm.sign(ownerPk, userOpHash);
        bytes memory ecdsaSig = abi.encodePacked(r, s, v);

        // Sign with wrong WOTS key
        bytes32[67] memory wotsSig = WOTS.sign(userOpHash, wrongSk);
        bytes32 confirmNext = keccak256("nextCommit");
        bytes32 proposeNext = keccak256("proposeNext");

        op.signature = _packFullSignature(ecdsaSig, wotsSig, wrongPk, confirmNext, proposeNext);

        // Should revert with PQC_CommitMismatch
        vm.prank(address(ep));
        vm.expectRevert(PQCWallet.PQC_CommitMismatch.selector);
        wallet.validateUserOp(op, userOpHash, 0);
    }

    /// **Feature: wots-gas-isolation, Property 3: validateUserOp Refactoring Equivalence**
    /// **Validates: Requirements 4.2, 4.3, 4.4**
    /// @notice Property test: validateUserOp reverts with wrong nonce
    /// forge-config: default.fuzz.runs = 256
    function testProperty_validateUserOp_WrongNonce(uint256 wrongNonce) public {
        uint256 correctNonce = wallet.nonce();
        
        // Ensure wrong nonce is different
        vm.assume(wrongNonce != correctNonce);

        IEntryPoint.UserOperation memory op;
        op.sender = address(wallet);
        op.nonce = wrongNonce;
        bytes memory callData = abi.encodeWithSelector(DummyTarget.setValue.selector, uint256(42));
        op.callData = abi.encodeWithSelector(PQCWallet.execute.selector, address(target), uint256(0), callData);

        bytes32 userOpHash = ep.getUserOpHash(op);

        // Sign with valid ECDSA
        (uint8 v, bytes32 r, bytes32 s) = vm.sign(ownerPk, userOpHash);
        bytes memory ecdsaSig = abi.encodePacked(r, s, v);

        // Sign with valid WOTS
        bytes32[67] memory wotsSig = WOTS.sign(userOpHash, secretKey);
        bytes32 confirmNext = keccak256("nextCommit");
        bytes32 proposeNext = keccak256("proposeNext");

        op.signature = _packFullSignature(ecdsaSig, wotsSig, publicKey, confirmNext, proposeNext);

        // Should revert with Nonce_Invalid
        vm.prank(address(ep));
        vm.expectRevert(PQCWallet.Nonce_Invalid.selector);
        wallet.validateUserOp(op, userOpHash, 0);
    }
}
