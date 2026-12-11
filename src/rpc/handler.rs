use std::time::{SystemTime, UNIX_EPOCH};
use serde::{Serialize, Deserialize};
use serde_json::{json, Value};
use sha2::{Sha256, Digest};
use warp::{Rejection, Reply};
use crate::models::Account;
use crate::storage::VortcoinStorage;
use crate::consensus::genesis::VORTCOIN_BURN_BLACKHOLE;

// =========================================================================
// PROTOCOL CONSTANTS (Jalur A: era 1,845,000 blocks × 10 VORT × 2 = 36.9M)
// =========================================================================
const BLOCKS_PER_ERA: u64 = 1_845_000;
const INITIAL_REWARD_NANO: u64 = 10_000_000_000;   // 10 VORT
const MAX_SUPPLY_NANO: u64 = 36_900_000_000_000_000;  // 36.9M VORT
const MINING_CHALLENGE_TTL_SECS: u64 = 300;        // 5 minutes
const MINING_DIFFICULTY: u32 = 20;                 // ~1s on modern hardware
const GAS_BURN_RATE_PERMILLE: u64 = 369;           // 36.9%

#[derive(Deserialize, Debug)]
pub struct JsonRpcRequest {
    pub jsonrpc: String,
    pub method: String,
    pub params: Option<Value>,
    pub id: Option<Value>,
}

#[derive(Serialize, Debug)]
pub struct JsonRpcResponse {
    pub jsonrpc: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<Value>,
    pub id: Value,
}

// =========================================================================
// MAIN RPC DISPATCHER
// =========================================================================
pub async fn process_unified_rpc_request(
    body: Value,
    storage: VortcoinStorage,
) -> Result<impl Reply, Rejection> {
    let req_id = body.get("id").cloned().unwrap_or(Value::Null);
    let method = body.get("method").and_then(|m| m.as_str()).unwrap_or("");
    let params = body.get("params");

    let response = match method {
        // ═════════════════════════════════════════════════════════════
        // get_status — network overview
        // ═════════════════════════════════════════════════════════════
        "get_status" => {
            let current_height = storage.read_u64("chain_current_height").max(1);
            let (circ_nano, circ_vort, account_count) = storage.calculate_dynamic_circulating_supply();
            let current_era = ((current_height.saturating_sub(1)) / BLOCKS_PER_ERA) + 1;
            let era_reward = INITIAL_REWARD_NANO >> ((current_era - 1) as u32).min(63);
            let block_reward = (era_reward as f64) / 1e9;

            JsonRpcResponse {
                jsonrpc: "2.0".into(),
                result: Some(json!({
                    "current_block_height": current_height,
                    "current_era": current_era,
                    "block_reward_vort": block_reward,
                    "circulating_supply_nano": circ_nano,
                    "circulating_supply_vort": circ_vort,
                    "total_accounts_count": account_count,
                    "halving_cycle_blocks": BLOCKS_PER_ERA,
                    "max_supply_vort": 36_900_000.0,
                    "network": "vortcoin_mainnet",
                    "consensus": "PoAV"
                })),
                error: None,
                id: req_id,
            }
        }

        // ═════════════════════════════════════════════════════════════
        // get_account_details
        // ═════════════════════════════════════════════════════════════
        "get_account_details" => {
            let address = params.and_then(|p| p.get("address"))
                .and_then(|a| a.as_str()).unwrap_or("");

            if address.is_empty() {
                JsonRpcResponse {
                    jsonrpc: "2.0".into(),
                    result: None,
                    error: Some(json!({"code": -32602, "message": "Missing 'address'"})),
                    id: req_id,
                }
            } else {
                let account = storage.get_or_create_account(address);
                let found = storage.get_account(address).is_some();

                let sys_label = crate::consensus::genesis::system_address_label(address);
                let user_label = storage.db
                    .get(format!("label_{}", address).as_bytes())
                    .ok().flatten()
                    .and_then(|v| String::from_utf8(v.to_vec()).ok());

                let label = sys_label.map(|s| s.to_string()).or(user_label);
                let is_system = sys_label.is_some();

                JsonRpcResponse {
                    jsonrpc: "2.0".into(),
                    result: Some(json!({
                        "address": account.address,
                        "balance_nano": account.balance,
                        "balance_vort": (account.balance as f64) / 1e9,
                        "found": found,
                        "label": label,
                        "is_system_address": is_system,
                        "rwa_holdings_count": account.rwa_holdings.len(),
                        "meme_holdings_count": account.meme_holdings.len(),
                    })),
                    error: None,
                    id: req_id,
                }
            }
        }

        // ═════════════════════════════════════════════════════════════
        // get_mining_challenge — issue PoW challenge (anti-spam gate)
        // ═════════════════════════════════════════════════════════════
        "get_mining_challenge" => {
            let challenge = format!("{:032x}", rand::random::<u128>());
            let expires_at = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs()
                + MINING_CHALLENGE_TTL_SECS;

            storage.db.insert(storage_key(&challenge), &expires_at.to_be_bytes()).ok();
            storage.db.flush().ok();

            JsonRpcResponse {
                jsonrpc: "2.0".into(),
                result: Some(json!({
                    "challenge": challenge,
                    "difficulty": MINING_DIFFICULTY,
                    "expires_in_secs": MINING_CHALLENGE_TTL_SECS
                })),
                error: None,
                id: req_id,
            }
        }

        // ═════════════════════════════════════════════════════════════
        // submit_web_share — PoW-gated mining reward
        // ═════════════════════════════════════════════════════════════
        "submit_web_share" => {
            let worker_wallet = params.and_then(|p| p.get("worker_wallet"))
                .and_then(|w| w.as_str()).unwrap_or("");
            let challenge = params.and_then(|p| p.get("challenge"))
                .and_then(|c| c.as_str()).unwrap_or("");
            let nonce = params.and_then(|p| p.get("nonce"))
                .and_then(|n| n.as_u64());

            if worker_wallet.is_empty() || challenge.is_empty() || nonce.is_none() {
                JsonRpcResponse {
                    jsonrpc: "2.0".into(),
                    result: None,
                    error: Some(json!({"code": -32602, "message": "Missing worker_wallet/challenge/nonce"})),
                    id: req_id,
                }
            } else {
                submit_share_impl(&storage, worker_wallet, challenge, nonce.unwrap(), req_id)
            }
        }

        // ═════════════════════════════════════════════════════════════
        // broadcast_transaction — real transfer with gas burn
        // ═════════════════════════════════════════════════════════════
        "broadcast_transaction" => {
            let from = params.and_then(|p| p.get("from")).and_then(|v| v.as_str()).unwrap_or("");
            let to = params.and_then(|p| p.get("to")).and_then(|v| v.as_str()).unwrap_or("");
            let amount_nano = params.and_then(|p| p.get("amount_nano")).and_then(|v| v.as_u64()).unwrap_or(0);

            if from.is_empty() || to.is_empty() || amount_nano == 0 {
                JsonRpcResponse {
                    jsonrpc: "2.0".into(),
                    result: None,
                    error: Some(json!({"code": -32602, "message": "Missing from/to/amount_nano"})),
                    id: req_id,
                }
            } else {
                let gas_fee = 36_900_000u64;  // 0.0369 VORT
                match storage.transfer_balance(from, to, amount_nano, gas_fee) {
                    Ok((sender_bal, receiver_bal)) => {
                        let burned = (gas_fee * GAS_BURN_RATE_PERMILLE) / 1000;
                        let mut burn = storage.get_or_create_account(VORTCOIN_BURN_BLACKHOLE);
                        burn.balance = burn.balance.saturating_add(burned);
                        let _ = storage.save_account(VORTCOIN_BURN_BLACKHOLE, &burn);

                        let circ = storage.read_u64("chain_circulating_nano");
                        storage.write_u64("chain_circulating_nano", circ.saturating_sub(burned)).ok();

                        let txid = format!("0x{:032x}", rand::random::<u128>());
                        let tx = json!({
                            "txid": txid,
                            "from": from, "to": to,
                            "amount_nano": amount_nano,
                            "gas_fee_nano": gas_fee,
                            "burned_nano": burned,
                            "timestamp": now_secs(),
                        });
                        let _ = storage.db.insert(format!("tx_{}", txid).as_bytes(),
                            serde_json::to_vec(&tx).unwrap_or_default());

                        JsonRpcResponse {
                            jsonrpc: "2.0".into(),
                            result: Some(json!({
                                "status": "success",
                                "txid": txid,
                                "sender_balance_nano": sender_bal,
                                "receiver_balance_nano": receiver_bal,
                                "burned_nano": burned,
                            })),
                            error: None,
                            id: req_id,
                        }
                    },
                    Err(e) => JsonRpcResponse {
                        jsonrpc: "2.0".into(),
                        result: None,
                        error: Some(json!({"code": -32003, "message": e})),
                        id: req_id,
                    },
                }
            }
        }

        // ═════════════════════════════════════════════════════════════
        // EXPLORER — list_recent_blocks
        // ═════════════════════════════════════════════════════════════
        "list_recent_blocks" => {
            let limit = params.and_then(|p| p.get("limit"))
                .and_then(|v| v.as_u64()).unwrap_or(20).min(100) as usize;

            let mut blocks: Vec<Value> = Vec::new();
            for item in storage.db.scan_prefix(b"blk_") {
                if let Ok((_, val)) = item {
                    if let Ok(b) = serde_json::from_slice::<Value>(&val) {
                        blocks.push(b);
                    }
                }
            }
            blocks.sort_by(|a, b| {
                b["height"].as_u64().unwrap_or(0).cmp(&a["height"].as_u64().unwrap_or(0))
            });
            blocks.truncate(limit);

            JsonRpcResponse {
                jsonrpc: "2.0".into(),
                result: Some(json!({
                    "blocks": blocks,
                    "count": blocks.len()
                })),
                error: None,
                id: req_id,
            }
        }

        // ═════════════════════════════════════════════════════════════
        // EXPLORER — get_block_by_height
        // ═════════════════════════════════════════════════════════════
        "get_block_by_height" => {
            let height = params.and_then(|p| p.get("height"))
                .and_then(|v| v.as_u64()).unwrap_or(0);

            let key = format!("blk_{:020}", height);
            match storage.db.get(key.as_bytes()) {
                Ok(Some(v)) => {
                    let block: Value = serde_json::from_slice(&v).unwrap_or(Value::Null);
                    JsonRpcResponse {
                        jsonrpc: "2.0".into(),
                        result: Some(json!({"block": block, "found": true})),
                        error: None,
                        id: req_id,
                    }
                },
                _ => JsonRpcResponse {
                    jsonrpc: "2.0".into(),
                    result: Some(json!({"block": null, "found": false})),
                    error: None,
                    id: req_id,
                },
            }
        }

        // ═════════════════════════════════════════════════════════════
        // EXPLORER — get_explorer_stats
        // ═════════════════════════════════════════════════════════════
        "get_explorer_stats" => {
            let height = storage.read_u64("chain_current_height").max(1);
            let (circ_nano, circ_vort, account_count) = storage.calculate_dynamic_circulating_supply();
            let era = ((height.saturating_sub(1)) / BLOCKS_PER_ERA) + 1;
            let latest_hash = storage.db.get("chain_latest_block_hash")
                .ok().flatten()
                .and_then(|v| String::from_utf8(v.to_vec()).ok())
                .unwrap_or_default();

            JsonRpcResponse {
                jsonrpc: "2.0".into(),
                result: Some(json!({
                    "chain_height": height,
                    "current_era": era,
                    "circulating_nano": circ_nano,
                    "circulating_vort": circ_vort,
                    "max_supply_vort": 36_900_000.0,
                    "total_accounts": account_count,
                    "latest_block_hash": latest_hash,
                    "network": "vortcoin_mainnet"
                })),
                error: None,
                id: req_id,
            }
        }

        // ═════════════════════════════════════════════════════════════
        // EXPLORER — list_top_holders
        // ═════════════════════════════════════════════════════════════
        "list_top_holders" => {
            let limit = params.and_then(|p| p.get("limit"))
                .and_then(|v| v.as_u64()).unwrap_or(20).min(100) as usize;

            let mut holders: Vec<(String, u64)> = Vec::new();
            for item in storage.db.scan_prefix(b"acc_") {
                if let Ok((k, v)) = item {
                    if let Ok(acc) = serde_json::from_slice::<Account>(&v) {
                        let key_str = String::from_utf8_lossy(&k);
                        let addr = key_str.strip_prefix("acc_").unwrap_or(&key_str).to_string();
                        holders.push((addr, acc.balance));
                    }
                }
            }
            holders.sort_by(|a, b| b.1.cmp(&a.1));
            holders.truncate(limit);

            let result: Vec<Value> = holders.iter().map(|(a, b)| json!({
                "address": a,
                "balance_nano": b,
                "balance_vort": (*b as f64) / 1e9,
            })).collect();

            JsonRpcResponse {
                jsonrpc: "2.0".into(),
                result: Some(json!({"holders": result})),
                error: None,
                id: req_id,
            }
        }

        // ═════════════════════════════════════════════════════════════
        // set_account_label — set public label (e.g. "Community Bridge Pool")
        // ═════════════════════════════════════════════════════════════
        "set_account_label" => {
            let address = params.and_then(|p| p.get("address"))
                .and_then(|a| a.as_str()).unwrap_or("");
            let label = params.and_then(|p| p.get("label"))
                .and_then(|l| l.as_str()).unwrap_or("");

            if address.is_empty() || label.is_empty() || label.len() > 64 {
                JsonRpcResponse {
                    jsonrpc: "2.0".into(),
                    result: None,
                    error: Some(json!({"code": -32602, "message": "Missing/oversized address or label"})),
                    id: req_id,
                }
            } else if crate::consensus::genesis::system_address_label(address).is_some() {
                JsonRpcResponse {
                    jsonrpc: "2.0".into(),
                    result: None,
                    error: Some(json!({"code": -32001, "message": "System addresses have fixed labels"})),
                    id: req_id,
                }
            } else {
                let _ = storage.db.insert(format!("label_{}", address).as_bytes(), label.as_bytes());
                let _ = storage.db.flush();
                JsonRpcResponse {
                    jsonrpc: "2.0".into(),
                    result: Some(json!({"status": "label_set", "address": address, "label": label})),
                    error: None,
                    id: req_id,
                }
            }
        }

        // ═════════════════════════════════════════════════════════════
        // DEFAULT — method not found
        // ═════════════════════════════════════════════════════════════
        _ => JsonRpcResponse {
            jsonrpc: "2.0".into(),
            result: None,
            error: Some(json!({"code": -32601, "message": format!("Method not found: {}", method)})),
            id: req_id,
        },
    };

    Ok(warp::reply::json(&response))
}

// =========================================================================
// SHARE SUBMISSION IMPLEMENTATION
// =========================================================================
fn submit_share_impl(
    storage: &VortcoinStorage,
    worker_wallet: &str,
    challenge: &str,
    nonce: u64,
    req_id: Value,
) -> JsonRpcResponse {
    let now = now_secs();

    // 1. Verify challenge exists and not expired
    let challenge_valid = match storage.db.get(storage_key(challenge).as_slice()) {
        Ok(Some(exp_bytes)) if exp_bytes.len() >= 8 => {
            let mut arr = [0u8; 8];
            arr.copy_from_slice(&exp_bytes[..8]);
            u64::from_be_bytes(arr) >= now
        },
        _ => false,
    };

    if !challenge_valid {
        return JsonRpcResponse {
            jsonrpc: "2.0".into(),
            result: None,
            error: Some(json!({"code": -32001, "message": "Challenge expired or not found"})),
            id: req_id,
        };
    }

    // 2. Verify PoW
    let zeros = count_leading_zeros(&challenge, nonce);
    if zeros < MINING_DIFFICULTY {
        return JsonRpcResponse {
            jsonrpc: "2.0".into(),
            result: None,
            error: Some(json!({
                "code": -32002,
                "message": format!("Insufficient PoW: {} < {}", zeros, MINING_DIFFICULTY)
            })),
            id: req_id,
        };
    }

    // 3. Consume challenge (single-use, anti-replay)
    let _ = storage.db.remove(storage_key(challenge).as_slice());

    // 4. Compute reward
    let current_height = storage.read_u64("chain_current_height").max(1);
    let current_era = ((current_height.saturating_sub(1)) / BLOCKS_PER_ERA) + 1;
    let reward_nano = INITIAL_REWARD_NANO >> ((current_era - 1) as u32).min(63);

    let circulating = storage.read_u64("chain_circulating_nano");
    if circulating.saturating_add(reward_nano) > MAX_SUPPLY_NANO {
        return JsonRpcResponse {
            jsonrpc: "2.0".into(),
            result: None,
            error: Some(json!({"code": -32004, "message": "Max supply reached"})),
            id: req_id,
        };
    }

    // 5. Credit worker
    let _ = storage.credit_balance(worker_wallet, reward_nano);

    // 6. Advance chain
    let new_height = current_height + 1;
    storage.write_u64("chain_current_height", new_height).ok();
    storage.write_u64("chain_circulating_nano", circulating.saturating_add(reward_nano)).ok();

    // 7. Persist block record
    let block_hash = persist_block(storage, new_height, worker_wallet, reward_nano, current_era, challenge, nonce);

    let reward_vort = (reward_nano as f64) / 1e9;
    JsonRpcResponse {
        jsonrpc: "2.0".into(),
        result: Some(json!({
            "status": "share_accepted",
            "block_height": new_height,
            "block_hash": block_hash,
            "current_era": current_era,
            "block_reward_allocated": reward_vort,
            "worker_wallet": worker_wallet,
        })),
        error: None,
        id: req_id,
    }
}

// =========================================================================
// BLOCK PERSISTENCE
// =========================================================================
fn persist_block(
    storage: &VortcoinStorage,
    height: u64,
    miner: &str,
    reward_nano: u64,
    era: u64,
    challenge: &str,
    nonce: u64,
) -> String {
    let ts = now_secs();
    let mut hasher = Sha256::new();
    hasher.update(format!("{}:{}:{}:{}:{}:{}", height, miner, reward_nano, challenge, nonce, ts).as_bytes());
    let block_hash = format!("0x{}", hex::encode(hasher.finalize()));

    let block = json!({
        "height": height,
        "miner": miner,
        "reward_nano": reward_nano,
        "era": era,
        "timestamp": ts,
        "block_hash": block_hash,
        "challenge": challenge,
        "nonce": nonce,
    });

    let key = format!("blk_{:020}", height);
    if let Ok(ser) = serde_json::to_vec(&block) {
        let _ = storage.db.insert(key.as_bytes(), ser);
    }
    let _ = storage.db.insert("chain_latest_block_hash", block_hash.as_bytes());
    let _ = storage.db.insert("chain_latest_block_height", &height.to_be_bytes());
    let _ = storage.db.flush();

    block_hash
}

// =========================================================================
// HELPERS
// =========================================================================
fn storage_key(challenge: &str) -> Vec<u8> {
    format!("challenge_{}", challenge).into_bytes()
}

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs()
}

fn count_leading_zeros(challenge: &str, nonce: u64) -> u32 {
    let mut hasher = Sha256::new();
    hasher.update(challenge.as_bytes());
    hasher.update(nonce.to_string().as_bytes());
    let digest = hasher.finalize();
    let mut zeros = 0u32;
    for &b in digest.iter() {
        if b == 0 { zeros += 8; }
        else { zeros += b.leading_zeros(); break; }
    }
    zeros
}
