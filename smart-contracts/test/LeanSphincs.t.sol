// SPDX-License-Identifier: MIT
pragma solidity ^0.8.24;

import {Test} from "forge-std/Test.sol";
import {Vm} from "forge-std/Vm.sol";
import {LeanSphincsVerifierContract} from "../contracts/vendor/leansphincs/LeanSphincsVerifierContract.sol";

contract LeanSphincsTest is Test {
    string constant ROOT = "testdata/lean-sphincs/";
    LeanSphincsVerifierContract verifier = new LeanSphincsVerifierContract();

    // EthLib's frozen YAML serializes each byte field as a single quoted hex string.
    function readField(string memory path, string memory name) private view returns (bytes memory) {
        string[] memory parts = vm.split(vm.readLine(path), "'");
        require(
            parts.length == 3 && keccak256(bytes(parts[0])) == keccak256(bytes(string.concat("  ", name, ": "))),
            "fixture field"
        );
        return vm.parseBytes(parts[1]);
    }

    function testEthLibVerificationCorpus() public {
        Vm.DirEntry[] memory entries = vm.readDir(string.concat(ROOT, "c4474ed4/verify"));
        uint256 count;
        for (uint256 i; i < entries.length; ++i) {
            if (!entries[i].isDir) continue;
            string memory path = string.concat(entries[i].path, "/data.yaml");
            assertEq(vm.readLine(path), "input:");
            bytes memory pk = readField(path, "public_key");
            bytes memory message = readField(path, "message");
            bytes memory signature = readField(path, "signature");
            string memory output = vm.readLine(path);
            vm.closeFile(path);
            bool valid = keccak256(bytes(output)) == keccak256("output: true");
            bool malformed = pk.length != 32 || message.length != 32 || signature.length != 7740;
            assertEq(output, malformed ? "output: null" : valid ? "output: true" : "output: false", path);
            assertEq(verifier.verifyRaw(pk, message, signature), valid, path);
            if (pk.length == 32 && message.length == 32) {
                assertEq(verifier.verify(bytes32(pk), bytes32(message), signature), valid, path);
            }
            ++count;
        }
        assertEq(count, 26);
    }

    function testEarlierLayeredSignatureIsRejected() public view {
        string memory data = vm.readFile(string.concat(ROOT, "legacy.json"));
        assertFalse(
            verifier.verify(
                vm.parseJsonBytes32(data, ".public_key"),
                vm.parseJsonBytes32(data, ".message"),
                vm.parseJsonBytes(data, ".signature")
            )
        );
    }
}
