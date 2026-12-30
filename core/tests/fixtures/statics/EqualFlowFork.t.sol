// SPDX-License-Identifier: MIT
pragma solidity 0.8.33;

import {Vm} from "forge-std/Vm.sol";
import {IERC20} from "@openzeppelin/contracts/token/ERC20/IERC20.sol";
import {IERC20Metadata} from "@openzeppelin/contracts/token/ERC20/extensions/IERC20Metadata.sol";
import {IPoolManager} from "@uniswap/v4-core/src/interfaces/IPoolManager.sol";
import {IV4Quoter} from "@uniswap/v4-periphery/src/interfaces/IV4Quoter.sol";
import {PoolId, PoolIdLibrary} from "@uniswap/v4-core/src/types/PoolId.sol";
import {PoolKey} from "@uniswap/v4-core/src/types/PoolKey.sol";
import {Currency} from "@uniswap/v4-core/src/types/Currency.sol";
import {StateLibrary} from "@uniswap/v4-core/src/libraries/StateLibrary.sol";
import {BasketConversionTestBase} from "../helpers/BasketConversionTestBase.sol";
import {StaticsTestBase} from "../helpers/StaticsTestBase.sol";
import {IStaticsLending} from "../../src/interfaces/IStaticsLending.sol";
import {IStaticsBasketToken} from "../../src/interfaces/IStaticsBasketToken.sol";

/// @dev Only the wallet execution ABI is needed to test the planner's exact wrapper.
/// This contract lives exclusively inside the disposable Foundry test VM.
contract WalletExecutionFixture {
    struct Call { address target; uint256 value; bytes data; }

    /// @notice Execute the planned single action from the test wallet.
    /// @param target Call destination.
    /// @param value Native value in wei.
    /// @param data Exact call bytes from Core.
    function execute(address target, uint256 value, bytes calldata data) external {
        _execute(target, value, data);
    }

    /// @notice Execute the planned ordered calls atomically.
    /// @param calls The approved token calls and the product action.
    function executeBatch(Call[] calldata calls) external {
        for (uint256 i; i < calls.length; ++i) {
            _execute(calls[i].target, calls[i].value, calls[i].data);
        }
    }

    function _execute(address target, uint256 value, bytes calldata data) private {
        (bool ok, bytes memory output) = target.call{value: value}(data);
        if (!ok) assembly ("memory-safe") { revert(add(output, 32), mload(output)) }
        if (bytes4(data[:4]) == IERC20.approve.selector) {
            require(abi.decode(output, (bool)), "approval did not return true");
        }
    }
}

contract EqualFlowStaticsForkTest is BasketConversionTestBase {
    using PoolIdLibrary for PoolKey;
    using StateLibrary for IPoolManager;

    uint256 private constant ANCHOR_NUMBER = 91_275_907;
    bytes32 private constant ANCHOR_HASH = 0x02e02a12d59e8291e0a55b72c67187857514d55a3291c3c0b21e7ec2c9a7756f;
    address private constant USDG = 0x5fc5360D0400a0Fd4f2af552ADD042D716F1d168;
    IPoolManager private constant PM = IPoolManager(0x8366a39CC670B4001A1121B8F6A443A643e40951);
    IV4Quoter private constant QUOTER = IV4Quoter(0x8Dc178eFB8111BB0973Dd9d722ebeFF267c98F94);
    address private constant AAPL = 0xaF3D76f1834A1d425780943C99Ea8A608f8a93f9;
    address private constant META = 0xc0D6457C16Cc70d6790Dd43521C899C87ce02f35;
    uint256 private constant LOAN_ID = 0;
    string private constant INPUT = ".tooling/basket-conversion/equalflow-input.json";
    string private constant PLAN = ".tooling/basket-conversion/equalflow-plan.json";
    string private constant REPORT = ".tooling/basket-conversion/equalflow-report.json";

    bytes private fixtureData;
    address[] private assets;
    address private wallet;
    uint256 private step;
    uint256 private profile;

    /// @notice Create a disposable Statics deployment over pinned external fork state.
    function setUp() public override {
        vm.createSelectFork(vm.envString("STATICS_ROBINHOOD_RPC"), ANCHOR_NUMBER);
        string memory header = vm.rpcJson("eth_getBlockByNumber", '["0x570c283",false]');
        assertEq(vm.parseJsonBytes32(header, ".hash"), ANCHOR_HASH, "historical hash");
        assertEq(block.chainid, 4663, "historical chain");
        assertEq(vm.parseJsonString(header, ".number"), "0x570c283", "historical L2 height");
        assertEq(USDG.codehash, 0x864cc9ad53b338b82da1f7cab85ab0b3d5c8861acb422b6fec63cf36234f36a6);
        assertEq(address(PM).codehash, 0xbd3881180b547f5fe817545743cfb4343e96b1bc6640dcd70c106b0066e95626);
        assertEq(address(QUOTER).codehash, 0xd707b1da8cb165e5ea35a3b4450d971eb562ec171e23492aa117036b78a868f6);
        assertEq(IERC20Metadata(USDG).decimals(), 6);

        StaticsTestBase.setUp();
        pm = PM;
        quoteToken = USDG;
        _installConversion();
        assets.push(AAPL);
        assets.push(META);
        Fixture memory basketFixture = _fixtureAssets(assets, USDG);
        fixtureData = abi.encode(basketFixture);
        for (uint256 i; i < assets.length; ++i) {
            assertGt(PM.getLiquidity(basketFixture.routes[i].pools[0].toId()), 0, "missing fork route liquidity");
        }

        conversionHook.setPreset(basketFixture.poolId, true, basketFixture.routes);
        conversionHook.setPreset(basketFixture.poolId, false, basketFixture.routes);
        wallet = address(new WalletExecutionFixture());
        deal(USDG, wallet, 10_000e6);
    }

    function _context() private view returns (Fixture memory) {
        return abi.decode(fixtureData, (Fixture));
    }

    function _deployPoolManager() internal pure override returns (IPoolManager) {
        return PM;
    }

    /// @notice Execute and reconcile Core plans sized for the 5,646-byte profile.
    function testStaticsSettlement5646() public {
        _settleRoundTrip(5646);
    }

    /// @notice Execute and reconcile Core plans sized for the 6,772-byte profile.
    function testStaticsSettlement6772() public {
        _settleRoundTrip(6772);
    }

    function _settleRoundTrip(uint256 proofSize) private {
        profile = proofSize;
        uint256 basketId = _context().basketId;
        uint256 shares = 10 ether;
        _stepWithAmounts("buy", shares, baskets.quoteMint(basketId, shares));
        (,,, uint40 eligibleAt) = IStaticsBasketToken(_context().token).rewardLedger().walletEligibility(wallet);
        assertGt(eligibleAt, vm.getBlockTimestamp());
        vm.warp(eligibleAt);
        deal(assets[0], address(this), 0.01 ether);
        IERC20(assets[0]).approve(address(diamond), 0.01 ether);
        assertEq(holderRewards.fundBasketHolderRewards(basketId, assets[0], 0.01 ether), 0.01 ether);
        uint256[] memory payouts = new uint256[](3);
        payouts[1] = holderRewards.basketHolderEarned(basketId, wallet, assets[0]);
        assertGt(payouts[1], 0);
        _stepWithAmounts("claim", 2, payouts);

        shares = 1 ether;
        _stepWithAmounts("sell", shares, baskets.quoteRedeem(basketId, shares));
        _stepWithAmounts("borrow", shares, lending.quoteBorrow(basketId, shares).principals);
        (, uint256[] memory fees) = lending.quoteExtension(LOAN_ID);
        _stepWithAmounts("extend", LOAN_ID, fees);
        _stepWithAmounts("repay", LOAN_ID, lending.loan(LOAN_ID).principals);
        vm.expectRevert(abi.encodeWithSignature("LoanNotFound(uint256)", LOAN_ID));
        lending.loan(LOAN_ID);
        for (uint256 i; i < assets.length; ++i) {
            assertEq(lending.outstandingPrincipal(basketId, assets[i]), 0);
        }
        _assertBacking(_context());
    }

    function _stepWithAmounts(string memory kind, uint256 amount, uint256[] memory amounts) private {
        bytes32 kindHash = keccak256(bytes(kind));
        bool buying = kindHash == keccak256("buy") || kindHash == keccak256("extend") || kindHash == keccak256("repay");
        bool selling = kindHash == keccak256("sell");
        IERC20 spendToken = buying ? IERC20(USDG) : selling ? IERC20(_context().token) : IERC20(address(0));
        // Clear surviving bounds explicitly between independent operations. Each step
        // must obtain an exact approval from Core or reuse a sufficient observation.
        if (address(spendToken) != address(0) && spendToken.allowance(wallet, address(conversionZap)) != 0) {
            vm.prank(wallet);
            require(spendToken.approve(address(conversionZap), 0), "fixture allowance reset failed");
        }
        uint256[] memory quoteLegs = kindHash == keccak256("claim") ? new uint256[](0) : _quote(amounts, buying);
        string memory key = string.concat("request", vm.toString(step));
        _writePlanInput(key, kind, amount, amounts, quoteLegs);
        string memory beforeState = _state(string.concat(key, "before"));
        bytes memory payload = _bridge("plan", INPUT, PLAN);
        require(payload.length != 0, "missing account calldata");
        vm.recordLogs();
        (bool ok, bytes memory output) = wallet.call(payload);
        if (!ok) assembly ("memory-safe") { revert(add(output, 32), mload(output)) }
        Vm.Log[] memory logs = vm.getRecordedLogs();
        string memory afterState = _state(string.concat(key, "after"));
        vm.serializeString(key, "before", beforeState);
        vm.serializeString(key, "after", afterState);
        vm.serializeBytes(key, "calldata", payload);
        vm.writeJson(vm.serializeBytes(key, "logs", abi.encode(logs)), REPORT);
        assertEq(_bridge("settle", PLAN, REPORT), hex"01", "Rust settlement did not confirm the step");
        ++step;
    }

    function _quote(uint256[] memory amounts, bool buying) private returns (uint256[] memory quoteLegs) {
        quoteLegs = new uint256[](assets.length);
        for (uint256 i; i < assets.length; ++i) {
            if (amounts[i] == 0) continue;
            PoolKey memory key = _context().routes[i].pools[0];
            IV4Quoter.QuoteExactSingleParams memory params = IV4Quoter.QuoteExactSingleParams(
                key, Currency.unwrap(key.currency0) == (buying ? USDG : assets[i]), uint128(amounts[i]), ""
            );
            (quoteLegs[i],) = buying ? QUOTER.quoteExactOutputSingle(params) : QUOTER.quoteExactInputSingle(params);
            assertGt(quoteLegs[i], 0, "empty quote");
        }
    }

    function _writePlanInput(
        string memory key, string memory kind, uint256 amount, uint256[] memory amounts, uint256[] memory quoteLegs
    ) private {
        uint256 basketId = _context().basketId;
        vm.serializeString(key, "kind", kind);
        vm.serializeString(key, "amount", vm.toString(amount));
        vm.serializeUint(key, "profile", profile);
        vm.serializeAddress(key, "wallet", wallet);
        vm.serializeAddress(key, "diamond", address(diamond));
        vm.serializeAddress(key, "basket", _context().token);
        vm.serializeAddress(key, "zap", address(conversionZap));
        vm.serializeAddress(key, "router", address(conversionRouter));
        vm.serializeAddress(key, "hook", address(conversionHook));
        vm.serializeAddress(key, "manager", address(PM));
        vm.serializeAddress(key, "quote", USDG);
        vm.serializeAddress(key, "assets", assets);
        vm.serializeBytes32(key, "pool", PoolId.unwrap(_context().poolId));
        vm.serializeBytes32(key, "preset", keccak256(abi.encode(_context().routes)));
        vm.serializeString(key, "basket_id", vm.toString(basketId));
        vm.serializeUint(key, "timestamp", vm.getBlockTimestamp());
        vm.serializeUint(key, "duration", baskets.basket(basketId).loanDuration);
        vm.serializeUint(key, "nonce", step);
        vm.serializeString(key, "amounts", _decimalStrings(amounts));
        vm.serializeString(key, "quote_legs", _decimalStrings(quoteLegs));
        if (keccak256(bytes(kind)) == keccak256("borrow")) {
            IStaticsLending.BorrowQuote memory terms = lending.quoteBorrow(basketId, amount);
            vm.serializeBytes(key, "borrow_terms", abi.encode(terms));
        }
        vm.writeJson(vm.serializeString(key, "state", _state(string.concat(key, "input"))), INPUT);
    }

    function _state(string memory key) private returns (string memory) {
        uint256[] memory balances = new uint256[](assets.length);
        uint256[] memory principal = new uint256[](assets.length);
        for (uint256 i; i < assets.length; ++i) {
            balances[i] = IERC20(assets[i]).balanceOf(wallet);
            principal[i] = lending.outstandingPrincipal(_context().basketId, assets[i]);
        }
        vm.serializeString(key, "balances", _decimalStrings(balances));
        vm.serializeString(key, "principal", _decimalStrings(principal));
        vm.serializeString(key, "shares", vm.toString(IERC20(_context().token).balanceOf(wallet)));
        vm.serializeString(key, "locked", vm.toString(IStaticsBasketToken(_context().token).lockedBalanceOf(wallet)));
        vm.serializeString(key, "quote", vm.toString(IERC20(USDG).balanceOf(wallet)));
        vm.serializeString(key, "quote_allowance", vm.toString(IERC20(USDG).allowance(wallet, address(conversionZap))));
        vm.serializeString(key, "basket_allowance", vm.toString(IERC20(_context().token).allowance(wallet, address(conversionZap))));
        bytes memory current;
        try lending.loan(LOAN_ID) returns (IStaticsLending.LoanView memory position) {
            current = abi.encode(position);
        } catch (bytes memory failure) {
            require(
                keccak256(failure) == keccak256(abi.encodeWithSignature("LoanNotFound(uint256)", LOAN_ID)),
                "unexpected loan read error"
            );
        }
        return vm.serializeBytes(key, "loan", current);
    }

    function _decimalStrings(uint256[] memory amounts) private pure returns (string[] memory values) {
        values = new string[](amounts.length);
        for (uint256 i; i < amounts.length; ++i) {
            values[i] = vm.toString(amounts[i]);
        }
    }

    function _bridge(string memory mode, string memory input, string memory output) private returns (bytes memory) {
        string[] memory args = new string[](4);
        args[0] = vm.envString("STATICS_FORK_BRIDGE");
        args[1] = mode;
        args[2] = input;
        args[3] = output;
        return vm.ffi(args);
    }
}
