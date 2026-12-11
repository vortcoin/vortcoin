use sled::Db;
use serde::Serialize;
use std::collections::HashMap;
use crate::models::Account;

/// Prefix untuk semua account (wajib konsisten dengan scan_prefix)
const ACC_PREFIX: &str = "acc_";
/// Prefix untuk block records
const BLK_PREFIX: &str = "blk_";
/// Prefix untuk challenge (anti-replay)
const CHALLENGE_PREFIX: &str = "challenge_";
/// Prefix untuk claim proof (idempotency)
const CLAIM_PREFIX: &str = "claim_";
/// Prefix untuk admin manual credit
const ADMIN_CREDIT_PREFIX: &str = "admin_credit_";

#[derive(Clone)]
pub struct VortcoinStorage {
    pub db: Db,
}

impl VortcoinStorage {
    pub fn init(path: &str) -> Self {
        match sled::open(path) {
            Ok(database) => VortcoinStorage { db: database },
            Err(_e) => {
                eprintln!("====================================================");
                eprintln!("[VORTCOIN LEDGER] DATABASE LOCKED");
                eprintln!("====================================================");
                eprintln!("Your PoAV node is already running in another process.");
                eprintln!("To query the running node without stopping it, use:");
                eprintln!("  curl -s -X POST http://localhost:8545/rpc \\");
                eprintln!("    -H \"Content-Type: application/json\" \\");
                eprintln!("    -d '{{\"jsonrpc\":\"2.0\",\"method\":\"get_account_details\",\"params\":{{\"address\":\"YOUR_WALLET\"}},\"id\":1}}'");
                eprintln!("====================================================");
                std::process::exit(1);
            }
        }
    }

    // ─────────────────────────────────────────────────────────────
    // KEY HELPERS
    // ─────────────────────────────────────────────────────────────

    fn account_key(address: &str) -> Vec<u8> {
        format!("{}{}", ACC_PREFIX, address).into_bytes()
    }

    pub fn block_key(height: u64) -> Vec<u8> {
        format!("{}{:020}", BLK_PREFIX, height).into_bytes()
    }

    pub fn challenge_key(challenge: &str) -> Vec<u8> {
        format!("{}{}", CHALLENGE_PREFIX, challenge).into_bytes()
    }

    pub fn claim_key(address: &str) -> Vec<u8> {
        format!("{}{}", CLAIM_PREFIX, address).into_bytes()
    }

    pub fn admin_credit_key(txid: &str) -> Vec<u8> {
        format!("{}{}", ADMIN_CREDIT_PREFIX, txid).into_bytes()
    }

    // ─────────────────────────────────────────────────────────────
    // ACCOUNT OPERATIONS
    // ─────────────────────────────────────────────────────────────

    pub fn save_account<T: Serialize>(&self, address: &str, account: &T) -> Result<(), &'static str> {
        let serialized = serde_json::to_vec(account)
            .map_err(|_| "Failed to serialize account")?;
        self.db.insert(Self::account_key(address), serialized)
            .map_err(|_| "Failed to write account to disk")?;
        self.db.flush().map_err(|_| "Failed to flush account")?;
        Ok(())
    }

    pub fn get_account(&self, address: &str) -> Option<Vec<u8>> {
        self.db.get(Self::account_key(address))
            .ok()
            .flatten()
            .map(|v| v.to_vec())
    }

    pub fn get_or_create_account(&self, address: &str) -> Account {
        if let Some(bytes) = self.get_account(address) {
            if let Ok(acc) = serde_json::from_slice::<Account>(&bytes) {
                return acc;
            }
        }
        Account {
            address: address.to_string(),
            balance: 0,
            rwa_holdings: HashMap::new(),
            meme_holdings: HashMap::new(),
        }
    }

    // ─────────────────────────────────────────────────────────────
    // CIRCULATING SUPPLY (from real accounts)
    // ─────────────────────────────────────────────────────────────

    pub fn calculate_dynamic_circulating_supply(&self) -> (u128, f64, u64) {
        let mut total_nano: u128 = 0;
        let mut account_count: u64 = 0;

        for item in self.db.scan_prefix(ACC_PREFIX.as_bytes()) {
            if let Ok((_, val)) = item {
                if let Ok(account) = serde_json::from_slice::<Account>(&val) {
                    total_nano = total_nano.saturating_add(account.balance as u128);
                    account_count += 1;
                }
            }
        }

        let total_vort = (total_nano as f64) / 1_000_000_000.0;
        (total_nano, total_vort, account_count)
    }

    // ─────────────────────────────────────────────────────────────
    // U64 COUNTER HELPERS (for chain state)
    // ─────────────────────────────────────────────────────────────

    pub fn read_u64(&self, key: &str) -> u64 {
        match self.db.get(key.as_bytes()) {
            Ok(Some(bytes)) if bytes.len() >= 8 => {
                let mut arr = [0u8; 8];
                arr.copy_from_slice(&bytes[..8]);
                u64::from_be_bytes(arr)
            },
            _ => 0,
        }
    }

    pub fn write_u64(&self, key: &str, val: u64) -> Result<(), &'static str> {
        self.db.insert(key.as_bytes(), &val.to_be_bytes())
            .map_err(|_| "Failed to write counter")?;
        self.db.flush().map_err(|_| "Failed to flush counter")?;
        Ok(())
    }

    // ─────────────────────────────────────────────────────────────
    // BALANCE OPERATIONS
    // ─────────────────────────────────────────────────────────────

    pub fn credit_balance(&self, address: &str, amount_nano: u64) -> Result<u64, &'static str> {
        let mut account = self.get_or_create_account(address);
        account.balance = account.balance.saturating_add(amount_nano);
        self.save_account(address, &account)?;
        Ok(account.balance)
    }

    pub fn transfer_balance(
        &self,
        from: &str,
        to: &str,
        amount_nano: u64,
        gas_fee_nano: u64,
    ) -> Result<(u64, u64), String> {
        let total_deduction = amount_nano.checked_add(gas_fee_nano)
            .ok_or_else(|| "Overflow calculating deduction".to_string())?;

        let mut sender = self.get_or_create_account(from);
        if sender.balance < total_deduction {
            return Err(format!(
                "Insufficient balance. Required: {} nano, Available: {} nano",
                total_deduction, sender.balance
            ));
        }

        let mut receiver = self.get_or_create_account(to);
        sender.balance -= total_deduction;
        receiver.balance = receiver.balance.saturating_add(amount_nano);

        self.save_account(from, &sender).map_err(|e| e.to_string())?;
        self.save_account(to, &receiver).map_err(|e| e.to_string())?;

        Ok((sender.balance, receiver.balance))
    }

    // ─────────────────────────────────────────────────────────────
    // MIGRATION — rekey old prefixless accounts to acc_
    // ─────────────────────────────────────────────────────────────

    pub fn migrate_prefixes(&self) -> (u64, u64) {
        println!("[MIGRATE] Scanning for prefixless account keys...");

        let mut to_migrate: Vec<(Vec<u8>, Vec<u8>, Vec<u8>)> = Vec::new();
        let system_prefixes = [
            "acc_", "blk_", "challenge_", "claim_", "admin_credit_",
            "chain_", "system_", "network_", "vort_",
        ];

        for item in self.db.iter() {
            if let Ok((k, v)) = item {
                let key_str = String::from_utf8_lossy(&k);
                let is_system = system_prefixes.iter().any(|p| key_str.starts_with(p));
                if is_system { continue; }

                // Consider it an old account if it looks like a vort_q_ address or valid JSON Account
                let looks_like_address = key_str.starts_with("vort_") || key_str.starts_with("vortcoin_");
                let looks_like_account = serde_json::from_slice::<Account>(&v).is_ok();

                if looks_like_address || looks_like_account {
                    let new_key = format!("{}{}", ACC_PREFIX, key_str);
                    to_migrate.push((new_key.into_bytes(), k.to_vec(), v.to_vec()));
                }
            }
        }

        let mut migrated = 0u64;
        let mut errors = 0u64;
        for (new_key, old_key, val) in to_migrate {
            match self.db.insert(&new_key, val) {
                Ok(_) => {
                    let _ = self.db.remove(&old_key);
                    migrated += 1;
                },
                Err(_) => errors += 1,
            }
        }
        let _ = self.db.flush();
        println!("[MIGRATE] Done. {} accounts migrated, {} errors.", migrated, errors);
        (migrated, errors)
    }
}