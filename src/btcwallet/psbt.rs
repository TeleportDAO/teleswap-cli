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
    let prevouts: Vec<TxOut> = psbt
        .inputs
        .iter()
        .enumerate()
        .map(|(i, input)| spent_output(psbt, i, input))
        .collect::<Result<_>>()?;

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
}
