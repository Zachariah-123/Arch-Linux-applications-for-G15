#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PROJECT_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"

if ! command -v cargo >/dev/null 2>&1 && [ -f "$HOME/.cargo/env" ]; then
    # shellcheck disable=SC1091
    source "$HOME/.cargo/env"
fi

echo "==> Building g15-osd (release)..."
cargo build --release --manifest-path "$PROJECT_DIR/Cargo.toml"

echo "==> Installing to /usr/local/bin/g15-osd (sudo required)..."
sudo install -Dm755 "$PROJECT_DIR/target/release/g15-osd" /usr/local/bin/g15-osd

echo ""
echo "Installed g15-osd!"
echo "  Test: g15-osd test volume 65"
echo "        g15-osd test brightness 80"
