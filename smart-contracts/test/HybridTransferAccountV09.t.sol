// SPDX-License-Identifier: MIT
pragma solidity ^0.8.24;

import {Test} from "forge-std/Test.sol";
import {HybridTransferAuthorization} from "../contracts/hybrid/HybridTransferAuthorization.sol";
import {HybridTransferAccountV09} from "../contracts/hybrid/HybridTransferAccountV09.sol";

import {BlockNumberPolicyAccount} from "./fixtures/BlockNumberPolicyAccount.sol";

contract HybridTransferAccountV09Test is Test {
    function testPackedValidationUsesEntryPointAndBothSignatures() public {
        address ep = makeAddr("entrypoint");
        HybridTransferAccountV09 account = new HybridTransferAccountV09(ep, makeAddr("owner"), bytes32(uint256(1)));
        HybridTransferAccountV09.PackedUserOperation memory op;
        op.signature = new bytes(65);
        vm.expectRevert(HybridTransferAuthorization.OnlyEntryPoint.selector);
        account.validateUserOp(op, bytes32(0), 0);
        vm.prank(ep);
        assertEq(account.validateUserOp(op, bytes32(0), 0), 1);
    }

    function testPolicyControlReadsBlockNumberDuringValidation() public {
        BlockNumberPolicyAccount probe = new BlockNumberPolicyAccount(address(this), makeAddr("owner"), bytes32(uint256(1)));
        HybridTransferAccountV09.PackedUserOperation memory unsignedOp;
        vm.roll(0);
        vm.expectRevert(BlockNumberPolicyAccount.GenesisBlock.selector);
        probe.validateUserOp(unsignedOp, bytes32(0), 0);
        vm.roll(1);
        assertEq(probe.validateUserOp(unsignedOp, bytes32(0), 0), 1);
    }
}
