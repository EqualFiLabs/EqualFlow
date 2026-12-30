"""Build and verify pinned, metadata-bearing artifacts for the PQ interop smoke."""

from hashlib import sha256
import io
import json
import os
from pathlib import Path
import platform
import shutil
import subprocess
import tarfile
from urllib.request import Request, urlopen

from pq_common import FOUNDRY_COMMIT, ROOT, check, output

PROJECT = ROOT / "integrations/pq-interop"
ETHLABS = ROOT / "integrations/ethlabs/pqai"
RAW = "https://raw.githubusercontent.com"
ARTIFACTS = {
    "LeanSphincs": "LeanSphincs.sol",
    "FrameOps": "FrameOps.sol",
    "SimpleSphincsAccountFactory": "SimpleSphincsAccountFactory.sol",
    "SimpleSphincsAccount": "SimpleSphincsAccount.sol",
    "ERC1967Proxy": "ERC1967Proxy.sol",
}


def fetch(url):
    request = Request(url, headers={"User-Agent": "EqualFlow-pq-interop/1.0"})
    with urlopen(request, timeout=60) as response:
        return response.read()


def require_sha256(data, digest, label):
    check(sha256(data).hexdigest() == digest, f"SHA-256 mismatch for {label}")
    return data


def extract_git(repo, revision, paths, dest):
    actual = output(["git", "rev-parse", "HEAD"], cwd=repo)
    check(actual == revision, f"initialize the pinned {repo.name} submodule")
    archive = subprocess.check_output(["git", "archive", revision, *paths], cwd=repo)
    dest.mkdir(parents=True, exist_ok=True)
    with tarfile.open(fileobj=io.BytesIO(archive)) as tar:
        tar.extractall(dest, filter="data")


def trailer(code):
    """Read the Solidity CBOR IPFS commitment from bytecode, including length."""
    raw = bytes.fromhex(code.removeprefix("0x"))
    length = int.from_bytes(raw[-2:], "big")
    suffix = raw[-length - 2:]
    check(length == 51 and suffix.startswith(bytes.fromhex("a2646970667358221220"))
          and suffix[-11:-2].startswith(bytes.fromhex("64736f6c6343")), "missing IPFS/CBOR metadata")
    return suffix.hex()


def build_contracts(profile, work, *, core_execution=False):
    check(platform.system() == "Linux" and platform.machine() == "x86_64",
          "the pinned interop compiler and execution stack require Linux x86_64")
    for tool in ("cast", "forge"):
        check(FOUNDRY_COMMIT in output([tool, "--version"]), "install Foundry v1.9.0")
    compiler = work / "solc"
    release = profile["solc"]["release"]
    compiler.write_bytes(require_sha256(fetch(f"https://binaries.soliditylang.org/linux-amd64/{release}"),
                                        profile["solc"]["sha256"], "solc"))
    compiler.chmod(0o700)
    check(release.split("-v", 1)[1] in output([compiler, "--version"]), "incorrect solc version")

    fixture = profile["ethlabsRevision"]
    extract_git(ETHLABS, fixture, [
        "src/LeanSphincsSimpleAccount.sol", "src/LeanSphincsFrameAccount.sol",
        "src/SimpleSphincsAccount.sol", "src/SimpleSphincsAccountFactory.sol", "src/frame/FrameOps.sol",
    ], work)
    for dependency in ("account-abstraction", "openzeppelin-contracts"):
        path = f"lib/{dependency}"
        revision = output(["git", "rev-parse", f"{fixture}:{path}"], cwd=ETHLABS)
        extract_git(ETHLABS / path, revision, ["contracts"], work / path)
    patch_env = dict(os.environ, GIT_CEILING_DIRECTORIES=str(work.parent))
    subprocess.run(["git", "apply", "--check", PROJECT / "contracts/ethlabs-5646.patch"],
                   cwd=work, env=patch_env, check=True)
    subprocess.run(["git", "apply", PROJECT / "contracts/ethlabs-5646.patch"],
                   cwd=work, env=patch_env, check=True)
    if profile["proofBytes"] == 6772:
        adapt_6772(work)
    upstream = profile["leanSphincsRevision"]
    verifier = f"{RAW}/ethereum/lean-sphincs/{upstream}/evm/src/LeanSphincs.sol"
    (work / "src/LeanSphincs.sol").write_bytes(require_sha256(fetch(verifier), profile["verifierSha256"], "verifier"))
    shutil.copyfile(PROJECT / "contracts/foundry.toml", work / "foundry.toml")
    (work / "test").mkdir()
    shutil.copyfile(ROOT / "smart-contracts/test/fixtures/PqInteropAccount.t.sol.in",
                    work / "test/PqInteropAccount.t.sol")
    artifacts_to_build = dict(ARTIFACTS)
    if core_execution:
        shutil.copyfile(ROOT / "smart-contracts/test/fixtures/CoreExecutionFixtures.sol.in",
                        work / "src/CoreExecutionFixtures.sol")
        for contract in ("CoreExecutionReceiver", "CoreExecutionToken"):
            artifacts_to_build[contract] = "CoreExecutionFixtures.sol"
    # Ignore inherited Foundry overrides so the retained input defines the build.
    env = {k: v for k, v in os.environ.items() if not k.startswith(("FOUNDRY_", "DAPP_"))}
    env["FOUNDRY_CONFIG"] = str(work / "foundry.toml")
    subprocess.run(["forge", "test", "--match-contract", "PqInteropAccountTest",
                    "--use", compiler, "--no-cache", "--offline", "--root", work],
                   cwd=work, env=env, check=True)
    info, = (work / "out/build-info").glob("*.json")
    build = json.loads(info.read_text())
    standard = {key: build["input"][key] for key in ("language", "settings", "sources")}
    settings = standard["settings"]
    check(build["solcVersion"] == "0.8.39" and settings["metadata"]["bytecodeHash"] == "ipfs"
          and settings["metadata"]["appendCBOR"] is True and settings["viaIR"] is True
          and settings["evmVersion"] == "prague" and settings["optimizer"] == {"enabled": True, "runs": 200},
          "unexpected Standard JSON compiler settings")
    standard_path = work / "standard.json"
    standard_path.write_text(json.dumps(standard, indent=2) + "\n")
    replay = json.loads(output([compiler, "--standard-json"], input=standard_path.read_text(), cwd=work))
    check(not any(error["severity"] == "error" for error in replay.get("errors", [])), "solc replay failed")
    artifacts = {}
    for contract, filename in artifacts_to_build.items():
        artifact = json.loads((work / "out" / filename / f"{contract}.json").read_text())
        source = next(iter(artifact["metadata"]["settings"]["compilationTarget"]))
        compiled = replay["contracts"][source][contract]
        creation = artifact["bytecode"]["object"]
        runtime = artifact["deployedBytecode"]["object"]
        check(compiled["evm"]["bytecode"]["object"] == creation[2:]
              and compiled["evm"]["deployedBytecode"]["object"] == runtime[2:]
              and compiled["metadata"] == artifact["rawMetadata"], f"Standard JSON mismatch for {contract}")
        commitment = trailer(runtime)
        check(commitment in creation, f"creation bytes lack the runtime IPFS commitment for {contract}")
        artifacts[contract] = (creation, commitment)
    return artifacts


def build_signer(profile):
    suffix = "-6772" if profile["proofBytes"] == 6772 else ""
    signer = PROJECT / ("signer" + suffix)
    lock = (signer / "Cargo.lock").read_text()
    check(f"#{profile['leanVMRevision']}\"" in lock, "Rust signer lock does not match profile revision")
    subprocess.run(["cargo", "test", "--locked", "--release"], cwd=signer, check=True)
    subprocess.run(["cargo", "build", "--locked", "--release"], cwd=signer, check=True)
    return signer / ("target/release/equalflow-interop-signer" + suffix)


def adapt_6772(work):
    """Apply only the width changes to the separately built 6772 release."""
    changes = {
        "LeanSphincsSimpleAccount.sol": [
            ("36-byte key", "40-byte key", 1),
            ("18-byte public", "20-byte public", 1),
            ("5,646-byte", "6,772-byte", 1),
            ("5646;", "6772;", 1),
            ("uint112(uint256(", "uint96(uint256(", 2),
            ("four-zero-byte", "eight-zero-byte", 1),
        ],
        "SimpleSphincsAccountFactory.sol": [
            ("uint112(uint256(", "uint96(uint256(", 2),
        ],
    }
    for name, replacements in changes.items():
        path = work / "src" / name
        source = path.read_text()
        for before, after, count in replacements:
            check(source.count(before) == count, f"unexpected 6772 account adaptation in {name}")
            source = source.replace(before, after)
        path.write_text(source)
