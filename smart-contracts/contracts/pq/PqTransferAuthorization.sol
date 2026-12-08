// SPDX-License-Identifier: MIT
pragma solidity ^0.8.24;

import {LeanSphincsVerifier} from "../vendor/leansphincs/LeanSphincsVerifier.sol";

/// @notice Shared authorization and native transfer for leanSPHINCS accounts.
abstract contract PqTransferAuthorization {
    address private immutable entryPoint;
    bytes32 private immutable pqKey;

    error OnlyEntryPoint();
    error InvalidConfiguration();
    error TransferFailed();

    event Transferred(address indexed recipient, uint256 amount);

    constructor(address ep, bytes32 publicKey) {
        if (ep == address(0) || publicKey == bytes32(0)) revert InvalidConfiguration();
        entryPoint = ep;
        pqKey = publicKey;
    }

    modifier onlyEntryPoint() {
        if (msg.sender != entryPoint) revert OnlyEntryPoint();
        _;
    }

    function validateAndPrefund(bytes calldata signature, bytes32 digest, uint256 missingAccountFunds)
        internal onlyEntryPoint returns (uint256 validationData)
    {
        validationData = LeanSphincsVerifier.verify(pqKey, digest, signature) ? 0 : 1;
        if (missingAccountFunds != 0) {
            // EntryPoint checks that the resulting deposit covers the required prefund.
            (bool paid,) = payable(msg.sender).call{value: missingAccountFunds}("");
            if (!paid) revert TransferFailed();
        }
    }

    /// @notice Execute one native transfer for the validating EntryPoint.
    function transfer(address payable recipient, uint256 amount) external onlyEntryPoint {
        (bool sent,) = recipient.call{value: amount}("");
        if (!sent) revert TransferFailed();
        emit Transferred(recipient, amount);
    }

    receive() external payable {}
}
