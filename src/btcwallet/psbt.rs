//! Local PSBT signing and finalization.
//!
//! The TeleSwap API returns PSBTs without `bip32_derivation` hints, so the
//! generic `Psbt::sign` key-lookup cannot find our key. Instead each input
//! is signed explicitly: the input's script is checked against the signer's
//! identity, the correct sighash is computed (SIGHASH_ALL for ECDSA types,
//! Default for taproot key-spend), and the final witness / scriptSig is
//! assembled by hand. Every signed transaction is cross-checked against the
//! `possibleTxId` the API predicted, when present.

use std::str::FromStr;

use bitcoin::hashes::Hash;
use bitcoin::key::TapTweak;
use bitcoin::script::PushBytesBuf;
use bitcoin::secp256k1::{Keypair, Message, Secp256k1};
use bitcoin::sighash::{Prevouts, SighashCache};
use bitcoin::{
    Amount, EcdsaSighashType, Psbt, ScriptBuf, TapSighashType, Transaction, TxOut, Witness,
};

use super::BtcSigner;
use crate::errors::{Result, TeleswapError};

/// A signed, finalized transaction ready for broadcast.
#[derive(Debug)]
pub struct SignedTx {
    pub txid: String,
    pub raw_hex: String,
    pub vsize: usize,
    pub fee_sats: Option<u64>,
}

/// Parse a base64 PSBT string.
pub fn parse_psbt(base64_psbt: &str) -> Result<Psbt> {
    Psbt::from_str(base64_psbt.trim())
        .map_err(|e| TeleswapError::Bitcoin(format!("invalid PSBT from API: {e}")))
}

/// Sign every input of `psbt` with `signer`, finalize, and extract the raw
/// transaction. Fails if any input is not spendable by this signer.
pub fn sign_and_finalize(psbt: &mut Psbt, signer: &BtcSigner) -> Result<SignedTx> {
    let secp = Secp256k1::new();
    let tx = psbt.unsigned_tx.clone();

    // Taproot sighashes commit to every spent output, so collect them all
    // up front (all inputs in a TeleSwap wrap PSBT belong to the signer).
    let prevouts = resolve_prevouts(psbt)?;

    let fee_sats = compute_fee(&tx, &prevouts);

    let mut cache = SighashCache::new(&tx);
    let mut finals: Vec<(Option<ScriptBuf>, Witness)> = Vec::with_capacity(psbt.inputs.len());

    for (i, prevout) in prevouts.iter().enumerate() {
        let spk = &prevout.script_pubkey;
        let value = prevout.value;
        let f = if spk.is_p2wpkh() {
            sign_p2wpkh(&secp, &mut cache, i, spk, value, signer)?
        } else if spk.is_p2sh() {
            sign_p2sh_p2wpkh(&secp, &mut cache, i, spk, value, signer)?
        } else if spk.is_p2pkh() {
            sign_p2pkh(&secp, &mut cache, i, spk, signer)?
        } else if spk.is_p2tr() {
            sign_p2tr(&secp, &mut cache, i, &prevouts, spk, signer)?
        } else {
            return Err(TeleswapError::Bitcoin(format!(
                "input {i} has an unsupported script type: {spk}"
            )));
        };
        finals.push(f);
    }

    for (i, (script_sig, witness)) in finals.into_iter().enumerate() {
        let input = &mut psbt.inputs[i];
        input.final_script_sig = script_sig;
        input.final_script_witness = Some(witness);
        // Spec-compliant finalization: drop signing artifacts.
        input.partial_sigs.clear();
        input.sighash_type = None;
        input.redeem_script = None;
        input.witness_script = None;
        input.bip32_derivation.clear();
    }

    let final_tx = psbt
        .clone()
        .extract_tx()
        .map_err(|e| TeleswapError::Bitcoin(format!("failed to extract transaction: {e}")))?;
    Ok(SignedTx {
        txid: final_tx.compute_txid().to_string(),
        raw_hex: bitcoin::consensus::encode::serialize_hex(&final_tx),
        vsize: final_tx.vsize(),
        fee_sats,
    })
}

/// Resolve every input's spent `TxOut` (from witness_utxo/non_witness_utxo).
fn resolve_prevouts(psbt: &Psbt) -> Result<Vec<TxOut>> {
    psbt.inputs
        .iter()
        .enumerate()
        .map(|(i, input)| spent_output(psbt, i, input))
        .collect()
}

/// Resolve the TxOut an input spends, from witness_utxo or non_witness_utxo.
fn spent_output(psbt: &Psbt, index: usize, input: &bitcoin::psbt::Input) -> Result<TxOut> {
    if let Some(ref utxo) = input.witness_utxo {
        return Ok(utxo.clone());
    }
    if let Some(ref prev_tx) = input.non_witness_utxo {
        let outpoint = psbt.unsigned_tx.input[index].previous_output;
        if prev_tx.compute_txid() != outpoint.txid {
            return Err(TeleswapError::Bitcoin(format!(
                "input {index}: non_witness_utxo txid does not match the outpoint \
                 (PSBT is inconsistent)"
            )));
        }
        return prev_tx
            .output
            .get(outpoint.vout as usize)
            .cloned()
            .ok_or_else(|| {
                TeleswapError::Bitcoin(format!("input {index}: outpoint vout out of range"))
            });
    }
    Err(TeleswapError::Bitcoin(format!(
        "input {index} carries neither witness_utxo nor non_witness_utxo; cannot sign"
    )))
}

fn compute_fee(tx: &Transaction, prevouts: &[TxOut]) -> Option<u64> {
    let total_in: u64 = prevouts.iter().map(|o| o.value.to_sat()).sum();
    let total_out: u64 = tx.output.iter().map(|o| o.value.to_sat()).sum();
    total_in.checked_sub(total_out)
}

/// Fail-closed policy for an API-built wrap PSBT.
///
/// [`sign_and_finalize`] only proves each *input* is ours. These checks prove
/// the *outputs* match what the user agreed to, so a compromised API (or a
/// malicious `--api-url`) cannot craft a PSBT that drains the wallet to an
/// attacker, redirects the change, inflates the fee, or re-points the minted
/// tokens to a different EVM recipient. Everything is validated against the
/// parsed PSBT transaction and its resolved prevouts — never the API's JSON
/// decomposition (`outputs`/`change`/`fee`/`possibleTxId`), which is equally
/// untrusted.
pub struct WrapPolicy<'a> {
    /// The configured signer; its address is an implicit change destination.
    pub signer: &'a BtcSigner,
    /// Explicit `--change-address` script, when the user set one.
    pub change_script: Option<ScriptBuf>,
    /// The wrap amount the user confirmed, in satoshis.
    pub amount_sats: u64,
    /// The 20-byte EVM recipient the minted tokens must be committed to.
    pub recipient_evm: [u8; 20],
    /// Sweep mode (`--full-amount`): the locker payment is bounded by the
    /// wallet balance rather than the nominal amount, so the exact-amount
    /// check is relaxed to an upper bound.
    pub full_amount: bool,
    /// Upper bound on the acceptable Bitcoin network fee (satoshis).
    pub max_fee_sats: u64,
}

/// Verify an unsigned wrap PSBT against [`WrapPolicy`]; error (fail closed)
/// on anything that would move funds contrary to what the user approved.
pub fn validate_wrap_psbt(psbt: &Psbt, policy: &WrapPolicy) -> Result<()> {
    let tx = &psbt.unsigned_tx;
    let prevouts = resolve_prevouts(psbt)?;
    let total_in: u64 = prevouts.iter().map(|o| o.value.to_sat()).sum();
    let total_out: u64 = tx.output.iter().map(|o| o.value.to_sat()).sum();
    let fee = total_in.checked_sub(total_out).ok_or_else(|| {
        TeleswapError::Bitcoin(
            "wrap PSBT outputs exceed inputs (would create value); refusing to sign".into(),
        )
    })?;
    if fee > policy.max_fee_sats {
        return Err(TeleswapError::Bitcoin(format!(
            "wrap PSBT fee {fee} sats exceeds the safety limit of {} sats; \
             refusing to sign (possible compromised API or --api-url)",
            policy.max_fee_sats
        )));
    }

    // Outputs paying an address the user controls are change, not an outflow.
    let own = policy.signer.address.script_pubkey();

    let mut op_return_outputs = 0usize;
    let mut recipient_committed = false;
    let mut payment_sats: u64 = 0;
    let mut payment_outputs = 0usize;

    for out in &tx.output {
        let spk = &out.script_pubkey;
        if spk.is_op_return() {
            op_return_outputs += 1;
            if out.value != Amount::ZERO {
                return Err(TeleswapError::Bitcoin(format!(
                    "wrap PSBT OP_RETURN output carries {} sats; refusing to sign",
                    out.value.to_sat()
                )));
            }
            // The request payload commits to the EVM recipient; a compromised
            // API redirecting the mint would drop those bytes.
            if spk
                .as_bytes()
                .windows(policy.recipient_evm.len())
                .any(|w| w == policy.recipient_evm)
            {
                recipient_committed = true;
            }
        } else if *spk == own || policy.change_script.as_ref() == Some(spk) {
            // Change back to the user — not an outflow.
        } else {
            payment_sats = payment_sats.saturating_add(out.value.to_sat());
            payment_outputs += 1;
        }
    }

    if op_return_outputs != 1 {
        return Err(TeleswapError::Bitcoin(format!(
            "wrap PSBT has {op_return_outputs} OP_RETURN outputs (expected exactly 1); \
             refusing to sign"
        )));
    }
    if !recipient_committed {
        return Err(TeleswapError::Bitcoin(
            "wrap PSBT OP_RETURN does not commit to your EVM recipient; the minted \
             tokens could be redirected — refusing to sign (possible compromised API \
             or --api-url)"
                .into(),
        ));
    }
    if payment_outputs != 1 {
        return Err(TeleswapError::Bitcoin(format!(
            "wrap PSBT pays {payment_outputs} non-change outputs (expected exactly 1 \
             locker deposit); refusing to sign (possible compromised API or --api-url)"
        )));
    }
    // The single non-change payment is the locker deposit. It must not exceed
    // what the user agreed to wrap; outside sweep mode it must equal it.
    if policy.full_amount {
        if payment_sats > total_in {
            return Err(TeleswapError::Bitcoin(
                "wrap PSBT locker deposit exceeds total inputs; refusing to sign".into(),
            ));
        }
    } else if payment_sats != policy.amount_sats {
        return Err(TeleswapError::Bitcoin(format!(
            "wrap PSBT sends {payment_sats} sats to the locker but you approved \
             {} sats; refusing to sign (possible compromised API or --api-url)",
            policy.amount_sats
        )));
    }
    Ok(())
}

fn ecdsa_sig_bytes(
    secp: &Secp256k1<bitcoin::secp256k1::All>,
    msg: &Message,
    signer: &BtcSigner,
) -> Vec<u8> {
    let sig = secp.sign_ecdsa(msg, &signer.secret_key);
    bitcoin::ecdsa::Signature {
        signature: sig,
        sighash_type: EcdsaSighashType::All,
    }
    .to_vec()
}

fn sign_p2wpkh(
    secp: &Secp256k1<bitcoin::secp256k1::All>,
    cache: &mut SighashCache<&Transaction>,
    index: usize,
    script_pubkey: &ScriptBuf,
    value: Amount,
    signer: &BtcSigner,
) -> Result<(Option<ScriptBuf>, Witness)> {
    let expected = ScriptBuf::new_p2wpkh(
        &signer
            .public_key
            .wpubkey_hash()
            .map_err(|_| TeleswapError::Bitcoin("uncompressed key for p2wpkh".into()))?,
    );
    if *script_pubkey != expected {
        return Err(not_ours(index, "p2wpkh"));
    }
    let sighash = cache
        .p2wpkh_signature_hash(index, script_pubkey, value, EcdsaSighashType::All)
        .map_err(|e| TeleswapError::Bitcoin(format!("sighash for input {index}: {e}")))?;
    let msg = Message::from_digest(sighash.to_byte_array());
    let sig = ecdsa_sig_bytes(secp, &msg, signer);
    let witness = Witness::from_slice(&[sig.as_slice(), &signer.public_key.to_bytes()]);
    Ok((None, witness))
}

fn sign_p2sh_p2wpkh(
    secp: &Secp256k1<bitcoin::secp256k1::All>,
    cache: &mut SighashCache<&Transaction>,
    index: usize,
    script_pubkey: &ScriptBuf,
    value: Amount,
    signer: &BtcSigner,
) -> Result<(Option<ScriptBuf>, Witness)> {
    let redeem_script = ScriptBuf::new_p2wpkh(
        &signer
            .public_key
            .wpubkey_hash()
            .map_err(|_| TeleswapError::Bitcoin("uncompressed key for p2sh-p2wpkh".into()))?,
    );
    let expected = ScriptBuf::new_p2sh(&redeem_script.script_hash());
    if *script_pubkey != expected {
        return Err(not_ours(index, "p2sh-p2wpkh"));
    }
    // Nested segwit signs exactly like p2wpkh over the redeem script.
    let sighash = cache
        .p2wpkh_signature_hash(index, &redeem_script, value, EcdsaSighashType::All)
        .map_err(|e| TeleswapError::Bitcoin(format!("sighash for input {index}: {e}")))?;
    let msg = Message::from_digest(sighash.to_byte_array());
    let sig = ecdsa_sig_bytes(secp, &msg, signer);
    let witness = Witness::from_slice(&[sig.as_slice(), &signer.public_key.to_bytes()]);
    let push = PushBytesBuf::try_from(redeem_script.into_bytes())
        .map_err(|_| TeleswapError::Bitcoin("redeem script too long".into()))?;
    let script_sig = bitcoin::script::Builder::new()
        .push_slice(push)
        .into_script();
    Ok((Some(script_sig), witness))
}

fn sign_p2pkh(
    secp: &Secp256k1<bitcoin::secp256k1::All>,
    cache: &mut SighashCache<&Transaction>,
    index: usize,
    script_pubkey: &ScriptBuf,
    signer: &BtcSigner,
) -> Result<(Option<ScriptBuf>, Witness)> {
    let expected = ScriptBuf::new_p2pkh(&signer.public_key.pubkey_hash());
    if *script_pubkey != expected {
        return Err(not_ours(index, "p2pkh"));
    }
    let sighash = cache
        .legacy_signature_hash(index, script_pubkey, EcdsaSighashType::All.to_u32())
        .map_err(|e| TeleswapError::Bitcoin(format!("sighash for input {index}: {e}")))?;
    let msg = Message::from_digest(sighash.to_byte_array());
    let sig = ecdsa_sig_bytes(secp, &msg, signer);
    let sig_push = PushBytesBuf::try_from(sig)
        .map_err(|_| TeleswapError::Bitcoin("signature too long".into()))?;
    let key_push = PushBytesBuf::try_from(signer.public_key.to_bytes())
        .map_err(|_| TeleswapError::Bitcoin("public key too long".into()))?;
    let script_sig = bitcoin::script::Builder::new()
        .push_slice(sig_push)
        .push_slice(key_push)
        .into_script();
    Ok((Some(script_sig), Witness::new()))
}

fn sign_p2tr(
    secp: &Secp256k1<bitcoin::secp256k1::All>,
    cache: &mut SighashCache<&Transaction>,
    index: usize,
    prevouts: &[TxOut],
    script_pubkey: &ScriptBuf,
    signer: &BtcSigner,
) -> Result<(Option<ScriptBuf>, Witness)> {
    let keypair = Keypair::from_secret_key(secp, &signer.secret_key);
    // BIP341 key-spend: tweak the internal key with an empty merkle root.
    let tweaked = keypair.tap_tweak(secp, None);
    let (output_key, _) = tweaked.to_keypair().x_only_public_key();
    let expected = ScriptBuf::new_p2tr_tweaked(
        bitcoin::key::TweakedPublicKey::dangerous_assume_tweaked(output_key),
    );
    if *script_pubkey != expected {
        return Err(not_ours(index, "p2tr"));
    }
    let sighash = cache
        .taproot_key_spend_signature_hash(index, &Prevouts::All(prevouts), TapSighashType::Default)
        .map_err(|e| TeleswapError::Bitcoin(format!("taproot sighash for input {index}: {e}")))?;
    let msg = Message::from_digest(sighash.to_byte_array());
    let sig = secp.sign_schnorr(&msg, &tweaked.to_keypair());
    let taproot_sig = bitcoin::taproot::Signature {
        signature: sig,
        sighash_type: TapSighashType::Default,
    };
    Ok((None, Witness::from_slice(&[taproot_sig.to_vec()])))
}

fn not_ours(index: usize, kind: &str) -> TeleswapError {
    TeleswapError::Bitcoin(format!(
        "input {index} ({kind}) is not spendable by the configured key; \
         the PSBT references a different address"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::btcwallet::BtcAddressType;
    use crate::config::SecretValue;
    use bitcoin::Network;

    const TEST_MNEMONIC: &str = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";

    fn signer(t: BtcAddressType) -> BtcSigner {
        BtcSigner::from_mnemonic(
            &SecretValue::new(TEST_MNEMONIC.into()),
            None,
            t,
            Network::Bitcoin,
        )
        .unwrap()
    }

    fn fixture_psbt(name: &str) -> Psbt {
        let raw = std::fs::read_to_string(format!(
            "{}/tests/fixtures/{name}.json",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap();
        let v: serde_json::Value = serde_json::from_str(&raw).unwrap();
        parse_psbt(v["data"]["unsignedTransaction"].as_str().unwrap()).unwrap()
    }

    fn fixture_possible_txid(name: &str) -> String {
        let raw = std::fs::read_to_string(format!(
            "{}/tests/fixtures/{name}.json",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap();
        let v: serde_json::Value = serde_json::from_str(&raw).unwrap();
        v["data"]["possibleTxId"].as_str().unwrap().to_string()
    }

    #[test]
    fn signs_real_p2wpkh_psbt_and_matches_possible_txid() {
        // Fixture captured from the live API for the BIP84 test key. For
        // segwit inputs the txid does not depend on the witness, so the
        // locally-computed txid must equal the API's possibleTxId exactly.
        let mut psbt = fixture_psbt("wrap_unsigned_polygon");
        let signed = sign_and_finalize(&mut psbt, &signer(BtcAddressType::P2wpkh)).unwrap();
        assert_eq!(signed.txid, fixture_possible_txid("wrap_unsigned_polygon"));
        assert_eq!(signed.fee_sats, Some(468));
        assert!(!signed.raw_hex.is_empty());
        // Witness present: raw tx contains segwit marker 0001.
        assert!(signed.raw_hex.starts_with("02000000000101"));
    }

    #[test]
    fn signs_p2tr_psbt() {
        let mut psbt = fixture_psbt("wrap_unsigned_p2tr");
        // The p2tr fixture was requested for the BIP86 reference address,
        // which our signer reproduces with an explicit 86' path.
        let signer = BtcSigner::from_mnemonic(
            &SecretValue::new(TEST_MNEMONIC.into()),
            Some("m/86'/0'/0'/0/0"),
            BtcAddressType::P2tr,
            Network::Bitcoin,
        )
        .unwrap();
        let signed = sign_and_finalize(&mut psbt, &signer).unwrap();
        assert_eq!(signed.txid, fixture_possible_txid("wrap_unsigned_p2tr"));
    }

    #[test]
    fn signs_p2pkh_psbt_with_non_witness_utxo() {
        // The API refuses to build p2pkh PSBTs over synthetic UTXOs (it
        // must fetch the real previous transaction), so this constructs an
        // equivalent PSBT locally: a synthetic funding tx paying the test
        // key, spent by a wrap-shaped transaction.
        use bitcoin::absolute::LockTime;
        use bitcoin::transaction::Version;
        use bitcoin::{Amount, OutPoint, Sequence, TxIn};

        let signer = signer(BtcAddressType::P2pkh);
        let funding = Transaction {
            version: Version::TWO,
            lock_time: LockTime::ZERO,
            input: vec![],
            output: vec![bitcoin::TxOut {
                value: Amount::from_sat(500_000),
                script_pubkey: signer.address.script_pubkey(),
            }],
        };
        let spend = Transaction {
            version: Version::TWO,
            lock_time: LockTime::ZERO,
            input: vec![TxIn {
                previous_output: OutPoint {
                    txid: funding.compute_txid(),
                    vout: 0,
                },
                script_sig: ScriptBuf::new(),
                sequence: Sequence::MAX,
                witness: Witness::new(),
            }],
            output: vec![bitcoin::TxOut {
                value: Amount::from_sat(499_000),
                script_pubkey: signer.address.script_pubkey(),
            }],
        };
        let mut psbt = Psbt::from_unsigned_tx(spend).unwrap();
        psbt.inputs[0].non_witness_utxo = Some(funding);

        let signed = sign_and_finalize(&mut psbt, &signer).unwrap();
        assert_eq!(signed.txid.len(), 64);
        assert!(
            !signed.raw_hex.starts_with("02000000000101"),
            "legacy tx must not have a witness"
        );
        assert_eq!(signed.fee_sats, Some(1_000));
    }

    #[test]
    fn signs_p2sh_p2wpkh_psbt() {
        // API fixture over a synthetic UTXO. The API does not predict a
        // txid for p2sh-p2wpkh (the final scriptSig affects it), so assert
        // the signed structure: segwit envelope + redeem-script scriptSig.
        let mut psbt = fixture_psbt("wrap_unsigned_p2sh");
        let signed = sign_and_finalize(&mut psbt, &signer(BtcAddressType::P2shP2wpkh)).unwrap();
        assert_eq!(signed.txid.len(), 64);
        assert!(
            signed.raw_hex.starts_with("02000000000101"),
            "segwit envelope expected"
        );
        // scriptSig = push(0x16) of the p2wpkh redeem script 0x0014<hash20>.
        assert!(
            signed
                .raw_hex
                .contains("17160014f990679acafe25c27615373b40bf22446d24ff44")
        );
    }

    #[test]
    fn refuses_to_sign_someone_elses_psbt() {
        let mut psbt = fixture_psbt("wrap_unsigned_polygon");
        // p2pkh signer cannot satisfy the p2wpkh input.
        let err = sign_and_finalize(&mut psbt, &signer(BtcAddressType::P2pkh)).unwrap_err();
        assert!(err.to_string().contains("not spendable"), "{err}");
    }

    #[test]
    fn rejects_garbage_psbt() {
        assert!(parse_psbt("definitely-not-a-psbt").is_err());
        assert!(parse_psbt("cHNidP8BAAAA").is_err());
    }

    // ---- WrapPolicy fail-closed output validation ------------------------

    /// The EVM recipient committed in the `wrap_unsigned_polygon` OP_RETURN.
    const RECIPIENT: [u8; 20] = [
        0x9b, 0xa9, 0x3c, 0x49, 0x5b, 0xec, 0xac, 0xb6, 0x3f, 0xc2, 0xb9, 0xcd, 0xbb, 0x6e, 0x8a,
        0x22, 0x08, 0xa1, 0x36, 0x63,
    ];

    fn wrap_policy(signer: &BtcSigner) -> WrapPolicy<'_> {
        WrapPolicy {
            signer,
            change_script: None,
            amount_sats: 100_000, // fixture wraps 0.001 BTC
            recipient_evm: RECIPIENT,
            full_amount: false,
            max_fee_sats: 1_000_000,
        }
    }

    #[test]
    fn wrap_policy_accepts_the_honest_fixture_psbt() {
        let signer = signer(BtcAddressType::P2wpkh);
        let psbt = fixture_psbt("wrap_unsigned_polygon");
        // Sanity: the fixture really is 3 outputs (locker, OP_RETURN, change).
        assert_eq!(psbt.unsigned_tx.output.len(), 3);
        assert!(validate_wrap_psbt(&psbt, &wrap_policy(&signer)).is_ok());
    }

    #[test]
    fn wrap_policy_rejects_drained_change_to_attacker() {
        // Malicious API: redirect the "change" to an address we don't own
        // (reuse the locker script as a stand-in foreign address). Now two
        // outputs are non-change → the single-payment invariant fails.
        let signer = signer(BtcAddressType::P2wpkh);
        let mut psbt = fixture_psbt("wrap_unsigned_polygon");
        let foreign = psbt.unsigned_tx.output[0].script_pubkey.clone();
        psbt.unsigned_tx.output[2].script_pubkey = foreign;
        let err = validate_wrap_psbt(&psbt, &wrap_policy(&signer)).unwrap_err();
        assert!(err.to_string().contains("non-change outputs"), "{err}");
    }

    #[test]
    fn wrap_policy_rejects_inflated_locker_payment() {
        // Malicious API: send more than the user approved to the locker.
        let signer = signer(BtcAddressType::P2wpkh);
        let mut psbt = fixture_psbt("wrap_unsigned_polygon");
        psbt.unsigned_tx.output[0].value = Amount::from_sat(200_000);
        // Balance it by shrinking change so inputs still cover outputs.
        psbt.unsigned_tx.output[2].value = Amount::from_sat(299_532);
        let err = validate_wrap_psbt(&psbt, &wrap_policy(&signer)).unwrap_err();
        assert!(err.to_string().contains("approved 100000 sats"), "{err}");
    }

    #[test]
    fn wrap_policy_rejects_redirected_mint_recipient() {
        // The BTC still goes to the locker, but the OP_RETURN commits to a
        // different EVM address — the minted tokens would land elsewhere.
        let signer = signer(BtcAddressType::P2wpkh);
        let psbt = fixture_psbt("wrap_unsigned_polygon");
        let mut policy = wrap_policy(&signer);
        policy.recipient_evm = [0xab; 20]; // not the committed recipient
        let err = validate_wrap_psbt(&psbt, &policy).unwrap_err();
        assert!(err.to_string().contains("does not commit"), "{err}");
    }

    #[test]
    fn wrap_policy_rejects_missing_op_return() {
        let signer = signer(BtcAddressType::P2wpkh);
        let mut psbt = fixture_psbt("wrap_unsigned_polygon");
        psbt.unsigned_tx.output.remove(1); // drop the OP_RETURN
        let err = validate_wrap_psbt(&psbt, &wrap_policy(&signer)).unwrap_err();
        assert!(err.to_string().contains("OP_RETURN"), "{err}");
    }

    #[test]
    fn wrap_policy_rejects_fee_over_the_cap() {
        // Malicious API: burn the surplus as miner fee by zeroing the change.
        let signer = signer(BtcAddressType::P2wpkh);
        let mut psbt = fixture_psbt("wrap_unsigned_polygon");
        psbt.unsigned_tx.output.remove(2); // remove change → fee = 400k sats
        let mut policy = wrap_policy(&signer);
        policy.max_fee_sats = 1_000; // realistic cap
        let err = validate_wrap_psbt(&psbt, &policy).unwrap_err();
        assert!(
            err.to_string().contains("exceeds the safety limit"),
            "{err}"
        );
    }

    #[test]
    fn wrap_policy_rejects_wrong_approved_amount() {
        // The PSBT is honest but the user approved a different amount.
        let signer = signer(BtcAddressType::P2wpkh);
        let psbt = fixture_psbt("wrap_unsigned_polygon");
        let mut policy = wrap_policy(&signer);
        policy.amount_sats = 250_000;
        assert!(validate_wrap_psbt(&psbt, &policy).is_err());
    }
}
