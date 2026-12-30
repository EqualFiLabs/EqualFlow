use std::{
    io::Write,
    path::Path,
    process::{Command, Output, Stdio},
};

use equalflow_core::MAX_ALLOWANCE_OBSERVATIONS;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const NATIVE: &str = include_str!("../examples/native-transfer.json");
const GOLDEN: &str = include_str!("../examples/native-transfer.plan.json");

fn cli(args: &[&str], stdin: Option<&[u8]>) -> Output {
    let mut process = Command::new(env!("CARGO_BIN_EXE_equalflow"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    if let Some(input) = stdin {
        process.stdin.take().unwrap().write_all(input).unwrap();
    }
    process.wait_with_output().unwrap()
}

fn response(output: &Output) -> Value {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stderr.is_empty());
    serde_json::from_slice(&output.stdout).unwrap()
}

fn failure(output: &Output) -> Value {
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    serde_json::from_slice::<Value>(&output.stderr).unwrap()["error"].clone()
}

#[test]
fn capabilities_pin_schema_limits_and_proof_profiles() {
    let output = cli(&["capabilities"], None);
    let value = response(&output);
    assert_eq!(value["schema_versions"], json!([1]));
    assert_eq!(value["entry_point"]["version"], "0.8");
    assert_eq!(value["max_user_operation_bytes"], 8_192);
    assert_eq!(
        value["max_allowance_observations"],
        MAX_ALLOWANCE_OBSERVATIONS
    );
    assert_eq!(
        value["proof_profiles"],
        json!([
            { "kind": "lean_sphincs_5646", "proof_bytes": 5646, "tag_bytes": 1, "tag": 0 },
            { "kind": "lean_sphincs_6772_model", "proof_bytes": 6772, "tag_bytes": 1, "tag": 0 },
            { "kind": "lean_sphincs_6772", "proof_bytes": 6772, "tag_bytes": 1, "tag": 0 }
        ])
    );
}

#[test]
fn plans_are_reproducible_from_files_or_stdin_and_inspect_accepts_the_golden() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let native_path = manifest.join("examples/native-transfer.json");
    let generated = cli(&["plan", native_path.to_str().unwrap()], None);
    let result = response(&generated);
    assert_eq!(generated.stdout, GOLDEN.as_bytes());

    let normalized = serde_json::to_vec(&serde_json::from_str::<Value>(NATIVE).unwrap()).unwrap();
    let from_stdin = cli(&["plan", "-"], Some(&normalized));
    assert_eq!(response(&from_stdin), result);
    assert_eq!(from_stdin.stdout, generated.stdout);

    let golden_path = manifest.join("examples/native-transfer.plan.json");
    let inspected = cli(&["inspect", golden_path.to_str().unwrap()], None);
    assert_eq!(
        response(&inspected),
        json!({
            "valid": true, "schema_version": 1, "commitment": result["commitment"],
        })
    );
}

#[test]
fn inspection_rejects_tampered_requests_envelopes_and_commitments() {
    let original: Value = serde_json::from_str(GOLDEN).unwrap();
    for (field, changed) in [
        ("/plan/request/intent/amount", json!("1000000000000001")),
        (
            "/plan/steps/0/envelope/packed_user_operation_bytes",
            json!(1),
        ),
        (
            "/commitment",
            json!("0x1111111111111111111111111111111111111111111111111111111111111111"),
        ),
    ] {
        let mut tampered = original.clone();
        *tampered.pointer_mut(field).unwrap() = changed;
        let output = cli(
            &["inspect", "-"],
            Some(&serde_json::to_vec(&tampered).unwrap()),
        );
        assert_eq!(failure(&output)["code"], "inconsistent_plan");
    }

    let mut tampered = original.clone();
    tampered["plan"]["steps"][0]["envelope"]["packed_user_operation_bytes"] = json!(0);
    let mut message = b"EqualFlow/Core/Plan/v1\0".to_vec();
    message.extend(serde_json::to_vec(&tampered["plan"]).unwrap());
    tampered["commitment"] = json!(format!("0x{}", hex::encode(Sha256::digest(message))));
    let output = cli(
        &["inspect", "-"],
        Some(&serde_json::to_vec(&tampered).unwrap()),
    );
    assert_eq!(failure(&output)["code"], "inconsistent_plan");
}

#[test]
fn largest_supported_allowance_snapshot_round_trips_in_the_cli() {
    let mut request: Value = serde_json::from_str(NATIVE).unwrap();
    let observations = (1..=MAX_ALLOWANCE_OBSERVATIONS)
        .map(|i| json!({
            "token": format!("0x{i:040x}"),
            "spender": "0x1111111111111111111111111111111111111111",
            "amount": "115792089237316195423570985008687907853269984665640564039457584007913129639935",
        }))
        .collect();
    request["snapshot"]["allowances"] = Value::Array(observations);
    let emitted = cli(&["plan", "-"], Some(&serde_json::to_vec(&request).unwrap()));
    assert_eq!(response(&emitted)["plan"]["request"], request);
    let inspected = cli(&["inspect", "-"], Some(&emitted.stdout));
    assert_eq!(response(&inspected)["valid"], true);

    let extra = json!({
        "token": "0xffffffffffffffffffffffffffffffffffffffff",
        "spender": "0x1111111111111111111111111111111111111111",
        "amount": "0",
    });
    request["snapshot"]["allowances"]
        .as_array_mut()
        .unwrap()
        .push(extra);
    let output = cli(&["plan", "-"], Some(&serde_json::to_vec(&request).unwrap()));
    assert_eq!(failure(&output)["code"], "invalid_snapshot");
}

#[test]
fn cli_errors_use_stable_codes_and_omit_unrecognized_input() {
    let output = cli(&["plan", "-"], Some(b"{"));
    assert_eq!(failure(&output)["code"], "invalid_json");
    assert_eq!(failure(&cli(&["plan"], None))["code"], "usage");

    let input = NATIVE.replace("native_transfer", "arbitrary_unknown_value");
    let output = cli(&["plan", "-"], Some(input.as_bytes()));
    let error = failure(&output);
    assert_eq!(error["code"], "invalid_json");
    assert!(error["message"].as_str().unwrap().contains("line"));
    assert!(!String::from_utf8_lossy(&output.stderr).contains("arbitrary_unknown_value"));

    let input = NATIVE.replace(r#""schema_version": 1"#, r#""schema_version": 2"#);
    let output = cli(&["plan", "-"], Some(input.as_bytes()));
    assert_eq!(failure(&output)["code"], "unsupported_version");
}
