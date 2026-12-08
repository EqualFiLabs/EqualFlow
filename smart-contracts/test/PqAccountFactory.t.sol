// SPDX-License-Identifier: MIT
pragma solidity ^0.8.24;

import {Test} from "forge-std/Test.sol";
import {PqAccountFactory} from "../contracts/pq/PqAccountFactory.sol";

contract PqAccountFactoryTest is Test {
    function testPredictionAndIdempotentCreationBindPublicKey() public {
        PqAccountFactory f = new PqAccountFactory();
        bytes32 pk = keccak256("pq");
        address account = f.getAddress(pk);
        assertNotEq(account, f.getAddress(bytes32(uint256(2))));
        vm.expectRevert(PqAccountFactory.OnlySenderCreator.selector);
        f.createAccount(pk);
        vm.startPrank(0x0A630a99Df908A81115A3022927Be82f9299987e);
        assertEq(f.createAccount(pk), account);
        assertGt(account.code.length, 0);
        assertEq(f.createAccount(pk), account);
    }
}
