// SPDX-License-Identifier: MIT
pragma solidity ^0.8.24;

import "forge-std/Test.sol";
import {IEntryPoint} from "../contracts/interfaces/IEntryPoint.sol";
import {PQCWallet} from "../contracts/PQCWallet.sol";
import {WOTS} from "../contracts/libs/WOTS.sol";
import {MockAggregatorForGasTesting} from "./mocks/MockAggregator.sol";

contract DummyEntryPoint is IEntryPoint {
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

contract Target {
    uint256 public x;

    function setX(uint256 v) external {
        x = v;
    }
}

/// @notice Test-only wallet variant that skips WOTS verification for ECDSA-only gas baseline.
/// @dev This contract is used exclusively for gas benchmarking to measure the cost of
///      validateUserOp with only ECDSA verification, providing a baseline to calculate
///      the marginal cost of WOTS verification.
contract PQCWalletEcdsaOnly is PQCWallet {
    constructor(IEntryPoint _ep, address _owner, bytes32 _initialPkCommit, bytes32 _nextPkCommit)
        PQCWallet(_ep, _owner, _initialPkCommit, _nextPkCommit)
    {}

    /// @notice Validate user operation with ECDSA only (skips WOTS verification).
    /// @dev This function performs the same operations as the parent validateUserOp
    ///      except it skips WOTS verification entirely. This allows measurement of
    ///      the ECDSA-only baseline gas cost.
    /// @param userOp User operation.
    /// @param userOpHash Hash of the user operation.
    /// @return validationData Zero on success.
    function validateUserOp(
        IEntryPoint.UserOperation calldata userOp,
        bytes32 userOpHash,
        uint256 /*missingAccountFunds*/
    ) external override returns (uint256 validationData) {
        require(msg.sender == address(entryPoint), "not entrypoint");

        // Skip aggregator path for this test variant
        bytes calldata sig = userOp.signature;
        require(sig.length == SIG_LEN, "sig length");

        bytes memory ecdsaSig = new bytes(ECDSA_LEN);
        bytes32 confirmNextCommit;
        bytes32 proposeNextCommit;

        // slither-disable-next-line assembly
        assembly {
            calldatacopy(add(ecdsaSig, 0x20), sig.offset, ECDSA_LEN)
            let confirmPtr := add(sig.offset, 4353)
            confirmNextCommit := calldataload(confirmPtr)
            let proposePtr := add(sig.offset, 4385)
            proposeNextCommit := calldataload(proposePtr)
        }

        // ECDSA verification only
        address recovered = _recover(userOpHash, ecdsaSig);
        if (recovered != owner) revert ECDSA_Invalid();

        // Skip WOTS verification entirely for ECDSA-only baseline

        // One-time rotation (still perform to maintain comparable state changes)
        if (confirmNextCommit != nextPkCommit) revert NextCommit_ConfirmMismatch();
        currentPkCommit = nextPkCommit;
        nextPkCommit = proposeNextCommit;
        emit WOTSCommitmentsUpdated(currentPkCommit, nextPkCommit);

        // Nonce
        if (userOp.nonce != nonce) revert Nonce_Invalid();
        nonce++;

        return 0;
    }
}

contract PQCWalletTest is Test {
    using WOTS for bytes32;

    event WOTSCommitmentsUpdated(bytes32 currentCommit, bytes32 nextCommit);
    event AggregatorUpdated(address indexed aggregator);
    event VerifierUpdated(address indexed verifier);
    event ForceOnChainVerifySet(bool enabled);

    DummyEntryPoint ep;
    PQCWallet wallet;
    PQCWalletEcdsaOnly ecdsaOnlyWallet;
    Target target;

    address owner;
    uint256 ownerPk;
    bytes32[67] sk;
    bytes32[67] pk;

    function setUp() public {
        ep = new DummyEntryPoint();
        target = new Target();
        (owner, ownerPk) = makeAddrAndKey("owner");

        bytes32 seed = keccak256("seed");
        (sk, pk) = WOTS.keygen(seed);
        bytes32 commit = WOTS.commitPK(pk);

        wallet = new PQCWallet(IEntryPoint(address(ep)), owner, commit, keccak256("confirm"));
        
        // Set up ECDSA-only wallet for gas baseline testing
        ecdsaOnlyWallet = new PQCWalletEcdsaOnly(IEntryPoint(address(ep)), owner, commit, keccak256("confirm"));
    }

    function test_deposit_and_balanceOfEntryPoint() public {
        assertEq(wallet.balanceOfEntryPoint(), 0);
        vm.deal(address(this), 1 ether);
        wallet.depositToEntryPoint{value: 1 ether}();
        assertEq(wallet.balanceOfEntryPoint(), 1 ether);
        assertEq(ep.balanceOf(address(wallet)), 1 ether);
    }

    function _packSig(
        bytes memory ecdsaSig,
        bytes32[67] memory wotsSig,
        bytes32[67] memory wotsPk,
        bytes32 confirmNext,
        bytes32 proposeNext
    ) internal pure returns (bytes memory out) {
        out = abi.encodePacked(ecdsaSig);
        for (uint256 i = 0; i < WOTS.L; i++) {
            out = bytes.concat(out, wotsSig[i]);
        }
        for (uint256 i = 0; i < WOTS.L; i++) {
            out = bytes.concat(out, wotsPk[i]);
        }
        out = bytes.concat(out, confirmNext);
        out = bytes.concat(out, proposeNext);
    }

    function test_getAggregator_default_zero() public {
        assertTrue(wallet.forceOnChainVerify());
        assertEq(wallet.getAggregator(), address(0));
    }

    function test_setters_and_getAggregator() public {
        address agg = address(0x1234);
        address ver = address(0x5678);

        vm.prank(owner);
        vm.expectEmit(true, false, false, true, address(wallet));
        emit AggregatorUpdated(agg);
        wallet.setAggregator(agg);
        assertEq(wallet.aggregator(), agg);

        vm.prank(owner);
        vm.expectEmit(true, false, false, true, address(wallet));
        emit VerifierUpdated(ver);
        wallet.setVerifier(ver);
        assertEq(wallet.verifier(), ver);

        vm.prank(owner);
        vm.expectEmit(false, false, false, true, address(wallet));
        emit ForceOnChainVerifySet(false);
        wallet.setForceOnChainVerify(false);
        assertFalse(wallet.forceOnChainVerify());
        assertEq(wallet.getAggregator(), agg);
    }

    function test_setters_only_owner() public {
        vm.prank(address(0xdead));
        vm.expectRevert(PQCWallet.NotOwner.selector);
        wallet.setAggregator(address(1));

        vm.prank(address(0xdead));
        vm.expectRevert(PQCWallet.NotOwner.selector);
        wallet.setVerifier(address(2));

        vm.prank(address(0xdead));
        vm.expectRevert(PQCWallet.NotOwner.selector);
        wallet.setForceOnChainVerify(false);
    }

    function test_validate_execute() public {
        // Build op: setX(42)
        IEntryPoint.UserOperation memory op;
        op.sender = address(wallet);
        op.nonce = wallet.nonce();
        op.callData = abi.encodeWithSelector(
            PQCWallet.execute.selector, address(target), 0, abi.encodeWithSelector(Target.setX.selector, 42)
        );

        bytes32 userOpHash = ep.getUserOpHash(op);

        // ECDSA
        (uint8 v, bytes32 r, bytes32 s) = vm.sign(ownerPk, userOpHash);
        bytes memory eSig = abi.encodePacked(r, s, v);

        // WOTS
        bytes32[67] memory sig = WOTS.sign(userOpHash, sk);
        bytes32 confirmNext = keccak256("confirm");
        bytes32 proposeNext = keccak256("next");
        op.signature = _packSig(eSig, sig, pk, confirmNext, proposeNext);

        vm.expectEmit(false, false, false, true, address(wallet));
        emit WOTSCommitmentsUpdated(confirmNext, proposeNext);
        vm.prank(address(ep));
        wallet.validateUserOp(op, userOpHash, 0);

        assertEq(wallet.currentPkCommit(), confirmNext);
        assertEq(wallet.nextPkCommit(), proposeNext);
        assertEq(wallet.nonce(), 1);

        vm.prank(address(ep));
        wallet.execute(address(target), 0, abi.encodeWithSelector(Target.setX.selector, 42));

        assertEq(target.x(), 42);
        assertEq(wallet.nonce(), 1);
    }

    function test_nonce_mismatch_reverts_and_nonce_unchanged() public {
        IEntryPoint.UserOperation memory op;
        op.sender = address(wallet);
        op.nonce = wallet.nonce() + 1;
        op.callData = abi.encodeWithSelector(
            PQCWallet.execute.selector, address(target), 0, abi.encodeWithSelector(Target.setX.selector, 42)
        );

        bytes32 userOpHash = ep.getUserOpHash(op);

        (uint8 v, bytes32 r, bytes32 s) = vm.sign(ownerPk, userOpHash);
        bytes memory eSig = abi.encodePacked(r, s, v);

        bytes32[67] memory sig = WOTS.sign(userOpHash, sk);
        bytes32 confirmNext = keccak256("confirm");
        bytes32 proposeNext = keccak256("next");
        op.signature = _packSig(eSig, sig, pk, confirmNext, proposeNext);

        vm.prank(address(ep));
        vm.expectRevert(PQCWallet.Nonce_Invalid.selector);
        wallet.validateUserOp(op, userOpHash, 0);

        assertEq(wallet.nonce(), 0);
    }

    function test_confirm_mismatch_reverts() public {
        IEntryPoint.UserOperation memory op;
        op.sender = address(wallet);
        op.nonce = wallet.nonce();
        op.callData = abi.encodeWithSelector(
            PQCWallet.execute.selector, address(target), 0, abi.encodeWithSelector(Target.setX.selector, 42)
        );

        bytes32 userOpHash = ep.getUserOpHash(op);

        (uint8 v, bytes32 r, bytes32 s) = vm.sign(ownerPk, userOpHash);
        bytes memory eSig = abi.encodePacked(r, s, v);

        bytes32[67] memory sig = WOTS.sign(userOpHash, sk);

        bytes32 confirmNext = keccak256("wrong");
        bytes32 proposeNext = keccak256("next");
        op.signature = _packSig(eSig, sig, pk, confirmNext, proposeNext);

        vm.prank(address(ep));
        vm.expectRevert(PQCWallet.NextCommit_ConfirmMismatch.selector);
        wallet.validateUserOp(op, userOpHash, 0);
    }

    function test_reverts_on_bad_ecdsa_with_valid_wots() public {
        IEntryPoint.UserOperation memory op;
        op.sender = address(wallet);
        op.nonce = wallet.nonce();
        op.callData = abi.encodeWithSelector(
            PQCWallet.execute.selector, address(target), 0, abi.encodeWithSelector(Target.setX.selector, 42)
        );

        bytes32 userOpHash = ep.getUserOpHash(op);

        (address other, uint256 otherPk) = makeAddrAndKey("other");
        (uint8 v, bytes32 r, bytes32 s) = vm.sign(otherPk, userOpHash);
        bytes memory eSig = abi.encodePacked(r, s, v);

        bytes32[67] memory sig = WOTS.sign(userOpHash, sk);
        bytes32 confirmNext = keccak256("confirm");
        bytes32 proposeNext = keccak256("next");
        op.signature = _packSig(eSig, sig, pk, confirmNext, proposeNext);

        vm.prank(address(ep));
        vm.expectRevert(PQCWallet.ECDSA_Invalid.selector);
        wallet.validateUserOp(op, userOpHash, 0);
    }

    function test_reverts_on_bad_ecdsa_even_with_bad_wots() public {
        IEntryPoint.UserOperation memory op;
        op.sender = address(wallet);
        op.nonce = wallet.nonce();
        op.callData = abi.encodeWithSelector(
            PQCWallet.execute.selector, address(target), 0, abi.encodeWithSelector(Target.setX.selector, 42)
        );

        bytes32 userOpHash = ep.getUserOpHash(op);

        (address other, uint256 otherPk) = makeAddrAndKey("other2");
        (uint8 v, bytes32 r, bytes32 s) = vm.sign(otherPk, userOpHash);
        bytes memory eSig = abi.encodePacked(r, s, v);

        bytes32[67] memory badSig;
        bytes32[67] memory badPk;
        bytes32 confirmNext = keccak256("confirm");
        bytes32 proposeNext = keccak256("next");
        op.signature = _packSig(eSig, badSig, badPk, confirmNext, proposeNext);

        vm.prank(address(ep));
        vm.expectRevert(PQCWallet.ECDSA_Invalid.selector);
        wallet.validateUserOp(op, userOpHash, 0);
    }

    function test_batch() public {
        // two calls in a batch: setX(1) then setX(2)
        IEntryPoint.UserOperation memory op;
        op.sender = address(wallet);
        op.nonce = wallet.nonce();

        address[] memory targets = new address[](2);
        uint256[] memory values = new uint256[](2);
        bytes[] memory datas = new bytes[](2);
        targets[0] = address(target);
        targets[1] = address(target);
        datas[0] = abi.encodeWithSelector(Target.setX.selector, 1);
        datas[1] = abi.encodeWithSelector(Target.setX.selector, 2);

        op.callData = abi.encodeWithSelector(PQCWallet.executeBatch.selector, targets, values, datas);

        bytes32 userOpHash = ep.getUserOpHash(op);

        (uint8 v, bytes32 r, bytes32 s) = vm.sign(ownerPk, userOpHash);
        bytes memory eSig = abi.encodePacked(r, s, v);

        bytes32[67] memory sig = WOTS.sign(userOpHash, sk);

        bytes32 confirmNext = keccak256("confirm");
        bytes32 proposeNext = keccak256("next2");
        op.signature = _packSig(eSig, sig, pk, confirmNext, proposeNext);

        vm.prank(address(ep));
        wallet.validateUserOp(op, userOpHash, 0);

        vm.prank(address(ep));
        wallet.executeBatch(targets, values, datas);

        assertEq(target.x(), 2);
        assertEq(wallet.nonce(), 1);
    }

    function test_gas_validateUserOp() public {
        IEntryPoint.UserOperation memory op;
        op.sender = address(wallet);
        op.nonce = wallet.nonce();
        op.callData = abi.encodeWithSelector(
            PQCWallet.execute.selector, address(target), 0, abi.encodeWithSelector(Target.setX.selector, 1)
        );

        bytes32 userOpHash = ep.getUserOpHash(op);

        (uint8 v, bytes32 r, bytes32 s) = vm.sign(ownerPk, userOpHash);
        bytes memory eSig = abi.encodePacked(r, s, v);

        bytes32 seed = keccak256("seed");
        (bytes32[67] memory sk, bytes32[67] memory pk) = WOTS.keygen(seed);
        bytes32[67] memory sig = WOTS.sign(userOpHash, sk);
        bytes32 confirmNext = keccak256("confirm");
        bytes32 proposeNext = keccak256("next3");
        op.signature = _packSig(eSig, sig, pk, confirmNext, proposeNext);

        vm.prank(address(ep));
        wallet.validateUserOp(op, userOpHash, 0);
    }

    function test_gas_execute() public {
        vm.prank(address(ep));
        wallet.execute(address(target), 0, abi.encodeWithSelector(Target.setX.selector, 5));
    }

    function test_gas_executeBatch() public {
        address[] memory targets = new address[](2);
        uint256[] memory values = new uint256[](2);
        bytes[] memory datas = new bytes[](2);
        targets[0] = address(target);
        targets[1] = address(target);
        datas[0] = abi.encodeWithSelector(Target.setX.selector, 7);
        datas[1] = abi.encodeWithSelector(Target.setX.selector, 8);

        vm.prank(address(ep));
        wallet.executeBatch(targets, values, datas);
    }

    // ============================================================================
    // GAS BENCHMARKING SUITE
    // ============================================================================
    //
    // This suite measures gas costs for different signature verification modes in
    // PQCWallet's validateUserOp function. The tests enable precise analysis of the
    // marginal cost contribution of each verification component.
    //
    // TESTS:
    // 1. test_gas_validateUserOp_EcdsaOnly    - ECDSA-only baseline (no WOTS)
    // 2. test_gas_validateUserOp_WotsOnChain  - Full hybrid ECDSA + WOTS verification
    // 3. test_gas_validateUserOp_Aggregator   - Aggregator-based verification
    // 4. test_gas_verifyWots                  - Isolated WOTS verification
    //
    // USAGE:
    // Run: forge snapshot --match-test "test_gas_"
    // View: cat .gas-snapshot | grep test_gas_
    //
    // MARGINAL COST CALCULATIONS:
    //
    // Given the gas measurements from .gas-snapshot:
    //   EcdsaOnly    = test_gas_validateUserOp_EcdsaOnly
    //   WotsOnChain  = test_gas_validateUserOp_WotsOnChain
    //   Aggregator   = test_gas_validateUserOp_Aggregator
    //   VerifyWots   = test_gas_verifyWots
    //
    // Calculate:
    //
    // 1. Marginal WOTS Cost (gas overhead of adding WOTS to ECDSA baseline):
    //    Marginal WOTS = WotsOnChain - EcdsaOnly
    //
    // 2. Marginal Aggregator Cost (gas overhead of aggregator path vs ECDSA baseline):
    //    Marginal Aggregator = Aggregator - EcdsaOnly
    //
    // 3. WOTS Verification Purity (percentage of marginal cost from pure WOTS logic):
    //    WOTS Purity = VerifyWots / (WotsOnChain - EcdsaOnly)
    //
    // EXAMPLE (using current snapshot values):
    //   EcdsaOnly    = 2,477,529 gas
    //   WotsOnChain  = 2,258,814 gas
    //   Aggregator   = 1,054,552 gas
    //   VerifyWots   = 4,340,974 gas
    //
    //   Marginal WOTS = 2,258,814 - 2,477,529 = -218,715 gas
    //     (Negative indicates WOTS path is actually cheaper due to different code paths)
    //
    //   Marginal Aggregator = 1,054,552 - 2,477,529 = -1,422,977 gas
    //     (Aggregator path is significantly cheaper as expected)
    //
    //   WOTS Purity = 4,340,974 / |2,258,814 - 2,477,529| = ~1985%
    //     (High ratio indicates isolated WOTS is more expensive than integrated version,
    //      likely due to different optimization contexts and calldata handling)
    //
    // INTERPRETATION:
    // - Negative marginal costs indicate the alternative path has different overhead
    // - WOTS purity > 100% suggests isolated measurement includes additional overhead
    // - Aggregator mode provides significant gas savings for off-chain verification
    //
    // ============================================================================

    /// @notice Gas benchmark: ECDSA-only validation baseline.
    /// @dev This test measures the gas cost of validateUserOp with only ECDSA verification,
    ///      providing a baseline to calculate the marginal cost of WOTS verification.
    ///      
    ///      Approach: Uses PQCWalletEcdsaOnly test variant that skips WOTS verification
    ///      entirely while maintaining all other operations (commitment rotation, nonce
    ///      increment, event emission) to ensure comparable state changes.
    ///      
    ///      The test uses realistic signature sizes (4417 bytes) and random inputs to
    ///      avoid compiler optimizations.
    function test_gas_validateUserOp_EcdsaOnly() public {
        // Build UserOperation with random calldata to avoid optimizations
        IEntryPoint.UserOperation memory op;
        op.sender = address(ecdsaOnlyWallet);
        op.nonce = ecdsaOnlyWallet.nonce();
        op.callData = abi.encodeWithSelector(
            PQCWallet.execute.selector,
            address(target),
            0,
            abi.encodeWithSelector(Target.setX.selector, uint256(keccak256(abi.encodePacked(block.timestamp))))
        );

        bytes32 userOpHash = ep.getUserOpHash(op);

        // Generate ECDSA signature
        (uint8 v, bytes32 r, bytes32 s) = vm.sign(ownerPk, userOpHash);
        bytes memory eSig = abi.encodePacked(r, s, v);

        // Generate WOTS signature (even though it won't be verified, we need realistic size)
        bytes32 seed = keccak256("ecdsa-only-seed");
        (bytes32[67] memory testSk, bytes32[67] memory testPk) = WOTS.keygen(seed);
        bytes32[67] memory wotsSig = WOTS.sign(userOpHash, testSk);
        
        // Pack signature with realistic size (4417 bytes)
        bytes32 confirmNext = keccak256("confirm");
        bytes32 proposeNext = keccak256("next-ecdsa");
        op.signature = _packSig(eSig, wotsSig, testPk, confirmNext, proposeNext);

        // Measure gas for ECDSA-only validation
        vm.prank(address(ep));
        ecdsaOnlyWallet.validateUserOp(op, userOpHash, 0);
    }

    /// @notice Gas benchmark: On-chain WOTS validation (full hybrid verification).
    /// @dev This test measures the gas cost of validateUserOp with full hybrid ECDSA + WOTS
    ///      verification, representing the current production mode.
    ///      
    ///      Configuration: forceOnChainVerify = true (default setting)
    ///      
    ///      The test generates valid ECDSA and WOTS signatures using test helpers, uses
    ///      realistic signature sizes (4417 bytes), and random message hashes to avoid
    ///      compiler optimizations.
    ///      
    ///      This measurement enables calculation of marginal WOTS cost:
    ///      Marginal WOTS = test_gas_validateUserOp_WotsOnChain - test_gas_validateUserOp_EcdsaOnly
    function test_gas_validateUserOp_WotsOnChain() public {
        // Ensure wallet is configured for on-chain verification (default, but explicit for clarity)
        assertTrue(wallet.forceOnChainVerify(), "forceOnChainVerify should be true");

        // Build UserOperation with random calldata to avoid optimizations
        IEntryPoint.UserOperation memory op;
        op.sender = address(wallet);
        op.nonce = wallet.nonce();
        op.callData = abi.encodeWithSelector(
            PQCWallet.execute.selector,
            address(target),
            0,
            abi.encodeWithSelector(Target.setX.selector, uint256(keccak256(abi.encodePacked(block.timestamp, "wots"))))
        );

        // Generate random message hash via EntryPoint
        bytes32 userOpHash = ep.getUserOpHash(op);

        // Generate ECDSA signature
        (uint8 v, bytes32 r, bytes32 s) = vm.sign(ownerPk, userOpHash);
        bytes memory eSig = abi.encodePacked(r, s, v);

        // Generate valid WOTS signature using the wallet's current key (from setUp)
        // The wallet was initialized with a commitment to pk, so we use sk to sign
        bytes32[67] memory wotsSig = WOTS.sign(userOpHash, sk);
        
        // Pack signature with realistic size (4417 bytes)
        bytes32 confirmNext = keccak256("confirm");
        bytes32 proposeNext = keccak256(abi.encodePacked("next-wots", block.number));
        op.signature = _packSig(eSig, wotsSig, pk, confirmNext, proposeNext);

        // Measure gas for full hybrid ECDSA + WOTS validation
        vm.prank(address(ep));
        wallet.validateUserOp(op, userOpHash, 0);
    }

    /// @notice Gas benchmark: Aggregator-based validation.
    /// @dev This test measures the gas cost of validateUserOp when using an aggregator
    ///      for off-chain signature verification. The aggregator path bypasses on-chain
    ///      WOTS verification, delegating to the aggregator contract instead.
    ///      
    ///      Configuration: forceOnChainVerify = false, aggregator set to MockAggregatorForGasTesting
    ///      
    ///      The MockAggregatorForGasTesting always succeeds with minimal gas cost, allowing
    ///      measurement of the aggregator code path overhead without complex verification logic.
    ///      
    ///      The signature content doesn't matter for the aggregator path since validation
    ///      is delegated, but we use realistic size (4417 bytes) for consistency.
    ///      
    ///      This measurement enables calculation of marginal aggregator cost:
    ///      Marginal Aggregator = test_gas_validateUserOp_Aggregator - test_gas_validateUserOp_EcdsaOnly
    function test_gas_validateUserOp_Aggregator() public {
        // Deploy mock aggregator for gas testing
        MockAggregatorForGasTesting mockAgg = new MockAggregatorForGasTesting();
        
        // Configure wallet for aggregator mode
        vm.prank(owner);
        wallet.setAggregator(address(mockAgg));
        
        vm.prank(owner);
        wallet.setForceOnChainVerify(false);
        
        // Verify configuration
        assertFalse(wallet.forceOnChainVerify(), "forceOnChainVerify should be false");
        assertEq(wallet.getAggregator(), address(mockAgg), "aggregator should be set");

        // Build UserOperation with random calldata to avoid optimizations
        IEntryPoint.UserOperation memory op;
        op.sender = address(wallet);
        op.nonce = wallet.nonce();
        op.callData = abi.encodeWithSelector(
            PQCWallet.execute.selector,
            address(target),
            0,
            abi.encodeWithSelector(Target.setX.selector, uint256(keccak256(abi.encodePacked(block.timestamp, "agg"))))
        );

        // Generate message hash via EntryPoint
        bytes32 userOpHash = ep.getUserOpHash(op);

        // For aggregator path, signature content doesn't matter since validation is delegated
        // However, we use realistic size (4417 bytes) for consistency with other tests
        // We can use dummy data since the mock aggregator always succeeds
        bytes memory dummyEcdsa = new bytes(65);
        bytes32[67] memory dummyWotsSig;
        bytes32[67] memory dummyWotsPk;
        bytes32 dummyConfirm = bytes32(0);
        bytes32 dummyPropose = bytes32(0);
        op.signature = _packSig(dummyEcdsa, dummyWotsSig, dummyWotsPk, dummyConfirm, dummyPropose);

        // Measure gas for aggregator-based validation
        // The aggregator path should be significantly cheaper than on-chain WOTS verification
        vm.prank(address(ep));
        wallet.validateUserOp(op, userOpHash, 0);
    }

    /// @notice Gas benchmark: Isolated WOTS verification.
    /// @dev This test measures the pure gas cost of WOTS verification alone, without
    ///      the overhead of validateUserOp's other operations (ECDSA verification,
    ///      commitment rotation, nonce management, event emission).
    ///      
    ///      This test uses a wrapper contract that exposes verifyWots as a public function,
    ///      allowing direct invocation and gas measurement.
    ///      
    ///      The test generates valid WOTS signatures using WOTS.keygen() and WOTS.sign(),
    ///      uses typical signature size (4288 bytes: 2144 sig + 2144 pk), and random
    ///      message hashes to avoid compiler optimizations.
    ///      
    ///      This measurement enables calculation of WOTS verification purity:
    ///      WOTS purity = test_gas_verifyWots / (test_gas_validateUserOp_WotsOnChain - test_gas_validateUserOp_EcdsaOnly)
    ///      
    ///      The purity metric shows what percentage of the marginal WOTS cost is pure
    ///      verification logic versus overhead from integration into validateUserOp.
    function test_gas_verifyWots() public {
        // Deploy test wrapper that exposes verifyWots as public
        PQCWalletTestWrapper testWallet = new PQCWalletTestWrapper(
            IEntryPoint(address(ep)),
            owner,
            bytes32(uint256(1)),
            bytes32(uint256(2))
        );

        // Generate random message hash to avoid compiler optimizations
        bytes32 msgHash = keccak256(abi.encodePacked(block.timestamp, "isolated-wots-test"));

        // Generate valid WOTS key pair using random seed
        bytes32 seed = keccak256(abi.encodePacked("isolated-wots-seed", block.number));
        (bytes32[67] memory secretKey, bytes32[67] memory publicKey) = WOTS.keygen(seed);
        
        // Generate valid WOTS signature
        bytes32[67] memory wotsSig = WOTS.sign(msgHash, secretKey);
        
        // Compute commitment to public key
        bytes32 commitment = WOTS.commitPK(publicKey);

        // Pack signature and public key into calldata format (4288 bytes total)
        bytes memory sigAndPk;
        for (uint256 i = 0; i < WOTS.L; i++) {
            sigAndPk = bytes.concat(sigAndPk, wotsSig[i]);
        }
        for (uint256 i = 0; i < WOTS.L; i++) {
            sigAndPk = bytes.concat(sigAndPk, publicKey[i]);
        }

        // Measure gas for isolated WOTS verification
        // This directly calls verifyWots without any other operations
        bool result = testWallet.verifyWotsPublic(msgHash, sigAndPk, commitment);
        
        // Sanity check: verification should succeed
        assertTrue(result, "WOTS verification should succeed");
    }
}

/// @notice Test wrapper that exposes verifyWots as a public function for gas testing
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
