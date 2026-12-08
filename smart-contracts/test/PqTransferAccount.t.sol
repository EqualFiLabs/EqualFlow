// SPDX-License-Identifier: MIT
pragma solidity ^0.8.24;

import {LeanSphincsVerifierContract} from "../contracts/vendor/leansphincs/LeanSphincsVerifierContract.sol";
import {Test} from "forge-std/Test.sol";
import {IEntryPoint} from "../contracts/interfaces/IEntryPoint.sol";
import {PqTransferAccount} from "./fixtures/PqTransferAccount.sol";

import {PqTransferAuthorization} from "../contracts/pq/PqTransferAuthorization.sol";

contract PqTransferAccountTest is Test {
    LeanSphincsVerifierContract private verifier = new LeanSphincsVerifierContract();
    PqTransferAccount private account;
    address private ep = makeAddr("entrypoint");

    function setUp() public {
        account = new PqTransferAccount(ep, bytes32(uint256(1)), verifier);
        vm.deal(address(account), 1 ether);
    }

    function testEntryPointOnly() public {
        IEntryPoint.UserOperation memory op;
        vm.expectRevert(PqTransferAuthorization.OnlyEntryPoint.selector);
        account.validateUserOp(op, bytes32(0), 0);
        vm.expectRevert(PqTransferAuthorization.OnlyEntryPoint.selector);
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
