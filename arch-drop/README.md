# `arch-drop` — Native Apple AirDrop for Arch Linux (AWDL)

A pure-**Rust** Cyberpunk desktop frontend for **real, out-of-the-box Apple AirDrop** on Arch Linux — powered by **`owly`** (userspace Rust AWDL + AirDrop engine).

- **No links**
- **No QR codes**
- **No 3rd-party iPhone/Mac apps**
- **Appears directly in your iPhone's native AirDrop Share Sheet!**

## Requirements (Dell G15 5530 / Intel `iwlwifi`)

```bash
yay -S owly
sudo systemctl enable --now owlyd
```

> **Intel `iwlwifi` Exclusive Mode:** Your Dell G15 5530's Intel Wi-Fi (`8086:7a70`) is supported by `owly` in **Exclusive Mode** on channel 6 — regular Wi-Fi pauses while `RADIO // ON` is active and **automatically reconnects** when you click `RADIO // OFF` or close `arch-drop`.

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
