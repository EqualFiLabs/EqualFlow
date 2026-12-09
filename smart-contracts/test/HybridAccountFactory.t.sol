// SPDX-License-Identifier: MIT
pragma solidity ^0.8.24;

import {Test} from "forge-std/Test.sol";
import {HybridAccountFactory} from "../contracts/hybrid/HybridAccountFactory.sol";

contract HybridAccountFactoryTest is Test {
    function testPredictionAndIdempotentCreationBindBothKeys() public {
        HybridAccountFactory f = new HybridAccountFactory();
        address owner = makeAddr("owner");
        bytes32 pk = keccak256("pq");
        address account = f.getAddress(owner, pk);
        assertNotEq(account, f.getAddress(makeAddr("other"), pk));
        assertNotEq(account, f.getAddress(owner, bytes32(uint256(2))));
        vm.expectRevert(HybridAccountFactory.OnlySenderCreator.selector);
        f.createAccount(owner, pk);
        vm.startPrank(0x0A630a99Df908A81115A3022927Be82f9299987e);
        assertEq(f.createAccount(owner, pk), account);
        assertGt(account.code.length, 0);
        assertEq(f.createAccount(owner, pk), account);
    }
}
