# `g15-drop` — G15 // DROP (Apple-Ecosystem AirDrop Bridge)

A pure-**Rust** local Wi-Fi AirDrop bridge designed to work **seamlessly with your Dell G15 5530's existing Intel AX201 Wi-Fi (`8086:7a70`)** — zero extra USB dongles, zero cloud, zero accounts!

## Two seamless ways to AirDrop from iPhone / iPad / Mac

### 1. Zero-Install Safari AirDrop (Scan QR Code)
1. Open `g15-drop` on your Dell G15.
2. Point your **iPhone Camera** at the QR code right inside the app.
3. Tap the link → Safari opens the frosted-glass **G15 // DROP** portal to send photos, videos, files, or text straight to `~/Downloads/G15-Drop/` (and download files dragged onto your laptop window!).

### 2. Native LocalSend v2 Compatibility (App Store)
Install the free open-source **LocalSend** app on iPhone, iPad, or Mac. Your laptop automatically broadcasts via UDP multicast (`224.0.0.167:53317`) and appears as **`Dell G15`** — tap to transfer bidirectionally at full Wi-Fi 6 speed with a native **Accept / Decline** prompt!

### 3. Optional iOS / macOS Share Sheet Shortcut
Create a 1-step Apple Shortcut:
1. Input: **Files / Images / Text** from **Share Sheet**
2. Action: **Get Contents of URL** → Method `POST` → `http://<laptop-ip>:53317/api/quick-drop?name=drop.bin` → Request Body: **File** (`Shortcut Input`)

## Install
```bash
chmod +x packaging/install.sh packaging/uninstall.sh
./packaging/install.sh
```
*(If you run a firewall like `ufw`, allow port `53317/tcp` and `53317/udp` on your home Wi-Fi.)*
