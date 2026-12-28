#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PROJECT_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"

if ! command -v cargo >/dev/null 2>&1 && [ -f "$HOME/.cargo/env" ]; then
    # shellcheck disable=SC1091
    source "$HOME/.cargo/env"
fi

echo "==> Building arch-drop (release)..."
cargo build --release --manifest-path "$PROJECT_DIR/Cargo.toml"

echo "==> Installing binary & desktop entry (sudo required)..."
sudo install -Dm755 "$PROJECT_DIR/target/release/arch-drop" /usr/local/bin/arch-drop
sudo install -Dm644 "$SCRIPT_DIR/arch-drop.desktop" /usr/local/share/applications/arch-drop.desktop

echo ""
echo "Installed arch-drop!"
echo "  GUI:    arch-drop"
echo "  Daemon: arch-drop daemon"
echo "  URL:    arch-drop url"
echo "  Firewall note: allow TCP+UDP port 53317 on your LAN if ufw/firewalld is enabled."
