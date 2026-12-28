#!/usr/bin/env bash
set -euo pipefail

sudo rm -f /usr/local/bin/g15-rgb
sudo rm -f /etc/udev/rules.d/99-alienware-aw-elc.rules
sudo rm -f /usr/local/share/applications/g15-rgb.desktop
sudo udevadm control --reload-rules
echo "Uninstalled G15 Aura Studio."
