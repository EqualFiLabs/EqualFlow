#!/usr/bin/env python3
"""Deploy the pinned Ethlabs account stack on Robinhood testnet or its local fork."""

import argparse
import json
from pathlib import Path
import subprocess
from urllib.parse import urlparse

from alto_local import client
from ethlabs_release_verify import ENTRY_POINT, address_word, code_hash, verify_release, view
from pq_common import ROOT, check, output

PROJECT = ROOT / "integrations/ethlabs"
UPSTREAM = PROJECT / "pqai"
LOCAL_RELEASE = ROOT / "mobile/assets/ethlabs-release.json"
ROBINHOOD_ENTRY_POINT_HASH = "0xe3a62a0c5b5cb9d217551addb1f46f0d856cb44a2458c4d73898c68b2674deef"
SENDER_CREATOR = "0x0a630a99df908a81115a3022927be82f9299987e"
SENDER_CREATOR_HASH = "0xa7d4dd260bca9c96da49f7c0682fdda7f0074694d935815a336d3e60ee3ec6ad"


def build_artifacts():
    local = json.loads(LOCAL_RELEASE.read_text())
    check(output(["git", "rev-parse", "HEAD"], cwd=UPSTREAM) == local["upstreamCommit"],
          "Ethlabs submodule is not the pinned upstream commit")
    sources = ["pqai/src/" + source + ".sol" for source in
               ("SimpleSphincsAccountFactory", "LeanSphincsVerifier", "EcdsaProofVerifier", "frame/FrameOps")]
    subprocess.run(["forge", "build", "--no-cache", "--root", ".", *sources], cwd=PROJECT, check=True)
    cfg = json.loads(output(["forge", "config", "--json"], cwd=PROJECT))
    check(cfg["solc"] == "0.8.33" and cfg["evm_version"] == "prague"
          and cfg["optimizer"] and cfg["optimizer_runs"] == 200
          and cfg["via_ir"] and cfg["bytecode_hash"] == "ipfs" and cfg["cbor_metadata"],
          "unexpected Ethlabs compiler profile")
    def artifact(source, name):
        path = PROJECT / "out" / (source + ".sol") / (name + ".json")
        data = json.loads(path.read_text())
        check(data["metadata"]["compiler"]["version"].startswith("0.8.33+"),
              f"unexpected compiler for {name}")
        init = data["bytecode"]["object"]
        check(init.startswith("0x") and len(init) > 2 and "__" not in init,
              f"unlinked or empty creation code for {name}")
        return init
    return local, {
        "proofVerifier": artifact("LeanSphincsVerifier", "LeanSphincsProofVerifier"),
        "ecdsaVerifier": artifact("EcdsaProofVerifier", "EcdsaProofVerifier"),
        "frameHelper": artifact("FrameOps", "FrameOps"),
        "factory": artifact("SimpleSphincsAccountFactory", "SimpleSphincsAccountFactory"),
    }


def write_new(path, data):
    with path.open("x") as file:
        json.dump(data, file, indent=2)
        file.write("\n")


def replace_journal(path, data):
    temporary = path.with_suffix(path.suffix + ".tmp")
    temporary.write_text(json.dumps(data, indent=2) + "\n")
    temporary.replace(path)


def deploy(rpc_url, signer, init, label):
    command = ["cast", "send", "--json", "--rpc-url", rpc_url, *signer, "--create", init]
    result = json.loads(output(command))
    check(result.get("status") in ("0x1", "0x01", 1), f"{label} transaction reverted")
    address = result.get("contractAddress")
    check(address and address != "0x" + "0" * 40, f"{label} has no contract address")
    return {"address": address.lower(), "transactionHash": result["transactionHash"],
            "blockNumber": int(result["blockNumber"], 16)}


def run(args):
    check(args.output.suffix == ".json", "output must be a .json file")
    journal_path = args.output.with_suffix(".partial.json")
    check(not args.output.exists() and not journal_path.exists(),
          "output or partial deployment journal already exists; inspect before retrying")
    if args.local_unlocked:
        host = urlparse(args.rpc).hostname
        check(host in ("localhost", "127.0.0.1", "::1"),
              "unlocked signing is allowed only through a loopback RPC")
        signer = ["--unlocked", "--from", args.local_unlocked]
    else:
        check(args.account, "use a Foundry keystore account for public deployment")
        signer = ["--account", args.account]
        if args.broadcast:
            check(not output(["git", "status", "--porcelain"], cwd=ROOT),
                  "public deployment requires a clean, committed source tree")
    rpc = client(args.rpc)
    check(int(rpc("eth_chainId"), 16) == 46630, "RPC must be Robinhood testnet chain 46630")
    block = rpc("eth_blockNumber")
    entry = args.entry_point
    check(entry.lower() == ENTRY_POINT, "unexpected EntryPoint address")
    entry_hash = (args.entry_point_runtime_keccak or ROBINHOOD_ENTRY_POINT_HASH).lower()
    check(args.local_unlocked or entry_hash == ROBINHOOD_ENTRY_POINT_HASH,
          "keystore deployment requires the reviewed Robinhood EntryPoint pin")
    check(code_hash(rpc, entry, block) == entry_hash, "EntryPoint runtime differs from the pin")
    sender_creator = address_word(view(rpc, entry, "senderCreator()", block))
    check(sender_creator == SENDER_CREATOR, "unexpected SenderCreator address")
    sender_creator_hash = code_hash(rpc, sender_creator, block)
    check(sender_creator_hash == SENDER_CREATOR_HASH, "SenderCreator runtime differs from the pin")
    local, artifacts = build_artifacts()
    if not args.broadcast:
        print(json.dumps({"chainId": 46630, "entryPoint": entry,
                          "senderCreator": sender_creator, "contracts": list(artifacts),
                          "broadcast": False}, sort_keys=True))
        return

    journal = {"status": "incomplete", "chainId": 46630, "entryPoint": entry,
               "components": {}, "note": "Mined transactions; inspect before any retry"}
    write_new(journal_path, journal)
    manifest = {"profile": "ethlabs-prague-v1", "chainId": 46630,
                "upstreamCommit": local["upstreamCommit"],
                "entryPoint": entry, "entryPointRuntimeKeccak": entry_hash,
                "senderCreator": sender_creator, "senderCreatorRuntimeKeccak": sender_creator_hash,
                "proxyRuntimeKeccak": local["proxyRuntimeKeccak"]}
    for name in ("proofVerifier", "ecdsaVerifier", "frameHelper", "factory"):
        init = artifacts[name]
        if name == "factory":
            encoded = output(["cast", "abi-encode", "f(address,address,address,address)",
                              entry, manifest["frameHelper"]["address"],
                              manifest["proofVerifier"]["address"],
                              manifest["ecdsaVerifier"]["address"]])
            init += encoded[2:]
        receipt = deploy(args.rpc, signer, init, name)
        journal["components"][name] = receipt
        replace_journal(journal_path, journal)
        manifest[name] = {"address": receipt["address"],
                          "runtimeKeccak": code_hash(rpc, receipt["address"], "latest"),
                          "transactionHash": receipt["transactionHash"],
                          "blockNumber": receipt["blockNumber"]}
        if name == "proofVerifier":
            check(manifest[name]["runtimeKeccak"] == local[name]["runtimeKeccak"],
                  "deployed proof verifier differs from pinned local release")
    implementation = address_word(view(rpc, manifest["factory"]["address"],
                                       "accountImplementation()", "latest"))
    manifest["implementation"] = {"address": implementation,
                                   "transactionHash": manifest["factory"]["transactionHash"],
                                   "blockNumber": manifest["factory"]["blockNumber"]}
    manifest["implementationRuntimeKeccak"] = code_hash(rpc, implementation, "latest")
    manifest["sourceCommit"] = output(["git", "rev-parse", "HEAD"], cwd=ROOT)
    verify_release(rpc, manifest)
    write_new(args.output, manifest)
    journal_path.unlink()
    print(json.dumps({"manifest": str(args.output), "factory": manifest["factory"]["address"],
                      "verified": True}, sort_keys=True))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--rpc", required=True)
    parser.add_argument("--entry-point", default=ENTRY_POINT)
    parser.add_argument("--entry-point-runtime-keccak",
                        help="override the Robinhood pin for an unlocked local fixture")
    parser.add_argument("--output", required=True, type=Path)
    signer = parser.add_mutually_exclusive_group(required=True)
    signer.add_argument("--account", help="Foundry keystore account name")
    signer.add_argument("--local-unlocked", help="Anvil unlocked sender, loopback RPC only")
    parser.add_argument("--broadcast", action="store_true", help="send real deployment transactions")
    run(parser.parse_args())


if __name__ == "__main__":
    main()
