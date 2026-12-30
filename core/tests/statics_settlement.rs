#[cfg(feature = "statics-fork")]
#[test]
fn statics_settlement_pinned_robinhood_fork() {
    use std::{env, fs, path::Path, process::Command};

    use equalflow_core::statics::CONTRACT_REVISION;

    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let endpoint = env::var("ROBINHOOD_MAINNET")
        .expect("statics-fork requires the configured Robinhood mainnet archive endpoint");
    assert!(
        !endpoint.is_empty(),
        "configured Robinhood endpoint is empty"
    );
    let storage = root.join("target/statics-m3");
    fs::create_dir_all(&storage).unwrap();
    let lock = fs::File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .open(storage.join("fork.lock"))
        .unwrap();
    lock.lock().unwrap();
    let checkout = storage.join("contracts");
    let expected = checkout.join(".git");
    if !expected.exists() {
        run(
            Command::new("git")
                .args([
                    "clone",
                    "--no-checkout",
                    "https://github.com/EqualFiLabs/statics.git",
                ])
                .arg(&checkout),
            &endpoint,
        );
        run(
            Command::new("git").current_dir(&checkout).args([
                "checkout",
                "--detach",
                CONTRACT_REVISION,
            ]),
            &endpoint,
        );
    }
    let head = run(
        Command::new("git")
            .current_dir(&checkout)
            .args(["rev-parse", "HEAD"]),
        &endpoint,
    );
    assert_eq!(head.trim(), CONTRACT_REVISION, "wrong Statics source pin");
    run(
        Command::new("git")
            .current_dir(&checkout)
            .args(["diff", "--exit-code", "HEAD", "--"]),
        &endpoint,
    );
    run(
        Command::new("git").current_dir(&checkout).args([
            "submodule",
            "update",
            "--init",
            "--recursive",
            "--depth",
            "1",
            "--",
            "lib/createx",
            "lib/forge-std",
            "lib/openzeppelin-contracts",
            "lib/openzeppelin-contracts-upgradeable",
            "lib/v4-periphery",
        ]),
        &endpoint,
    );
    let fixture = checkout.join("test/equalflow/EqualFlowFork.t.sol");
    fs::create_dir_all(fixture.parent().unwrap()).unwrap();
    fs::create_dir_all(checkout.join(".tooling/basket-conversion")).unwrap();
    fs::copy(
        root.join("tests/fixtures/statics/EqualFlowFork.t.sol"),
        fixture,
    )
    .unwrap();
    let forge = || {
        let mut command = Command::new("forge");
        command.env_clear();
        for key in [
            "PATH",
            "HOME",
            "SVM_HOME",
            "XDG_CACHE_HOME",
            "SSL_CERT_FILE",
            "SSL_CERT_DIR",
        ] {
            if let Some(value) = env::var_os(key) {
                command.env(key, value);
            }
        }
        command
    };
    let version = run(forge().arg("--version"), &endpoint);
    assert!(
        version.starts_with("forge Version: 1.9.0\n"),
        "fork fixture requires Foundry v1.9.0"
    );
    let output = run(
        forge()
            .current_dir(&checkout)
            .env("STATICS_ROBINHOOD_RPC", &endpoint)
            .env(
                "STATICS_FORK_BRIDGE",
                env!("CARGO_BIN_EXE_statics-fork-bridge"),
            )
            .env("FOUNDRY_PROFILE", "default")
            .env("FOUNDRY_TEST", "test/equalflow")
            .env("FOUNDRY_BYTECODE_HASH", "ipfs")
            .env("FOUNDRY_CBOR_METADATA", "true")
            .args([
                "test",
                "--ffi",
                "--threads",
                "1",
                "--match-path",
                "test/equalflow/EqualFlowFork.t.sol",
                "-vv",
            ]),
        &endpoint,
    );
    assert!(output.contains("2 passed; 0 failed; 0 skipped"), "{output}");
    assert!(
        output.contains("[PASS] testStaticsSettlement5646()"),
        "{output}"
    );
    assert!(
        output.contains("[PASS] testStaticsSettlement6772()"),
        "{output}"
    );
    println!("{output}");
}

#[cfg(feature = "statics-fork")]
fn run(command: &mut std::process::Command, endpoint: &str) -> String {
    let output = command
        .output()
        .expect("could not start Statics fixture command");
    let abridge = |raw: &[u8]| {
        let mut safe = String::from_utf8_lossy(raw).replace(endpoint, "[RPC]");
        if let Some((_, location)) = endpoint.split_once("://") {
            for fragment in location
                .split(['/', '@', '?', '#', '&', '='])
                .filter(|part| part.len() > 3)
            {
                safe = safe.replace(fragment, "[RPC]");
            }
        }
        safe
    };
    let stdout = abridge(&output.stdout);
    let stderr = abridge(&output.stderr);
    assert!(
        output.status.success(),
        "fixture command failed\n{stdout}\n{stderr}"
    );
    stdout
}
