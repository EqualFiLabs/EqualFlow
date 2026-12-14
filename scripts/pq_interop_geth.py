"""Disposable Prague Geth using canonical EntryPoint genesis allocations."""

from contextlib import contextmanager
import json
import os
from secrets import token_hex
import subprocess

from alto_local import container, endpoint, wait_ready
from pq_common import check, encode, output
from pq_interop_build import RAW, fetch, require_sha256, trailer

GETH = "ethereum/client-go@sha256:9dc2db05933ea9b359b4c07960931ef75f42f8f411018c825eb95d882e82fdc1"
CHAIN_ID = 31337


@contextmanager
def geth_chain(directory, spec):
    # Build a developer genesis so Geth has its usual Prague system contracts.
    genesis = json.loads(output(["docker", "run", "--rm", "--network", "none", GETH,
                                 "--verbosity", "0", "--dev", "dumpgenesis"]))
    config = genesis["config"]
    config["chainId"] = CHAIN_ID
    config.pop("osakaTime", None)
    config["blobSchedule"].pop("osaka", None)
    check(config["pragueTime"] == 0 and config["terminalTotalDifficulty"] == 0,
          "unexpected Geth developer genesis")
    genesis["gasLimit"] = hex(30_000_000)
    alloc_url = f"{RAW}/OffchainLabs/genesis-file-generator/{spec['genesisRevision']}/genesis/genesis.json"
    alloc = json.loads(fetch(alloc_url))["alloc"]
    for field, checksum, nonce in (("address", "runtimeSha256", 2),
                                   ("senderCreator", "senderCreatorRuntimeSha256", 1)):
        addr = spec[field]
        allocation = alloc[addr]
        code = allocation["code"]
        require_sha256(bytes.fromhex(code[2:]), spec[checksum], f"EntryPoint {field} runtime")
        trailer(code)
        check(allocation["nonce"] == nonce and not allocation.get("storage"), "unexpected EntryPoint allocation")
        genesis["alloc"][addr[2:].lower()] = {"code": code, "nonce": hex(nonce), "balance": "0x0"}

    # This keystore and password are disposable and live only in this private directory.
    with open(os.open(directory / "password", os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600), "w") as file:
        file.write(token_hex(32) + "\n")
    mount = ["--user", f"{os.getuid()}:{os.getgid()}",
             "--mount", f"type=bind,src={directory},dst=/fixture"]
    datadir = ["--datadir", "/fixture/data"]
    subprocess.run(["docker", "run", "--rm", "--network", "none", *mount, GETH, *datadir,
                    "--verbosity", "0", "--password", "/fixture/password", "account", "new"],
                   check=True, stdout=subprocess.DEVNULL)
    keystore, = (directory / "data/keystore").iterdir()
    deployer = json.loads(keystore.read_text())["address"]
    genesis["alloc"][deployer] = {"balance": hex(100 * 10**18)}
    (directory / "genesis.json").write_text(json.dumps(genesis))
    subprocess.run(["docker", "run", "--rm", "--network", "none", *mount, GETH, *datadir,
                    "--verbosity", "0", "init", "/fixture/genesis.json"], check=True, stdout=subprocess.DEVNULL)
    with container(*mount, "-p", "127.0.0.1::8545", "-p", "127.0.0.1::4337",
                   GETH, *datadir, "--password", "/fixture/password", "--dev", "--dev.period", "1",
                   "--http", "--http.addr", "0.0.0.0", "--http.api", "eth,net,web3,debug",
                   "--nodiscover", "--maxpeers", "0", "--verbosity", "1") as ident:
        rpc = endpoint(ident, 8545)
        check(int(wait_ready(rpc, ident), 16) == CHAIN_ID, "unexpected local Geth chain ID")
        check("geth/v1.16.7" in rpc("web3_clientVersion").lower(), "unexpected execution client")
        ep, creator = spec["address"], spec["senderCreator"]
        for addr in (ep, creator):
            check(rpc("eth_getCode", addr, "latest") == alloc[addr]["code"], "EntryPoint runtime readback failed")
        check(int(rpc("eth_call", {"to": ep, "data": encode("senderCreator()")}, "latest"), 16) == int(creator, 16)
              and int(rpc("eth_call", {"to": creator, "data": encode("entryPoint()")}, "latest"), 16) == int(ep, 16),
              "EntryPoint identity mismatch")
        domain_type = output(["cast", "keccak",
                              "EIP712Domain(string name,string version,uint256 chainId,address verifyingContract)"])
        name = output(["cast", "keccak", "ERC4337"])
        version = output(["cast", "keccak", "1"])
        domain = output(["cast", "abi-encode", "f(bytes32,bytes32,bytes32,uint256,address)",
                         domain_type, name, version, str(CHAIN_ID), ep])
        expected = output(["cast", "keccak", domain])
        actual = rpc("eth_call", {"to": ep, "data": encode("getDomainSeparatorV4()")}, "latest")
        check(actual == expected, "EntryPoint EIP-712 domain did not bind the local chain ID")
        check(rpc("eth_accounts") == ["0x" + deployer], "unexpected Geth developer account")
        yield ident, rpc, "0x" + deployer
