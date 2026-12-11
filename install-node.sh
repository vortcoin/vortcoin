#!/bin/bash
# =========================================================================
# VORTCOIN L1 — Installer (build-from-source)
# Requires: curl, git, Rust >= 1.70
# =========================================================================
set -e

echo "================================================================="
echo "🌀 VORTCOIN L1 MINER INSTALLER"
echo "================================================================="

OS_TYPE="$(uname -s)"
ARCH_TYPE="$(uname -m)"
TARGET_DIR="$HOME/.vortcoin"
INSTALL_DIR="/usr/local/bin"
REPO_URL="https://github.com/vortcoin/vortcoin.git"

echo "[SYSTEM] $OS_TYPE ($ARCH_TYPE)"

# 1. Ensure Rust
if ! command -v cargo &> /dev/null; then
    echo "[RUST] Installing toolchain..."
    curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
    # shellcheck disable=SC1091
    source "$HOME/.cargo/env"
fi

# 2. Clone & build
mkdir -p "$TARGET_DIR"
cd "$TARGET_DIR"

if [ -d "$TARGET_DIR/.git" ]; then
    echo "[GIT] Pulling latest..."
    git pull --ff-only
else
    echo "[GIT] Cloning $REPO_URL ..."
    rm -rf "$TARGET_DIR/tmp_clone"
    git clone "$REPO_URL" "$TARGET_DIR/tmp_clone"
    # Handle nested folder (repo may be vortcoin-main/vortcoin-main)
    if [ -f "$TARGET_DIR/tmp_clone/Cargo.toml" ]; then
        cp -r "$TARGET_DIR/tmp_clone/." "$TARGET_DIR/"
    elif [ -f "$TARGET_DIR/tmp_clone/vortcoin-main/Cargo.toml" ]; then
        cp -r "$TARGET_DIR/tmp_clone/vortcoin-main/." "$TARGET_DIR/"
    else
        echo "ERROR: Cannot find Cargo.toml in cloned repo"; exit 1
    fi
    rm -rf "$TARGET_DIR/tmp_clone"
fi

echo "[CARGO] Building release binary (3-10 min)..."
cargo build --release

BIN_PATH="$TARGET_DIR/target/release/vortcoin-cli"
[ -f "$BIN_PATH" ] || { echo "ERROR: Build failed"; exit 1; }

# 3. Install
if [ -w "$INSTALL_DIR" ]; then
    cp "$BIN_PATH" "$INSTALL_DIR/vortcoin-cli"
else
    sudo cp "$BIN_PATH" "$INSTALL_DIR/vortcoin-cli"
fi

echo "================================================================="
echo "✓ VORTCOIN INSTALLED"
echo "================================================================="
echo " CLI : $INSTALL_DIR/vortcoin-cli"
echo ""
echo " Create wallet:  vortcoin-cli wallet-create"
echo " Start miner  :  vortcoin-cli node-start --miner-address <ADDR> --remote https://rpc.vortcoin.org"
echo "================================================================="