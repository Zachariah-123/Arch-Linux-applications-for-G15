#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PROJECT_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"

if ! command -v cargo >/dev/null 2>&1 && [ -f "$HOME/.cargo/env" ]; then
    # shellcheck disable=SC1091
    source "$HOME/.cargo/env"
fi

echo "==> Building g15-drop (release)..."
cargo build --release --manifest-path "$PROJECT_DIR/Cargo.toml"

echo "==> Installing binary & desktop entry (sudo required)..."
sudo install -Dm755 "$PROJECT_DIR/target/release/g15-drop" /usr/local/bin/g15-drop
sudo install -Dm644 "$SCRIPT_DIR/g15-drop.desktop" /usr/local/share/applications/g15-drop.desktop

echo ""
echo "Installed G15 // DROP!"
echo "  GUI:    g15-drop"
echo "  Daemon: g15-drop daemon"
echo "  URL:    g15-drop url"
echo "  Firewall note: allow TCP+UDP port 53317 on your LAN if ufw/firewalld is enabled."
