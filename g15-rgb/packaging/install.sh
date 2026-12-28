#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PROJECT_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"

if ! command -v cargo >/dev/null 2>&1 && [ -f "$HOME/.cargo/env" ]; then
    # shellcheck disable=SC1091
    source "$HOME/.cargo/env"
fi

echo "==> Building g15-rgb (release)..."
cargo build --release --manifest-path "$PROJECT_DIR/Cargo.toml"

echo "==> Installing binary, udev rule & desktop entry (sudo required)..."
sudo install -Dm755 "$PROJECT_DIR/target/release/g15-rgb" /usr/local/bin/g15-rgb
sudo install -Dm644 "$SCRIPT_DIR/99-alienware-aw-elc.rules" /etc/udev/rules.d/99-alienware-aw-elc.rules
sudo install -Dm644 "$SCRIPT_DIR/g15-rgb.desktop" /usr/local/share/applications/g15-rgb.desktop

echo "==> Reloading udev rules..."
sudo udevadm control --reload-rules
sudo udevadm trigger --subsystem-match=hidraw

echo ""
echo "Installed G15 Aura Studio!"
echo "  GUI: g15-rgb"
echo "  CLI: g15-rgb status"
