"""Fail-closed checks for the public Ethlabs release record."""

import sys
from pathlib import Path
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
import ethlabs_release_verify as release


def address(byte):
    return "0x" + byte * 40


def word(value):
    return "0x" + value[2:].rjust(64, "0")


class ReleaseTest(unittest.TestCase):
    def setUp(self):
        self.entry = release.ENTRY_POINT
        self.sender = address("2")
        self.proof = address("3")
        self.ecdsa = address("4")
        self.frame = address("5")
        self.factory = address("6")
        self.implementation = address("7")
        self.wallet = address("8")
        self.owner = "0x" + "ab" * 32
        self.hashes = {a: "0x" + c * 64 for a, c in (
            (self.entry, "1"), (self.sender, "2"), (self.proof, "3"),
            (self.ecdsa, "4"), (self.frame, "5"), (self.factory, "6"),
            (self.implementation, "7"), (self.wallet, "8"))}
        records = {}
        for number, (name, addr) in enumerate((
            ("proofVerifier", self.proof), ("ecdsaVerifier", self.ecdsa),
            ("frameHelper", self.frame), ("factory", self.factory)), 1):
            records[name] = {"address": addr, "runtimeKeccak": self.hashes[addr],
                             "transactionHash": "0x" + str(number) * 64, "blockNumber": 1}
        self.manifest = {"profile": "ethlabs-prague-v1", "chainId": 46630,
                         "upstreamCommit": release.UPSTREAM_COMMIT,
                         "entryPoint": self.entry, "entryPointRuntimeKeccak": self.hashes[self.entry],
                         "senderCreator": self.sender,
                         "senderCreatorRuntimeKeccak": self.hashes[self.sender],
                         "implementation": {"address": self.implementation,
                                            "transactionHash": records["factory"]["transactionHash"],
                                            "blockNumber": 1},
                         "implementationRuntimeKeccak": self.hashes[self.implementation],
                         "proxyRuntimeKeccak": self.hashes[self.wallet], **records}
        self.views = {
            (self.entry, "senderCreator()"): word(self.sender),
            (self.factory, "senderCreator()"): word(self.sender),
            (self.factory, "accountImplementation()"): word(self.implementation),
            (self.implementation, "entryPoint()"): word(self.entry),
            (self.implementation, "frameVerifyHelper()"): word(self.frame),
            (self.implementation, "proofVerifier()"): word(self.proof),
            (self.implementation, "ecdsaVerifier()"): word(self.ecdsa),
            (self.wallet, "owner()"): self.owner,
            (self.wallet, "recoveryKey()"): word(release.ZERO_ADDRESS),
        }
        self.receipts = {record["transactionHash"]: {
            "status": "0x1", "contractAddress": record["address"], "blockNumber": "0x1"}
            for record in records.values()}
        self.blocks = []

    def rpc(self, method, *params):
        if method == "eth_chainId":
            return hex(46630)
        if method == "eth_blockNumber":
            return "0x2"
        if method == "eth_getBlockByNumber":
            return {"hash": "0x" + "aa" * 32}
        if method == "eth_getTransactionReceipt":
            return self.receipts.get(params[0])
        if method == "eth_getStorageAt":
            self.blocks.append(params[-1])
            return word(self.implementation)
        raise AssertionError(method)

    def verify(self, wallet=True):
        def hashed(_rpc, address, block):
            self.blocks.append(block)
            return self.hashes[address]

        def viewed(_rpc, address, signature, block):
            self.blocks.append(block)
            return self.views[(address, signature)]

        with patch.object(release, "code_hash", side_effect=hashed), \
             patch.object(release, "view", side_effect=viewed):
            return release.verify_release(self.rpc, self.manifest,
                                          self.wallet if wallet else None,
                                          self.owner if wallet else None)

    def test_valid_release_and_wallet_use_one_snapshot(self):
        self.assertTrue(self.verify()["verified"])
        self.assertEqual(set(self.blocks), {"0x2"})

    def test_wrong_code_is_rejected(self):
        self.manifest["factory"]["runtimeKeccak"] = "0x" + "ff" * 32
        with self.assertRaisesRegex(RuntimeError, "factory code mismatch"):
            self.verify()

    def test_wrong_implementation_link_is_rejected(self):
        self.views[(self.factory, "accountImplementation()")] = word(address("9"))
        with self.assertRaisesRegex(RuntimeError, "factory implementation mismatch"):
            self.verify()

    def test_missing_or_reverted_receipt_is_rejected(self):
        self.receipts[self.manifest["factory"]["transactionHash"]]["status"] = "0x0"
        with self.assertRaisesRegex(RuntimeError, "factory deployment receipt"):
            self.verify()

    def test_wrong_owner_or_recovery_is_rejected(self):
        self.views[(self.wallet, "owner()")] = "0x" + "cd" * 32
        with self.assertRaisesRegex(RuntimeError, "wallet current owner mismatch"):
            self.verify()
        self.views[(self.wallet, "owner()")] = self.owner
        self.views[(self.wallet, "recoveryKey()")] = word(address("9"))
        with self.assertRaisesRegex(RuntimeError, "wallet recovery key mismatch"):
            self.verify()

    def test_wrong_chain_is_rejected(self):
        self.manifest["chainId"] = 31337
        with self.assertRaisesRegex(RuntimeError, "expected Robinhood testnet"):
            self.verify(wallet=False)

    def test_wrong_upstream_source_is_rejected(self):
        self.manifest["upstreamCommit"] = "0" * 40
        with self.assertRaisesRegex(RuntimeError, "expected Robinhood testnet"):
            self.verify(wallet=False)


if __name__ == "__main__":
    unittest.main()
