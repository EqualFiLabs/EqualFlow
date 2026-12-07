#!/usr/bin/env python3
"""Exercise the public CLI and the pinned verifier on a private, ephemeral Prague chain."""

import hashlib
import json
import os
from pathlib import Path
import subprocess
import time
from contextlib import contextmanager

ROOT = Path(__file__).resolve().parents[1]
CONTRACTS = ROOT / "smart-contracts"
VECTORS = CONTRACTS / "testdata" / "lean-sphincs"
VENDOR = CONTRACTS / "contracts" / "vendor" / "leansphincs"
FOUNDRY_COMMIT = "6056c5845d34205a83cf7108042adb137325c9df"


def check(condition, message):
    if not condition:
        raise RuntimeError(message)


def output(args, **kwargs):
    return subprocess.check_output(args, text=True, **kwargs).strip()


def check_manifest(directory):
    for line in (directory / "SHA256SUMS").read_text().splitlines():
        if line and not line.startswith("#"):
            expected, name = line.split(maxsplit=1)
            actual = hashlib.sha256((directory / name).read_bytes()).hexdigest()
            check(actual == expected, f"checksum mismatch for {name}")


def build(directory):
    for tool in ("anvil", "cast", "forge"):
        check(FOUNDRY_COMMIT in output([tool, "--version"]), "install Foundry v1.9.0")
    check_manifest(VENDOR)
    check_manifest(VECTORS / "c4474ed4")
    cargo = ["cargo", "build", "--locked", "--release", "--bin", "equalflow-pq", "--message-format=json"]
    messages = map(json.loads, output(cargo, cwd=ROOT / "pq-cli").splitlines())
    cli = next(item["executable"] for item in messages if item.get("executable"))
    artifact = compile_contract(directory, VENDOR / "LeanSphincsVerifierContract.sol")
    return cli, artifact["deployedBytecode"]["object"]


def compile_contract(directory, source):
    contract = source.stem
    artifacts = directory / contract
    env = dict(os.environ, FOUNDRY_PROFILE="pq", FOUNDRY_OUT=str(artifacts))
    subprocess.run(["forge", "build", "--no-cache", "--out", str(artifacts), str(source)],
                   cwd=CONTRACTS, env=env, check=True)
    artifact = json.loads((artifacts / f"{contract}.sol" / f"{contract}.json").read_text())
    settings = artifact["metadata"]["settings"]
    check(settings["viaIR"] and settings["evmVersion"] == "prague"
          and settings["optimizer"] == {"enabled": True, "runs": 200}
          and settings["metadata"]["bytecodeHash"] == "ipfs", "unexpected verifier build settings")
    code = artifact["deployedBytecode"]["object"]
    runtime = bytes.fromhex(code.removeprefix("0x"))
    # solc 0.8.30's CBOR map contains a SHA-256 IPFS multihash and compiler version.
    check(runtime[-53:-43] == bytes.fromhex("a2646970667358221220")
          and runtime[-11:] == bytes.fromhex("64736f6c634300081e0033"), "unexpected runtime metadata")
    return artifact


@contextmanager
def local_chain(directory):
    ipc = directory / "anvil.ipc"
    args = ["anvil", "--host", "127.0.0.1", "--port", "0", "--ipc", str(ipc),
            "--hardfork", "prague", "--steps-tracing", "--silent"]
    process = subprocess.Popen(args, stdout=subprocess.DEVNULL)

    def rpc(method, *params):
        return json.loads(output(["cast", "rpc", "--rpc-url", str(ipc), "--raw", method],
                                 input=json.dumps(params), timeout=30))

    try:
        for _ in range(200):
            if ipc.is_socket():
                break
            check(process.poll() is None, "Anvil exited before opening its private socket")
            time.sleep(0.05)
        check(ipc.is_socket(), "Anvil startup timed out")
        yield rpc
    finally:
        process.terminate()
        process.wait(timeout=10)


def calldata(pk, digest, sig):
    return output(["cast", "calldata", "verify(bytes32,bytes32,bytes)", pk, digest, sig])


def mined_receipt(rpc, tx_hash):
    for _ in range(100):
        receipt = rpc("eth_getTransactionReceipt", tx_hash)
        if receipt:
            return receipt
        time.sleep(0.05)
    raise RuntimeError("local transaction receipt timed out")


def measure(rpc, dest, data, label):
    tx = {"to": dest, "data": data, "gas": "0xf4240"}
    check(int(rpc("eth_call", tx, "latest"), 16) == 1, f"{label} failed Solidity verification")
    tx["from"] = rpc("eth_accounts")[0]
    tx_hash = rpc("eth_sendTransaction", tx)
    receipt = mined_receipt(rpc, tx_hash)
    check(int(receipt["status"], 16) == 1, "local verification transaction failed")
    trace = rpc("debug_traceTransaction", tx_hash, {
        "disableMemory": True, "disableStack": True, "disableStorage": True,
    })
    execution = sum(step["gasCost"] for step in trace["structLogs"])
    raw = bytes.fromhex(data[2:])
    zeros = raw.count(0)
    tokens = zeros + 4 * (len(raw) - zeros)
    gas = int(receipt["gasUsed"], 16)
    check(len(raw) == 7876 and execution > 0, "incomplete verifier measurement")
    check(gas == 21000 + max(4 * tokens + execution, 10 * tokens), "Prague receipt mismatch")
    print(f"{label} solidity=valid execution_gas={execution} calldata_bytes={len(raw)} "
          f"zero={zeros} nonzero={len(raw)-zeros} receipt_gas={gas}", flush=True)
    return execution, gas


def encode(method, *args):
    return output(["cast", "calldata", method, *map(str, args)])



def install_fixture(rpc, creator, init):
    # Simulate creation, including child contracts, constructor storage and immutables.
    tx = {"from": creator, "data": init, "gas": hex(12_000_000)}
    runtime = rpc("eth_call", tx, "latest")
    diff = rpc("debug_traceCall", tx, "latest", {"tracer": "prestateTracer", "tracerConfig": {"diffMode": True}})
    root = None
    for addr, state in diff["post"].items():
        if "code" not in state:
            continue
        check(rpc("eth_getCode", addr, "latest") == "0x", "fixture address collision")
        rpc("anvil_setCode", addr, state["code"])
        rpc("anvil_setNonce", addr, hex(state["nonce"]))
        for slot, value in state.get("storage", {}).items():
            rpc("anvil_setStorageAt", addr, slot, value)
            check(rpc("eth_getStorageAt", addr, slot, "latest") == value, "constructor storage mismatch")
        check(rpc("eth_getCode", addr, "latest") == state["code"], "constructor runtime mismatch")
        if state["code"] == runtime:
            root = addr
    check(root is not None, "missing constructed account")
    return root



def mnemonic_file(directory):
    mnemonic = json.loads(output(["cast", "wallet", "new-mnemonic", "--json", "--accounts", "0"]))["data"]["mnemonic"]
    path = directory / "ecdsa-mnemonic"
    with open(os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600), "w") as f:
        f.write(mnemonic)
    return str(path)
