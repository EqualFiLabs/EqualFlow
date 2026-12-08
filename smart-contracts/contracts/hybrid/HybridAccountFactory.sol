// SPDX-License-Identifier: MIT
pragma solidity ^0.8.24;

import {HybridTransferAccountV09} from "./HybridTransferAccountV09.sol";

/// @notice One deterministic ETH account per signer pair on EntryPoint v0.9.
contract HybridAccountFactory {
    address public constant ENTRY_POINT = 0x433709009B8330FDa32311DF1C2AFA402eD8D009;
    address private constant SENDER_CREATOR = 0x0A630a99Df908A81115A3022927Be82f9299987e;

    error OnlySenderCreator();
    event AccountCreated(address indexed account, address indexed signer, bytes32 pqKey);

    /// @notice Predict the account that will hold funds for this signer pair.
    function getAddress(address signer, bytes32 pqKey) public view returns (address) {
        bytes32 initHash = keccak256(abi.encodePacked(
            type(HybridTransferAccountV09).creationCode, abi.encode(ENTRY_POINT, signer, pqKey)
        ));
        return address(uint160(uint256(keccak256(abi.encodePacked(bytes1(0xff), address(this), bytes32(0), initHash)))));
    }

    /// @notice Deploy the account during validation of its first operation.
    function createAccount(address signer, bytes32 pqKey) external returns (address account) {
        if (msg.sender != SENDER_CREATOR) revert OnlySenderCreator();
        account = getAddress(signer, pqKey);
        if (account.code.length == 0) {
            account = address(new HybridTransferAccountV09{salt: bytes32(0)}(ENTRY_POINT, signer, pqKey));
            emit AccountCreated(account, signer, pqKey);
        }
    }
}
