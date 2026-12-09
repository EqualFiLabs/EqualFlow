"""Build and install pinned, metadata-bearing Ethlabs fixtures on disposable Prague Anvil."""
import json
import subprocess
from pathlib import Path
import os

from ethlabs_wallet import RELEASE, check_release_contract, v09, view
from pq_common import ROOT, check, install_fixture, output

PROJECT = ROOT / "integrations/ethlabs"
SOURCES = PROJECT / "pqai"


def install(rpc):
    check(output(["git", "rev-parse", "HEAD"], cwd=SOURCES) == RELEASE["upstreamCommit"],
          "initialize the pinned Ethlabs submodule")
    subprocess.run(["git", "submodule", "update", "--init", "--depth", "1", "lib/account-abstraction",
                    "lib/openzeppelin-contracts"], cwd=SOURCES, check=True)
    sources = ["pqai/src/" + name + ".sol" for name in
               ["SimpleSphincsAccountFactory", "LeanSphincsVerifier", "EcdsaProofVerifier"]]
    subprocess.run(["forge", "build", "--root", ".", *sources], cwd=PROJECT, check=True)
    # Recompile the retained Standard JSON without relying on the build cache.
    cfg = json.loads(output(["forge", "config", "--json"], cwd=PROJECT))
    check(cfg["bytecode_hash"] == "ipfs" and cfg["cbor_metadata"] and cfg["via_ir"],
          "effective Ethlabs compiler profile lost its metadata commitment")
    name = "SimpleSphincsAccountFactory"
    saved = json.loads((PROJECT / "out" / (name + ".sol") / (name + ".json")).read_text())
    infos = PROJECT / "out/build-info"
    build = next((b for file in infos.glob("*.json") if (b := json.loads(file.read_text())).get("solcVersion") == "0.8.33"
                  and b["output"]["contracts"].get("pqai/src/" + name + ".sol", {}).get(name, {}).get("metadata")
                  == saved["rawMetadata"]), None)
    check(build is not None, "missing source and compiler input")
    standard = {k: build["input"][k] for k in ("language", "settings", "sources")}
    check(standard["settings"]["metadata"].get("appendCBOR") is True, "CBOR disabled in compiler input")
    compiler = Path(os.environ.get("SVM_HOME", Path.home() / ".svm")) / "0.8.33/solc-0.8.33"
    replay = json.loads(output([compiler, "--standard-json"], input=json.dumps(standard)))["contracts"]
    def artifact(source, name):
        a = json.loads((PROJECT / "out" / (source + ".sol") / (name + ".json")).read_text())
        target = next(iter(a["metadata"]["settings"]["compilationTarget"]))
        compiled = replay[target][name]
        check(compiled["evm"]["bytecode"]["object"] == a["bytecode"]["object"][2:]
              and compiled["evm"]["deployedBytecode"]["object"] == a["deployedBytecode"]["object"][2:]
              and compiled["metadata"] == a["rawMetadata"], f"Standard JSON mismatch for {name}")
        settings = a["metadata"]["settings"]
        runtime = a["deployedBytecode"]["object"]
        check(a["metadata"]["compiler"]["version"].startswith("0.8.33+") and settings["metadata"]["bytecodeHash"] == "ipfs"
              and settings["evmVersion"] == "prague" and settings["viaIR"] and
              runtime[-106:-86] == "a2646970667358221220" and runtime.endswith("64736f6c63430008210033"),
              f"unexpected settings or missing IPFS/CBOR in {name}")
        return a["bytecode"]["object"], runtime[-106:]

    creators = rpc("eth_accounts")
    def fixture(i, source, name, args=""):
        code, trailer = artifact(source, name)
        addr = install_fixture(rpc, creators[i], code + args)
        check(rpc("eth_getCode", addr, "latest").endswith(trailer), f"{name} runtime mismatch")
        return addr

    proof = fixture(4, "LeanSphincsVerifier", "LeanSphincsProofVerifier")
    ecdsa = fixture(5, "EcdsaProofVerifier", "EcdsaProofVerifier")
    # Prague has no EIP-8141 instructions. This internal-only Solidity library
    # reverts on every call and deliberately disables the frame-only entry path.
    no_frames = fixture(6, "FrameOps", "FrameOps")
    args = output(["cast", "abi-encode", "f(address,address,address,address)", v09.EP, no_frames, proof, ecdsa])
    factory = fixture(1, "SimpleSphincsAccountFactory", "SimpleSphincsAccountFactory", args[2:])
    impl = "0x" + view(rpc, factory, "accountImplementation()")[-40:]
    check(rpc("eth_getCode", impl, "latest").endswith(artifact("SimpleSphincsAccount", "SimpleSphincsAccount")[1]),
          "implementation runtime mismatch")
    artifact("ERC1967Proxy", "ERC1967Proxy")
    check_release_contract(rpc, factory, RELEASE["factory"])
    check_release_contract(rpc, proof, RELEASE["proofVerifier"])
    check(output(["cast", "keccak", rpc("eth_getCode", impl, "latest")]) == RELEASE["implementationRuntimeKeccak"],
          "implementation does not match EqualFlow release manifest")
    return factory
