// SPDX-License-Identifier: BUSL-1.1
pragma solidity ^0.8.24;

library AttestTypes {
    // Domain: {name:"EqualFiPQCProver", version:"1"}
    // Matches EF v1.3 wallet spec.
    bytes32 internal constant EIP712_DOMAIN_TYPEHASH =
        keccak256("EIP712Domain(string name,string version,uint256 chainId,address verifyingContract)");
    bytes32 internal constant NAME_HASH   = keccak256(bytes("EqualFiPQCProver"));
    bytes32 internal constant VER_HASH    = keccak256(bytes("1"));

    // Attest struct typehash (field order locked)
    // Attest(bytes32 userOpHash,address wallet,address entryPoint,uint256 chainId,
    //        bytes32 pqcSigDigest,bytes32 currentPkCommit,bytes32 confirmNextCommit,bytes32 proposeNextCommit,
    //        uint64 expiresAt,address prover)
    bytes32 internal constant ATTEST_TYPEHASH = keccak256(
        "Attest(bytes32 userOpHash,address wallet,address entryPoint,uint256 chainId,bytes32 pqcSigDigest,bytes32 currentPkCommit,bytes32 confirmNextCommit,bytes32 proposeNextCommit,uint64 expiresAt,address prover)"
    );

    struct Attest {
        bytes32 userOpHash;
        address wallet;
        address entryPoint;
        uint256 chainId;
        bytes32 pqcSigDigest;
        bytes32 currentPkCommit;
        bytes32 confirmNextCommit;
        bytes32 proposeNextCommit;
        uint64  expiresAt;
        address prover;
    }

    function domainSeparator(uint256 chainId, address verifying) internal pure returns (bytes32) {
        return keccak256(abi.encode(
            EIP712_DOMAIN_TYPEHASH,
            NAME_HASH,
            VER_HASH,
            chainId,
            verifying
        ));
    }
}