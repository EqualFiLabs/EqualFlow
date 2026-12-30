use crate::{
    AccountCapabilities, Address, Call, Deployment, Error, ErrorCode, HexBytes, SizedEnvelope,
    Snapshot, Uint256, Wrapper,
};

const WORD: usize = 32;
const EXECUTE: [u8; 4] = [0xb6, 0x1d, 0x27, 0xf6];
const EXECUTE_BATCH: [u8; 4] = [0x34, 0xfc, 0xd5, 0xbe];
pub(crate) const TRANSFER: [u8; 4] = [0xa9, 0x05, 0x9c, 0xbb];
pub(crate) const APPROVE: [u8; 4] = [0x09, 0x5e, 0xa7, 0xb3];

pub(crate) fn address_amount_call(
    selector: [u8; 4],
    address: Address,
    amount: Uint256,
) -> HexBytes {
    let mut encoded = selector.to_vec();
    push_address(&mut encoded, address);
    encoded.extend(amount.to_be_bytes());
    HexBytes(encoded)
}

pub(crate) fn measure_envelope(
    snapshot: &Snapshot,
    calls: &[Call],
    first_step: bool,
    limit: usize,
) -> Result<SizedEnvelope, Error> {
    let (wrapper, call_data) = encode_calls(calls, snapshot.account)?;
    let init_code = match (&snapshot.deployment, first_step) {
        (
            Deployment::Counterfactual {
                factory,
                factory_data,
            },
            true,
        ) => {
            let mut bytes = factory.as_bytes().to_vec();
            bytes.extend_from_slice(&factory_data.0);
            bytes
        }
        _ => Vec::new(),
    };
    let mut signature = vec![0; usize::from(snapshot.proof.proof_bytes) + 1];
    signature[0] = snapshot.proof.tag;

    // A dependent step has no planned nonce. The zero word occupies the same ABI space.
    let nonce = if first_step {
        snapshot.nonce
    } else {
        Uint256::ZERO
    };
    let packed = encode_user_operation(
        snapshot.sender,
        nonce,
        &init_code,
        &call_data,
        &[[0; 32]; 3],
        &snapshot.paymaster_and_data.0,
        &signature,
    );

    if packed.len() > limit {
        return Err(Error::too_large(packed.len(), limit));
    }
    Ok(SizedEnvelope {
        wrapper,
        init_code: HexBytes(init_code),
        call_data: HexBytes(call_data),
        signature_bytes: signature.len(),
        packed_user_operation_bytes: packed.len(),
    })
}

pub(crate) fn encode_calls(
    calls: &[Call],
    account: AccountCapabilities,
) -> Result<(Wrapper, Vec<u8>), Error> {
    if let [call] = calls
        && account.execute
    {
        let mut data = EXECUTE.to_vec();
        data.extend(encode_call_tuple(call));
        return Ok((Wrapper::Execute, data));
    }

    if !account.execute_batch {
        return Err(Error::new(
            ErrorCode::AccountCapabilityMissing,
            "account lacks the required execution method",
        ));
    }

    // A dynamic array of dynamic tuples. Its element offsets are relative to
    // the first offset word after the array length.
    let mut data = EXECUTE_BATCH.to_vec();
    push_size(&mut data, WORD);
    push_size(&mut data, calls.len());
    let mut tail = Vec::new();
    for call in calls {
        push_size(&mut data, WORD * calls.len() + tail.len());
        tail.extend(encode_call_tuple(call));
    }
    data.extend(tail);
    Ok((Wrapper::ExecuteBatch, data))
}

fn encode_call_tuple(call: &Call) -> Vec<u8> {
    let mut encoded = Vec::new();
    push_address(&mut encoded, call.target);
    encoded.extend(call.value.to_be_bytes());
    push_size(&mut encoded, WORD * 3);
    push_dynamic(&mut encoded, &call.data.0);
    encoded
}

pub(crate) fn encode_user_operation(
    sender: Address,
    nonce: Uint256,
    init_code: &[u8],
    call_data: &[u8],
    gas: &[[u8; 32]; 3],
    paymaster_and_data: &[u8],
    signature: &[u8],
) -> Vec<u8> {
    // abi.encode(op) of one dynamic v0.8 PackedUserOperation tuple.
    let mut encoded = Vec::new();
    push_size(&mut encoded, WORD);
    push_address(&mut encoded, sender);
    encoded.extend(nonce.to_be_bytes());
    let mut tail = Vec::new();
    let tuple_head_size = WORD * 9;
    for field in [init_code, call_data] {
        push_size(&mut encoded, tuple_head_size + tail.len());
        push_dynamic(&mut tail, field);
    }
    // Fixed-width accountGasLimits, preVerificationGas and gasFees.
    encoded.extend(gas.iter().flatten());
    for field in [paymaster_and_data, signature] {
        push_size(&mut encoded, tuple_head_size + tail.len());
        push_dynamic(&mut tail, field);
    }

    encoded.extend(tail);
    encoded
}

pub(crate) fn push_address(encoded: &mut Vec<u8>, address: Address) {
    encoded.extend([0; 12]);
    encoded.extend(address.as_bytes());
}

pub(crate) fn push_size(encoded: &mut Vec<u8>, value: usize) {
    encoded.extend(Uint256::from(value as u64).to_be_bytes());
}

pub(crate) fn push_dynamic(encoded: &mut Vec<u8>, value: &[u8]) {
    debug_assert_eq!(encoded.len() % WORD, 0);
    push_size(encoded, value.len());
    encoded.extend(value);
    encoded.resize(encoded.len().next_multiple_of(WORD), 0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packed_tuple_matches_independent_abi_vector() {
        let address = Address::new([0x11; 20]);
        let actual = encode_user_operation(
            address,
            42.into(),
            &[0xcd; 33],
            &[0xab; 5],
            &[[0; 32]; 3],
            &[0xef; 52],
            &[0x00, 0xfa, 0xce],
        );
        // Generated by cast abi-encode with one PackedUserOperation tuple argument.
        let expected = include_str!("../tests/fixtures/packed-user-operation.hex");
        assert_eq!(
            hex::encode(actual),
            expected.trim().strip_prefix("0x").unwrap()
        );
    }

    #[test]
    fn batch_matches_independent_abi_vector() {
        let calls = [
            Call {
                target: Address::new([0x11; 20]),
                value: 1.into(),
                data: HexBytes(vec![0x01]),
            },
            Call {
                target: Address::new([0x22; 20]),
                value: 2.into(),
                data: HexBytes(vec![0x02; 33]),
            },
        ];
        let account = AccountCapabilities {
            execute: true,
            execute_batch: true,
        };
        let (wrapper, actual) = encode_calls(&calls, account).unwrap();
        // Generated by cast calldata with a dynamic array of call tuples.
        let expected = include_str!("../tests/fixtures/execute-batch.hex");
        assert_eq!(wrapper, Wrapper::ExecuteBatch);
        assert_eq!(
            hex::encode(actual),
            expected.trim().strip_prefix("0x").unwrap()
        );
    }
}
