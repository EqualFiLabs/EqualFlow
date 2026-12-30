use num_bigint::BigUint;
use serde::{Deserialize, Serialize};

use super::{
    BlockPin, Conversion, ConversionRequest, Facts, Market, Route, Trade,
    abi::{validate_count, validate_swap_amount},
    check_count, hash_routes, invalid, pack_amounts,
};
use crate::{Bytes32, Error, Uint256};

const QUOTE_LIFETIME_SECONDS: u64 = 120;
const BASIS_POINTS: u64 = 10_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum QuoteSource {
    Preset { expected_hash: Bytes32 },
    Inline,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QuoteLeg {
    pub constituent_amount: Uint256,
    pub quote_amount: Uint256,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QuoteInput {
    pub block: BlockPin,
    pub source: QuoteSource,
    pub routes: Vec<Route>,
    pub legs: Vec<QuoteLeg>,
    pub slippage_bps: u16,
}

/// Explicit economic bounds and reviewed routes. Preset calldata omits paths,
/// but the plan commits to the paths and their directional hash.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewedQuote {
    pub input: QuoteInput,
    pub deadline: u64,
    pub total: Uint256,
    pub limit: Uint256,
    pub route_limits: Vec<Uint256>,
}

impl ReviewedQuote {
    pub fn new(input: QuoteInput, trade: &Trade) -> Result<Self, Error> {
        let (deadline, total, limit, route_limits) = bounds(&input, trade)?;
        Ok(Self {
            input,
            deadline,
            total,
            limit,
            route_limits,
        })
    }

    pub fn contract_request(&self) -> Result<ConversionRequest, Error> {
        let (expected_preset_hash, routes) = match self.input.source {
            QuoteSource::Inline => (Bytes32::ZERO, self.input.routes.clone()),
            QuoteSource::Preset { expected_hash } => (expected_hash, vec![]),
        };
        Ok(ConversionRequest {
            deadline: self.deadline.into(),
            limit: self.limit,
            route_limits: pack_amounts(&self.route_limits)?,
            expected_preset_hash,
            routes,
        })
    }

    pub(crate) fn validate(
        &self,
        market: &Market,
        facts: &Facts,
        trade: &Trade,
    ) -> Result<(), Error> {
        if self.input.block != facts.block {
            return Err(invalid(
                "conversion quote and basket facts are from different blocks",
            ));
        }
        check_count(market, &self.input.routes)?;
        check_count(market, &self.input.legs)?;
        let (deadline, total, limit, route_limits) = bounds(&self.input, trade)?;
        if (self.deadline, self.total, self.limit, &self.route_limits)
            != (deadline, total, limit, &route_limits)
        {
            return Err(invalid("conversion bounds do not match the reviewed quote"));
        }
        let kind = trade.conversion();
        if let QuoteSource::Preset { expected_hash } = self.input.source {
            let current = if kind.buying() {
                facts.buy_preset
            } else {
                facts.sell_preset
            };
            if current != Some(expected_hash)
                || expected_hash == Bytes32::ZERO
                || hash_routes(&self.input.routes)? != expected_hash
            {
                return Err(invalid(
                    "directional preset is missing or stale, requiring a fresh quote",
                ));
            }
        }
        for (i, (route, leg)) in self.input.routes.iter().zip(&self.input.legs).enumerate() {
            let impaired = kind == Conversion::Repay && facts.impaired(i);
            if let Trade::Borrow { terms, .. }
            | Trade::Repay {
                loan: super::Loan { terms, .. },
                ..
            } = trade
            {
                check_count(market, &terms.principals)?;
                let expected = if impaired {
                    Uint256::ZERO
                } else {
                    terms.principals[i]
                };
                if leg.constituent_amount != expected {
                    return Err(invalid(
                        "credit quote amounts differ from the loan principal in basket order",
                    ));
                }
            }
            if impaired {
                if leg.quote_amount != Uint256::ZERO
                    || leg.constituent_amount != Uint256::ZERO
                    || (self.input.source == QuoteSource::Inline && !route.skipped())
                {
                    return Err(invalid(
                        "impaired repayment legs must have zero amounts and omit inline paths",
                    ));
                }
                continue;
            }
            route.validate()?;
            let asset = market.constituents[i];
            if route.currencies.first() != Some(&market.quote_token)
                || route.currencies.last() != Some(&asset)
                || route
                    .pools
                    .iter()
                    .any(|pool| pool.hooks == market.pool_key.hooks)
                || route.currencies.iter().any(|currency| {
                    *currency == market.basket_token
                        || facts.unsupported_route_currencies.contains(currency)
                        || market
                            .constituents
                            .iter()
                            .enumerate()
                            .any(|(i, asset)| currency == asset && facts.impaired(i))
                })
            {
                return Err(invalid(
                    "route does not follow the supported quote-to-constituent path",
                ));
            }
            if (route.pools.is_empty() && leg.constituent_amount != leg.quote_amount)
                || (leg.constituent_amount == Uint256::ZERO) != (leg.quote_amount == Uint256::ZERO)
            {
                return Err(invalid("quote amount does not match the constituent leg"));
            }
            if !route.pools.is_empty() && leg.constituent_amount != Uint256::ZERO {
                validate_swap_amount(leg.constituent_amount)?;
            }
        }
        Ok(())
    }
}

fn bounds(
    input: &QuoteInput,
    trade: &Trade,
) -> Result<(u64, Uint256, Uint256, Vec<Uint256>), Error> {
    validate_count(input.legs.len())?;
    if input.slippage_bps > 500 {
        return Err(invalid("slippage exceeds 500 basis points"));
    }
    let mut deadline = input
        .block
        .timestamp
        .checked_add(QUOTE_LIFETIME_SECONDS)
        .ok_or_else(|| invalid("conversion deadline overflow"))?;
    if let Trade::Extend { loan } = trade {
        deadline = deadline.min(loan.terms.maturity);
    }
    if deadline <= input.block.timestamp {
        return Err(invalid("credit extension quote is already expired"));
    }
    let total = input.legs.iter().try_fold(Uint256::ZERO, |total, leg| {
        total
            .checked_add(leg.quote_amount)
            .ok_or_else(|| invalid("aggregate quote overflow"))
    })?;
    let kind = trade.conversion();
    let buying = kind.buying();
    if total != Uint256::ZERO {
        validate_swap_amount(total)?;
    }
    let limit = bound(total, buying, input.slippage_bps)?;
    if limit == Uint256::ZERO && !matches!(kind, Conversion::Extend | Conversion::Repay) {
        return Err(invalid("conversion quote has zero aggregate bound"));
    }
    let limits = input
        .legs
        .iter()
        .map(|leg| bound(leg.quote_amount, buying, input.slippage_bps))
        .collect::<Result<Vec<_>, _>>()?;
    Ok((deadline, total, limit, limits))
}

fn bound(amount: Uint256, buying: bool, bps: u16) -> Result<Uint256, Error> {
    let bps = u64::from(bps);
    let factor = if buying {
        BASIS_POINTS + bps
    } else {
        BASIS_POINTS - bps
    };
    let numerator = BigUint::from_bytes_be(&amount.to_be_bytes()) * factor;
    let padding = if buying { BASIS_POINTS - 1 } else { 0 };
    let raw = ((numerator + padding) / BASIS_POINTS).to_bytes_be();
    let mut word = [0; 32];
    let offset = 32usize
        .checked_sub(raw.len())
        .ok_or_else(|| invalid("slippage limit overflows uint256"))?;
    word[offset..].copy_from_slice(&raw);
    Ok(Uint256::from_be_bytes(word))
}
