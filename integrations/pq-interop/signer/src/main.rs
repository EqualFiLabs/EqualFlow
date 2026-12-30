use std::io::{self, Read, Write};

use lean_sphincs::{
    LeanSphincsPublicKey, LeanSphincsSignature, MESSAGE_LEN, Message, PUB_KEY_SIZE, SECRET_KEY_LEN,
    SIG_SIZE, key_gen, sign, verify,
};
use zeroize::Zeroizing;

const DIGEST_BYTES: usize = 32;
const _: () = assert!(MESSAGE_LEN == 36 && PUB_KEY_SIZE == 36 && SIG_SIZE == 5646);

fn digest_message(digest: &[u8; DIGEST_BYTES]) -> Message {
    let mut message = [0; MESSAGE_LEN];
    message[..DIGEST_BYTES].copy_from_slice(digest);
    message
}

fn require_eof(input: &mut impl Read) -> io::Result<()> {
    if input.read(&mut [0])? == 0 {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "trailing input",
        ))
    }
}

fn main() -> io::Result<()> {
    let mut args = std::env::args().skip(1);
    let command = args.next();
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    match (command.as_deref(), args.next()) {
        (Some("keygen"), None) => {
            let mut seed = Zeroizing::new([0; SECRET_KEY_LEN]);
            input.read_exact(seed.as_mut())?;
            require_eof(&mut input)?;
            output.write_all(&key_gen(&seed).to_bytes())
        }
        (Some("sign"), None) => {
            let mut seed = Zeroizing::new([0; SECRET_KEY_LEN]);
            let mut digest = [0; DIGEST_BYTES];
            input.read_exact(seed.as_mut())?;
            input.read_exact(&mut digest)?;
            require_eof(&mut input)?;
            output.write_all(&sign(&seed, &digest_message(&digest)).to_bytes())
        }
        (Some("verify"), None) => {
            let mut public_key = [0; PUB_KEY_SIZE];
            let mut digest = [0; DIGEST_BYTES];
            let mut signature = [0; SIG_SIZE];
            input.read_exact(&mut public_key)?;
            input.read_exact(&mut digest)?;
            input.read_exact(&mut signature)?;
            require_eof(&mut input)?;
            let valid = verify(
                &LeanSphincsPublicKey::from_bytes(&public_key),
                &digest_message(&digest),
                &LeanSphincsSignature::from_bytes(&signature),
            );
            output.write_all(&[u8::from(valid)])
        }
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "expected keygen, sign, or verify with binary input on stdin",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_digest_order_and_appends_four_zero_bytes() {
        let digest = std::array::from_fn(|i| (i + 1) as u8);
        assert_eq!(
            digest_message(&digest),
            [digest.as_slice(), &[0; 4]].concat().as_slice()
        );
    }
}
