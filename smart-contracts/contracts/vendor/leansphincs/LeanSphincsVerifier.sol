// SPDX-License-Identifier: MIT
pragma solidity ^0.8.24;

/// @title LeanSphincsVerifier
/// @notice Gas-optimized EVM/Yul verifier for ethereum/EthLib's formally verified
///         Keccak-256 stateless hash-based signature scheme `leanSPHINCS`.
/// @dev Specification: ethereum/EthLib `EthLib/Cryptography/Sphincs/` (commit dce7a2de2).
///      Parameters:
///        - Hash: Ethereum native Keccak-256 (FIPS 202 with original 0x01 padding), n = 16 bytes
///        - Public key: 32 bytes (`PK.seed (16B) || PK.root (16B)`) = 1 EVM storage slot
///        - Message: 32 bytes (`bytes32` hash)
///        - Signature: 7,740 bytes (`R (16) || FORS (4,224) || L0 (1,156) || L1 (1,156) || L2 (1,188)`)
///        - FORS: k = 24 trees of height a = 10
///        - Hypertree: d = 3 layers of heights (8, 8, 10), total height H = 26 (2^30 sig lifetime)
///        - WOTS+C: w = 4 (2-bit digits), v = 64 chains, target digit sum T = 128 (64 chain steps/layer)
///        - Verification work: at most 515 Keccak-f[1600] permutations
///      Formally proven strongly unforgeable in the Random Permutation Model with error
///      at most (q + 264,685) / 2^127 (128-bit classical / 64-bit Grover security).
///      Compiles cleanly with both legacy solc codegen and `--via-ir`.
library LeanSphincsVerifier {
    /// @notice Fixed byte length of a serialized leanSPHINCS signature.
    uint256 internal constant SIG_SIZE = 7740;

    /// @notice Fixed byte length of a serialized leanSPHINCS public key.
    uint256 internal constant PUB_KEY_SIZE = 32;

    /// @notice Fixed byte length of a leanSPHINCS message digest.
    uint256 internal constant MESSAGE_SIZE = 32;

    /// @notice Verifies a leanSPHINCS signature over a 32-byte message hash under a 32-byte public key.
    /// @dev Returns `false` (never reverts) on invalid signature length, invalid WOTS+C digit sum,
    ///      or mismatched top Merkle root.
    /// @param pubKey  32-byte public key (`PK.seed || PK.root`).
    /// @param message 32-byte message hash to verify.
    /// @param sig     7,740-byte serialized leanSPHINCS signature.
    /// @return ok     `true` iff the signature is valid under `pubKey` for `message`.
    function verify(bytes32 pubKey, bytes32 message, bytes calldata sig) internal pure returns (bool ok) {
        if (sig.length != SIG_SIZE) return false;

        assembly ("memory-safe") {
            // Convention: every 16-byte digest is carried LEFT-ALIGNED in the high 128 bits of a
            // 256-bit word (the raw output of `keccak256` or `calldataload`). Writing a 32-byte
            // word at offset +48 and then overwriting offset +64 (or ignoring bytes past the hash
            // length) eliminates nearly all 128-bit shifts and bitmasks across all 515 hashes.

            // Shared branchless 2x-unrolled Merkle climb for both FORS (type=3, keyPair=leaf0, height=10)
            // and hypertree layers (type=2, keyPair=0, height=8 or 10; all heights are even).
            // Placement invariant: mstore(hBuf48 + off, node) writes 16B digest + 16B tail (at hBuf64..79
            // when off=0, or unused padding hBuf80..95 when off=16, strictly below tBuf at hBuf+0x60=96);
            // calldatacopy(hBuf64 - off, cdPtr, 16) then writes the exact 16B sibling without touching node.
            function climb(hBuf, baseAdrs, cdPtr, node, pos, height) -> nextCd, root {
                let hBuf32 := add(hBuf, 32)
                let hBuf48 := add(hBuf, 48)
                for {} height { height := sub(height, 2) } {
                    // Step 1
                    baseAdrs := add(baseAdrs, 0x0000000000000000000000010000000000000000000000000000000000000000)
                    let off := shl(4, and(pos, 1))
                    pos := shr(1, pos)
                    mstore(hBuf32, or(baseAdrs, shl(128, pos)))
                    mstore(add(hBuf48, off), node)
                    calldatacopy(sub(add(hBuf, 64), off), cdPtr, 16)
                    node := keccak256(hBuf, 80)

                    // Step 2
                    baseAdrs := add(baseAdrs, 0x0000000000000000000000010000000000000000000000000000000000000000)
                    off := shl(4, and(pos, 1))
                    pos := shr(1, pos)
                    mstore(hBuf32, or(baseAdrs, shl(128, pos)))
                    mstore(add(hBuf48, off), node)
                    calldatacopy(sub(add(hBuf, 64), off), add(cdPtr, 16), 16)
                    cdPtr := add(cdPtr, 32)
                    node := keccak256(hBuf, 80)
                }
                nextCd := cdPtr
                root := node
            }

            // Recover FORS public key M_0 = T_k(PK.seed, ADRS_roots(idx), root_0 || ... || root_23)
            function recoverFors(hBuf, cdPtr, leaf0, d0) -> nextCd, forsPk {
                let forsBase := 0
                {
                    let leafShifted := shl(192, leaf0)
                    // ADRS_roots(idx): type=4 (FORS_ROOTS), keyPair=leaf0, word2=0, word3=0
                    mstore(add(hBuf, 0x80), or(shl(224, 4), leafShifted))
                    forsBase := or(shl(224, 3), leafShifted)
                }

                let tDst := add(hBuf, 0x90)
                let tEnd := add(tDst, 384)
                let kappaBase := 0

                for {} iszero(eq(tDst, tEnd)) {
                    tDst := add(tDst, 16)
                    kappaBase := add(kappaBase, 1024)
                } {
                    let tIdx := or(kappaBase, shr(246, d0))
                    d0 := shl(10, d0)

                    // z = 0: leaf hash F(PK.seed, ADRS_fors(idx, 0, tIdx), secret)
                    mstore(add(hBuf, 32), or(forsBase, shl(128, tIdx)))
                    mstore(add(hBuf, 48), calldataload(cdPtr))
                    cdPtr := add(cdPtr, 16)
                    let node := keccak256(hBuf, 64)

                    // z = 1..10: climb FORS Merkle path
                    cdPtr, node := climb(hBuf, forsBase, cdPtr, node, tIdx, 10)
                    mstore(tDst, node)
                }

                nextCd := cdPtr
                forsPk := keccak256(add(hBuf, 0x60), 432)
            }

            // Recover WOTS+C leaf X_l = T_v(PK.seed, ADRS_pk(K), end_0 || ... || end_63)
            function wotsLeaf(hBuf, cdPtr, leaf, msgIn) -> valid, nextCd, leafOut {
                let hBuf32 := add(hBuf, 32)
                let hBuf48 := add(hBuf, 48)
                let leafShifted := shl(192, leaf)

                // WOTS+C encoding: D = Th(PK.seed, ADRS_enc(K), msgIn || BE_32(counter))
                // keccak256(hBuf, 68) only hashes bytes 0..67, so bytes 68..95 are ignored.
                mstore(hBuf32, or(shl(224, 7), leafShifted))
                mstore(hBuf48, msgIn)
                mstore(add(hBuf, 64), calldataload(cdPtr))
                cdPtr := add(cdPtr, 4)
                let encRaw := keccak256(hBuf, 68)
                {
                    let encDigest := shr(128, encRaw)
                    // SWAR sum of 64 2-bit digits of encDigest; must equal TARGET_SUM = 128
                    let swar := add(
                        and(encDigest, 0x33333333333333333333333333333333),
                        and(shr(2, encDigest), 0x33333333333333333333333333333333)
                    )
                    swar := add(
                        and(swar, 0x0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f),
                        and(shr(4, swar), 0x0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f)
                    )
                    valid := eq(and(shr(120, mul(swar, 0x01010101010101010101010101010101)), 0xff), 128)
                }
                if valid {
                    let tBuf := add(hBuf, 0x60)
                    // ADRS_pk(K): type=1 (WOTS_PK), keyPair=leaf, word2=0, word3=0
                    mstore(add(tBuf, 32), or(shl(224, 1), leafShifted))

                    let tDst := add(tBuf, 48)
                    let tEnd := add(tDst, 1024)
                    for {} iszero(eq(tDst, tEnd)) {
                        tDst := add(tDst, 16)
                        leafShifted := add(leafShifted, 0x0000000000000000000000010000000000000000000000000000000000000000)
                    } {
                        let mu := shr(254, encRaw)
                        encRaw := shl(2, encRaw)
                        let val := calldataload(cdPtr)
                        cdPtr := add(cdPtr, 16)

                        switch mu
                        case 0 {
                            mstore(hBuf32, leafShifted)
                            mstore(hBuf48, val)
                            val := keccak256(hBuf, 64)
                            mstore(hBuf32, or(leafShifted, 0x0000000000000000000000000000000100000000000000000000000000000000))
                            mstore(hBuf48, val)
                            val := keccak256(hBuf, 64)
                            mstore(hBuf32, or(leafShifted, 0x0000000000000000000000000000000200000000000000000000000000000000))
                            mstore(hBuf48, val)
                            val := keccak256(hBuf, 64)
                        }
                        case 1 {
                            mstore(hBuf32, or(leafShifted, 0x0000000000000000000000000000000100000000000000000000000000000000))
                            mstore(hBuf48, val)
                            val := keccak256(hBuf, 64)
                            mstore(hBuf32, or(leafShifted, 0x0000000000000000000000000000000200000000000000000000000000000000))
                            mstore(hBuf48, val)
                            val := keccak256(hBuf, 64)
                        }
                        case 2 {
                            mstore(hBuf32, or(leafShifted, 0x0000000000000000000000000000000200000000000000000000000000000000))
                            mstore(hBuf48, val)
                            val := keccak256(hBuf, 64)
                        }
                        mstore(tDst, val)
                    }

                    nextCd := cdPtr
                    leafOut := keccak256(tBuf, 1072)
                }
            }

            // Single reusable scratch allocation:
            //   hBuf [0x000..0x05f]: 84-byte H_msg / 64-80 byte addressed hash scratchpad
            //   tBuf [0x060..0x4af]: 48-byte prefix + up to 1,024-byte T_k / T_v payload + 16B tail
            let hBuf := mload(0x40)
            mstore(0x40, add(hBuf, 0x4b0))

            let cdPtr := sig.offset
            let remIdx := 0
            let curMsg := 0

            // Steps 1 & 2: H_msg + FORS recovery
            {
                mstore(hBuf, calldataload(cdPtr))
                mstore(add(hBuf, 16), pubKey)
                mstore(add(hBuf, 48), message)
                mstore(add(hBuf, 80), 0)
                let d0 := keccak256(hBuf, 84)
                mstore(add(hBuf, 80), shl(224, 1))
                let d1 := keccak256(hBuf, 84)

                let tree0 := and(or(shl(8, and(d0, 0xffff)), shr(248, d1)), 0x3ffff)
                let leaf0 := and(shr(240, d1), 0xff)
                remIdx := or(shl(8, tree0), leaf0)

                let prefix0 := or(and(pubKey, not(0xffffffffffffffffffffffffffffffff)), tree0)
                mstore(hBuf, prefix0)
                mstore(add(hBuf, 0x60), prefix0)
                cdPtr, curMsg := recoverFors(hBuf, add(cdPtr, 16), leaf0, d0)
            }

            // Steps 3-5: Three hypertree layers (heights 8, 8, 10)
            let valid := 1
            for { let layer := 0 } lt(layer, 3) { layer := add(layer, 1) } {
                let height := add(8, shl(1, eq(layer, 2)))
                let leaf := and(remIdx, add(0xff, mul(0x300, eq(layer, 2))))
                remIdx := shr(height, remIdx)

                {
                    let layerPrefix := or(and(pubKey, not(0xffffffffffffffffffffffffffffffff)), or(shl(96, layer), remIdx))
                    mstore(hBuf, layerPrefix)
                    mstore(add(hBuf, 0x60), layerPrefix)
                }

                valid, cdPtr, curMsg := wotsLeaf(hBuf, cdPtr, leaf, curMsg)
                if iszero(valid) { break }

                cdPtr, curMsg := climb(hBuf, shl(224, 2), cdPtr, curMsg, leaf, height)
            }

            // Step 6: Compare high 16 bytes of computed top root M_3 with low 16 bytes of pubKey
            ok := and(valid, eq(shr(128, curMsg), and(pubKey, 0xffffffffffffffffffffffffffffffff)))
        }
    }

    /// @notice Byte-slice verification entry point matching EthLib's strict length checks.
    /// @dev Returns `false` if `pubKey.length != 32`, `message.length != 32`, or `sig.length != 7740`.
    function verifyRaw(bytes calldata pubKey, bytes calldata message, bytes calldata sig)
        internal
        pure
        returns (bool)
    {
        if (pubKey.length != PUB_KEY_SIZE || message.length != MESSAGE_SIZE || sig.length != SIG_SIZE) {
            return false;
        }
        bytes32 pk;
        bytes32 msgHash;
        assembly ("memory-safe") {
            pk := calldataload(pubKey.offset)
            msgHash := calldataload(message.offset)
        }
        return verify(pk, msgHash, sig);
    }
}
