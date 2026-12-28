# Arch Linux Applications for G15

A collection of native **Rust** utilities and desktop applications built specifically for **Dell G15** laptops running **Arch Linux** (tested on Dell G15 5530, BIOS `1.36.0`, kernel `7.3.x`, Hyprland/Wayland).

## Applications

| App | Description | Tech |
|---|---|---|
| [`dell-g15-fanctl`](./dell-g15-fanctl) | **G15 Thermal Studio** — Full per-fan speed control, custom drag-and-drop fan curves with hysteresis, platform profiles (`alienware_wmi` WMAX), emergency thermal override, live telemetry charts, systemd daemon, and Hyprland-ready CLI. | Rust, `egui`/`eframe`, systemd |
| [`screen-circumciser`](./screen-circumciser) | **Screen Circumciser** — Native Windows 11 Snipping Tool clone for Arch Linux / Hyprland with Rectangle, Freeform, Window & Fullscreen capture, delay timer, pen/highlighter/shapes/text/redact/crop/rotate markup, eyedropper, and clipboard/PNG/JPG export. | Rust, `egui`/`eframe`, `grim`, `hyprctl` |
| [`g15-osd`](./g15-osd) | **macOS-style Volume & Brightness OSD** — Native Wayland `wlr-layer-shell` frosted-glass overlay with spring-damped 16-segment pill bar, dynamic speaker/sun SDF icons, click-through overlay, zero idle RAM. | Rust, `smithay-client-toolkit`, Wayland |
| [`g15-rgb`](./g15-rgb) | **G15 Aura Studio** — Native 4-zone RGB keyboard controller for Dell G15 (`AW-ELC 187c:0551 / 187c:0550`) with interactive keyboard preview, 7 hardware modes, presets, zone probe, udev rule, and CLI. | Rust, `egui`/`eframe`, `hidraw` |

## Repository Structure

```text
Arch-Linux-applications-for-G15/
├── dell-g15-fanctl/
│   ├── crates/
│   │   ├── g15-core/    # Sysfs discovery, curve engine, config & IPC protocol
│   │   ├── g15-fand/    # Root systemd daemon + Unix socket server
│   │   ├── g15-cli/     # Scriptable CLI client (Hyprland / Waybar ready)
│   │   └── g15-ui/      # Native Wayland/X11 GUI
│   ├── packaging/       # systemd unit, .desktop file, install/uninstall scripts
│   └── README.md
├── screen-circumciser/
│   ├── src/             # Capture overlay, annotation rasterizer, clipboard, UI
│   ├── packaging/       # .desktop file, install/uninstall scripts
│   └── README.md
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
