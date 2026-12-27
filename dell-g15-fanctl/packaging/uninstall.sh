#!/usr/bin/env bash
set -euo pipefail

echo "==> Stopping & disabling g15-fand (restoring BIOS auto fan control)..."
sudo systemctl disable --now g15-fand 2>/dev/null || true
sudo rm -f /etc/systemd/system/g15-fand.service
sudo systemctl daemon-reload

echo "==> Removing installed binaries & desktop entry..."
sudo rm -f /usr/local/bin/g15-fand /usr/local/bin/g15-cli /usr/local/bin/g15-ui
sudo rm -f /usr/local/share/applications/dell-g15-fanctl.desktop

echo "Uninstalled. Configuration was kept at /etc/g15-fand/config.toml (remove manually if desired)."
