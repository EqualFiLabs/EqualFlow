//! Fixed-width Dart FFI adapter. No keys or signatures cross a process boundary.
use equalflow_pq::{MESSAGE_LEN, PUB_KEY_SIZE, SECRET_KEY_LEN, SIG_SIZE};
use std::panic::catch_unwind;

/// # Safety
/// Inputs and output must be disjoint, aligned, valid buffers of the declared sizes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn equalflow_public_key(
    seed: *const [u8; SECRET_KEY_LEN],
    output: *mut [u8; PUB_KEY_SIZE],
) -> i32 {
    if seed.is_null() || output.is_null() {
        return 1;
    }
    catch_unwind(|| unsafe { output.write(equalflow_pq::public_key(&*seed)) }).map_or(1, |_| 0)
}

/// # Safety
/// Inputs and output must be disjoint, aligned, valid buffers of the declared sizes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn equalflow_sign(
    seed: *const [u8; SECRET_KEY_LEN],
    digest: *const [u8; MESSAGE_LEN],
    output: *mut [u8; SIG_SIZE],
) -> i32 {
    if seed.is_null() || digest.is_null() || output.is_null() {
        return 1;
    }
    catch_unwind(|| unsafe { output.write(equalflow_pq::sign(&*seed, &*digest)) }).map_or(1, |_| 0)
}

/// # Safety
/// All inputs must be valid, readable buffers of the declared sizes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn equalflow_verify(
    key: *const [u8; PUB_KEY_SIZE],
    digest: *const [u8; MESSAGE_LEN],
    signature: *const [u8; SIG_SIZE],
) -> i32 {
    if key.is_null() || digest.is_null() || signature.is_null() {
        return 1;
    }
    match catch_unwind(|| unsafe { equalflow_pq::verify(&*key, &*digest, &*signature) }) {
        Ok(true) => 0,
        _ => 1,
    }
}
