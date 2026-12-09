"""Disposable, loopback-published Docker services for the strict bundler smoke."""
from contextlib import contextmanager
import json
import os
import re
import subprocess
import time
from urllib.error import HTTPError, URLError
from urllib.request import Request, urlopen

from pq_common import ROOT, check, install_fixture, output

# Upstream multi-architecture Foundry v1.9.0 OCI manifest.
FOUNDRY = "ghcr.io/foundry-rs/foundry@sha256:3a392c18f9b16e665e932de159fb6fa9ed972c4b4352f2f76a1a8c7ca9b57d39"


class RpcError(RuntimeError):
    def __init__(self, error):
        self.code = error.get("code")
        super().__init__(error.get("message", str(error))[:1800])


def client(url):
    def rpc(method, *params):
        body = json.dumps({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}).encode()
        req = Request(url, data=body, headers={"Content-Type": "application/json"})
        try:
            response = urlopen(req, timeout=120)
        except HTTPError as error:
            response = error
        with response:
            answer = json.load(response)
        if "error" in answer:
            raise RpcError(answer["error"])
        return answer["result"]
    return rpc


@contextmanager
def container(*args):
    ident = output(["docker", "run", "-d", *args])
    try:
        yield ident
    except Exception:
        logs = subprocess.run(["docker", "logs", "--tail", "10", ident], stdout=subprocess.PIPE,
                              stderr=subprocess.STDOUT, text=True).stdout
        # Remove hex data (including disposable key material) from container diagnostics.
        print(re.sub(r"(?:0x)?[0-9a-fA-F]{64,}", "[redacted]", logs)[-1800:], flush=True)
        raise
    finally:
        subprocess.run(["docker", "rm", "-f", ident], check=True, stdout=subprocess.DEVNULL)


def wait_ready(rpc, container_id):
    for _ in range(100):
        try:
            return rpc("eth_chainId")
        except (URLError, ConnectionError):
            check(output(["docker", "inspect", "-f", "{{.State.Running}}", container_id]) == "true",
                  "local RPC service exited during startup")
            time.sleep(0.2)
    raise RuntimeError("local RPC service startup timed out")


def endpoint(container_id, port):
    address = output(["docker", "port", container_id, f"{port}/tcp"])
    check(address.startswith("127.0.0.1:"), "local service must bind loopback")
    return client("http://" + address)


@contextmanager
def chain():
    with container("-p", "127.0.0.1::8545", "-p", "127.0.0.1::4337", "--entrypoint", "anvil",
                   FOUNDRY, "--host", "0.0.0.0", "--hardfork", "prague", "--steps-tracing", "--silent") as ident:
        rpc = endpoint(ident, 8545)
        wait_ready(rpc, ident)
        yield ident, rpc


def install_helpers(rpc, image):
    # Use the artifacts shipped with the same Alto image that will perform validation.
    names = {"pimlico-simulation-contract": "PimlicoSimulations.sol/PimlicoSimulations",
             "entrypoint-simulation-contract-v9": "EntryPointSimulations.sol/EntryPointSimulations09"}
    result = {}
    for creator, (key, name) in zip(rpc("eth_accounts")[5:7], names.items()):
        script = 'console.log(require("/app/src/contracts/" + process.argv[1] + ".json").bytecode.object)'
        init = output(["docker", "run", "--rm", "--network", "none", "--entrypoint", "node", image,
                       "-e", script, name])
        result[key] = install_fixture(rpc, creator, init)
    return result


@contextmanager
def strict_alto(directory, chain_id, rpc, entrypoint):
    iid = directory / "alto-image-id"
    subprocess.run(["docker", "build", "--load", "--iidfile", iid, ROOT / "ops/alto"], check=True)
    image = iid.read_text().strip()
    helpers = install_helpers(rpc, image)
    executor = json.loads(output(["cast", "wallet", "new", "--json"]))["data"][0]
    rpc("anvil_setBalance", executor["address"], hex(3 * 10**18))
    config = {"network-name": "equalflow-local", "rpc-url": "http://127.0.0.1:8545", "port": 4337,
              "entrypoints": entrypoint, "executor-private-keys": executor["private_key"],
              "safe-mode": True, "dangerous-skip-user-operation-validation": False,
              "deploy-simulations-contract": False, "refilling-wallets": False, "log-level": "warn", "max-bundle-wait": 1, "max-bundle-size": 1, **helpers}
    path = directory / "alto.json"
    with open(os.open(path, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600), "w") as f:
        json.dump(config, f)
    with container("--network", "container:" + chain_id, "--mount", f"type=bind,src={path},dst=/config.json,readonly",
                   "--entrypoint", "node", image, "/app/src/esm/cli/alto.js", "run", "--config", "/config.json") as ident:
        bundler = endpoint(chain_id, 4337)
        check(wait_ready(bundler, ident) == rpc("eth_chainId"), "bundler chain ID mismatch")
        check([a.lower() for a in bundler("eth_supportedEntryPoints")] == [entrypoint.lower()],
              "incorrect supported EntryPoint")
        yield bundler, executor["address"]
