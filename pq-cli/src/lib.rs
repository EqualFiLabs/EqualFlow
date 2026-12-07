//! Raw wire operations for the c4474ed4 layered leanSPHINCS profile.
use lean_sphincs::{LeanSphincsPublicKey, LeanSphincsSignature};

pub use lean_sphincs::{MESSAGE_LEN, PUB_KEY_SIZE, SECRET_KEY_LEN, SIG_SIZE};

pub fn public_key(seed: &[u8; SECRET_KEY_LEN]) -> [u8; PUB_KEY_SIZE] {
    lean_sphincs::key_gen(seed).to_bytes()
}

pub fn sign(seed: &[u8; SECRET_KEY_LEN], digest: &[u8; MESSAGE_LEN]) -> [u8; SIG_SIZE] {
    lean_sphincs::sign(seed, digest).to_bytes()
}

pub fn verify(
    pk: &[u8; PUB_KEY_SIZE],
    digest: &[u8; MESSAGE_LEN],
    signature: &[u8; SIG_SIZE],
) -> bool {
    lean_sphincs::verify(
        &LeanSphincsPublicKey::from_bytes(pk),
        digest,
        &LeanSphincsSignature::from_bytes(signature),
    )
}
