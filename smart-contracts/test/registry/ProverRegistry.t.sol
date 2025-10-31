// SPDX-License-Identifier: UNLICENSED
pragma solidity ^0.8.24;

import "forge-std/Test.sol";
import {ProverRegistry} from "../../contracts/registry/ProverRegistry.sol";

contract ProverRegistryTest is Test {
    ProverRegistry reg;
    address prover = address(0xBEEF);

    function setUp() public {
        reg = new ProverRegistry();
    }

    function test_set_and_get() public {
        reg.set(prover, true, 1, hex"");
        (bool allowed, uint8 schemeId, ) = reg.get(prover);
        assertTrue(allowed);
        assertEq(schemeId, 1);
        assertTrue(reg.isAllowed(prover, 1));
        assertFalse(reg.isAllowed(prover, 2));
    }
}