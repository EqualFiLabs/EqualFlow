"""Stock Rundler on the disposable execution client's shared network."""

from contextlib import contextmanager
import json
import os

from alto_local import container, endpoint, wait_ready
from pq_common import check, mined_receipt, output

RUNDLER = "alchemyplatform/rundler@sha256:ffdc5fca2d5566152af6fe96f88c50a4cf22ce88852bb626c591d3e8ea426178"


@contextmanager
def stock_rundler(directory, chain_container, rpc, version, entrypoint, fund_from=None):
    chain_id = rpc("eth_chainId")
    check(chain_id == "0x7a69", "expected the disposable chain")
    wallet = json.loads(output(["cast", "wallet", "new", "--json"]))["data"][0]
    if fund_from is None:
        rpc("anvil_setBalance", wallet["address"], hex(3 * 10**18))
    else:
        tx = rpc("eth_sendTransaction", {"from": fund_from, "to": wallet["address"], "value": hex(3 * 10**18)})
        check(int(mined_receipt(rpc, tx)["status"], 16) == 1, "failed to fund local bundler executor")
    # Docker reads an owner-only file, and the caller disposes of the directory.
    env = directory / "rundler.env"
    with open(os.open(env, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600), "w") as file:
        file.write("SIGNER_PRIVATE_KEYS=" + wallet["private_key"] + "\n")
    with container("--network", "container:" + chain_container, "--env-file", str(env),
                   "-e", "CHAIN_ID=" + str(int(chain_id, 16)), RUNDLER, "node",
                   "--network", "dev", "--node_http", "http://127.0.0.1:8545",
                   "--rpc.port", "4337", "--enabled_entry_points", version) as node:
        bundler = endpoint(chain_container, 4337)
        check(wait_ready(bundler, node) == chain_id, "unexpected bundler chain ID")
        supported = bundler("eth_supportedEntryPoints")
        check([str(address).lower() for address in supported] == [entrypoint.lower()],
              "unexpected supported EntryPoints")
        yield bundler, wallet["address"]
