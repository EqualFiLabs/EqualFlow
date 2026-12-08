// SPDX-License-Identifier: MIT
pragma solidity ^0.8.24;

import {Test} from "forge-std/Test.sol";
import {PqTransferAuthorization} from "../contracts/pq/PqTransferAuthorization.sol";
import {PqTransferAccountV09} from "../contracts/pq/PqTransferAccountV09.sol";

import {BlockNumberPolicyAccount} from "./fixtures/BlockNumberPolicyAccount.sol";

contract PqTransferAccountV09Test is Test {
    function testPackedValidationUsesEntryPointAndRejectsEcdsaOnly() public {
        address ep = makeAddr("entrypoint");
        PqTransferAccountV09 account = new PqTransferAccountV09(ep, bytes32(uint256(1)));
        PqTransferAccountV09.PackedUserOperation memory op;
        op.signature = new bytes(65);
        vm.expectRevert(PqTransferAuthorization.OnlyEntryPoint.selector);
        account.validateUserOp(op, bytes32(0), 0);
        vm.prank(ep);
        assertEq(account.validateUserOp(op, bytes32(0), 0), 1);
    }

    function testRawEthLibProofAuthorizesOnlyItsKeyAndDigest() public {
        // EthLib YAML quotes public_key, message and signature in that order.
        string memory path = "testdata/lean-sphincs/c4474ed4/verify/verify_valid_known_answer/data.yaml";
        string[] memory fields = vm.split(vm.readFile(path), "'");
        bytes32 key = bytes32(vm.parseBytes(fields[1]));
        bytes32 digest = bytes32(vm.parseBytes(fields[3]));
        PqTransferAccountV09 account = new PqTransferAccountV09(address(this), key);
        PqTransferAccountV09.PackedUserOperation memory op;
        op.signature = vm.parseBytes(fields[5]);
        assertEq(op.signature.length, 7740);
        assertEq(account.validateUserOp(op, digest, 0), 0);
        assertEq(account.validateUserOp(op, bytes32(uint256(digest) ^ 1), 0), 1);
        PqTransferAccountV09 other = new PqTransferAccountV09(address(this), bytes32(uint256(key) ^ 1));
        assertEq(other.validateUserOp(op, digest, 0), 1);

        (uint8 v, bytes32 r, bytes32 s) = vm.sign(1, digest);
        bytes memory ec = abi.encodePacked(r, s, v);
        op.signature = bytes.concat(ec, op.signature);
        assertEq(account.validateUserOp(op, digest, 0), 1);
        op.signature = ec;
        assertEq(account.validateUserOp(op, digest, 0), 1);
    }

    function testPolicyControlReadsBlockNumberDuringValidation() public {
        BlockNumberPolicyAccount probe = new BlockNumberPolicyAccount(address(this), bytes32(uint256(1)));
        PqTransferAccountV09.PackedUserOperation memory unsignedOp;
        vm.roll(0);
        vm.expectRevert(BlockNumberPolicyAccount.GenesisBlock.selector);
        probe.validateUserOp(unsignedOp, bytes32(0), 0);
        vm.roll(1);
        assertEq(probe.validateUserOp(unsignedOp, bytes32(0), 0), 1);
    }
}
