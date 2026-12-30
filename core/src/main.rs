#![forbid(unsafe_code)]

use std::{
    env,
    ffi::OsStr,
    fs::File,
    io::{self, Read, Write},
    process::ExitCode,
};

use equalflow_core::{
    COMMITMENT_DOMAIN, ENTRY_POINT_V08, Error, ErrorCode, MAX_ALLOWANCE_OBSERVATIONS,
    MAX_USER_OPERATION_BYTES, Plan, PlanRequest, ProofKind, SCHEMA_VERSION, TransferAdapter,
    TransferIntent, inspect, plan,
};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

const MAX_JSON_BYTES: u64 = 1024 * 1024;

fn main() -> ExitCode {
    let args: Vec<_> = env::args_os().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            let _ = write_json(io::stderr().lock(), &json!({ "error": error }));
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[std::ffi::OsString]) -> Result<(), Error> {
    let stdout = io::stdout().lock();
    match args.first().and_then(|argument| argument.to_str()) {
        Some("capabilities") if args.len() == 1 => write_json(stdout, &capabilities()),
        Some("plan") if args.len() == 2 => {
            let request: PlanRequest<TransferIntent> = read_json(&args[1])?;
            write_json(stdout, &plan(&TransferAdapter, request)?)
        }
        Some("inspect") if args.len() == 2 => {
            let saved: Plan<TransferIntent> = read_json(&args[1])?;
            inspect(&TransferAdapter, &saved)?;
            write_json(
                stdout,
                &json!({
                    "schema_version": SCHEMA_VERSION,
                    "valid": true,
                    "commitment": saved.commitment,
                }),
            )
        }
        _ => Err(Error::new(
            ErrorCode::Usage,
            "use equalflow capabilities, equalflow plan <file|-> or equalflow inspect <file|->",
        )),
    }
}

fn capabilities() -> Value {
    let profiles = [
        ProofKind::LeanSphincs5646,
        ProofKind::LeanSphincs6772Model,
        ProofKind::LeanSphincs6772,
    ];
    json!({
        "schema_versions": [SCHEMA_VERSION],
        "commands": ["capabilities", "plan", "inspect"],
        "intent_kinds": ["native_transfer", "erc20_transfer"],
        "mode": "offline_planning",
        "entry_point": { "version": "0.8", "address": ENTRY_POINT_V08 },
        "account_methods": ["execute(address,uint256,bytes)", "executeBatch((address,uint256,bytes)[])"],
        "max_user_operation_bytes": MAX_USER_OPERATION_BYTES,
        "max_allowance_observations": MAX_ALLOWANCE_OBSERVATIONS,
        "commitment": { "algorithm": "sha256", "domain": COMMITMENT_DOMAIN },
        "proof_profiles": profiles.map(|kind| json!({
            "kind": kind,
            "proof_bytes": kind.proof_bytes(),
            "tag_bytes": 1,
            "tag": kind.tag(),
        })),
    })
}

fn read_json<T: DeserializeOwned>(path: &OsStr) -> Result<T, Error> {
    let reader: Box<dyn Read> = if path == "-" {
        Box::new(io::stdin().lock())
    } else {
        Box::new(File::open(path).map_err(io_error)?)
    };

    let mut bytes = Vec::new();
    reader
        .take(MAX_JSON_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(io_error)?;
    if bytes.len() as u64 > MAX_JSON_BYTES {
        return Err(Error::new(
            ErrorCode::InvalidJson,
            "JSON exceeds the 1 MiB input limit",
        ));
    }

    serde_json::from_slice(&bytes).map_err(|error| {
        let category = match error.classify() {
            serde_json::error::Category::Syntax => "invalid JSON syntax",
            serde_json::error::Category::Data => "JSON does not match the requested schema",
            serde_json::error::Category::Eof => "incomplete JSON",
            serde_json::error::Category::Io => "could not read JSON",
        };
        Error::new(
            ErrorCode::InvalidJson,
            format!(
                "{category} at line {}, column {}",
                error.line(),
                error.column()
            ),
        )
    })
}

fn write_json(writer: impl Write, value: &impl Serialize) -> Result<(), Error> {
    let mut writer = writer;
    serde_json::to_writer_pretty(&mut writer, value)
        .map_err(|error| Error::new(ErrorCode::Io, error.to_string()))?;
    writer.write_all(b"\n").map_err(io_error)?;
    writer.flush().map_err(io_error)
}

fn io_error(error: io::Error) -> Error {
    Error::new(ErrorCode::Io, error.to_string())
}
