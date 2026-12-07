mod files;

use clap::{Parser, Subcommand};
use equalflow_pq::{MESSAGE_LEN, SECRET_KEY_LEN, public_key, sign, verify};
use std::{error::Error, path::PathBuf, process::ExitCode, time::Instant};
use zeroize::Zeroizing;

#[derive(Parser)]
#[command(
    version,
    about = "Sign an exact 32-byte digest under the c4474ed4 leanSPHINCS profile"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Generate a disposable plaintext key in an owner-only (0700) directory.
    Keygen {
        #[arg(long)]
        key: PathBuf,
        #[arg(long)]
        public_key: PathBuf,
    },
    /// Sign 0x followed by 64 hex digits. Write 7,740 raw bytes.
    Sign {
        #[arg(long)]
        key: PathBuf,
        #[arg(long)]
        digest: String,
        #[arg(long)]
        out: PathBuf,
    },
    /// Verify a raw public key and signature. Exit 0 valid, 1 invalid, 2 input error.
    Verify {
        #[arg(long)]
        public_key: PathBuf,
        #[arg(long)]
        digest: String,
        #[arg(long)]
        signature: PathBuf,
    },
}

fn digest_bytes(digest: &str) -> Result<[u8; MESSAGE_LEN], &'static str> {
    let error = "digest must be 0x followed by exactly 64 hexadecimal digits";
    let mut bytes = [0; MESSAGE_LEN];
    hex::decode_to_slice(digest.strip_prefix("0x").ok_or(error)?, &mut bytes).map_err(|_| error)?;
    Ok(bytes)
}

fn run(command: Command) -> Result<ExitCode, Box<dyn Error>> {
    match command {
        Command::Keygen {
            key,
            public_key: output,
        } => {
            let mut seed = Zeroizing::new([0; SECRET_KEY_LEN]);
            getrandom::fill(seed.as_mut())?;
            let start = Instant::now();
            let pk = public_key(&seed);
            let elapsed = start.elapsed();
            files::write_keypair(&key, &output, &seed, &pk)?;
            println!("keygen_ms={:.3}", elapsed.as_secs_f64() * 1000.0);
        }
        Command::Sign { key, digest, out } => {
            let digest = digest_bytes(&digest)?;
            let seed = files::read_seed(&key)?;
            let start = Instant::now();
            let signature = sign(&seed, &digest);
            let elapsed = start.elapsed();
            files::write_signature(&out, &signature)?;
            println!("sign_ms={:.3}", elapsed.as_secs_f64() * 1000.0);
        }
        Command::Verify {
            public_key,
            digest,
            signature,
        } => {
            let valid = verify(
                &files::read_public(&public_key)?,
                &digest_bytes(&digest)?,
                &files::read_public(&signature)?,
            );
            println!("{}", if valid { "valid" } else { "invalid" });
            return Ok(ExitCode::from(u8::from(!valid)));
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn main() -> ExitCode {
    match run(Cli::parse().command) {
        Ok(code) => code,
        Err(error) => {
            eprintln!("equalflow-pq: {error}");
            ExitCode::from(2)
        }
    }
}
