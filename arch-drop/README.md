# `arch-drop` — Native Apple AirDrop for Arch Linux (AWDL)

A pure-**Rust** Cyberpunk desktop frontend for **real, out-of-the-box Apple AirDrop** on Arch Linux — powered by **`owly`** (userspace Rust AWDL + AirDrop engine).

**Confirmed working** on **Dell G15 5530** (`Intel iwlwifi 8086:7a70`, kernel `7.3.11-arch1-2`, Hyprland/Wayland, `owly 0.5.0`) directly with an **iPhone**!

- **No links**
- **No QR codes**
- **No 3rd-party iPhone/Mac apps**
- **Appears directly in your iPhone's native AirDrop Share Sheet!**

## One-Time Setup (Arch Linux + Dell G15 5530)

```bash
# 1. Install and start owly (native Rust AWDL engine)
yay -S owly
sudo systemctl enable --now owlyd

# 2. Load the tun kernel module (owlyd is sandboxed from auto-loading it)
sudo modprobe tun
echo tun | sudo tee /etc/modules-load.d/tun.conf

# 3. Allow AirDrop traffic (TCP 8771 / UDP 5353) on awdl0 only (if using firewalld)
sudo firewall-cmd --permanent --zone=trusted --add-interface=awdl0
sudo firewall-cmd --reload
```

> **Intel `iwlwifi` Exclusive Mode:** Your Intel Wi-Fi (`8086:7a70`) runs in Exclusive Mode on channel 6 — regular Wi-Fi pauses while `RADIO // ON` is active and **automatically reconnects** when you click `RADIO // OFF` or close `arch-drop`.

## Install `arch-drop`

```bash
chmod +x packaging/install.sh packaging/uninstall.sh
./packaging/install.sh
```

## Usage
1. Launch `arch-drop` (opens floating & centered in Hyprland).
2. Click **`RADIO // ON`**.
3. On your iPhone, set AirDrop to **Everyone for 10 Minutes**.
4. Open the iPhone Share Sheet → **AirDrop** → tap your laptop → click **ACCEPT** in `arch-drop`!
5. To send to your iPhone: drag files onto `arch-drop` and click **`AIRDROP`** next to your iPhone on the radar.

Files are saved to `~/Downloads/Arch-Drop/`.

## Compatibility
- Auto-detects **`owly 0.5.x`** (standard CLI + `/sys/class/net/awdl0` polling + interactive `y`/`n` stdin) **and** newer `owly` builds with `--json` Lines output.
