use std::collections::HashMap;
use crate::models::Account;

// ── SYSTEM ADDRESSES (NO SEED PHRASE — GENESIS ONLY) ─────────────────────

/// Anchor vault — reserves the canonical chain identity. Never holds user funds.
pub const VORTCOIN_ANCHOR_NODE_LOCK: &str =
    "vortcoin_q_pure_anchor_node_matrix_secure_lock";

/// Legacy bridge outlet — DEPRECATED. Kept for genesis bookkeeping only.
/// Do NOT use for user deposits. Use a regular wallet (with seed) instead.
pub const VORTCOIN_CROSS_CHAIN_BRIDGE_OUTLET: &str =
    "vortcoin_q_cross_chain_wrapped_bridge_outlet";

/// Burn blackhole — accumulates burned VORT (deflation proof).
pub const VORTCOIN_BURN_BLACKHOLE: &str =
    "vort_q_burn_blackhole_0x000000000000";

// ── PUBLIC LABELS (for explorer / RPC display) ───────────────────────────

pub fn system_address_label(addr: &str) -> Option<&'static str> {
    match addr {
        VORTCOIN_ANCHOR_NODE_LOCK          => Some("Anchor Vault (Genesis Reserved)"),
        VORTCOIN_CROSS_CHAIN_BRIDGE_OUTLET => Some("Legacy Bridge Vault (Deprecated)"),
        VORTCOIN_BURN_BLACKHOLE            => Some("Burn Blackhole (Deflation Proof)"),
        _ => None,
    }
}

/// Build the initial genesis state. All balances start at 0 (fair launch).
pub fn generate_genesis_ledger() -> HashMap<String, Account> {
    let mut state = HashMap::new();

    for addr in [
        VORTCOIN_ANCHOR_NODE_LOCK,
        VORTCOIN_CROSS_CHAIN_BRIDGE_OUTLET,
        VORTCOIN_BURN_BLACKHOLE,
    ] {
        state.insert(addr.to_string(), Account {
            address: addr.to_string(),
            balance: 0,
            rwa_holdings: HashMap::new(),
            meme_holdings: HashMap::new(),
        });
    }

    state
}