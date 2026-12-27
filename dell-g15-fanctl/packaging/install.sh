#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PROJECT_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"

echo "==> Building release binaries..."
if ! command -v cargo >/dev/null 2>&1 && [ -f "$HOME/.cargo/env" ]; then
    # shellcheck disable=SC1091
    source "$HOME/.cargo/env"
fi

cargo build --release --manifest-path "$PROJECT_DIR/Cargo.toml"

echo "==> Installing binaries to /usr/local/bin (sudo required)..."
sudo install -Dm755 "$PROJECT_DIR/target/release/g15-fand" /usr/local/bin/g15-fand
sudo install -Dm755 "$PROJECT_DIR/target/release/g15-cli" /usr/local/bin/g15-cli
sudo install -Dm755 "$PROJECT_DIR/target/release/g15-ui" /usr/local/bin/g15-ui

echo "==> Installing systemd unit & desktop entry..."
sudo install -Dm644 "$SCRIPT_DIR/g15-fand.service" /etc/systemd/system/g15-fand.service
sudo install -Dm644 "$SCRIPT_DIR/dell-g15-fanctl.desktop" /usr/local/share/applications/dell-g15-fanctl.desktop
sudo install -d -m 755 /etc/g15-fand

echo "==> Enabling and starting g15-fand..."
sudo systemctl daemon-reload
sudo systemctl enable --now g15-fand

echo ""
echo "Installed successfully!"
echo "  GUI:  g15-ui  (or launch 'G15 Thermal Studio' from your app launcher)"
echo "  CLI:  g15-cli status"
echo "  Logs: journalctl -u g15-fand -f"
echo ""
echo "Note: Ensure your user is in the 'wheel' group to control fans without sudo."
