"""Deployment safety gates must stop before any transaction is sent."""

from argparse import Namespace
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
import ethlabs_testnet_deploy as deploy


class DeploymentSafetyTest(unittest.TestCase):
    def arguments(self, path, **changes):
        values = {"output": path, "rpc": "http://127.0.0.1:8545",
                  "local_unlocked": "0x" + "11" * 20, "account": None,
                  "entry_point": deploy.ENTRY_POINT,
                  "entry_point_runtime_keccak": "0x" + "22" * 32,
                  "broadcast": True}
        values.update(changes)
        return Namespace(**values)

    def test_existing_journal_prevents_retry(self):
        with TemporaryDirectory() as directory:
            path = Path(directory) / "release.json"
            path.with_suffix(".partial.json").write_text("incomplete")
            with self.assertRaisesRegex(RuntimeError, "partial deployment journal"):
                deploy.run(self.arguments(path))

    def test_unlocked_sender_requires_loopback_rpc(self):
        with TemporaryDirectory() as directory:
            with self.assertRaisesRegex(RuntimeError, "loopback RPC"):
                deploy.run(self.arguments(Path(directory) / "release.json",
                                          rpc="https://rpc.testnet.chain.robinhood.com"))

    def test_wrong_chain_stops_before_build_or_send(self):
        with TemporaryDirectory() as directory, \
             patch.object(deploy, "client", return_value=lambda *_: "0x1"), \
             patch.object(deploy, "build_artifacts") as build, \
             patch.object(deploy, "deploy") as send:
            with self.assertRaisesRegex(RuntimeError, "chain 46630"):
                deploy.run(self.arguments(Path(directory) / "release.json"))
            build.assert_not_called()
            send.assert_not_called()

    def test_noncanonical_entrypoint_stops_before_build_or_send(self):
        with TemporaryDirectory() as directory, \
             patch.object(deploy, "client", return_value=lambda *_: hex(46630)), \
             patch.object(deploy, "build_artifacts") as build, \
             patch.object(deploy, "deploy") as send:
            with self.assertRaisesRegex(RuntimeError, "unexpected EntryPoint"):
                deploy.run(self.arguments(Path(directory) / "release.json",
                                          entry_point="0x" + "11" * 20))
            build.assert_not_called()
            send.assert_not_called()


    def test_keystore_cannot_override_entrypoint_pin(self):
        with TemporaryDirectory() as directory, \
             patch.object(deploy, "client", return_value=lambda *_: hex(46630)), \
             patch.object(deploy, "build_artifacts") as build:
            with self.assertRaisesRegex(RuntimeError, "reviewed Robinhood EntryPoint pin"):
                deploy.run(self.arguments(Path(directory) / "release.json",
                                          local_unlocked=None, account="testnet", broadcast=False))
            build.assert_not_called()

    def test_sender_creator_code_mismatch_stops_before_build(self):
        with TemporaryDirectory() as directory, \
             patch.object(deploy, "client", return_value=lambda *_: hex(46630)), \
             patch.object(deploy, "code_hash", side_effect=[deploy.ROBINHOOD_ENTRY_POINT_HASH, "0x0"]), \
             patch.object(deploy, "view", return_value="0x" + "00" * 12 + deploy.SENDER_CREATOR[2:]), \
             patch.object(deploy, "build_artifacts") as build:
            with self.assertRaisesRegex(RuntimeError, "SenderCreator runtime differs"):
                deploy.run(self.arguments(Path(directory) / "release.json", entry_point_runtime_keccak=None))
            build.assert_not_called()


if __name__ == "__main__":
    unittest.main()
