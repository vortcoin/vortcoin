// =========================================================================
// VORTCOIN CLAIM SIGNING — Ed25519 for cross-node reward migration
// =========================================================================

use ed25519_dalek::{Signer, Verifier, SigningKey, VerifyingKey, Signature};
use sha2::{Sha256, Digest};

const DOMAIN_TAG: &[u8] = b"vortcoin_claim_v1";

pub fn signing_key_from_seed(quantum_seed: &[u8; 64]) -> SigningKey {
    let mut h = Sha256::new();
    h.update(DOMAIN_TAG);
    h.update(quantum_seed);
    let digest = h.finalize();
    let mut seed = [0u8; 32];
    seed.copy_from_slice(&digest[..32]);
    SigningKey::from_bytes(&seed)
}

pub fn sign_claim(
    signing_key: &SigningKey,
    address: &str,
    balance_nano: u64,
    timestamp: u64,
) -> [u8; 64] {
    let msg = build_claim_message(address, balance_nano, timestamp);
    signing_key.sign(&msg).to_bytes()
}

pub fn verify_claim(
    verifying_key: &VerifyingKey,
    address: &str,
    balance_nano: u64,
    timestamp: u64,
    sig_bytes: &[u8],
) -> bool {
    if sig_bytes.len() != 64 { return false; }
    let mut sig_arr = [0u8; 64];
    sig_arr.copy_from_slice(sig_bytes);

    let signature = Signature::from_bytes(&sig_arr);
    let msg = build_claim_message(address, balance_nano, timestamp);
    verifying_key.verify(&msg, &signature).is_ok()
}

pub fn pubkey_hex_from_seed(quantum_seed: &[u8; 64]) -> String {
    let sk = signing_key_from_seed(quantum_seed);
    hex::encode(sk.verifying_key().to_bytes())
}

pub fn parse_pubkey_hex(hex_str: &str) -> Option<VerifyingKey> {
    let bytes = hex::decode(hex_str).ok()?;
    if bytes.len() != 32 { return None; }
    let mut arr = [0u8; 32];
    arr.copy_from_slice(&bytes);
    VerifyingKey::from_bytes(&arr).ok()
}

fn build_claim_message(address: &str, balance_nano: u64, timestamp: u64) -> Vec<u8> {
    let mut msg = Vec::new();
    msg.extend_from_slice(DOMAIN_TAG);
    msg.extend_from_slice(b"|address:");
    msg.extend_from_slice(address.as_bytes());
    msg.extend_from_slice(b"|balance_nano:");
    msg.extend_from_slice(&balance_nano.to_be_bytes());
    msg.extend_from_slice(b"|timestamp:");
    msg.extend_from_slice(&timestamp.to_be_bytes());
    msg
}
