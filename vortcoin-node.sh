#!/bin/bash
# =========================================================================
# VORTCOIN NETWORK - RETAIL MINER INSTALLER
# Purpose: Install for RETAIL users. Always connects to main chain anchor.
#         Rewards sync to Contabo immediately.
# For ANCHOR deployment (Contabo), use vortcoin-service-setup.sh instead.
# =========================================================================

set -e

ACTUAL_USER=${SUDO_USER:-$USER}
ACTUAL_HOME=$(eval echo ~$ACTUAL_USER)

clear
echo "================================================================="
echo "VORTCOIN NETWORK (VORT) - RETAIL MINER INSTALLER"
echo "================================================================="
echo ""
echo "  ⚠️  This installer is for RETAIL MINERS only."
echo "  It will configure your node to submit shares to the main"
echo "  VORTCOIN chain (rpc.vortcoin.org). Your rewards will be"
echo "  credited to your wallet on the main chain."
echo ""
echo "  If you are deploying the ANCHOR node (Contabo), stop now"
echo "  and use: vortcoin-service-setup.sh"
echo ""
read -rp "  Continue? (y/N): " CONTINUE
if [[ ! "$CONTINUE" =~ ^[Yy]$ ]]; then
    echo "  Aborted."
    exit 0
fi

# =========================================================================
# STEP 0 — WALLET INPUT (MANDATORY)
# =========================================================================
echo ""
echo "═══════════════════════════════════════════════════════════════════"
echo "  MINER WALLET CONFIGURATION"
echo "═══════════════════════════════════════════════════════════════════"
echo ""
echo "  Your wallet address is REQUIRED. All mining rewards will be"
echo "  credited to this address on the main chain."
echo ""
echo "  Format: vort_q_xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx"
echo ""
echo "  If you don't have one yet, generate it FIRST in another terminal:"
echo "    vortcoin-cli wallet-create"
echo "    (Copy the 'Public Address' — NOT the seed phrase)"
echo ""
echo "  ⚠️  Do NOT use the anchor vault wallet"
echo "      (vortcoin_q_pure_anchor_node_matrix_secure_lock)"
echo "      — that wallet is reserved and will be rejected."
echo ""

MINER_ADDRESS=""
while [ -z "$MINER_ADDRESS" ]; do
    read -rp "  Enter your VORTCOIN wallet address: " MINER_ADDRESS
    MINER_ADDRESS=$(echo "$MINER_ADDRESS" | tr -d '[:space:]')

    if [ -z "$MINER_ADDRESS" ]; then
        echo "  ✗ Address cannot be empty. Try again."
        continue
    fi

    if [[ ! "$MINER_ADDRESS" =~ ^vort_q_[a-f0-9]{20,}$ ]]; then
        echo "  ✗ Invalid format. Must start with 'vort_q_' followed by hex."
        echo "    Example: vort_q_a1b2c3d4e5f6g7h8i9j0k1l2m3n4o5p"
        MINER_ADDRESS=""
        continue
    fi

    if [ "$MINER_ADDRESS" = "vortcoin_q_pure_anchor_node_matrix_secure_lock" ]; then
        echo "  ✗ This is the RESERVED anchor vault. Use a different wallet."
        echo "    Run: vortcoin-cli wallet-create"
        MINER_ADDRESS=""
        continue
    fi

    echo ""
    echo "  You entered: $MINER_ADDRESS"
    read -rp "  Is this correct? (y/N): " CONFIRM
    if [[ ! "$CONFIRM" =~ ^[Yy]$ ]]; then
        echo "  Restarting wallet input..."
        MINER_ADDRESS=""
    fi
done

echo ""
echo "  ✓ Wallet accepted: $MINER_ADDRESS"
echo ""

# =========================================================================
# STEP 1 — SYSTEM DEPENDENCIES
# =========================================================================
echo "Checking Linux system dependencies..."
sudo apt-get update -y
sudo apt-get install -y curl git build-essential libssl-dev pkg-config

# =========================================================================
# STEP 2 — FIREWALL
# =========================================================================
echo "Configuring firewall (P2P 3690, RPC 8545)..."

if command -v ufw &> /dev/null; then
    sudo ufw allow 3690/tcp comment 'VORTCOIN P2P TCP' > /dev/null 2>&1 || true
    sudo ufw allow 3690/udp comment 'VORTCOIN P2P UDP' > /dev/null 2>&1 || true
    sudo ufw allow 8545/tcp comment 'VORTCOIN RPC API' > /dev/null 2>&1 || true
    sudo ufw status | grep -q "active" && sudo ufw reload
fi

if command -v iptables &> /dev/null; then
    sudo iptables -C INPUT -p tcp --dport 3690 -j ACCEPT >/dev/null 2>&1 \
        || sudo iptables -A INPUT -p tcp --dport 3690 -j ACCEPT \
           -m comment --comment "VORTCOIN P2P TCP"
    sudo iptables -C INPUT -p udp --dport 3690 -j ACCEPT >/dev/null 2>&1 \
        || sudo iptables -A INPUT -p udp --dport 3690 -j ACCEPT \
           -m comment --comment "VORTCOIN P2P UDP"
    sudo iptables -C INPUT -p tcp --dport 8545 -j ACCEPT >/dev/null 2>&1 \
        || sudo iptables -A INPUT -p tcp --dport 8545 -j ACCEPT \
           -m comment --comment "VORTCOIN RPC API"

    if command -v iptables-save &> /dev/null; then
        sudo iptables-save | sudo tee /etc/iptables/rules.v4 > /dev/null 2>&1 || true
    fi
fi

# =========================================================================
# STEP 3 — INSTALL RUST
# =========================================================================
if ! [ -f "$ACTUAL_HOME/.cargo/bin/cargo" ]; then
    echo "Rust not found. Installing toolchain..."
    sudo -u "$ACTUAL_USER" curl --proto '=https' --tlsv1.2 -sSf https://rustup.rs \
        | sudo -u "$ACTUAL_USER" sh -s -- -y
fi

export PATH="$ACTUAL_HOME/.cargo/bin:$PATH"

# =========================================================================
# STEP 4 — CLONE REPO
# =========================================================================
echo "Downloading VORTCOIN Core..."
cd "$ACTUAL_HOME" || exit

if [ -d "$ACTUAL_HOME/vortcoin_miner_node" ]; then
    cd "$ACTUAL_HOME/vortcoin_miner_node" || exit
    sudo -u "$ACTUAL_USER" git pull --ff-only
else
    sudo -u "$ACTUAL_USER" git clone https://github.com/vortcoin/vortcoin.git \
        "$ACTUAL_HOME/vortcoin_miner_node"
    cd "$ACTUAL_HOME/vortcoin_miner_node" || exit
fi

# =========================================================================
# STEP 5 — BUILD
# =========================================================================
echo "Compiling VORTCOIN Core (3-10 minutes)..."
sudo -u "$ACTUAL_USER" "$ACTUAL_HOME/.cargo/bin/cargo" build --release

BINARY_PATH="$ACTUAL_HOME/vortcoin_miner_node/target/release/vortcoin-cli"
if [ ! -f "$BINARY_PATH" ]; then
    echo "ERROR: Build failed."
    exit 1
fi

# =========================================================================
# STEP 6 — REGISTER SYSTEMD SERVICE (RETAIL MODE)
# =========================================================================
echo ""
echo "Registering systemd service (RETAIL MODE — remote anchor)..."

sudo systemctl stop vortcoin-node.service > /dev/null 2>&1 || true

sudo tee /etc/systemd/system/vortcoin-node.service > /dev/null << EOF
[Unit]
Description=VORTCOIN Retail Miner (Remote Anchor Sync)
After=network.target

[Service]
Type=simple
User=$ACTUAL_USER
WorkingDirectory=$ACTUAL_HOME/vortcoin_miner_node
ExecStart=$BINARY_PATH node-start --miner-address $MINER_ADDRESS --remote https://rpc.vortcoin.org
Restart=always
RestartSec=10
StandardOutput=journal
StandardError=journal
Environment="PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin:$ACTUAL_HOME/.cargo/bin"

[Install]
WantedBy=multi-user.target
EOF

# =========================================================================
# STEP 7 — START SERVICE
# =========================================================================
sudo systemctl daemon-reload
sudo systemctl enable vortcoin-node.service > /dev/null 2>&1
sudo systemctl start vortcoin-node.service

# =========================================================================
# STEP 8 — LOG ROTATION
# =========================================================================
sudo mkdir -p /etc/systemd/journald.conf.d
sudo tee /etc/systemd/journald.conf.d/vortcoin.conf > /dev/null << EOF
[Journal]
SystemMaxUse=100M
SystemMaxFileSize=20M
MaxRetentionSec=7day
EOF
sudo systemctl restart systemd-journald

# =========================================================================
# POST-INSTALL VERIFICATION
# =========================================================================
sleep 3

echo ""
echo "═══════════════════════════════════════════════════════════════════"
echo "  INSTALLATION COMPLETE — RETAIL MINER"
echo "═══════════════════════════════════════════════════════════════════"
echo ""
echo "  Miner address : $MINER_ADDRESS"
echo "  Mode          : REMOTE → https://rpc.vortcoin.org"
echo "  Service       : /etc/systemd/system/vortcoin-node.service"
echo ""

if sudo systemctl is-active --quiet vortcoin-node.service; then
    echo "  ✓ Service is RUNNING"
    echo ""
    echo "  First 15 lines of log:"
    echo "  ─────────────────────────────────────────────"
    sudo journalctl -u vortcoin-node.service -n 15 --no-pager
    echo "  ─────────────────────────────────────────────"
    echo ""
    echo "  You should see '[REMOTE] Target anchor: https://rpc.vortcoin.org'"
    echo "  and periodic '[ACCEPT] block #N reward X VORT' every ~30s."
else
    echo "  ✗ Service FAILED to start. Check:"
    echo "      sudo journalctl -u vortcoin-node.service -xe --no-pager | tail -50"
fi

echo ""
echo "═══════════════════════════════════════════════════════════════════"
echo "  MONITORING"
echo "═══════════════════════════════════════════════════════════════════"
echo "  Live logs       : sudo journalctl -u vortcoin-node.service -f"
echo "  Service status  : sudo systemctl status vortcoin-node.service"
echo "  Stop            : sudo systemctl stop vortcoin-node.service"
echo "  Restart         : sudo systemctl restart vortcoin-node.service"
echo "═══════════════════════════════════════════════════════════════════"