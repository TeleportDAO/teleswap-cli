//! Dynamic ABI encoding of TeleSwap contract calls.
//!
//! The API returns `{contractAddress, method, params, value}` where `params`
//! is a positional JSON array. Rather than hand-mapping each method, the
//! params are coerced against the method's ABI (the `methodABI` fragment the
//! API ships when present, else the vendored ABI JSON) and encoded with
//! alloy's dyn-abi. This keeps the CLI correct even if TeleSwap adds
//! parameters, as long as the vendored ABI is current.

use alloy::dyn_abi::{DynSolType, DynSolValue, JsonAbiExt, Specifier};
use alloy::json_abi::{Function, JsonAbi};
use alloy::primitives::{Address, I256, U256};
use serde_json::Value;

use crate::errors::{Result, TeleswapError};

/// Find `method` in an ABI JSON document (a full ABI array).
pub fn find_function(abi_json: &str, method: &str, param_count: usize) -> Result<Function> {
    let abi: JsonAbi = serde_json::from_str(abi_json)
        .map_err(|e| TeleswapError::Parse(format!("invalid ABI JSON: {e}")))?;
    let overloads = abi.function(method).ok_or_else(|| TeleswapError::Evm {
        message: format!("method {method} not found in ABI"),
        revert: None,
    })?;
    overloads
        .iter()
        .find(|f| f.inputs.len() == param_count)
        .or_else(|| overloads.first())
        .cloned()
        .ok_or_else(|| TeleswapError::Evm {
            message: format!("method {method} has no usable overload"),
            revert: None,
        })
}

/// Build a `Function` from a single ABI fragment (the `methodABI` object the
/// API returns inline).
pub fn function_from_fragment(fragment: &Value) -> Result<Function> {
    serde_json::from_value(fragment.clone())
        .map_err(|e| TeleswapError::Parse(format!("invalid methodABI fragment from API: {e}")))
}

/// Encode `method(params...)` calldata (selector + ABI-encoded args).
pub fn encode_call(function: &Function, params: &[Value]) -> Result<Vec<u8>> {
    if function.inputs.len() != params.len() {
        return Err(TeleswapError::Evm {
            message: format!(
                "method {} expects {} params but the API returned {}",
                function.name,
                function.inputs.len(),
                params.len()
            ),
            revert: None,
        });
    }
    let mut values = Vec::with_capacity(params.len());
    for (param, value) in function.inputs.iter().zip(params) {
        let ty: DynSolType = param
            .resolve()
            .map_err(|e| TeleswapError::Parse(format!("cannot resolve ABI type {param:?}: {e}")))?;
        values.push(json_to_sol(value, &ty).map_err(|e| {
            TeleswapError::Parse(format!(
                "param {:?} does not fit ABI type {ty}: {e}",
                short(value)
            ))
        })?);
    }
    function
        .abi_encode_input(&values)
        .map_err(|e| TeleswapError::Evm {
            message: format!("ABI encoding failed: {e}"),
            revert: None,
        })
}

fn short(v: &Value) -> String {
    let s = v.to_string();
    if s.chars().count() > 60 {
        // Char-safe truncation: API-supplied values may contain multi-byte
        // UTF-8 and this runs on an error-formatting path.
        format!("{}…", s.chars().take(60).collect::<String>())
    } else {
        s
    }
}

/// Coerce a JSON value (as the TeleSwap API emits them) into a DynSolValue.
fn json_to_sol(value: &Value, ty: &DynSolType) -> anyhow::Result<DynSolValue> {
    use anyhow::{anyhow, bail};
    Ok(match ty {
        DynSolType::Address => {
            let s = value
                .as_str()
                .ok_or_else(|| anyhow!("expected address string"))?;
            DynSolValue::Address(s.parse::<Address>()?)
        }
        DynSolType::Uint(bits) => {
            let v = match value {
                Value::String(s) if s.starts_with("0x") => {
                    U256::from_str_radix(s.trim_start_matches("0x"), 16)?
                }
                Value::String(s) => U256::from_str_radix(s, 10)?,
                Value::Number(n) => {
                    let u = n
                        .as_u64()
                        .ok_or_else(|| anyhow!("negative or fractional uint"))?;
                    U256::from(u)
                }
                _ => bail!("expected uint, got {value}"),
            };
            DynSolValue::Uint(v, *bits)
        }
        DynSolType::Int(bits) => {
            let v = match value {
                Value::String(s) => I256::from_dec_str(s)?,
                Value::Number(n) => {
                    let i = n.as_i64().ok_or_else(|| anyhow!("fractional int"))?;
                    I256::try_from(i)?
                }
                _ => bail!("expected int, got {value}"),
            };
            DynSolValue::Int(v, *bits)
        }
        DynSolType::Bool => {
            let b = match value {
                Value::Bool(b) => *b,
                Value::String(s) if s == "true" => true,
                Value::String(s) if s == "false" => false,
                _ => bail!("expected bool, got {value}"),
            };
            DynSolValue::Bool(b)
        }
        DynSolType::Bytes => {
            let s = value
                .as_str()
                .ok_or_else(|| anyhow!("expected hex bytes string"))?;
            DynSolValue::Bytes(alloy::hex::decode(s.trim_start_matches("0x"))?)
        }
        DynSolType::FixedBytes(n) => {
            let s = value
                .as_str()
                .ok_or_else(|| anyhow!("expected hex string"))?;
            let bytes = alloy::hex::decode(s.trim_start_matches("0x"))?;
            if bytes.len() != *n {
                bail!("expected {n} bytes, got {}", bytes.len());
            }
            let mut word = [0u8; 32];
            word[..*n].copy_from_slice(&bytes);
            DynSolValue::FixedBytes(word.into(), *n)
        }
        DynSolType::String => DynSolValue::String(
            value
                .as_str()
                .ok_or_else(|| anyhow!("expected string"))?
                .to_string(),
        ),
        DynSolType::Array(inner) => {
            let arr = value.as_array().ok_or_else(|| anyhow!("expected array"))?;
            DynSolValue::Array(
                arr.iter()
                    .map(|v| json_to_sol(v, inner))
                    .collect::<anyhow::Result<Vec<_>>>()?,
            )
        }
        DynSolType::FixedArray(inner, len) => {
            let arr = value.as_array().ok_or_else(|| anyhow!("expected array"))?;
            if arr.len() != *len {
                bail!("expected fixed array of {len}, got {}", arr.len());
            }
            DynSolValue::FixedArray(
                arr.iter()
                    .map(|v| json_to_sol(v, inner))
                    .collect::<anyhow::Result<Vec<_>>>()?,
            )
        }
        DynSolType::Tuple(types) => {
            // The API emits tuples as positional JSON arrays.
            let arr = value
                .as_array()
                .ok_or_else(|| anyhow!("expected tuple array"))?;
            if arr.len() != types.len() {
                bail!("expected tuple of {}, got {}", types.len(), arr.len());
            }
            DynSolValue::Tuple(
                arr.iter()
                    .zip(types)
                    .map(|(v, t)| json_to_sol(v, t))
                    .collect::<anyhow::Result<Vec<_>>>()?,
            )
        }
        other => bail!("unsupported ABI type {other}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assets;
    use serde_json::json;

    fn fixture_data(name: &str) -> Value {
        let raw = std::fs::read_to_string(format!(
            "{}/tests/fixtures/{name}.json",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap();
        serde_json::from_str::<Value>(&raw).unwrap()["data"].clone()
    }

    #[test]
    fn encodes_base_network_swap_and_unwrap_fixture() {
        // Real params captured from the live API (polygon USDT -> BTC).
        let data = fixture_data("unwrap_inputs_polygon_usdt");
        let params = data["inputs"]["params"].as_array().unwrap();
        let function =
            find_function(assets::CCBURN_ROUTER_ABI, "swapAndUnwrap", params.len()).unwrap();
        let calldata = encode_call(&function, params).unwrap();
        let hex = alloy::hex::encode(&calldata);
        // Selector for swapAndUnwrap(address,uint256[],bool,address[],uint256,bytes,uint8,bytes,uint256)
        assert_eq!(&hex[..8], alloy::hex::encode(function.selector()));
        // Spot-check embedded values: exchange connector address and amount.
        assert!(hex.contains("083ec5df8f7a1160690e979e23b5aaad0b1269eb"));
        assert!(hex.contains(&format!("{:x}", 100_000_000u64)));
        // Locker locking script bytes appear in the tail.
        assert!(hex.contains("0014ba6280d5e911e7a515fe4f4de2acb9cebd77dba6"));
    }

    #[test]
    fn encodes_cross_chain_fixture_via_method_abi() {
        // Ethereum unwrap: tuple param + int64 relayer fee, using the
        // methodABI fragment the API returned inline.
        let data = fixture_data("unwrap_inputs_ethereum");
        let params = data["inputs"]["params"].as_array().unwrap();
        let function = function_from_fragment(&data["methodABI"]).unwrap();
        assert_eq!(function.name, "swapAndUnwrap");
        let calldata = encode_call(&function, params).unwrap();
        let hex = alloy::hex::encode(&calldata);
        assert!(hex.contains("c02aaa39b223fe8d0a0e5c4f27ead9083c756cc2")); // WETH
        assert!(hex.contains("0014a3a619d6c52bb143fb7def7bac8266579151eb6d")); // locker script
    }

    #[test]
    fn cross_chain_fixture_encodes_identically_with_vendored_abi() {
        // The vendored EthConnector ABI must agree byte-for-byte with the
        // API's inline methodABI for the same params.
        let data = fixture_data("unwrap_inputs_ethereum");
        let params = data["inputs"]["params"].as_array().unwrap();
        let from_fragment =
            encode_call(&function_from_fragment(&data["methodABI"]).unwrap(), params).unwrap();
        let from_vendored = encode_call(
            &find_function(assets::ETH_CONNECTOR_ABI, "swapAndUnwrap", params.len()).unwrap(),
            params,
        )
        .unwrap();
        assert_eq!(
            alloy::hex::encode(from_fragment),
            alloy::hex::encode(from_vendored)
        );
    }

    #[test]
    fn encodes_erc20_approve() {
        let function = find_function(assets::ERC20_ABI, "approve", 2).unwrap();
        let calldata = encode_call(
            &function,
            &[
                json!("0x0009876C47F6b2f0BCB41eb9729736757486c75f"),
                json!("100000000"),
            ],
        )
        .unwrap();
        let hex = alloy::hex::encode(&calldata);
        assert!(hex.starts_with("095ea7b3")); // approve(address,uint256) selector
        assert!(hex.contains("0009876c47f6b2f0bcb41eb9729736757486c75f"));
    }

    #[test]
    fn wrong_param_count_is_an_error() {
        let function = find_function(assets::ERC20_ABI, "approve", 2).unwrap();
        let err = encode_call(&function, &[json!("0x00")]).unwrap_err();
        assert!(err.to_string().contains("expects 2 params"));
    }

    #[test]
    fn type_mismatch_is_a_parse_error() {
        let function = find_function(assets::ERC20_ABI, "approve", 2).unwrap();
        let err = encode_call(&function, &[json!("not-an-address"), json!("100")]).unwrap_err();
        assert!(matches!(err, TeleswapError::Parse(_)), "{err}");
    }

    #[test]
    fn unknown_method_is_an_error() {
        assert!(find_function(assets::ERC20_ABI, "definitelyNotAMethod", 0).is_err());
    }
}
