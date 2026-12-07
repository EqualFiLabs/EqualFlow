use equalflow_pq::{public_key, sign, verify};
use serde_json::Value;
use std::{fs, path::Path};

const VECTORS: &str = "../smart-contracts/testdata/lean-sphincs";

fn bytes(field: &Value) -> Vec<u8> {
    hex::decode(field.as_str().unwrap().strip_prefix("0x").unwrap()).unwrap()
}
fn field<const N: usize>(value: &Value) -> Option<[u8; N]> {
    bytes(value).try_into().ok()
}
fn check_signature(input: &Value) -> Option<bool> {
    Some(verify(
        &field(&input["public_key"])?,
        &field(&input["message"])?,
        &field(&input["signature"])?,
    ))
}

#[test]
fn ethlib_known_answers() {
    for (group, expected_count) in [("key_gen", 4), ("sign", 5), ("verify", 26)] {
        let dir = Path::new(VECTORS).join("c4474ed4").join(group);
        let mut count = 0;
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if !path.is_dir() {
                continue;
            }
            let case: Value =
                serde_yaml::from_slice(&fs::read(path.join("data.yaml")).unwrap()).unwrap();
            let input = &case["input"];
            let result = match group {
                "key_gen" => field(&input["seed"]).map(|seed| hex::encode(public_key(&seed))),
                "sign" => field(&input["seed"])
                    .zip(field(&input["message"]))
                    .map(|(seed, msg)| hex::encode(sign(&seed, &msg))),
                _ => {
                    assert_eq!(check_signature(input), case["output"].as_bool(), "{path:?}");
                    count += 1;
                    continue;
                }
            };
            assert_eq!(
                result.map(|s| format!("0x{s}")),
                case["output"].as_str().map(str::to_owned),
                "{path:?}"
            );
            count += 1;
        }
        assert_eq!(count, expected_count);
    }
}

#[test]
fn rejects_earlier_layered_profile() {
    let case =
        serde_json::from_slice(&fs::read(Path::new(VECTORS).join("legacy.json")).unwrap()).unwrap();
    assert_eq!(check_signature(&case), Some(false));
}
