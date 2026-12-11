#![allow(dead_code)]

use clap::{Parser, Subcommand};
use sha2::{Sha256, Digest};
use std::collections::HashMap;
use std::net::TcpListener;
use std::time::{Instant, Duration, SystemTime, UNIX_EPOCH};
use warp::Filter;

pub mod consensus;
pub mod rpc;
pub mod models;
pub mod crypto;
pub mod storage;
pub mod rwa;

use models::Account;
use crypto::wallet_secure::SecureVortcoinWallet;
use storage::VortcoinStorage;
use rwa::framework::VortcoinFramework;
use consensus::genesis::{
    VORTCOIN_ANCHOR_NODE_LOCK,
    VORTCOIN_CROSS_CHAIN_BRIDGE_OUTLET,
    VORTCOIN_BURN_BLACKHOLE,
};

// =========================================================================
// PROTOCOL CONSTANTS (Jalur A: era 1,845,000 × 10 VORT × 2 = 36.9M)
// =========================================================================
pub const MAX_SUPPLY_NANO: u64   = 36_900_000_000_000_000;  // 36.9M VORT
pub const BLOCKS_PER_ERA: u64    = 1_845_000;
pub const TARGET_BLOCK_TIME_SECS: u64 = 30;
pub const GAS_FEE_NANO: u64      = 36_900_000;              // 0.0369 VORT
pub const GAS_BURN_PERMILLE: u64 = 369;                     // 36.9%

// =========================================================================
// CLI STRUCTURE
// =========================================================================
#[derive(Parser)]
#[command(name = "vortcoin-cli")]
#[command(about = "VORTCOIN CLI - Hard-Sound Scarcity x Monolithic Speed x RWA Assetization", version = "1.3.69")]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// 1. Create a new quantum-hardened 24-word wallet
    WalletCreate,
    /// 2. Check on-chain balance (VORT + RWA + memecoins)
    Balance {
        #[arg(short, long)] address: String,
    },
    /// 3. Transfer VORT (36.9% gas burn)
    Transfer {
        #[arg(short, long)] from: String,
        #[arg(short, long)] to: String,
        #[arg(short, long)] amount: u64,
    },
    /// 4. Dev-framework: mint new token (RWA/memecoin)
    DevMint {
        #[arg(short, long)] ticker: String,
        #[arg(short, long)] supply: u64,
        #[arg(short, long)] is_rwa: bool,
        #[arg(short, long)] creator_address: Option<String>,
    },
    /// 5. Market metrics
    MarketMetrics,
    /// 6. Claim RWA yield dividend
    YieldClaim {
        #[arg(short, long)] address: String,
        #[arg(short, long)] asset_id: String,
    },
    /// 7. Launch PoAV mining node (local or remote)
    NodeStart {
        #[arg(short, long)] miner_address: Option<String>,
        #[arg(short, long)] remote: Option<String>,
    },
    /// 8. Bridge: lock native VORT
    BridgeToWrapped {
        #[arg(short, long)] from_address: String,
        #[arg(short, long)] target_network: String,
        #[arg(short, long)] target_wallet_escrow: String,
        #[arg(short, long)] amount: u64,
    },
    /// 9. Bridge: release native VORT (manual flow)
    BridgeToNative {
        #[arg(short, long)] to_address: String,
        #[arg(short, long)] from_network: String,
        #[arg(short, long)] proof_tx_hash: String,
        #[arg(short, long)] amount: u64,
    },
    /// 10. Import account snapshot (bulk)
    CoreImportSnapshot {
        #[arg(short, long)] file_path: String,
    },
    /// 11. MIGRATION: rekey legacy prefixless accounts to acc_
    MigratePrefixes,
    /// 12. MIGRATION: backfill synthetic blocks for pre-Phase-7 history
    BackfillBlocks,
    /// 13. MIGRATION: transfer ALL funds from anchor vault to a real wallet
    MigrateAnchorVault {
        #[arg(short, long)] to_address: String,
    },
    /// 14. CLAIM: export a signed snapshot from local DB
    ExportSignedSnapshot {
        #[arg(short, long)] address: String,
        #[arg(short, long)] seed_phrase: String,
    },
    /// 15. CLAIM: import a signed claim on the main chain
    ClaimImport {
        #[arg(short, long)] file_path: String,
    },
    /// 16. ADMIN: manually credit an address (audit-logged)
    AdminCredit {
        #[arg(short, long)] address: String,
        #[arg(short, long)] amount_nano: u64,
        #[arg(short, long)] reason: String,
    },
    /// 17. DIAG: scan & report account health
    DiagScan,
    /// 18. Set public label for a wallet (explorer display)
    SetLabel {
        #[arg(short, long)] address: String,
        #[arg(short, long)] label: String,
    },
}

// =========================================================================
// REWARD CALCULATION
// =========================================================================
pub fn calculate_adaptive_block_reward(current_height: u64, current_circulating_nano: u64) -> u64 {
    if current_height == 0 { return 0; }
    let era = (current_height - 1) / BLOCKS_PER_ERA;
    let initial_reward_nano = 10 * 1_000_000_000;
    let standard_reward = if era >= 64 { 0 } else { initial_reward_nano >> era };

    if current_circulating_nano >= MAX_SUPPLY_NANO {
        0
    } else if current_circulating_nano + standard_reward > MAX_SUPPLY_NANO {
        MAX_SUPPLY_NANO - current_circulating_nano
    } else {
        standard_reward
    }
}

// =========================================================================
// MAIN
// =========================================================================
#[tokio::main]
async fn main() {
    let cli = Cli::parse();
    let storage = VortcoinStorage::init("./vortcoin_ledger_db");

    // ── GENESIS BOOTSTRAP (runs only once) ─────────────────────
    if storage.db.get("system_genesis_state").unwrap().is_none() {
        println!("[GENESIS] Initializing anchor accounts...");
        for (addr, account) in consensus::genesis::generate_genesis_ledger() {
            let _ = storage.save_account(&addr, &account);
        }
        let _ = storage.db.insert("system_genesis_state", b"initialized");
        storage.write_u64("chain_current_height", 1).ok();
        storage.write_u64("chain_circulating_nano", 0).ok();
        println!("[GENESIS] Anchor vault + bridge outlet + burn blackhole initialized.");
    }

    match &cli.command {
        Commands::WalletCreate => cmd_wallet_create(&storage),
        Commands::Balance { address } => cmd_balance(&storage, address),
        Commands::Transfer { from, to, amount } => cmd_transfer(&storage, from, to, *amount),
        Commands::DevMint { ticker, supply, is_rwa, creator_address } =>
            cmd_dev_mint(&storage, ticker, *supply, *is_rwa, creator_address.as_deref()),
        Commands::MarketMetrics => cmd_market_metrics(),
        Commands::YieldClaim { address, asset_id } => cmd_yield_claim(&storage, address, asset_id),
        Commands::BridgeToWrapped { from_address, target_network, target_wallet_escrow, amount } =>
            cmd_bridge_to_wrapped(&storage, from_address, target_network, target_wallet_escrow, *amount),
        Commands::BridgeToNative { to_address, from_network, proof_tx_hash, amount } =>
            cmd_bridge_to_native(&storage, to_address, from_network, proof_tx_hash, *amount),
        Commands::CoreImportSnapshot { file_path } => cmd_core_import_snapshot(&storage, file_path),
        Commands::MigratePrefixes => cmd_migrate_prefixes(&storage),
        Commands::BackfillBlocks => cmd_backfill_blocks(&storage),
        Commands::MigrateAnchorVault { to_address } => cmd_migrate_anchor_vault(&storage, to_address),
        Commands::ExportSignedSnapshot { address, seed_phrase } =>
            cmd_export_signed_snapshot(&storage, address, seed_phrase),
        Commands::ClaimImport { file_path } => cmd_claim_import(&storage, file_path),
        Commands::AdminCredit { address, amount_nano, reason } =>
            cmd_admin_credit(&storage, address, *amount_nano, reason),
        Commands::DiagScan => cmd_diag_scan(&storage),
        Commands::SetLabel { address, label } => cmd_set_label(&storage, address, label),
        Commands::NodeStart { miner_address, remote } =>
            cmd_node_start(storage.clone(), miner_address.clone(), remote.clone()).await,
    }
}

// =========================================================================
// UTILITIES
// =========================================================================
fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs()
}

fn solve_pow(challenge: &str, difficulty: u32) -> u64 {
    let mut nonce: u64 = 0;
    loop {
        let mut h = Sha256::new();
        h.update(challenge.as_bytes());
        h.update(nonce.to_string().as_bytes());
        let digest = h.finalize();
        let mut zeros = 0u32;
        for &b in digest.iter() {
            if b == 0 { zeros += 8; }
            else { zeros += b.leading_zeros(); break; }
        }
        if zeros >= difficulty { return nonce; }
        nonce = nonce.wrapping_add(1);
    }
}

fn echo_banner() {
    println!(r#"
╔══════════════════════════════════════════════════════════════╗
║  V O R T C O I N   L A Y E R - 1   C O R E   E N G I N E     ║
║  Proof of Adaptive Velocity  |  Max Supply 36.9M VORT         ║
╚══════════════════════════════════════════════════════════════╝
"#);
}

// =========================================================================
// COMMAND: wallet-create
// =========================================================================
fn cmd_wallet_create(storage: &VortcoinStorage) {
    let wallet = SecureVortcoinWallet::create_new_wallet();
    let mut hasher = Sha256::new();
    hasher.update(&wallet.quantum_seed);
    let address_hash = hasher.finalize();
    let vortcoin_address = format!("vort_q_{}", hex::encode(&address_hash[12..]));

    let new_account = Account {
        address: vortcoin_address.clone(),
        balance: 0,
        rwa_holdings: HashMap::new(),
        meme_holdings: HashMap::new(),
    };
    let _ = storage.save_account(&vortcoin_address, &new_account);

    println!("╔══════════════════════════════════════════════════════════════╗");
    println!("║     VORTCOIN QUANTUM-HARDENED WALLET CREATED                 ║");
    println!("╚══════════════════════════════════════════════════════════════╝");
    println!();
    println!("Public Address : {}", vortcoin_address);
    println!("Seed Phrase    : {}", wallet.mnemonic_phrase);
    println!();
    println!("⚠️  SAVE THE SEED PHRASE OFFLINE — it is the ONLY way to");
    println!("    recover this wallet. VORTCOIN cannot recover it for you.");
}

// =========================================================================
// COMMAND: balance
// =========================================================================
fn cmd_balance(storage: &VortcoinStorage, address: &str) {
    match storage.get_account(address) {
        Some(data) => {
            let account: Account = serde_json::from_slice(&data).unwrap();

            // System label
            let sys_label = consensus::genesis::system_address_label(address);
            let user_label = storage.db
                .get(format!("label_{}", address).as_bytes())
                .ok().flatten()
                .and_then(|v| String::from_utf8(v.to_vec()).ok());
            let label = sys_label.map(String::from).or(user_label);

            println!("VORTCOIN ACCOUNT REPORT");
            println!("─────────────────────────────────────────────────────");
            println!("Address            : {}", account.address);
            if let Some(l) = label {
                println!("Label              : {}", l);
            }
            println!("Native VORT        : {:.9} VORT", account.balance as f64 / 1e9);
            println!("RWA Holdings       : {} categories", account.rwa_holdings.len());
            for (id, amt) in &account.rwa_holdings {
                println!("  └─ {} : {} shares", id, amt);
            }
            println!("Memecoin Holdings  : {} tokens", account.meme_holdings.len());
            for (id, amt) in &account.meme_holdings {
                println!("  └─ {} : {} tokens", id, amt);
            }
            println!("─────────────────────────────────────────────────────");
        },
        None => println!("Account not found in ledger: {}", address),
    }
}

// =========================================================================
// COMMAND: transfer
// =========================================================================
fn cmd_transfer(storage: &VortcoinStorage, from: &str, to: &str, amount_vort: u64) {
    let nano_amount = amount_vort * 1_000_000_000;

    match storage.transfer_balance(from, to, nano_amount, GAS_FEE_NANO) {
        Ok((s_bal, r_bal)) => {
            let burned = (GAS_FEE_NANO * GAS_BURN_PERMILLE) / 1000;
            let mut burn = storage.get_or_create_account(VORTCOIN_BURN_BLACKHOLE);
            burn.balance = burn.balance.saturating_add(burned);
            let _ = storage.save_account(VORTCOIN_BURN_BLACKHOLE, &burn);

            let circ = storage.read_u64("chain_circulating_nano");
            storage.write_u64("chain_circulating_nano", circ.saturating_sub(burned)).ok();

            println!("✓ TRANSFER SUCCESS");
            println!("  Amount      : {} VORT", amount_vort);
            println!("  Gas fee     : {} nano (36.9% burned = {} nano)", GAS_FEE_NANO, burned);
            println!("  Sender bal  : {:.9} VORT", s_bal as f64 / 1e9);
            println!("  Receiver bal: {:.9} VORT", r_bal as f64 / 1e9);
        },
        Err(e) => println!("✗ Transfer failed: {}", e),
    }
}

// =========================================================================
// COMMAND: dev-mint
// =========================================================================
fn cmd_dev_mint(storage: &VortcoinStorage, ticker: &str, supply: u64, is_rwa: bool, creator: Option<&str>) {
    let creation_fee_nano = 36_900_000_000u64;  // 36.9 VORT

    if let Some(addr) = creator {
        let mut acc = storage.get_or_create_account(addr);
        if acc.balance < creation_fee_nano {
            println!("✗ Mint requires 36.9 VORT creation fee. Your balance: {:.4} VORT",
                acc.balance as f64 / 1e9);
            return;
        }
        acc.balance -= creation_fee_nano;
        let _ = storage.save_account(addr, &acc);

        let mut burn = storage.get_or_create_account(VORTCOIN_BURN_BLACKHOLE);
        burn.balance = burn.balance.saturating_add(creation_fee_nano);
        let _ = storage.save_account(VORTCOIN_BURN_BLACKHOLE, &burn);

        let circ = storage.read_u64("chain_circulating_nano");
        storage.write_u64("chain_circulating_nano", circ.saturating_sub(creation_fee_nano)).ok();
        println!("[BURN] 36.9 VORT creation fee burned.");
    } else {
        println!("⚠️  No --creator-address provided. Minting FREE (dev mode).");
        println!("    In production, this must be a 36.9 VORT burn.");
    }

    if is_rwa {
        let doc = format!("SPV Custodian Certificate for {}", ticker);
        let metadata = VortcoinFramework::tokenize_asset(ticker, supply, doc.as_bytes());
        println!("\n✓ RWA TOKEN MINTED");
        println!("  Ticker       : {}", metadata.ticker);
        println!("  Token ID     : {}", metadata.token_id);
        println!("  Document hash: {}", metadata.legal_document_hash.unwrap_or_default());
    } else {
        let metadata = VortcoinFramework::mint_memecoin(ticker, supply);
        println!("\n✓ MEMECOIN MINTED");
        println!("  Ticker   : {}", metadata.ticker);
        println!("  Token ID : {}", metadata.token_id);
    }
}

// =========================================================================
// COMMAND: market-metrics
// =========================================================================
fn cmd_market_metrics() {
    let mock_param = consensus::price_discovery::MarketGenesisParam {
        current_network_difficulty: 12,
        estimated_hardware_cost_usd_daily: 0.66,
    };
    let reward_nano = 10 * 1_000_000_000;
    let floor = consensus::price_discovery::VortcoinPriceDiscovery::calculate_intrinsic_floor_price(&mock_param, reward_nano);

    println!("MARKET VIABILITY METRICS");
    println!("─────────────────────────────────────────────────────");
    println!("Active Validators      : {}", mock_param.current_network_difficulty);
    println!("Daily Emission         : ~28,800 VORT (30s block)");
    println!("Estimated Floor Price  : ${:.6} USD", floor);
    println!("Max Supply             : 36,900,000 VORT");
    println!("─────────────────────────────────────────────────────");
}

// =========================================================================
// COMMAND: yield-claim
// =========================================================================
fn cmd_yield_claim(storage: &VortcoinStorage, address: &str, asset_id: &str) {
    let mock_pool = rwa::yield_engine::RwaYieldPool {
        pool_id: "pool_august_2026".into(),
        total_accumulated_usd: 10000,
        buyback_rate_vort: 100000,
    };
    match rwa::yield_engine::VortcoinYieldEngine::distribute_rwa_dividend(storage, address, &mock_pool, asset_id) {
        Ok(reward) => println!("✓ Claimed {:.9} VORT", reward as f64 / 1e9),
        Err(e) => println!("✗ Claim failed: {}", e),
    }
}

// =========================================================================
// COMMAND: bridge-to-wrapped
// =========================================================================
fn cmd_bridge_to_wrapped(
    storage: &VortcoinStorage,
    from: &str,
    target_net: &str,
    target_escrow: &str,
    amount: u64,
) {
    // SAFETY: block deposits from deprecated outlet
    if from == VORTCOIN_CROSS_CHAIN_BRIDGE_OUTLET {
        println!("✗ The protocol bridge outlet is DEPRECATED and cannot initiate");
        println!("  cross-chain transactions (no seed phrase).");
        println!();
        println!("  Use a regular wallet for listing:");
        println!("    vortcoin-cli wallet-create");
        println!("    vortcoin-cli bridge-to-wrapped --from <WALLET_LISTING> ...");
        return;
    }

    // SAFETY: block deposits TO deprecated outlet
    if target_escrow == VORTCOIN_CROSS_CHAIN_BRIDGE_OUTLET {
        println!("✗ Cannot send to the legacy bridge outlet (deprecated).");
        println!("  Use a regular wallet you control as the destination.");
        return;
    }

    let nano = amount * 1_000_000_000;
    match storage.transfer_balance(from, target_escrow, nano, GAS_FEE_NANO) {
        Ok(_) => {
            println!("✓ BRIDGE LOCK SUCCESS");
            println!("  Locked        : {} VORT", amount);
            println!("  Destination   : {}", target_escrow);
            println!("  Target network: {}", target_net.to_uppercase());
            println!();
            println!("  ⚠️  If target_escrow is your WALLET_LISTING, proceed to");
            println!("      transfer to the external chain via your bridge contract.");
            println!("      (Native VORTCOIN bridge to EVM/Solana = roadmap)");
        },
        Err(e) => println!("✗ Bridge failed: {}", e),
    }
}

// =========================================================================
// COMMAND: bridge-to-native (manual flow)
// =========================================================================
fn cmd_bridge_to_native(
    _storage: &VortcoinStorage,
    to: &str,
    from_net: &str,
    proof: &str,
    amount: u64,
) {
    if proof.len() < 32 {
        println!("✗ Invalid proof tx hash.");
        return;
    }

    println!("bridge-to-native is MANUAL in this version.");
    println!();
    println!("  Source network : {}", from_net.to_uppercase());
    println!("  Proof tx       : {}", &proof[..32.min(proof.len())]);
    println!("  Amount         : {} VORT", amount);
    println!("  Destination    : {}", to);
    println!();
    println!("  Manual steps:");
    println!("    1. Verify the tx on {} block explorer.", from_net.to_uppercase());
    println!("    2. From your WALLET_LISTING, transfer to destination:");
    println!("       vortcoin-cli transfer --from <WALLET_LISTING> --to {} --amount {}",
        to, amount);
    println!();
    println!("  (Automated native bridge release = roadmap Q3 2026)");
}

// =========================================================================
// COMMAND: core-import-snapshot
// =========================================================================
fn cmd_core_import_snapshot(storage: &VortcoinStorage, file_path: &str) {
    let content = match std::fs::read_to_string(file_path) {
        Ok(c) => c,
        Err(e) => { println!("✗ Cannot read {}: {}", file_path, e); return; }
    };
    let map: HashMap<String, u64> = match serde_json::from_str(&content) {
        Ok(m) => m,
        Err(e) => { println!("✗ Invalid JSON: {}", e); return; }
    };
    let mut count = 0;
    for (address, balance_nano) in map {
        let acc = Account {
            address: address.clone(),
            balance: balance_nano,
            rwa_holdings: HashMap::new(),
            meme_holdings: HashMap::new(),
        };
        let _ = storage.save_account(&address, &acc);
        count += 1;
    }
    println!("✓ Imported {} accounts", count);
}

// =========================================================================
// COMMAND: migrate-prefixes
// =========================================================================
fn cmd_migrate_prefixes(storage: &VortcoinStorage) {
    println!("⚠️  This operation will rekey legacy accounts to acc_ prefix.");
    println!("    Backup DB before proceeding. Continue? (y/N)");

    let mut input = String::new();
    std::io::stdin().read_line(&mut input).ok();
    if !input.trim().eq_ignore_ascii_case("y") {
        println!("Aborted.");
        return;
    }

    let (migrated, errors) = storage.migrate_prefixes();

    let (circ_nano, _, _) = storage.calculate_dynamic_circulating_supply();
    storage.write_u64("chain_circulating_nano", circ_nano as u64).ok();

    println!("─────────────────────────────────────────────────────");
    println!("Migrated      : {} accounts", migrated);
    println!("Errors        : {}", errors);
    println!("Circulating   : {:.4} VORT (recalculated)", circ_nano as f64 / 1e9);
    println!("─────────────────────────────────────────────────────");
}

// =========================================================================
// COMMAND: backfill-blocks
// =========================================================================
fn cmd_backfill_blocks(storage: &VortcoinStorage) {
    let height = storage.read_u64("chain_current_height");
    if height == 0 {
        println!("No chain height found.");
        return;
    }
    println!("Backfilling {} synthetic blocks...", height);

    let mut created = 0;
    for h in 1..=height {
        let key = format!("blk_{:020}", h);
        if storage.db.get(key.as_bytes()).ok().flatten().is_some() {
            continue;
        }
        let era = ((h - 1) / BLOCKS_PER_ERA) + 1;
        let synthetic = serde_json::json!({
            "height": h,
            "miner": "vort_q_pre_migration_synthetic",
            "reward_nano": 10_000_000_000u64,
            "era": era,
            "timestamp": 1787336900 + (h * 5),
            "block_hash": format!("0xbackfill_{:020x}", h),
            "synthetic": true,
        });
        let _ = storage.db.insert(key.as_bytes(), serde_json::to_vec(&synthetic).unwrap());
        created += 1;
    }
    let _ = storage.db.flush();
    println!("✓ Backfilled {} synthetic blocks (marked 'synthetic:true').", created);
}

// =========================================================================
// COMMAND: migrate-anchor-vault
// =========================================================================
fn cmd_migrate_anchor_vault(storage: &VortcoinStorage, to_address: &str) {
    println!("═══════════════════════════════════════════════════════════════════");
    println!("  ANCHOR VAULT MIGRATION — ONE-TIME OPERATION");
    println!("═══════════════════════════════════════════════════════════════════");
    println!();

    // ── VALIDATION 1: target format ────────────────────────────
    if !to_address.starts_with("vort_q_") {
        println!("✗ Invalid target address. Must start with 'vort_q_'.");
        return;
    }

    // ── VALIDATION 2: cannot send to anchor itself ─────────────
    if to_address == VORTCOIN_ANCHOR_NODE_LOCK {
        println!("✗ Cannot migrate anchor to itself.");
        return;
    }

    // ── VALIDATION 3: cannot send to any other system address ──
    if consensus::genesis::system_address_label(to_address).is_some() {
        println!("✗ Target cannot be a system-reserved address.");
        return;
    }

    // ── VALIDATION 4: target must exist in DB ──────────────────
    let target_acc = match storage.get_account(to_address) {
        Some(bytes) => match serde_json::from_slice::<Account>(&bytes) {
            Ok(a) => a,
            Err(_) => { println!("✗ Target account data corrupted."); return; }
        },
        None => {
            println!("✗ Target wallet does not exist in ledger: {}", to_address);
            println!("  Create it first with: vortcoin-cli wallet-create");
            return;
        }
    };

    println!("  Target wallet    : {}", to_address);
    println!("  Target balance   : {:.9} VORT (before)", target_acc.balance as f64 / 1e9);
    println!();

    // ── READ SOURCE ────────────────────────────────────────────
    let vault_bytes = match storage.get_account(VORTCOIN_ANCHOR_NODE_LOCK) {
        Some(b) => b,
        None => {
            println!("✗ Anchor vault not found in DB.");
            println!("  This node may not be the original anchor, or DB was reset.");
            return;
        }
    };

    let vault_acc: Account = match serde_json::from_slice(&vault_bytes) {
        Ok(a) => a,
        Err(_) => { println!("✗ Anchor vault data corrupted."); return; }
    };

    let migrate_amount = vault_acc.balance;

    println!("  Source (vault)   : {}", VORTCOIN_ANCHOR_NODE_LOCK);
    println!("  Vault balance    : {:.9} VORT", migrate_amount as f64 / 1e9);
    println!();

    if migrate_amount == 0 {
        println!("⚠️  Vault balance is 0. Nothing to migrate.");
        println!("  Run: vortcoin-cli diag-scan  to investigate.");
        return;
    }

    // ── CONFIRMATION ───────────────────────────────────────────
    println!("═══════════════════════════════════════════════════════════════════");
    println!("  MIGRATION SUMMARY");
    println!("═══════════════════════════════════════════════════════════════════");
    println!("  From  : {}", VORTCOIN_ANCHOR_NODE_LOCK);
    println!("  Amount: {:.9} VORT", migrate_amount as f64 / 1e9);
    println!("  To    : {}", to_address);
    println!();
    println!("  After migration:");
    println!("    Vault balance      : 0 VORT");
    println!("    Target balance     : {:.9} VORT",
        target_acc.balance.saturating_add(migrate_amount) as f64 / 1e9);
    println!();
    println!("  ⚠️  This operation is IRREVERSIBLE.");
    println!("  ⚠️  Total circulating supply is UNCHANGED (just moved).");
    println!("  ⚠️  Chain height is UNCHANGED.");
    println!();
    print!("  Type 'MIGRATE' to confirm: ");
    use std::io::Write;
    std::io::stdout().flush().ok();

    let mut input = String::new();
    std::io::stdin().read_line(&mut input).ok();

    if input.trim() != "MIGRATE" {
        println!("  ✗ Aborted. No changes made.");
        return;
    }

    // ── EXECUTE ────────────────────────────────────────────────
    println!();
    println!("[EXECUTING] Migration in progress...");

    // 1. Zero out vault
    let mut vault_new = vault_acc.clone();
    vault_new.balance = 0;
    if let Err(e) = storage.save_account(VORTCOIN_ANCHOR_NODE_LOCK, &vault_new) {
        println!("✗ Failed to update vault: {:?}", e);
        println!("  No changes committed.");
        return;
    }

    // 2. Credit target
    let mut target_new = target_acc.clone();
    target_new.balance = target_new.balance.saturating_add(migrate_amount);
    if let Err(e) = storage.save_account(to_address, &target_new) {
        // ROLLBACK vault
        let mut rollback_vault = vault_acc.clone();
        rollback_vault.balance = migrate_amount;
        let _ = storage.save_account(VORTCOIN_ANCHOR_NODE_LOCK, &rollback_vault);
        println!("✗ Failed to credit target: {:?}", e);
        println!("  Rollback complete — vault balance restored.");
        return;
    }

    // 3. Circulating supply UNCHANGED (moved, not minted) — no write needed.

    // 4. Audit log
    let ts = now_secs();
    let mut log_hasher = Sha256::new();
    log_hasher.update(format!(
        "{}:{}:{}:{}",
        VORTCOIN_ANCHOR_NODE_LOCK, to_address, migrate_amount, ts
    ).as_bytes());
    let log_id = format!("0x{}", hex::encode(log_hasher.finalize()));

    let log_entry = serde_json::json!({
        "type": "anchor_vault_migration",
        "log_id": log_id,
        "from": VORTCOIN_ANCHOR_NODE_LOCK,
        "to": to_address,
        "amount_nano": migrate_amount,
        "timestamp": ts,
    });
    let _ = storage.db.insert(format!("migration_{}", log_id).as_bytes(),
        serde_json::to_vec(&log_entry).unwrap_or_default());
    let _ = storage.db.flush();

    println!("✓ MIGRATION SUCCESSFUL");
    println!();
    println!("  Vault balance  : 0 VORT (reserved)");
    println!("  Target balance : {:.9} VORT", target_new.balance as f64 / 1e9);
    println!("  Log ID         : {}", log_id);
    println!();
    println!("  Next steps:");
    println!("    1. Set label (optional):");
    println!("       vortcoin-cli set-label --address {} --label \"Hold Wallet\"", to_address);
    println!("    2. Update service file:");
    println!("       ExecStart=... node-start --miner-address <WALLET_MINING>");
    println!("    3. sudo systemctl daemon-reload && sudo systemctl restart vortcoin-node");
}

// =========================================================================
// COMMAND: export-signed-snapshot (user side)
// =========================================================================
fn cmd_export_signed_snapshot(storage: &VortcoinStorage, address: &str, seed_phrase: &str) {
    let account = match storage.get_account(address) {
        Some(bytes) => serde_json::from_slice::<Account>(&bytes).unwrap(),
        None => { println!("✗ Address not found in local DB: {}", address); return; }
    };
    if account.balance == 0 {
        println!("✗ Zero balance, nothing to export.");
        return;
    }

    let wallet = match SecureVortcoinWallet::recover_from_mnemonic(seed_phrase) {
        Ok(w) => w,
        Err(e) => { println!("✗ Invalid seed phrase: {}", e); return; }
    };

    let signing_key = crypto::signing::signing_key_from_seed(&wallet.quantum_seed);
    let ts = now_secs();
    let sig = crypto::signing::sign_claim(&signing_key, address, account.balance, ts);
    let pubkey_hex = crypto::signing::pubkey_hex_from_seed(&wallet.quantum_seed);

    let proof = serde_json::json!({
        "address": address,
        "balance_nano": account.balance,
        "timestamp": ts,
        "pubkey_hex": pubkey_hex,
        "signature_hex": hex::encode(sig),
        "chain_id": "vortcoin_mainnet_v1",
        "source_node": std::env::var("HOSTNAME").unwrap_or_else(|_| "unknown".into()),
    });

    let short = address.chars().rev().take(8).collect::<String>().chars().rev().collect::<String>();
    let filename = format!("vortcoin_claim_{}_{}.json", short, ts);
    std::fs::write(&filename, serde_json::to_string_pretty(&proof).unwrap()).ok();

    println!("✓ Claim proof written: {}", filename);
    println!("  Balance : {:.9} VORT", account.balance as f64 / 1e9);
    println!("  Send this file to the VORTCOIN team for main-chain credit.");
}

// =========================================================================
// COMMAND: claim-import (operator side)
// =========================================================================
fn cmd_claim_import(storage: &VortcoinStorage, file_path: &str) {
    let content = match std::fs::read_to_string(file_path) {
        Ok(c) => c,
        Err(e) => { println!("✗ Cannot read {}: {}", file_path, e); return; }
    };
    let proof: serde_json::Value = match serde_json::from_str(&content) {
        Ok(v) => v,
        Err(e) => { println!("✗ Invalid JSON: {}", e); return; }
    };

    let address = proof["address"].as_str().unwrap_or("");
    let balance = proof["balance_nano"].as_u64().unwrap_or(0);
    let timestamp = proof["timestamp"].as_u64().unwrap_or(0);
    let pubkey_hex = proof["pubkey_hex"].as_str().unwrap_or("");
    let sig_hex = proof["signature_hex"].as_str().unwrap_or("");

    if address.is_empty() || balance == 0 || sig_hex.is_empty() {
        println!("✗ Malformed proof.");
        return;
    }

    let pubkey = match crypto::signing::parse_pubkey_hex(pubkey_hex) {
        Some(k) => k,
        None => { println!("✗ Invalid pubkey"); return; }
    };
    let sig_bytes = match hex::decode(sig_hex) {
        Ok(b) => b,
        Err(_) => { println!("✗ Invalid signature hex"); return; }
    };

    if !crypto::signing::verify_claim(&pubkey, address, balance, timestamp, &sig_bytes) {
        println!("✗ Signature verification FAILED");
        return;
    }

    // Idempotency
    if storage.db.get(storage::VortcoinStorage::claim_key(address).as_slice()).ok().flatten().is_some() {
        println!("✗ Already claimed. Aborting to prevent double-credit.");
        return;
    }

    let _ = storage.credit_balance(address, balance);
    storage.db.insert(storage::VortcoinStorage::claim_key(address).as_slice(),
        &timestamp.to_be_bytes()).ok();

    let circ = storage.read_u64("chain_circulating_nano");
    storage.write_u64("chain_circulating_nano", circ.saturating_add(balance)).ok();

    let log_key = format!("claim_log_{}_{}", timestamp, address);
    let _ = storage.db.insert(log_key.as_bytes(), proof.to_string().as_bytes());

    println!("✓ CLAIM ACCEPTED");
    println!("  Address  : {}", address);
    println!("  Amount   : {:.9} VORT", balance as f64 / 1e9);
    println!("  Verified : Ed25519 signature OK");
}

// =========================================================================
// COMMAND: admin-credit
// =========================================================================
fn cmd_admin_credit(storage: &VortcoinStorage, address: &str, amount_nano: u64, reason: &str) {
    if amount_nano == 0 { println!("✗ Zero amount"); return; }
    let _ = storage.credit_balance(address, amount_nano);

    let circ = storage.read_u64("chain_circulating_nano");
    storage.write_u64("chain_circulating_nano", circ.saturating_add(amount_nano)).ok();

    let txid = format!("{:032x}", rand::random::<u128>());
    let log = serde_json::json!({
        "address": address,
        "amount_nano": amount_nano,
        "reason": reason,
        "timestamp": now_secs(),
        "txid": txid,
    });
    let _ = storage.db.insert(storage::VortcoinStorage::admin_credit_key(&txid).as_slice(),
        serde_json::to_vec(&log).unwrap());
    let _ = storage.db.flush();

    println!("✓ ADMIN CREDIT");
    println!("  Address : {}", address);
    println!("  Amount  : {:.9} VORT", amount_nano as f64 / 1e9);
    println!("  Reason  : {}", reason);
    println!("  TxID    : {}", txid);
}

// =========================================================================
// COMMAND: diag-scan
// =========================================================================
fn cmd_diag_scan(storage: &VortcoinStorage) {
    println!("DIAGNOSTIC SCAN");
    println!("─────────────────────────────────────────────────────");

    let mut total_accounts = 0u64;
    let mut total_balance = 0u128;
    let mut zero_balance = 0u64;
    let mut non_prefixed_keys: Vec<String> = Vec::new();

    for item in storage.db.iter() {
        if let Ok((k, v)) = item {
            let key_str = String::from_utf8_lossy(&k);
            if let Ok(acc) = serde_json::from_slice::<Account>(&v) {
                total_accounts += 1;
                total_balance += acc.balance as u128;
                if acc.balance == 0 { zero_balance += 1; }
                if !key_str.starts_with("acc_") {
                    non_prefixed_keys.push(key_str.to_string());
                }
            }
        }
    }

    println!("Total accounts (JSON-parseable) : {}", total_accounts);
    println!("Accounts with zero balance      : {}", zero_balance);
    println!("Total balance                   : {:.4} VORT", total_balance as f64 / 1e9);
    println!("Chain height                    : {}", storage.read_u64("chain_current_height"));
    println!("Circulating (stored)            : {:.4} VORT",
        storage.read_u64("chain_circulating_nano") as f64 / 1e9);
    let (real_circ, _, _) = storage.calculate_dynamic_circulating_supply();
    println!("Circulating (recalculated)      : {:.4} VORT", real_circ as f64 / 1e9);

    if !non_prefixed_keys.is_empty() {
        println!("\n⚠️  {} accounts WITHOUT acc_ prefix found:", non_prefixed_keys.len());
        for k in non_prefixed_keys.iter().take(10) {
            println!("  - {}", k);
        }
        if non_prefixed_keys.len() > 10 {
            println!("  ... and {} more", non_prefixed_keys.len() - 10);
        }
        println!("→ Run: vortcoin-cli migrate-prefixes");
    }
    println!("─────────────────────────────────────────────────────");
}

// =========================================================================
// COMMAND: set-label
// =========================================================================
fn cmd_set_label(storage: &VortcoinStorage, address: &str, label: &str) {
    if consensus::genesis::system_address_label(address).is_some() {
        println!("✗ System addresses have fixed labels and cannot be changed.");
        return;
    }

    if label.is_empty() {
        println!("✗ Label cannot be empty.");
        return;
    }

    if label.len() > 64 {
        println!("✗ Label max 64 characters.");
        return;
    }

    // Verify address exists
    if storage.get_account(address).is_none() {
        println!("✗ Address not found in ledger: {}", address);
        println!("  Create it first with: vortcoin-cli wallet-create");
        return;
    }

    storage.db.insert(format!("label_{}", address).as_bytes(), label.as_bytes()).ok();
    storage.db.flush().ok();

    println!("✓ Label set");
    println!("  Address : {}", address);
    println!("  Label   : {}", label);
    println!();
    println!("  Explorer will now display this label.");
}

// =========================================================================
// COMMAND: node-start (local or remote)
// =========================================================================
async fn cmd_node_start(storage: VortcoinStorage, miner_address: Option<String>, remote: Option<String>) {
    echo_banner();

    if let Some(url) = remote {
        run_remote_client(&url, &miner_address).await;
        return;
    }

    // ── LOCAL MINING (anchor mode) ─────────────────────────────
    println!("[MODE] Local anchor node (canonical chain owner)");

    let target_payout = match miner_address {
        Some(addr) => {
            if consensus::genesis::system_address_label(&addr).is_some() {
                println!("✗ System-reserved address cannot be used as mining wallet:");
                println!("  {}", addr);
                println!();
                println!("  Create a personal wallet: vortcoin-cli wallet-create");
                println!("  Then use: --miner-address <YOUR_WALLET>");
                std::process::exit(1);
            }
            addr
        },
        None => {
            println!("✗ Missing --miner-address flag.");
            println!();
            println!("  Anchor node (Contabo):");
            println!("    vortcoin-cli node-start --miner-address <DEV_WALLET>");
            println!();
            println!("  Retail miner (VPS):");
            println!("    vortcoin-cli node-start --miner-address <USER_WALLET> \\");
            println!("      --remote https://rpc.vortcoin.org");
            println!();
            println!("  Create a wallet first:");
            println!("    vortcoin-cli wallet-create");
            std::process::exit(1);
        }
    };

    // Spawn RPC gateway
    let storage_rpc = storage.clone();
    tokio::spawn(async move {
        start_rpc_gateway(storage_rpc, 8545).await;
    });

    // Recover circulating from real accounts
    let (real_circ, _, _) = storage.calculate_dynamic_circulating_supply();
    let stored_circ = storage.read_u64("chain_circulating_nano");
    if real_circ as u64 > stored_circ {
        storage.write_u64("chain_circulating_nano", real_circ as u64).ok();
        println!("[RECOVERY] Circulating synced: {:.4} VORT", real_circ as f64 / 1e9);
    }

    // P2P socket placeholder
    match TcpListener::bind("0.0.0.0:3690") {
        Ok(_l) => println!("[P2P] Bound 0.0.0.0:3690 (accept loop WIP)"),
        Err(e) => println!("[P2P WARN] Cannot bind 3690: {}", e),
    }

    // Mining loop
    let mut height = storage.read_u64("chain_current_height").max(1);
    let mut difficulty: u32 = 12;
    let target_time = TARGET_BLOCK_TIME_SECS;

    loop {
        let t0 = Instant::now();
        let circulating = storage.read_u64("chain_circulating_nano");
        let reward = calculate_adaptive_block_reward(height, circulating);

        println!("─────────────────────────────────────────────────────");
        println!("[Block #{}] Era {} | Diff {}",
            height, (height - 1) / BLOCKS_PER_ERA + 1, difficulty);
        println!("Reward: {:.4} VORT | Supply: {:.4} VORT",
            reward as f64 / 1e9, circulating as f64 / 1e9);

        if reward > 0 {
            let mut acc = storage.get_or_create_account(&target_payout);
            acc.balance = acc.balance.saturating_add(reward);
            let _ = storage.save_account(&target_payout, &acc);
            let new_circ = circulating.saturating_add(reward);
            storage.write_u64("chain_circulating_nano", new_circ).ok();
            storage.write_u64("chain_current_height", height + 1).ok();

            // Persist block
            let mut hasher = Sha256::new();
            hasher.update(format!("{}:{}:{}", height, target_payout, reward).as_bytes());
            let block_hash = format!("0x{}", hex::encode(hasher.finalize()));
            let block = serde_json::json!({
                "height": height,
                "miner": target_payout,
                "reward_nano": reward,
                "era": (height - 1) / BLOCKS_PER_ERA + 1,
                "timestamp": now_secs(),
                "block_hash": block_hash,
            });
            let _ = storage.db.insert(format!("blk_{:020}", height).as_bytes(),
                serde_json::to_vec(&block).unwrap());
            let _ = storage.db.insert("chain_latest_block_hash", block_hash.as_bytes());
            let _ = storage.db.flush();

            println!("[DB] Block #{} committed. Total: {:.4} VORT",
                height, new_circ as f64 / 1e9);
        }

        // PoAV adaptive difficulty
        let elapsed = t0.elapsed().as_secs().max(1);
        difficulty = consensus::poav::PoAVConsensus::calculate_adaptive_difficulty(
            difficulty, elapsed, target_time,
        );

        if reward == 0 && height > 1 {
            println!("[ALERT] Max supply reached. Mining halted.");
            break;
        }

        tokio::time::sleep(Duration::from_secs(target_time)).await;
        height += 1;
    }
}

// =========================================================================
// REMOTE CLIENT — submit shares to anchor
// =========================================================================
async fn run_remote_client(remote_url: &str, miner_address: &Option<String>) {
    let wallet = match miner_address {
        Some(w) if !w.is_empty() => {
            if consensus::genesis::system_address_label(w).is_some() {
                println!("✗ System-reserved address cannot be used as mining wallet.");
                println!("  Create a personal wallet: vortcoin-cli wallet-create");
                return;
            }
            w.clone()
        },
        _ => {
            println!("✗ --miner-address is required in remote mode.");
            return;
        }
    };

    let client = reqwest::Client::new();
    let rpc = format!("{}/rpc", remote_url.trim_end_matches('/'));
    println!("[REMOTE] Target anchor: {}", rpc);
    println!("[REMOTE] Wallet: {}", wallet);

    loop {
        // 1. Get challenge
        let ch_req = serde_json::json!({
            "jsonrpc": "2.0", "method": "get_mining_challenge",
            "params": {}, "id": 1
        });

        let ch_resp: serde_json::Value = match client.post(&rpc).json(&ch_req).send().await {
            Ok(r) => match r.json().await {
                Ok(v) => v,
                Err(e) => {
                    println!("[ERR] Bad challenge response: {}", e);
                    tokio::time::sleep(Duration::from_secs(10)).await;
                    continue;
                }
            },
            Err(e) => {
                println!("[ERR] Cannot reach anchor: {}", e);
                tokio::time::sleep(Duration::from_secs(10)).await;
                continue;
            }
        };

        let challenge = ch_resp["result"]["challenge"].as_str().unwrap_or("").to_string();
        let difficulty = ch_resp["result"]["difficulty"].as_u64().unwrap_or(20) as u32;

        if challenge.is_empty() {
            println!("[ERR] Empty challenge");
            tokio::time::sleep(Duration::from_secs(10)).await;
            continue;
        }

        println!("[PoW] Solving {} (diff {})...",
            &challenge[..16.min(challenge.len())], difficulty);
        let nonce = solve_pow(&challenge, difficulty);

        // 2. Submit
        let submit = serde_json::json!({
            "jsonrpc": "2.0", "method": "submit_web_share",
            "params": {
                "worker_wallet": wallet,
                "challenge": challenge,
                "nonce": nonce
            },
            "id": 2
        });

        match client.post(&rpc).json(&submit).send().await {
            Ok(r) => match r.json::<serde_json::Value>().await {
                Ok(v) => {
                    if let Some(err) = v.get("error") {
                        println!("[REJECT] {}", err);
                    } else {
                        println!("[ACCEPT] block #{} reward {} VORT",
                            v["result"]["block_height"],
                            v["result"]["block_reward_allocated"]);
                    }
                },
                Err(_) => println!("[OK] (unparseable response)"),
            },
            Err(e) => println!("[ERR] Submit failed: {}", e),
        }

        tokio::time::sleep(Duration::from_secs(30)).await;
    }
}

// =========================================================================
// RPC GATEWAY
// =========================================================================
async fn start_rpc_gateway(storage: VortcoinStorage, port: u16) {
    let storage_filter = warp::any().map(move || storage.clone());

    let cors = warp::cors()
        .allow_any_origin()
        .allow_methods(vec!["POST", "OPTIONS"])
        .allow_headers(vec!["Content-Type", "Authorization"]);

    let rpc_route = warp::post()
        .and(warp::path("rpc"))
        .and(warp::body::json())
        .and(storage_filter)
        .and_then(|body: serde_json::Value, s: VortcoinStorage| async move {
            match rpc::handler::process_unified_rpc_request(body, s).await {
                Ok(reply) => Ok::<_, warp::Rejection>(
                    warp::reply::with_status(reply, warp::http::StatusCode::OK)
                ),
                Err(rej) => Err(rej),
            }
        });

    let options_route = warp::options()
        .and(warp::path("rpc"))
        .map(|| warp::reply::with_status(warp::reply(), warp::http::StatusCode::OK));

    let routes = rpc_route.or(options_route).with(cors);

    println!("[RPC] Gateway: http://0.0.0.0:{}", port);
    warp::serve(routes).run(([0, 0, 0, 0], port)).await;
}
