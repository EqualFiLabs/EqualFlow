// SPDX-License-Identifier: MIT
pragma solidity ^0.8.24;

import {LeanSphincsVerifierContract} from "../contracts/vendor/leansphincs/LeanSphincsVerifierContract.sol";
import {PqAccountFactory} from "../contracts/pq/PqAccountFactory.sol";
import {Test} from "forge-std/Test.sol";
import {PqTransferAuthorization} from "../contracts/pq/PqTransferAuthorization.sol";
import {PqTransferAccountV09} from "../contracts/pq/PqTransferAccountV09.sol";

import {BlockNumberPolicyAccount} from "./fixtures/BlockNumberPolicyAccount.sol";

contract PqTransferAccountV09Test is Test {
    LeanSphincsVerifierContract private verifier = new LeanSphincsVerifierContract();

    function testPackedValidationUsesEntryPointAndRejectsEcdsaOnly() public {
        address ep = makeAddr("entrypoint");
        PqTransferAccountV09 account = new PqTransferAccountV09(ep, bytes32(uint256(1)), verifier);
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
        PqAccountFactory factory = new PqAccountFactory();
        bytes32 otherKey = bytes32(uint256(key) ^ 1);
        vm.startPrank(0x0A630a99Df908A81115A3022927Be82f9299987e);
        PqTransferAccountV09 account = PqTransferAccountV09(payable(factory.createAccount(key)));
        PqTransferAccountV09 other = PqTransferAccountV09(payable(factory.createAccount(otherKey)));
        vm.stopPrank();
        PqTransferAccountV09.PackedUserOperation memory op;
        op.signature = vm.parseBytes(fields[5]);
        assertEq(op.signature.length, 7740);
        vm.startPrank(factory.ENTRY_POINT());
        vm.expectCall(address(factory), abi.encodeCall(factory.verify, (key, digest, op.signature)));
        assertEq(account.validateUserOp(op, digest, 0), 0);
        assertEq(account.validateUserOp(op, bytes32(uint256(digest) ^ 1), 0), 1);
        vm.expectCall(address(factory), abi.encodeCall(factory.verify, (otherKey, digest, op.signature)));
        assertEq(other.validateUserOp(op, digest, 0), 1);

        (uint8 v, bytes32 r, bytes32 s) = vm.sign(1, digest);
        bytes memory ec = abi.encodePacked(r, s, v);
        op.signature = bytes.concat(ec, op.signature);
        assertEq(account.validateUserOp(op, digest, 0), 1);
        op.signature = ec;
        assertEq(account.validateUserOp(op, digest, 0), 1);
        vm.stopPrank();
    }

    function testPolicyControlReadsBlockNumberDuringValidation() public {
        BlockNumberPolicyAccount probe = new BlockNumberPolicyAccount(address(this), bytes32(uint256(1)), verifier);
        PqTransferAccountV09.PackedUserOperation memory unsignedOp;
        vm.roll(0);
        vm.expectRevert(BlockNumberPolicyAccount.GenesisBlock.selector);
        probe.validateUserOp(unsignedOp, bytes32(0), 0);
        vm.roll(1);
        assertEq(probe.validateUserOp(unsignedOp, bytes32(0), 0), 1);
    }
}
