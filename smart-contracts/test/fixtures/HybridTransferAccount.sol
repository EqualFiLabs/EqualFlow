// SPDX-License-Identifier: MIT
pragma solidity ^0.8.24;

import {IEntryPoint} from "../../contracts/interfaces/IEntryPoint.sol";
import {LeanSphincsVerifier} from "../../contracts/vendor/leansphincs/LeanSphincsVerifier.sol";

/// @notice Local v0.6 account fixture. The EntryPoint owns nonce accounting.
contract HybridTransferAccount {
    address private immutable entryPoint;
    address private immutable owner;
    bytes32 private immutable pqKey;
    uint256 private constant HALF_ORDER = 0x7fffffffffffffffffffffffffffffff5d576e7357a4501ddfe92f46681b20a0;

    error OnlyEntryPoint();
    error InvalidConfiguration();
    error TransferFailed();

    event Transferred(address indexed recipient, uint256 amount);

    constructor(address ep, address signer, bytes32 publicKey) {
        if (ep == address(0) || signer == address(0)) revert InvalidConfiguration();
        entryPoint = ep;
        owner = signer;
        pqKey = publicKey;
    }

    modifier onlyEntryPoint() {
        if (msg.sender != entryPoint) revert OnlyEntryPoint();
        _;
    }

    /// @notice Validate r || s || v || leanSPHINCS over the unprefixed EntryPoint digest.
    /// @return validationData Zero on success or one on signature failure.
    function validateUserOp(IEntryPoint.UserOperation calldata op, bytes32 digest, uint256 missingAccountFunds)
        external onlyEntryPoint returns (uint256 validationData)
    {
        validationData = validSignature(op.signature, digest) ? 0 : 1;
        if (missingAccountFunds != 0) {
            // EntryPoint checks that the resulting deposit covers the required prefund.
            (bool paid,) = payable(msg.sender).call{value: missingAccountFunds}("");
            if (!paid) revert TransferFailed();
        }
    }

    function validSignature(bytes calldata sig, bytes32 digest) private view returns (bool) {
        if (sig.length != 65 + LeanSphincsVerifier.SIG_SIZE) return false;
        bytes32 r = bytes32(sig[:32]);
        bytes32 s = bytes32(sig[32:64]);
        uint8 v = uint8(sig[64]);
        if (uint256(s) > HALF_ORDER || (v != 27 && v != 28) || ecrecover(digest, v, r, s) != owner) return false;
        return LeanSphincsVerifier.verify(pqKey, digest, sig[65:]);
    }

    /// @notice Execute one native transfer for the validating EntryPoint.
    function transfer(address payable recipient, uint256 amount) external onlyEntryPoint {
        (bool sent,) = recipient.call{value: amount}("");
        if (!sent) revert TransferFailed();
        emit Transferred(recipient, amount);
    }

    receive() external payable {}
}
