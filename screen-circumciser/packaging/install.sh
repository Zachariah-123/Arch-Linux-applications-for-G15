#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PROJECT_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"

if ! command -v cargo >/dev/null 2>&1 && [ -f "$HOME/.cargo/env" ]; then
    # shellcheck disable=SC1091
    source "$HOME/.cargo/env"
fi

echo "==> Building screen-circumciser (release)..."
cargo build --release --manifest-path "$PROJECT_DIR/Cargo.toml"

echo "==> Installing to /usr/local/bin (sudo required)..."
sudo install -Dm755 "$PROJECT_DIR/target/release/screen-circumciser" /usr/local/bin/screen-circumciser
sudo install -Dm644 "$SCRIPT_DIR/screen-circumciser.desktop" /usr/local/share/applications/screen-circumciser.desktop

echo ""
echo "Installed Screen Circumciser!"
echo "  Run:      screen-circumciser"
echo "  Snip key: screen-circumciser --rect   (great for Super+Shift+S / Print in Hyprland)"
echo "  Optional: sudo pacman -S --needed wl-clipboard   (keeps copied images after closing app)"
