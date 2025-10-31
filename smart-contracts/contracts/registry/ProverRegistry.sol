// SPDX-License-Identifier: BUSL-1.1
pragma solidity ^0.8.24;

import {IProverRegistry} from "./IProverRegistry.sol";

abstract contract Ownable {
    address public owner;
    event OwnershipTransferred(address indexed prev, address indexed next);

    modifier onlyOwner() {
        require(msg.sender == owner, "OWN");
        _;
    }

    constructor() {
        owner = msg.sender;
        emit OwnershipTransferred(address(0), msg.sender);
    }
    function transferOwnership(address next) external onlyOwner {
        owner = next;
        emit OwnershipTransferred(msg.sender, next);
    }
}

contract ProverRegistry is IProverRegistry, Ownable {
    struct Info {
        bool allowed;
        uint8 schemeId;
        bytes pqcPubkey;
    }
    mapping(address => Info) private _prov;

    function set(address prover, bool allowed, uint8 schemeId, bytes calldata pqcPubkey) external onlyOwner {
        _prov[prover] = Info({allowed: allowed, schemeId: schemeId, pqcPubkey: pqcPubkey});
        emit ProverUpdated(prover, allowed, schemeId, pqcPubkey);
    }

    function isAllowed(address prover, uint8 schemeId) external view returns (bool) {
        Info memory i = _prov[prover];
        return i.allowed && i.schemeId == schemeId;
    }

    function get(address prover) external view returns (bool, uint8, bytes memory) {
        Info memory i = _prov[prover];
        return (i.allowed, i.schemeId, i.pqcPubkey);
    }
}