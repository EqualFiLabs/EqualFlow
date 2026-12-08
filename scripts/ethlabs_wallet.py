"""Local Ethlabs ERC-4337 operations, signed by the EqualFlow Rust CLI."""
import argparse
import json
import runpy
import time
from pathlib import Path
from types import SimpleNamespace

from alto_local import client
from pq_common import ROOT, check, encode, mined_receipt, output

v09 = SimpleNamespace(**runpy.run_path(str(ROOT / "scripts/pq-bundler-smoke")))
ZERO = "0x" + "00" * 20
RELEASE = json.loads((ROOT / "mobile/assets/ethlabs-release.json").read_text())
IMPLEMENTATION_SLOT = "0x360894a13ba1a3210667c828492db98dca3e2076cc3735a920a3ca505d382bbc"


def runtime_hash(code):
    return output(["cast", "keccak", code])


def check_release_contract(rpc, address, record):
    check(address.lower() == record["address"]
          and runtime_hash(rpc("eth_getCode", address, "latest")) == record["runtimeKeccak"],
          "contract does not match EqualFlow release manifest")


def view(rpc, to, method, *args):
    return rpc("eth_call", {"to": to, "data": encode(method, *args)}, "latest")


def operation(rpc, bundler, cli, keys, factory, action, target, amount=0):
    """Salt zero and no recovery key; the original public key fixes the address across rotations."""
    check_release_contract(rpc, factory, RELEASE["factory"])
    implementation = "0x" + view(rpc, factory, "accountImplementation()")[-40:]
    check(runtime_hash(rpc("eth_getCode", implementation, "latest")) == RELEASE["implementationRuntimeKeccak"],
          "factory implementation does not match EqualFlow release manifest")
    verifier = "0x" + view(rpc, implementation, "proofVerifier()")[-40:]
    check_release_contract(rpc, verifier, RELEASE["proofVerifier"])
    pk = "0x" + (keys / "pk").read_bytes().hex()
    sender = "0x" + view(rpc, factory, "getAddress(bytes32,address,uint256)", pk, ZERO, 0)[-40:]
    check(int(rpc("eth_chainId"), 16) == int(bundler("eth_chainId"), 16) == RELEASE["chainId"]
          and v09.EP.lower() == RELEASE["entryPoint"]
          and v09.EP.lower() in [x.lower() for x in bundler("eth_supportedEntryPoints")], "wrong local network")
    nonce = v09.query(rpc, "getNonce(address,uint192)", sender, 0)
    code = rpc("eth_getCode", sender, "latest")
    deployed = code != "0x"
    if deployed:
        active = "0x" + rpc("eth_getStorageAt", sender, IMPLEMENTATION_SLOT, "latest")[-40:]
        check(runtime_hash(code) == RELEASE["proxyRuntimeKeccak"]
              and runtime_hash(rpc("eth_getCode", active, "latest")) == RELEASE["implementationRuntimeKeccak"],
              "active wallet implementation does not match EqualFlow release manifest")
    if action == "rotate":
        check(deployed and len(bytes.fromhex(target.removeprefix("0x"))) == 32
              and int(target, 16) >> 160 and target.lower() != pk, "invalid replacement public key")
        data = encode("execute(address,uint256,bytes)", sender, 0, encode("rotateOwnerKey(bytes32)", target))
    else:
        check(amount > 0 and int(target, 16) > 0, "invalid transfer")
        data = encode("execute(address,uint256,bytes)", target, amount, "0x")
    op = {"sender": sender, "nonce": hex(int(nonce, 16)), "callData": data}
    if not deployed:
        op.update(factory=factory, factoryData=encode("createAccount(bytes32,address,uint256)", pk, ZERO, 0))
    block = rpc("eth_getBlockByNumber", "latest", False)
    tip = int(rpc("eth_maxPriorityFeePerGas"), 16)
    op.update(maxPriorityFeePerGas=hex(tip), maxFeePerGas=hex(2 * int(block["baseFeePerGas"], 16) + tip))
    quote = bundler("eth_estimateUserOperationGas", {**op, "signature": "0x00" + "ff" * 7740}, v09.EP)
    verification = int(quote["verificationGasLimit"], 16)
    check(0 < verification <= 495999, "estimate exceeds local wallet verification budget")
    op.update(verificationGasLimit=hex(min(499999, verification + 68000)),
              callGasLimit=quote["callGasLimit"], preVerificationGas=quote["preVerificationGas"], signature="0x")
    signed, digest = v09.signed(rpc, cli, keys, op)
    signed["signature"] = "0x00" + signed["signature"][2:]
    return signed, digest


def submit(rpc, bundler, signed, digest):
    check(bundler("eth_sendUserOperation", signed, v09.EP) == digest, "unexpected admission hash")
    for _ in range(120):
        result = bundler("eth_getUserOperationReceipt", digest)
        if result:
            receipt = mined_receipt(rpc, result["receipt"]["transactionHash"])
            nonce, success, cost, _ = v09.operation_event(receipt["logs"], signed["sender"], digest)
            check(result["success"] is True and result["userOpHash"] == digest and success == 1
                  and nonce == int(signed["nonce"], 16) and int(receipt["status"], 16) == 1,
                  "missing successful EntryPoint execution")
            print(f"confirmed sender={signed['sender']} nonce={nonce} fee_wei={cost}", flush=True)
            return
        time.sleep(0.5)
    raise RuntimeError("operation receipt timed out")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description="Send or rotate on a disposable Ethlabs v0.9 local wallet")
    parser.add_argument("--chain-port", required=True, type=int)
    parser.add_argument("--bundler-port", required=True, type=int)
    parser.add_argument("--factory", required=True)
    parser.add_argument("--signer", required=True, type=Path, help="EqualFlow Rust CLI executable")
    parser.add_argument("--keys", required=True, type=Path, help="owner-only directory containing key and pk")
    commands = parser.add_subparsers(dest="action", required=True)
    send = commands.add_parser("send")
    send.add_argument("target", help="recipient address")
    send.add_argument("amount", type=int, help="amount in wei")
    commands.add_parser("rotate").add_argument("target", help="backed-up replacement public key")
    args = parser.parse_args()
    chain = client(f"http://127.0.0.1:{args.chain_port}")
    bundler = client(f"http://127.0.0.1:{args.bundler_port}")
    submit(chain, bundler, *operation(chain, bundler, args.signer, args.keys, args.factory,
                                      args.action, args.target, getattr(args, "amount", 0)))
