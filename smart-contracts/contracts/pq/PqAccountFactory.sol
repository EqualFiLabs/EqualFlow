// SPDX-License-Identifier: MIT
pragma solidity ^0.8.24;

import {PqTransferAccountV09} from "./PqTransferAccountV09.sol";

import {LeanSphincsVerifierContract} from "../vendor/leansphincs/LeanSphincsVerifierContract.sol";

/// @notice Shared leanSPHINCS verifier and one deterministic ETH account per public key on EntryPoint v0.9.
contract PqAccountFactory is LeanSphincsVerifierContract {
    address public constant ENTRY_POINT = 0x433709009B8330FDa32311DF1C2AFA402eD8D009;
    address private constant SENDER_CREATOR = 0x0A630a99Df908A81115A3022927Be82f9299987e;

    error OnlySenderCreator();
    event AccountCreated(address indexed account, bytes32 pqKey);

    /// @notice Predict the account that will hold funds for this public key.
    function getAddress(bytes32 pqKey) public view returns (address) {
        bytes32 initHash = keccak256(abi.encodePacked(
            type(PqTransferAccountV09).creationCode, abi.encode(ENTRY_POINT, pqKey, address(this))
        ));
        return address(uint160(uint256(keccak256(abi.encodePacked(bytes1(0xff), address(this), bytes32(0), initHash)))));
    }

    /// @notice Deploy the account during validation of its first operation.
    function createAccount(bytes32 pqKey) external returns (address account) {
        if (msg.sender != SENDER_CREATOR) revert OnlySenderCreator();
        account = getAddress(pqKey);
        if (account.code.length == 0) {
            account = address(new PqTransferAccountV09{salt: bytes32(0)}(ENTRY_POINT, pqKey, this));
            emit AccountCreated(account, pqKey);
        }
    }
}
