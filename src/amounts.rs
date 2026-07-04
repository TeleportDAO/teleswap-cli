//! Exact decimal/integer money math.
//!
//! BTC-side amounts use `rust_decimal::Decimal` (8 fractional digits);
//! EVM-side amounts use `alloy::primitives::U256` in smallest units.
//! `f64` is never used for money anywhere in this crate.

use alloy::primitives::U256;
use rust_decimal::Decimal;

use crate::errors::{Result, TeleswapError};

pub const SATS_PER_BTC: u64 = 100_000_000;

/// Parse a human BTC amount string; must be positive with at most 8 decimals.
pub fn parse_btc(s: &str) -> Result<Decimal> {
    let d: Decimal = s
        .trim()
        .parse()
        .map_err(|_| TeleswapError::Validation(format!("invalid BTC amount: {s:?}")))?;
    if d <= Decimal::ZERO {
        return Err(TeleswapError::Validation(format!(
            "BTC amount must be positive, got {s}"
        )));
    }
    if d.scale() > 8 {
        return Err(TeleswapError::Validation(format!(
            "BTC amount {s} has more than 8 decimal places"
        )));
    }
    Ok(d.normalize())
}

/// BTC decimal → satoshis (exact).
pub fn btc_to_sats(btc: Decimal) -> Result<u64> {
    let sats = btc * Decimal::from(SATS_PER_BTC);
    if sats.fract() != Decimal::ZERO {
        return Err(TeleswapError::Validation(format!(
            "amount {btc} is not representable in satoshis"
        )));
    }
    u64::try_from(sats.trunc().mantissa())
        .map_err(|_| TeleswapError::Validation(format!("BTC amount {btc} out of range")))
}

/// Satoshis → BTC decimal string (8 dp, trailing zeros trimmed).
pub fn sats_to_btc_string(sats: u64) -> String {
    let d = Decimal::from(sats) / Decimal::from(SATS_PER_BTC);
    format_decimal(d)
}

/// Parse a human token amount into smallest units given the token decimals.
/// Exact: rejects more fractional digits than the token supports.
pub fn parse_token_amount(s: &str, decimals: u32) -> Result<U256> {
    let trimmed = s.trim();
    let d: Decimal = trimmed
        .parse()
        .map_err(|_| TeleswapError::Validation(format!("invalid amount: {s:?}")))?;
    if d <= Decimal::ZERO {
        return Err(TeleswapError::Validation(format!(
            "amount must be positive, got {s}"
        )));
    }
    if d.scale() > decimals {
        return Err(TeleswapError::Validation(format!(
            "amount {s} has more decimal places than the token supports ({decimals})"
        )));
    }
    // Split into integer and fraction to avoid Decimal's 96-bit mantissa
    // limit when scaling by 10^decimals for 18-decimals tokens.
    let (int_part, frac_part) = match trimmed.split_once('.') {
        Some((i, f)) => (i, f),
        None => (trimmed, ""),
    };
    let int_units = U256::from_str_radix(if int_part.is_empty() { "0" } else { int_part }, 10)
        .map_err(|_| TeleswapError::Validation(format!("invalid amount: {s:?}")))?
        .checked_mul(U256::from(10u64).pow(U256::from(decimals)))
        .ok_or_else(|| TeleswapError::Validation(format!("amount {s} out of range")))?;
    let frac_digits: String = frac_part.chars().take(decimals as usize).collect();
    let frac_units = if frac_digits.is_empty() {
        U256::ZERO
    } else {
        let padded = format!("{frac_digits:0<width$}", width = decimals as usize);
        U256::from_str_radix(&padded, 10)
            .map_err(|_| TeleswapError::Validation(format!("invalid amount: {s:?}")))?
    };
    int_units
        .checked_add(frac_units)
        .ok_or_else(|| TeleswapError::Validation(format!("amount {s} out of range")))
}

/// Validate a raw smallest-units integer string (for `--raw`).
pub fn parse_raw_units(s: &str) -> Result<U256> {
    let v = U256::from_str_radix(s.trim(), 10)
        .map_err(|_| TeleswapError::Validation(format!("invalid raw integer amount: {s:?}")))?;
    if v.is_zero() {
        return Err(TeleswapError::Validation(
            "raw amount must be positive".into(),
        ));
    }
    Ok(v)
}

/// Smallest units → human decimal string for display.
pub fn format_units(units: &str, decimals: u32) -> String {
    let Ok(v) = U256::from_str_radix(units.trim(), 10) else {
        return units.to_string();
    };
    let divisor = U256::from(10u64).pow(U256::from(decimals));
    if divisor.is_zero() {
        return units.to_string();
    }
    let int = v / divisor;
    let frac = v % divisor;
    if frac.is_zero() {
        return int.to_string();
    }
    let frac_str = format!("{frac:0>width$}", width = decimals as usize);
    let trimmed = frac_str.trim_end_matches('0');
    format!("{int}.{trimmed}")
}

/// Render a Decimal without scientific notation or trailing zeros.
pub fn format_decimal(d: Decimal) -> String {
    let s = d.normalize().to_string();
    if s.is_empty() { "0".into() } else { s }
}

/// Apply a percentage slippage to an integer amount string, rounding down:
/// `min_out = amount * (100 - pct) / 100`.
pub fn apply_slippage(amount: &str, pct: Decimal) -> Result<String> {
    if !(Decimal::ZERO..=Decimal::from(100)).contains(&pct) {
        return Err(TeleswapError::Validation(format!(
            "slippage must be between 0 and 100, got {pct}"
        )));
    }
    let v = U256::from_str_radix(amount.trim(), 10)
        .map_err(|_| TeleswapError::Parse(format!("invalid integer amount from API: {amount}")))?;
    // Work in basis points (2 dp of a percent) to stay in integer math.
    let bps = (pct * Decimal::from(100)).round().mantissa().unsigned_abs();
    let keep = U256::from(10_000u64 - u64::try_from(bps).unwrap_or(10_000).min(10_000));
    Ok((v * keep / U256::from(10_000u64)).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;

    #[test]
    fn parse_btc_valid() {
        assert_eq!(
            parse_btc("0.001").unwrap(),
            Decimal::from_str("0.001").unwrap()
        );
        assert_eq!(parse_btc("1").unwrap(), Decimal::ONE);
        assert_eq!(parse_btc("0.00000001").unwrap().scale(), 8);
    }

    #[test]
    fn parse_btc_rejects_bad_input() {
        assert!(parse_btc("abc").is_err());
        assert!(parse_btc("-1").is_err());
        assert!(parse_btc("0").is_err());
        assert!(parse_btc("0.000000001").is_err()); // 9 dp
    }

    #[test]
    fn btc_sats_roundtrip() {
        assert_eq!(btc_to_sats(parse_btc("0.001").unwrap()).unwrap(), 100_000);
        assert_eq!(btc_to_sats(parse_btc("1").unwrap()).unwrap(), 100_000_000);
        assert_eq!(btc_to_sats(parse_btc("0.00000001").unwrap()).unwrap(), 1);
        assert_eq!(sats_to_btc_string(100_000), "0.001");
        assert_eq!(sats_to_btc_string(1), "0.00000001");
        assert_eq!(sats_to_btc_string(150_000_000), "1.5");
    }

    #[test]
    fn token_amount_exact_conversion() {
        // 100 USDT (6 decimals) = 100_000_000
        assert_eq!(
            parse_token_amount("100", 6).unwrap(),
            U256::from(100_000_000u64)
        );
        // 0.5 WETH (18 decimals)
        assert_eq!(
            parse_token_amount("0.5", 18).unwrap(),
            U256::from(500_000_000_000_000_000u64)
        );
        // 1.5 teleBTC (8 decimals)
        assert_eq!(
            parse_token_amount("1.5", 8).unwrap(),
            U256::from(150_000_000u64)
        );
        // Large 18-decimals amount exceeding Decimal's scaling range
        assert_eq!(
            parse_token_amount("1000000", 18).unwrap(),
            U256::from_str_radix("1000000000000000000000000", 10).unwrap()
        );
    }

    #[test]
    fn token_amount_rejects_excess_precision() {
        assert!(parse_token_amount("1.1234567", 6).is_err());
        assert!(parse_token_amount("0", 6).is_err());
        assert!(parse_token_amount("-5", 6).is_err());
    }

    #[test]
    fn format_units_roundtrip() {
        assert_eq!(format_units("100000000", 6), "100");
        assert_eq!(format_units("62439763", 6), "62.439763");
        assert_eq!(
            format_units("851535591365347006444", 18),
            "851.535591365347006444"
        );
        assert_eq!(format_units("160612", 8), "0.00160612");
        assert_eq!(format_units("0", 18), "0");
        assert_eq!(format_units("not-a-number", 18), "not-a-number");
    }

    #[test]
    fn slippage_math() {
        assert_eq!(
            apply_slippage("1000000", Decimal::from(1)).unwrap(),
            "990000"
        );
        assert_eq!(
            apply_slippage("1000000", Decimal::from_str("0.5").unwrap()).unwrap(),
            "995000"
        );
        assert_eq!(apply_slippage("1000000", Decimal::ZERO).unwrap(), "1000000");
        assert!(apply_slippage("1000000", Decimal::from(101)).is_err());
    }

    #[test]
    fn raw_units_validation() {
        assert_eq!(parse_raw_units("12345").unwrap(), U256::from(12345u64));
        assert!(parse_raw_units("0").is_err());
        assert!(parse_raw_units("1.5").is_err());
        assert!(parse_raw_units("0x10").is_err());
    }
}
