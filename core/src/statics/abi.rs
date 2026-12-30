use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use sha3::{Digest, Keccak256};

use super::invalid;
use crate::{
    Address, Bytes32, Error, HexBytes, Uint256,
    abi::{push_address, push_dynamic, push_size},
};

pub const MAX_CONSTITUENTS: usize = 16;
const WORD: usize = 32;
const MAX_HOOK_DATA_BYTES: usize = 8_192;
const REQUEST: &str = "(uint256,uint256,bytes,bytes32,(address[],(address,address,uint24,int24,address)[],bytes[])[])";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PoolKey {
    pub currency0: Address,
    pub currency1: Address,
    pub fee: u32,
    pub tick_spacing: i32,
    pub hooks: Address,
}

impl PoolKey {
    pub fn id(self) -> Result<Bytes32, Error> {
        self.validate()?;
        Ok(hash(self.abi()))
    }

    fn validate(self) -> Result<(), Error> {
        if self.currency0 == Address::ZERO
            || self.currency0 >= self.currency1
            || self.fee > 0xff_ffff
            || !(-8_388_608..=8_388_607).contains(&self.tick_spacing)
        {
            return Err(invalid(
                "pool key does not match the ordered ERC-20 pair or ABI widths",
            ));
        }
        Ok(())
    }

    fn abi(self) -> Vec<u8> {
        let mut data = Vec::with_capacity(5 * WORD);
        push_address(&mut data, self.currency0);
        push_address(&mut data, self.currency1);
        push_size(&mut data, self.fee as usize);
        data.extend([if self.tick_spacing < 0 { 255 } else { 0 }; 28]);
        data.extend(self.tick_spacing.to_be_bytes());
        push_address(&mut data, self.hooks);
        data
    }

    pub(crate) fn matches_pair(self, a: Address, b: Address) -> bool {
        self.currency0 == a.min(b) && self.currency1 == a.max(b)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Route {
    /// Always ordered from quote token to constituent. Sell traverses in reverse.
    pub currencies: Vec<Address>,
    pub pools: Vec<PoolKey>,
    pub hook_data: Vec<HexBytes>,
}

impl Route {
    pub(crate) fn skipped(&self) -> bool {
        self.currencies.is_empty() && self.pools.is_empty() && self.hook_data.is_empty()
    }

    pub(crate) fn validate(&self) -> Result<(), Error> {
        if self.pools.len() > 4
            || self.currencies.len() != self.pools.len() + 1
            || self.hook_data.len() != self.pools.len()
            || self
                .hook_data
                .iter()
                .any(|value| value.0.len() > MAX_HOOK_DATA_BYTES)
        {
            return Err(invalid("invalid route shape or hook data length"));
        }
        let mut seen = BTreeSet::new();
        if self
            .currencies
            .iter()
            .any(|&currency| currency == Address::ZERO || !seen.insert(currency))
        {
            return Err(invalid("route contains native currency or a cycle"));
        }
        for (pool, pair) in self.pools.iter().zip(self.currencies.windows(2)) {
            pool.validate()?;
            if !pool.matches_pair(pair[0], pair[1]) {
                return Err(invalid("route pool currencies do not match the hop"));
            }
        }
        Ok(())
    }

    fn abi(&self) -> Vec<u8> {
        let mut currencies = Vec::new();
        push_size(&mut currencies, self.currencies.len());
        for &currency in &self.currencies {
            push_address(&mut currencies, currency);
        }
        let mut pools = Vec::new();
        push_size(&mut pools, self.pools.len());
        for &pool in &self.pools {
            pools.extend(pool.abi());
        }
        let hook_data = array(self.hook_data.iter().map(|value| dynamic_bytes(&value.0)));
        let mut head = Vec::new();
        push_size(&mut head, 3 * WORD);
        push_size(&mut head, 3 * WORD + currencies.len());
        push_size(&mut head, 3 * WORD + currencies.len() + pools.len());
        head.extend(currencies);
        head.extend(pools);
        head.extend(hook_data);
        head
    }
}

/// Minimal common-width bytes, in constituent order.
pub fn pack_amounts(amounts: &[Uint256]) -> Result<HexBytes, Error> {
    validate_count(amounts.len())?;
    let max = amounts
        .iter()
        .max()
        .expect("count is positive")
        .to_be_bytes();
    let width = WORD - max.iter().take(WORD - 1).take_while(|&&b| b == 0).count();
    let mut packed = Vec::with_capacity(1 + width * amounts.len());
    packed.push(width as u8);
    for amount in amounts {
        packed.extend(&amount.to_be_bytes()[WORD - width..]);
    }
    Ok(HexBytes(packed))
}

pub fn unpack_amounts(packed: &HexBytes, expected_count: usize) -> Result<Vec<Uint256>, Error> {
    validate_count(expected_count)?;
    let Some((&width, body)) = packed.0.split_first() else {
        return Err(invalid("empty packed amounts"));
    };
    let width = usize::from(width);
    if !(1..=WORD).contains(&width) || body.len() != width * expected_count {
        return Err(invalid("invalid packed amount size or constituent count"));
    }
    if width > 1 && body.iter().step_by(width).all(|&b| b == 0) {
        return Err(invalid("nonminimal packed amount width"));
    }
    Ok(body
        .chunks_exact(width)
        .map(|raw| {
            let mut word = [0; WORD];
            word[WORD - width..].copy_from_slice(raw);
            Uint256::from_be_bytes(word)
        })
        .collect())
}

pub fn reward_mask(positions: &[u8], constituent_count: usize) -> Result<u32, Error> {
    validate_count(constituent_count)?;
    let mut mask = 0;
    for &index in positions {
        if usize::from(index) > constituent_count {
            return Err(invalid("reward position lies outside the basket"));
        }
        mask |= 1 << index;
    }
    validate_reward_mask(mask, constituent_count)?;
    Ok(mask)
}

pub(crate) fn validate_reward_mask(mask: u32, count: usize) -> Result<(), Error> {
    validate_count(count)?;
    if mask == 0 || mask >= 1 << (count + 1) {
        return Err(invalid(
            "reward mask selects no rewards or has out-of-range bits",
        ));
    }
    Ok(())
}

pub fn hash_routes(routes: &[Route]) -> Result<Bytes32, Error> {
    validate_count(routes.len())?;
    for route in routes {
        route.validate()?;
    }
    Ok(hash(dynamic_parameter(routes_abi(routes))))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Conversion {
    Buy,
    Sell,
    Borrow,
    Extend,
    Repay,
}

impl Conversion {
    pub(crate) fn buying(self) -> bool {
        matches!(self, Self::Buy | Self::Extend | Self::Repay)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConversionRequest {
    pub deadline: Uint256,
    pub limit: Uint256,
    pub route_limits: HexBytes,
    pub expected_preset_hash: Bytes32,
    pub routes: Vec<Route>,
}

impl ConversionRequest {
    fn encode(&self, count: usize, allow_skipped: bool) -> Result<Vec<u8>, Error> {
        let limits = unpack_amounts(&self.route_limits, count)?;
        if self.expected_preset_hash == Bytes32::ZERO {
            if self.routes.len() != count {
                return Err(invalid("inline routes must match the constituent count"));
            }
            for (route, limit) in self.routes.iter().zip(limits) {
                if !(allow_skipped && limit == Uint256::ZERO && route.skipped()) {
                    route.validate()?;
                }
            }
        } else if !self.routes.is_empty() {
            return Err(invalid("preset requests must omit inline routes"));
        }
        let mut data = Vec::new();
        data.extend(self.deadline.to_be_bytes());
        data.extend(self.limit.to_be_bytes());
        push_size(&mut data, 5 * WORD);
        data.extend(self.expected_preset_hash.as_bytes());
        let packed = dynamic_bytes(&self.route_limits.0);
        push_size(&mut data, 5 * WORD + packed.len());
        data.extend(packed);
        data.extend(routes_abi(&self.routes));
        Ok(data)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShareAction {
    Mint,
    Redeem,
    RedeemImpaired,
}

pub fn share_calldata(
    action: ShareAction,
    basket_id: Uint256,
    shares: Uint256,
    receiver: Address,
    limits: &[Uint256],
) -> Result<HexBytes, Error> {
    let signature = match action {
        ShareAction::Mint => "mint(uint256,uint256,address,bytes)",
        ShareAction::Redeem => "redeem(uint256,uint256,address,bytes)",
        ShareAction::RedeemImpaired => "redeemImpaired(uint256,uint256,address,bytes)",
    };
    if shares == Uint256::ZERO || receiver == Address::ZERO {
        return Err(invalid("shares and receiver must be nonzero"));
    }
    let mut head = Vec::new();
    head.extend(basket_id.to_be_bytes());
    head.extend(shares.to_be_bytes());
    push_address(&mut head, receiver);
    push_size(&mut head, 4 * WORD);
    push_dynamic(&mut head, &pack_amounts(limits)?.0);
    Ok(calldata(signature, head))
}

pub fn extend_calldata(loan_id: Uint256, gross_amounts: &[Uint256]) -> Result<HexBytes, Error> {
    let mut head = loan_id.to_be_bytes().to_vec();
    push_size(&mut head, 2 * WORD);
    push_dynamic(&mut head, &pack_amounts(gross_amounts)?.0);
    Ok(calldata("extend(uint256,bytes)", head))
}

pub fn claim_calldata(basket_id: Uint256, mask: u32, count: usize) -> Result<HexBytes, Error> {
    validate_reward_mask(mask, count)?;
    let mut encoded = basket_id.to_be_bytes().to_vec();
    push_size(&mut encoded, mask as usize);
    Ok(calldata(
        "claimBasketHolderRewards(uint256,uint32)",
        encoded,
    ))
}

pub fn conversion_calldata(
    action: Conversion,
    pool: Bytes32,
    amount_or_loan_id: Uint256,
    receiver: Option<Address>,
    request: &ConversionRequest,
    count: usize,
) -> Result<HexBytes, Error> {
    let mut data = pool.as_bytes().to_vec();
    data.extend(amount_or_loan_id.to_be_bytes());
    let signature = match action {
        Conversion::Buy | Conversion::Sell => {
            validate_swap_amount(amount_or_loan_id)?;
            let receiver = receiver
                .filter(|receiver| *receiver != Address::ZERO)
                .ok_or_else(|| invalid("zap receiver is required"))?;
            push_address(&mut data, receiver);
            if action == Conversion::Buy {
                "buy"
            } else {
                "sell"
            }
        }
        _ => {
            if receiver.is_some() {
                return Err(invalid("credit settles to the payer or original borrower"));
            }
            match action {
                Conversion::Borrow => {
                    if amount_or_loan_id == Uint256::ZERO {
                        return Err(invalid("borrow shares must be nonzero"));
                    }
                    "borrowToQuote"
                }
                Conversion::Extend => "extendWithQuote",
                Conversion::Repay => "repayWithQuote",
                _ => unreachable!(),
            }
        }
    };
    let offset = data.len() + WORD;
    push_size(&mut data, offset);
    data.extend(request.encode(count, action == Conversion::Repay)?);
    let parameters = if receiver.is_some() {
        "bytes32,uint256,address"
    } else {
        "bytes32,uint256"
    };
    Ok(calldata(
        &format!("{signature}({parameters},{REQUEST})"),
        data,
    ))
}

/// Wallet conversion through the router, with one exact-output buy or exact-input sell.
pub fn router_calldata(
    buy: bool,
    key: PoolKey,
    quote: Address,
    shares: Uint256,
    request: &ConversionRequest,
    count: usize,
) -> Result<HexBytes, Error> {
    let id = key.id()?;
    validate_swap_amount(shares)?;
    if quote != key.currency0 && quote != key.currency1 {
        return Err(invalid("quote token is outside the router pool pair"));
    }
    let zero_for_one = (key.currency0 == quote) == buy;
    let price_limit: Uint256 = if zero_for_one {
        4_295_128_740u64.into()
    } else {
        "1461446703485210103287273052203988822378723970341"
            .parse()
            .expect("valid constant")
    };
    let amount = if buy {
        shares
    } else {
        Uint256::from_be_bytes(shares.to_be_bytes().map(|byte| !byte))
            .checked_add(1u64.into())
            .expect("nonzero amount")
    };
    let mut step = key.abi();
    push_size(&mut step, usize::from(zero_for_one));
    step.extend(amount.to_be_bytes());
    step.extend(price_limit.to_be_bytes());
    push_size(&mut step, 9 * WORD);
    push_dynamic(&mut step, &dynamic_parameter(request.encode(count, false)?));
    let mut head = id.as_bytes().to_vec();
    push_size(&mut head, 7 * WORD);
    for value in [
        if buy { Uint256::ZERO } else { shares },
        if buy { request.limit } else { Uint256::ZERO },
        if buy { Uint256::ZERO } else { request.limit },
        if buy { shares } else { Uint256::ZERO },
        request.deadline,
    ] {
        head.extend(value.to_be_bytes());
    }
    head.extend(array(std::iter::once(step)));
    Ok(calldata(
        "execute(bytes32,((address,address,uint24,int24,address),(bool,int256,uint160),bytes)[],uint256,(uint256,uint256,uint256,uint256))",
        head,
    ))
}

pub(crate) fn validate_count(count: usize) -> Result<(), Error> {
    if !(1..=MAX_CONSTITUENTS).contains(&count) {
        return Err(invalid("basket must have one to sixteen constituents"));
    }
    Ok(())
}

pub(crate) fn validate_swap_amount(value: Uint256) -> Result<(), Error> {
    let bytes = value.to_be_bytes();
    if value == Uint256::ZERO || bytes[..16] != [0; 16] || bytes[16] > 127 {
        return Err(invalid(
            "conversion amount is outside the positive int128 range",
        ));
    }
    Ok(())
}

fn routes_abi(routes: &[Route]) -> Vec<u8> {
    array(routes.iter().map(Route::abi))
}

fn array(items: impl ExactSizeIterator<Item = Vec<u8>>) -> Vec<u8> {
    let mut head = Vec::new();
    let mut tail = Vec::new();
    let offset = WORD * items.len();
    push_size(&mut head, items.len());
    for item in items {
        push_size(&mut head, offset + tail.len());
        tail.extend(item);
    }
    head.extend(tail);
    head
}

fn dynamic_parameter(value: Vec<u8>) -> Vec<u8> {
    let mut data = Vec::new();
    push_size(&mut data, WORD);
    data.extend(value);
    data
}

fn dynamic_bytes(value: &[u8]) -> Vec<u8> {
    let mut data = Vec::new();
    push_dynamic(&mut data, value);
    data
}

pub(crate) fn hash(value: impl AsRef<[u8]>) -> Bytes32 {
    Bytes32::new(Keccak256::digest(value).into())
}

fn calldata(signature: &str, data: Vec<u8>) -> HexBytes {
    let mut result = hash(signature).as_bytes()[..4].to_vec();
    result.extend(data);
    HexBytes(result)
}
