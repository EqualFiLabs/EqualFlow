// SPDX-License-Identifier: MIT
pragma solidity ^0.8.24;

import {Test} from "forge-std/Test.sol";
import {IEntryPoint} from "../contracts/interfaces/IEntryPoint.sol";
import {HybridTransferAccount} from "./fixtures/HybridTransferAccount.sol";

import {HybridTransferAuthorization} from "../contracts/hybrid/HybridTransferAuthorization.sol";

contract HybridTransferAccountTest is Test {
    HybridTransferAccount private account;
    address private ep = makeAddr("entrypoint");

    function setUp() public {
        account = new HybridTransferAccount(ep, makeAddr("owner"), bytes32(uint256(1)));
        vm.deal(address(account), 1 ether);
    }

    function testEntryPointOnly() public {
        IEntryPoint.UserOperation memory op;
        vm.expectRevert(HybridTransferAuthorization.OnlyEntryPoint.selector);
        account.validateUserOp(op, bytes32(0), 0);
        vm.expectRevert(HybridTransferAuthorization.OnlyEntryPoint.selector);
        account.transfer(payable(address(this)), 1);
    }

    function testMalformedSignatureReturnsFailure() public {
        IEntryPoint.UserOperation memory op;
        op.signature = new bytes(65);
        vm.prank(ep);
        assertEq(account.validateUserOp(op, bytes32(0), 0), 1);
        assertEq(address(account).balance, 1 ether);
    }
}
