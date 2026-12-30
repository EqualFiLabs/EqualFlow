use equalflow_core::{
    Address, Bytes32, HexBytes, Uint256,
    statics::{
        Conversion, ConversionRequest, PoolKey, Route, SDK_REVISION, ShareAction, claim_calldata,
        conversion_calldata, extend_calldata, hash_routes, pack_amounts, reward_mask,
        router_calldata, share_calldata, unpack_amounts,
    },
};
use serde::Deserialize;
use sha2::{Digest, Sha256};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Vectors {
    revision: String,
    receiver: Address,
    basket_id: Uint256,
    loan: Uint256,
    shares: Uint256,
    pool_id: Bytes32,
    conversion_pool: PoolKey,
    cases: Vec<Case>,
    widths: Vec<Width>,
    reward_mask_count: usize,
    reward_mask_digest: Bytes32,
}

#[derive(Deserialize)]
struct Case {
    count: usize,
    routes: Vec<Route>,
    positions: Vec<u8>,
    mask: u32,
    maximums: Vec<Uint256>,
    impaired: Vec<Uint256>,
    request: ConversionRequest,
    expected_preset_hash: Bytes32,
    mint: HexBytes,
    redeem: HexBytes,
    impaired_redeem: HexBytes,
    compact_extend: HexBytes,
    claim: HexBytes,
    buy: HexBytes,
    sell: HexBytes,
    borrow: HexBytes,
    extend: HexBytes,
    repay: HexBytes,
    inline: Option<ConversionRequest>,
    inline_buy: Option<HexBytes>,
    inline_sell: Option<HexBytes>,
    impaired_repay: Option<ConversionRequest>,
    impaired_repay_call: Option<HexBytes>,
    router_buy: Option<HexBytes>,
    router_sell: Option<HexBytes>,
}

#[derive(Deserialize)]
struct Width {
    amounts: Vec<Uint256>,
    bytes: HexBytes,
}

fn vectors() -> Vectors {
    serde_json::from_str(include_str!("fixtures/statics/vectors.json")).unwrap()
}

#[test]
fn statics_vectors_match_pinned_sdk_for_all_constituent_counts_and_widths() {
    let v = vectors();
    assert_eq!(v.revision, SDK_REVISION);
    assert_eq!(v.conversion_pool.id().unwrap(), v.pool_id);
    assert_eq!(v.cases.len(), 16);
    assert_eq!(v.widths.len(), 32);
    for (index, width) in v.widths.iter().enumerate() {
        let bytes = pack_amounts(&width.amounts).unwrap();
        assert_eq!(bytes.0[0], (index + 1) as u8);
        assert_eq!(bytes, width.bytes);
        assert_eq!(
            unpack_amounts(&bytes, width.amounts.len()).unwrap(),
            width.amounts
        );
    }
    for (index, case) in v.cases.iter().enumerate() {
        assert_eq!(case.count, index + 1);
        assert_eq!(
            hash_routes(&case.routes).unwrap(),
            case.expected_preset_hash
        );
        assert_eq!(
            pack_amounts(&case.maximums).unwrap(),
            case.request.route_limits
        );
        for (kind, bounds, expected) in [
            (ShareAction::Mint, &case.maximums, &case.mint),
            (ShareAction::Redeem, &case.maximums, &case.redeem),
            (
                ShareAction::RedeemImpaired,
                &case.impaired,
                &case.impaired_redeem,
            ),
        ] {
            assert_eq!(
                share_calldata(kind, v.basket_id, v.shares, v.receiver, bounds).unwrap(),
                *expected
            );
        }
        assert_eq!(
            extend_calldata(v.loan, &case.maximums).unwrap(),
            case.compact_extend
        );
        assert_eq!(reward_mask(&case.positions, case.count).unwrap(), case.mask);
        assert_eq!(
            claim_calldata(v.basket_id, case.mask, case.count).unwrap(),
            case.claim
        );
        for (kind, amount, receiver, expected) in [
            (Conversion::Buy, v.shares, Some(v.receiver), &case.buy),
            (Conversion::Sell, v.shares, Some(v.receiver), &case.sell),
            (Conversion::Borrow, v.shares, None, &case.borrow),
            (Conversion::Extend, v.loan, None, &case.extend),
            (Conversion::Repay, v.loan, None, &case.repay),
        ] {
            assert_eq!(
                conversion_calldata(kind, v.pool_id, amount, receiver, &case.request, case.count)
                    .unwrap(),
                *expected,
                "SDK parity for {} constituents and {kind:?}",
                case.count,
            );
        }
    }
}

#[test]
fn statics_vectors_match_router_inline_multihop_and_impaired_repay() {
    let v = vectors();
    let case = &v.cases[1];
    for (kind, expected) in [
        (Conversion::Buy, &case.inline_buy),
        (Conversion::Sell, &case.inline_sell),
    ] {
        assert_eq!(
            conversion_calldata(
                kind,
                v.pool_id,
                v.shares,
                Some(v.receiver),
                case.inline.as_ref().unwrap(),
                case.count,
            )
            .unwrap(),
            *expected.as_ref().unwrap()
        );
    }
    for (buying, expected) in [(true, &case.router_buy), (false, &case.router_sell)] {
        assert_eq!(
            router_calldata(
                buying,
                v.conversion_pool,
                v.conversion_pool.currency0,
                v.shares,
                &case.request,
                case.count,
            )
            .unwrap(),
            *expected.as_ref().unwrap()
        );
    }
    assert_eq!(
        conversion_calldata(
            Conversion::Repay,
            v.pool_id,
            v.loan,
            None,
            case.impaired_repay.as_ref().unwrap(),
            case.count,
        )
        .unwrap(),
        *case.impaired_repay_call.as_ref().unwrap()
    );
}

#[test]
fn statics_vectors_reject_malformed_amounts_routes_and_rewards() {
    let v = vectors();
    let case = &v.cases[1];
    for (bytes, expected) in [
        (vec![], 1),
        (vec![0, 0], 1),
        (vec![33, 0], 1),
        (vec![2, 0, 1], 1),
        (vec![2, 1, 0], 2),
        (vec![1], 0),
        (vec![1, 2, 3], 1),
    ] {
        assert!(unpack_amounts(&HexBytes(bytes), expected).is_err());
    }
    assert!(pack_amounts(&[]).is_err());
    assert!(pack_amounts(&[Uint256::ZERO; 17]).is_err());
    assert!(claim_calldata(v.basket_id, 0, 16).is_err());
    assert!(claim_calldata(v.basket_id, 1 << 17, 16).is_err());
    assert!(reward_mask(&[3], 2).is_err());
    assert!(reward_mask(&[0], 17).is_err());
    assert!(
        conversion_calldata(
            Conversion::Buy,
            v.pool_id,
            Uint256::MAX,
            Some(v.receiver),
            &case.request,
            case.count,
        )
        .is_err()
    );
    let mut request = case.request.clone();
    request.routes = case.routes.clone();
    assert!(
        conversion_calldata(
            Conversion::Buy,
            v.pool_id,
            v.shares,
            Some(v.receiver),
            &request,
            case.count,
        )
        .is_err()
    );
    let mut request = case.inline.clone().unwrap();
    request.routes[0].currencies[1] = request.routes[0].currencies[0];
    assert!(hash_routes(&request.routes).is_err());
    assert!(
        conversion_calldata(
            Conversion::Sell,
            v.pool_id,
            v.shares,
            Some(v.receiver),
            &request,
            case.count,
        )
        .is_err()
    );
    let mut request = case.impaired_repay.clone().unwrap();
    request.route_limits = pack_amounts(&[1u64.into(), 1u64.into()]).unwrap();
    assert!(
        conversion_calldata(
            Conversion::Repay,
            v.pool_id,
            v.loan,
            None,
            &request,
            case.count
        )
        .is_err()
    );
}

#[test]
fn statics_vectors_match_sdk_commitment_for_every_valid_reward_mask() {
    let vectors = vectors();
    let mut digest = Sha256::new();
    let mut mask_count = 0;
    for count in 1..=16 {
        for mask in 1..(1 << (count + 1)) {
            digest.update(claim_calldata(vectors.basket_id, mask, count).unwrap().0);
            mask_count += 1;
        }
    }
    assert_eq!(mask_count, 262_124);
    assert_eq!(mask_count, vectors.reward_mask_count);
    assert_eq!(
        Bytes32::new(digest.finalize().into()),
        vectors.reward_mask_digest
    );
}
