#!/usr/bin/env python3
"""Read-only verification of a deployed Ethlabs release and optional wallet."""

import argparse
import json
from pathlib import Path

from alto_local import client
from pq_common import check, output

IMPLEMENTATION_SLOT = "0x360894a13ba1a3210667c828492db98dca3e2076cc3735a920a3ca505d382bbc"
ZERO_ADDRESS = "0x" + "00" * 20
ENTRY_POINT = "0x433709009b8330fda32311df1c2afa402ed8d009"
UPSTREAM_COMMIT = "d4d93bcfccb1dc2e85bbdd462ac960af2152e344"


def code_hash(rpc, address, block):
    code = rpc("eth_getCode", address, block)
    check(isinstance(code, str) and code.startswith("0x") and len(code) > 2,
          f"no runtime code at {address}")
    return output(["cast", "keccak", code]).lower()


def view(rpc, address, signature, block):
    selector = output(["cast", "sig", signature])
    result = rpc("eth_call", {"to": address, "data": selector}, block)
    check(isinstance(result, str) and result.startswith("0x") and len(result) == 66,
          f"invalid {signature} return at {address}")
    return result.lower()


def address_word(value):
    check(len(value) == 66 and int(value[2:26], 16) == 0, "invalid address return")
    return "0x" + value[-40:]


def same(actual, expected, label):
    check(isinstance(expected, str) and actual.lower() == expected.lower(), f"{label} mismatch")


def verify_release(rpc, manifest, wallet=None, expected_owner_key=None):
    check(manifest.get("profile") == "ethlabs-prague-v1" and manifest.get("chainId") == 46630
          and manifest.get("upstreamCommit") == UPSTREAM_COMMIT,
          "expected Robinhood testnet Ethlabs release manifest")
    check(int(rpc("eth_chainId"), 16) == 46630, "wrong RPC chain")
    block = rpc("eth_blockNumber")
    block_info = rpc("eth_getBlockByNumber", block, False)
    check(block_info and block_info.get("hash"), "snapshot block unavailable")

    entry = manifest["entryPoint"]
    same(entry, ENTRY_POINT, "canonical EntryPoint address")
    same(code_hash(rpc, entry, block), manifest["entryPointRuntimeKeccak"], "EntryPoint code")
    same(address_word(view(rpc, entry, "senderCreator()", block)),
         manifest["senderCreator"], "EntryPoint senderCreator")
    same(code_hash(rpc, manifest["senderCreator"], block),
         manifest["senderCreatorRuntimeKeccak"], "SenderCreator code")

    for name in ("proofVerifier", "ecdsaVerifier", "frameHelper", "factory"):
        record = manifest[name]
        same(code_hash(rpc, record["address"], block), record["runtimeKeccak"], f"{name} code")
        receipt = rpc("eth_getTransactionReceipt", record["transactionHash"])
        check(receipt and int(receipt["status"], 16) == 1,
              f"{name} deployment receipt missing or reverted")
        same(receipt["contractAddress"], record["address"], f"{name} deployment address")
        check(int(receipt["blockNumber"], 16) == record["blockNumber"] <= int(block, 16),
              f"{name} deployment block mismatch")

    implementation = address_word(view(rpc, manifest["factory"]["address"],
                                       "accountImplementation()", block))
    same(address_word(view(rpc, manifest["factory"]["address"], "senderCreator()", block)),
         manifest["senderCreator"], "factory senderCreator")
    same(implementation, manifest["implementation"]["address"], "factory implementation")
    same(manifest["implementation"]["transactionHash"],
         manifest["factory"]["transactionHash"], "implementation creation transaction")
    check(manifest["implementation"]["blockNumber"] == manifest["factory"]["blockNumber"],
          "implementation creation block mismatch")
    same(code_hash(rpc, implementation, block),
         manifest["implementationRuntimeKeccak"], "implementation code")
    for selector, expected, label in (
        ("entryPoint()", entry, "implementation EntryPoint"),
        ("frameVerifyHelper()", manifest["frameHelper"]["address"], "frame helper"),
        ("proofVerifier()", manifest["proofVerifier"]["address"], "proof verifier"),
        ("ecdsaVerifier()", manifest["ecdsaVerifier"]["address"], "ECDSA verifier"),
    ):
        same(address_word(view(rpc, implementation, selector, block)), expected, label)

    if wallet is not None:
        check(expected_owner_key is not None and len(expected_owner_key) == 66,
              "wallet check requires a bytes32 current owner key")
        same(code_hash(rpc, wallet, block), manifest["proxyRuntimeKeccak"], "wallet proxy code")
        same("0x" + rpc("eth_getStorageAt", wallet, IMPLEMENTATION_SLOT, block)[-40:],
             implementation, "wallet implementation slot")
        same(view(rpc, wallet, "owner()", block), expected_owner_key, "wallet current owner")
        same(address_word(view(rpc, wallet, "recoveryKey()", block)),
             ZERO_ADDRESS, "wallet recovery key")
    else:
        check(expected_owner_key is None, "owner key requires a wallet address")

    return {"chainId": 46630, "block": int(block, 16), "blockHash": block_info["hash"],
            "factory": manifest["factory"]["address"], "wallet": wallet, "verified": True}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--rpc", required=True)
    parser.add_argument("--manifest", required=True, type=Path)
    parser.add_argument("--wallet")
    parser.add_argument("--expected-owner-key")
    args = parser.parse_args()
    result = verify_release(client(args.rpc), json.loads(args.manifest.read_text()),
                            args.wallet, args.expected_owner_key)
    print(json.dumps(result, sort_keys=True))


if __name__ == "__main__":
    main()
