use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::Path,
    process::{Command, Output},
};
use tempfile::{TempDir, tempdir};

const DIGEST: &str = "0x030a11181f262d343b424950575e656c737a81888f969da4abb2b9c0c7ced5dc";
const HEADER: &[u8] = b"EqualFlow/leanSPHINCS/c4474ed4/v1\n";

fn private_dir() -> TempDir {
    let dir = tempdir().unwrap();
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
    dir
}

fn cli(dir: &Path, args: &[&str], status: i32) -> Output {
    let result = Command::new(env!("CARGO_BIN_EXE_equalflow-pq"))
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap();
    assert_eq!(
        result.status.code(),
        Some(status),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    result
}

fn keygen(dir: &Path, key: &str, public: &str, status: i32) -> Output {
    cli(
        dir,
        &["keygen", "--key", key, "--public-key", public],
        status,
    )
}

fn sign(dir: &Path, digest: &str, status: i32) -> Output {
    cli(
        dir,
        &["sign", "--key", "key", "--digest", digest, "--out", "sig"],
        status,
    )
}

#[test]
fn exact_files_digest_and_exit_codes() {
    let tmp = private_dir();
    let dir = tmp.path();
    let result = keygen(dir, "key", "pub", 0);
    let key = fs::read(dir.join("key")).unwrap();
    assert!(key.starts_with(HEADER));
    assert_eq!(key.len(), HEADER.len() + 32);
    assert_eq!(
        fs::metadata(dir.join("key")).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let seed_hex = hex::encode(&key[HEADER.len()..]);
    assert!(!String::from_utf8_lossy(&result.stdout).contains(&seed_hex));
    assert!(result.stderr.is_empty());
    assert_eq!(fs::metadata(dir.join("pub")).unwrap().len(), 32);
    for bad in [
        &DIGEST[2..],
        &DIGEST[..64],
        &format!("{DIGEST}00"),
        &format!("{}zz", &DIGEST[..64]),
    ] {
        sign(dir, bad, 2);
        assert!(!dir.join("sig").exists());
    }
    sign(dir, DIGEST, 0);
    let signature = fs::read(dir.join("sig")).unwrap();
    assert_eq!(signature.len(), 7740);
    sign(dir, DIGEST, 2);
    assert!(fs::read(dir.join("sig")).unwrap() == signature);
    let verify = |digest: &str, status| {
        cli(
            dir,
            &[
                "verify",
                "--signature",
                "sig",
                "--digest",
                digest,
                "--public-key",
                "pub",
            ],
            status,
        )
    };
    verify(DIGEST, 0);
    verify(&format!("0x{:064x}", 0), 1);
    for len in [7739, 7741] {
        fs::write(dir.join("sig"), vec![0; len]).unwrap();
        verify(DIGEST, 2);
    }
}

#[test]
fn rejects_unsafe_keys_and_preserves_existing_outputs() {
    let tmp = private_dir();
    let dir = tmp.path();
    keygen(dir, "key", "pub", 0);
    let key = fs::read(dir.join("key")).unwrap();
    let seed_hex = hex::encode(&key[HEADER.len()..]);
    keygen(dir, "unused", "./unused", 2);
    keygen(dir, "key", "unused", 2);
    keygen(dir, "unused", "pub", 2);
    assert!(!dir.join("unused").exists());
    assert!(fs::read(dir.join("key")).unwrap() == key);
    fs::rename(dir.join("key"), dir.join("original")).unwrap();
    symlink("original", dir.join("key")).unwrap();
    sign(dir, DIGEST, 2);
    fs::remove_file(dir.join("key")).unwrap();
    fs::rename(dir.join("original"), dir.join("key")).unwrap();
    fs::set_permissions(dir.join("key"), fs::Permissions::from_mode(0o644)).unwrap();
    sign(dir, DIGEST, 2);
    fs::set_permissions(dir.join("key"), fs::Permissions::from_mode(0o600)).unwrap();
    fs::set_permissions(dir, fs::Permissions::from_mode(0o755)).unwrap();
    sign(dir, DIGEST, 2);
    keygen(dir, "new", "new.pub", 2);
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).unwrap();
    for malformed in [
        key[1..].to_vec(),
        key[..key.len() - 1].to_vec(),
        [key.as_slice(), &[0]].concat(),
    ] {
        fs::write(dir.join("key"), malformed).unwrap();
        let result = sign(dir, DIGEST, 2);
        assert!(result.stdout.is_empty());
        assert!(!String::from_utf8_lossy(&result.stderr).contains(&seed_hex));
    }
    assert!(!dir.join("sig").exists());
    assert_eq!(fs::read_dir(dir).unwrap().count(), 2);
}

#[test]
fn restrictive_umask_still_produces_readable_private_files() {
    let tmp = private_dir();
    let status = Command::new("sh")
        .args([
            "-c",
            r#"umask 0777; exec "$0" keygen --key key --public-key pub"#,
            env!("CARGO_BIN_EXE_equalflow-pq"),
        ])
        .current_dir(tmp.path())
        .status()
        .unwrap();
    assert!(status.success());
    for name in ["key", "pub"] {
        assert_eq!(
            fs::metadata(tmp.path().join(name))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
    }
    sign(tmp.path(), DIGEST, 0);
}

#[test]
fn concurrent_keygen_keeps_the_winning_public_key() {
    let tmp = private_dir();
    let spawn = |name: &str| {
        Command::new(env!("CARGO_BIN_EXE_equalflow-pq"))
            .current_dir(tmp.path())
            .args(["keygen", "--key", "key", "--public-key", name])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap()
    };
    let mut a = spawn("a");
    let mut b = spawn("b");
    let (winner, loser) = match (a.wait().unwrap().code(), b.wait().unwrap().code()) {
        (Some(0), Some(2)) => ("a", "b"),
        (Some(2), Some(0)) => ("b", "a"),
        codes => panic!("unexpected keygen statuses {codes:?}"),
    };
    assert!(!tmp.path().join(loser).exists());
    sign(tmp.path(), DIGEST, 0);
    cli(
        tmp.path(),
        &[
            "verify",
            "--public-key",
            winner,
            "--digest",
            DIGEST,
            "--signature",
            "sig",
        ],
        0,
    );
}
