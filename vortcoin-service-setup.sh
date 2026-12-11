#!/bin/bash
# =========================================================================
# VORTCOIN NETWORK - UNIVERSAL NODE SETUP (ANCHOR OR RETAIL)
# Purpose: Rebuild + configure existing repo. Works for:
#   - Anchor operator (Contabo) — runs local, owns the chain
#   - Retail miner (VPS) — syncs to anchor
# =========================================================================

set -e

ACTUAL_USER=${SUDO_USER:-$USER}
ACTUAL_HOME=$(eval echo ~$ACTUAL_USER)
PROJECT_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
SERVICE_FILE="/etc/systemd/system/vortcoin-node.service"
DEFAULT_REMOTE="https://rpc.vortcoin.org"

clear
echo "================================================================="
echo "VORTCOIN L1 NODE SETUP — ANCHOR OR RETAIL"
echo "================================================================="
echo ""

if [ ! -f "$PROJECT_ROOT/Cargo.toml" ]; then
    echo "✗ Run this from the repo root (Cargo.toml not found)."
    exit 1
fi

# =========================================================================
# STEP 0 — CHOOSE NODE ROLE
# =========================================================================
echo "═══════════════════════════════════════════════════════════════════"
echo "  NODE ROLE"
echo "═══════════════════════════════════════════════════════════════════"
echo ""
echo "  [1] ANCHOR OPERATOR (Contabo / canonical chain owner)"
echo "      • Runs a LOCAL node — owns the canonical ledger"
echo "      • Accepts share submissions from retail miners"
echo "      • Does NOT connect to any remote anchor"
echo "      • Only ONE anchor should exist per chain"
echo ""
echo "  [2] RETAIL MINER (VPS user)"
echo "      • Connects to a REMOTE anchor"
echo "      • Submits PoW shares for reward"
echo "      • Rewards credited to your wallet on main chain"
echo ""
read -rp "  Select role [1/2]: " NODE_ROLE
NODE_ROLE=${NODE_ROLE:-1}

if [[ "$NODE_ROLE" != "1" && "$NODE_ROLE" != "2" ]]; then
    echo "  ✗ Invalid choice."
    exit 1
fi

# =========================================================================
# STEP 1 — WALLET CONFIGURATION (role-dependent)
# =========================================================================
echo ""
echo "═══════════════════════════════════════════════════════════════════"
echo "  WALLET CONFIGURATION"
echo "═══════════════════════════════════════════════════════════════════"
echo ""

# Detect existing wallet
CURRENT_MINER=""
if [ -f "$SERVICE_FILE" ]; then
    CURRENT_MINER=$(sudo grep -oP 'node-start.*--miner-address \K[a-zA-Z0-9_]+' \
        "$SERVICE_FILE" 2>/dev/null || true)
fi

if [ -n "$CURRENT_MINER" ]; then
    echo "  Detected existing wallet: $CURRENT_MINER"
    read -rp "  Keep this wallet? (Y/n): " KEEP
    if [[ "$KEEP" =~ ^[Nn]$ ]]; then
        CURRENT_MINER=""
    fi
fi

if [ "$NODE_ROLE" = "1" ]; then
    echo ""
    echo "  ⚠️  ANCHOR MODE: You are the canonical chain owner."
    echo "      Enter your DEV/OPERATOR wallet (NOT the anchor vault)."
    echo ""
    echo "      ⛔ DO NOT enter: vortcoin_q_pure_anchor_node_matrix_secure_lock"
    echo "         (that address is reserved for genesis bookkeeping only)"
    echo ""
    echo "      If you don't have a wallet yet, generate one first:"
    echo "        vortcoin-cli wallet-create"
else
    echo ""
    echo "  RETAIL MODE: Enter your personal wallet for rewards."
    echo ""
    echo "      If you don't have a wallet yet, generate one first:"
    echo "        vortcoin-cli wallet-create"
fi
echo ""

MINER_ADDRESS="$CURRENT_MINER"
while [ -z "$MINER_ADDRESS" ]; do
    read -rp "  Enter wallet address: " MINER_ADDRESS
    MINER_ADDRESS=$(echo "$MINER_ADDRESS" | tr -d '[:space:]')

    if [ -z "$MINER_ADDRESS" ]; then
        echo "  ✗ Cannot be empty."
        continue
    fi

    if [[ ! "$MINER_ADDRESS" =~ ^vort_q_[a-f0-9]{20,}$ ]]; then
        echo "  ✗ Invalid format. Must match: vort_q_<hex>"
        MINER_ADDRESS=""
        continue
    fi

    if [ "$MINER_ADDRESS" = "vortcoin_q_pure_anchor_node_matrix_secure_lock" ]; then
        echo "  ✗ RESERVED anchor vault — cannot be used as mining wallet."
        echo "    Create a personal wallet: vortcoin-cli wallet-create"
        MINER_ADDRESS=""
        continue
    fi

    echo ""
    echo "  You entered: $MINER_ADDRESS"
    read -rp "  Confirm? (y/N): " CONFIRM
    if [[ ! "$CONFIRM" =~ ^[Yy]$ ]]; then
        MINER_ADDRESS=""
    fi
done

echo "  ✓ Wallet: $MINER_ADDRESS"

# =========================================================================
# STEP 2 — REMOTE URL (retail only)
# =========================================================================
REMOTE_URL=""
if [ "$NODE_ROLE" = "2" ]; then
    echo ""
    echo "═══════════════════════════════════════════════════════════════════"
    echo "  REMOTE ANCHOR URL"
    echo "═══════════════════════════════════════════════════════════════════"
    echo ""
    echo "  Default: $DEFAULT_REMOTE"
    echo "  Press Enter to accept, or enter a custom URL."
    echo ""
    read -rp "  Remote anchor URL [$DEFAULT_REMOTE]: " REMOTE_URL
    REMOTE_URL=${REMOTE_URL:-$DEFAULT_REMOTE}
    echo "  ✓ Anchor: $REMOTE_URL"

    # Verify anchor is reachable
    echo ""
    echo "  Verifying anchor is reachable..."
    if curl -s --max-time 5 -X POST "$REMOTE_URL/rpc" \
        -H "Content-Type: application/json" \
        -d '{"jsonrpc":"2.0","method":"get_status","id":1}' \
        | grep -q '"result"'; then
        echo "  ✓ Anchor is online."
    else
        echo "  ⚠️  Cannot reach $REMOTE_URL — will retry on service start."
    fi
fi

# =========================================================================
# STEP 3 — BUILD
# =========================================================================
echo ""
echo "[STEP 3/6] Building latest node binary..."

if [ -f "$ACTUAL_HOME/.cargo/bin/cargo" ]; then
    sudo -u "$ACTUAL_USER" "$ACTUAL_HOME/.cargo/bin/cargo" build --release
elif command -v cargo &> /dev/null; then
    sudo -u "$ACTUAL_USER" cargo build --release
else
    echo "  ✗ Rust compiler not found."
    exit 1
fi

BINARY_PATH="$PROJECT_ROOT/target/release/vortcoin-cli"
if [ ! -f "$BINARY_PATH" ]; then
    echo "  ✗ Build failed."
    exit 1
fi
echo "  ✓ Build complete."

# =========================================================================
# STEP 4 — FIREWALL
# =========================================================================
echo "[STEP 4/6] Configuring firewall..."
if command -v ufw &> /dev/null; then
    sudo ufw allow 3690/tcp comment 'VORTCOIN P2P TCP' > /dev/null 2>&1 || true
    sudo ufw allow 3690/udp comment 'VORTCOIN P2P UDP' > /dev/null 2>&1 || true
    sudo ufw allow 8545/tcp comment 'VORTCOIN RPC API' > /dev/null 2>&1 || true
    sudo ufw status | grep -q "active" && sudo ufw reload
fi
if command -v iptables &> /dev/null; then
    sudo iptables -C INPUT -p tcp --dport 3690 -j ACCEPT >/dev/null 2>&1 \
        || sudo iptables -A INPUT -p tcp --dport 3690 -j ACCEPT -m comment --comment "VORTCOIN P2P TCP"
    sudo iptables -C INPUT -p tcp --dport 8545 -j ACCEPT >/dev/null 2>&1 \
        || sudo iptables -A INPUT -p tcp --dport 8545 -j ACCEPT -m comment --comment "VORTCOIN RPC API"
fi
echo "  ✓ Ports 3690, 8545 configured."

# =========================================================================
# STEP 5 — SYSTEMD SERVICE (role-dependent)
# =========================================================================
echo ""
echo "[STEP 5/6] Registering systemd service..."

sudo systemctl stop vortcoin-node.service > /dev/null 2>&1 || true

if [ "$NODE_ROLE" = "1" ]; then
    EXEC_START="$BINARY_PATH node-start --miner-address $MINER_ADDRESS"
    SERVICE_DESC="VORTCOIN Anchor Node (Canonical Chain)"
else
    EXEC_START="$BINARY_PATH node-start --miner-address $MINER_ADDRESS --remote $REMOTE_URL"
    SERVICE_DESC="VORTCOIN Retail Miner (Remote Sync)"
fi

sudo tee "$SERVICE_FILE" > /dev/null << EOF
[Unit]
Description=$SERVICE_DESC
After=network.target

[Service]
Type=simple
User=$ACTUAL_USER
WorkingDirectory=$PROJECT_ROOT
ExecStart=$EXEC_START
Restart=always
RestartSec=10
StandardOutput=journal
StandardError=journal
Environment="PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin:$ACTUAL_HOME/.cargo/bin"

[Install]
WantedBy=multi-user.target
EOF

sudo systemctl daemon-reload
sudo systemctl enable vortcoin-node.service > /dev/null 2>&1
sudo systemctl start vortcoin-node.service
echo "  ✓ Service registered and started."

# =========================================================================
# STEP 6 — LOG ROTATION
# =========================================================================
echo "[STEP 6/6] Configuring journald log rotation..."
sudo mkdir -p /etc/systemd/journald.conf.d
sudo tee /etc/systemd/journald.conf.d/vortcoin.conf > /dev/null << EOF
[Journal]
SystemMaxUse=100M
SystemMaxFileSize=20M
MaxRetentionSec=7day
EOF
sudo systemctl restart systemd-journald

# =========================================================================
# VERIFICATION
# =========================================================================
sleep 3

echo ""
echo "═══════════════════════════════════════════════════════════════════"
echo "  SETUP COMPLETE"
echo "═══════════════════════════════════════════════════════════════════"
echo ""
echo "  Role          : $([ "$NODE_ROLE" = "1" ] && echo "ANCHOR (local)" || echo "RETAIL (remote)")"
echo "  Miner address : $MINER_ADDRESS"
if [ "$NODE_ROLE" = "2" ]; then
    echo "  Anchor URL    : $REMOTE_URL"
fi
echo "  Service file  : $SERVICE_FILE"
echo "  ExecStart     : $EXEC_START"
echo ""

if sudo systemctl is-active --quiet vortcoin-node.service; then
    echo "  ✓ Service is RUNNING"
    echo ""
    echo "  Recent log:"
    echo "  ─────────────────────────────────────────────"
    sudo journalctl -u vortcoin-node.service -n 15 --no-pager
    echo "  ─────────────────────────────────────────────"
else
    echo "  ✗ Service FAILED. Check:"
    echo "      sudo journalctl -u vortcoin-node.service -xe --no-pager | tail -50"
fi

echo ""
echo "═══════════════════════════════════════════════════════════════════"
if [ "$NODE_ROLE" = "1" ]; then
    echo "  ANCHOR NOTES"
    echo "═══════════════════════════════════════════════════════════════════"
    echo ""
    echo "  • This node is the canonical chain. It runs independently."
    echo "  • Retail miners will connect to your RPC via:"
    echo "      https://rpc.vortcoin.org  (must be proxied via Cloudflare)"
    echo "  • Ensure port 8545 is exposed (or reverse-proxied)."
else
    echo "  RETAIL NOTES"
    echo "═══════════════════════════════════════════════════════════════════"
    echo ""
    echo "  • Rewards are credited to your wallet on the main chain."
    echo "  • You should see logs like: [ACCEPT] block #N reward X VORT"
    echo "  • If you see [ERR] Cannot reach anchor, check network/firewall."
fi
echo ""
echo "  Monitor: sudo journalctl -u vortcoin-node.service -f"
echo "═══════════════════════════════════════════════════════════════════"