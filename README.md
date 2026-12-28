# Arch Linux Applications for G15

A collection of native **Rust** utilities and desktop applications built specifically for **Dell G15** laptops running **Arch Linux** (tested on Dell G15 5530, BIOS `1.36.0`, kernel `7.3.x`, Hyprland/Wayland).

## Applications

| App | Description | Tech |
|---|---|---|
| [`dell-g15-fanctl`](./dell-g15-fanctl) | **G15 Thermal Studio** — Full per-fan speed control, custom drag-and-drop fan curves with hysteresis, platform profiles (`alienware_wmi` WMAX), emergency thermal override, live telemetry charts, systemd daemon, and Hyprland-ready CLI. | Rust, `egui`/`eframe`, systemd |
| [`screen-circumciser`](./screen-circumciser) | **Screen Circumciser** — Native Windows 11 Snipping Tool clone for Arch Linux / Hyprland with Rectangle, Freeform, Window & Fullscreen capture (auto-hiding & full-desktop), delay timer, pen/highlighter/shapes/text/redact/crop/rotate markup, eyedropper, and clipboard/PNG/JPG export. | Rust, `egui`/`eframe`, `grim`, `hyprctl` |
| [`g15-osd`](./g15-osd) | **Cyberpunk × macOS Volume & Brightness OSD** — Native Wayland `wlr-layer-shell` frosted cyber-glass overlay with scanlines, neon gradient rim, angular speaker/sun/media icons, spring-damped 16-segment LED bar, click-through overlay, zero idle RAM. | Rust, `smithay-client-toolkit`, Wayland |
| [`g15-rgb`](./g15-rgb) | **G15 // AURA DECK** — Pure-Rust Cyberpunk 4-zone RGB keyboard controller for Dell G15 (`AW-ELC 187c:0551 / 187c:0550`) with glowing interactive keyboard preview, 7 hardware modes, presets, zone probe, udev rule, and `cycle`/CLI support. | Rust, `egui`/`eframe`, `hidraw` |
| [`g15-drop`](./g15-drop) | **G15 // DROP** — Pure-Rust Apple-ecosystem Wi-Fi AirDrop bridge (works on Intel Wi-Fi with zero extra hardware): LocalSend v2 protocol + animated radar + pure-Rust QR code + zero-install iPhone/Mac Safari web portal + iOS Shortcut endpoint. | Rust, `egui`/`eframe`, HTTP/UDP |

## Repository Structure

```text
Arch-Linux-applications-for-G15/
├── dell-g15-fanctl/      # G15 Thermal Studio (g15-core, g15-fand, g15-cli, g15-ui)
├── screen-circumciser/   # Screen Circumciser (Windows 11 Snipping Tool clone)
├── g15-osd/              # Cyberpunk × macOS Wayland OSD (volume, brightness, media)
├── g15-rgb/              # G15 // AURA DECK (4-zone AW-ELC RGB controller)
├── g15-drop/             # G15 // DROP (Apple-ecosystem Wi-Fi AirDrop bridge)
├── LICENSE
└── README.md
```

## Quick Start (`dell-g15-fanctl`)

```bash
cd dell-g15-fanctl
./packaging/install.sh
g15-ui
```

See [`dell-g15-fanctl/README.md`](./dell-g15-fanctl/README.md) for full documentation, preview mode (`--mock`), and Hyprland keybind examples.

## License

[MIT](./LICENSE)
