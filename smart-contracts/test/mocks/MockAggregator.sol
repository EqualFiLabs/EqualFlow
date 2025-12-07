// SPDX-License-Identifier: MIT
pragma solidity ^0.8.24;

import {IWalletAggregator} from "../../contracts/interfaces/IWalletAggregator.sol";
import {IEntryPoint} from "../../contracts/interfaces/IEntryPoint.sol";

/// @notice Mock aggregator that reverts on any call to signal usage in tests.
contract MockAggregator is IWalletAggregator {
    error MockAggregatorWasCalled();

    function validateUserOp(
        IEntryPoint.UserOperation calldata,
        bytes32
    ) external pure override {
        revert MockAggregatorWasCalled();
    }
}

/// @notice Mock aggregator for gas testing that always succeeds with minimal gas cost.
/// @dev This contract is used exclusively for gas benchmarking tests to measure the
///      aggregator code path overhead without performing actual signature verification.
///      It always succeeds immediately, allowing measurement of the minimal gas cost
///      for the aggregator validation flow.
contract MockAggregatorForGasTesting is IWalletAggregator {
    /// @notice Validate a user operation via the aggregator (always succeeds).
    /// @dev This function intentionally does nothing and always succeeds to provide
    ///      a minimal gas cost baseline for aggregator-based validation testing.
    /// @param userOp The user operation to validate (unused).
    /// @param userOpHash The hash of the user operation (unused).
    function validateUserOp(
        IEntryPoint.UserOperation calldata userOp,
        bytes32 userOpHash
    ) external pure override {
        // Always succeeds with minimal gas cost for gas testing purposes
        return;
    }
}

