# Arch Linux Applications for G15

A collection of native **Rust** utilities and desktop applications built specifically for **Dell G15** laptops running **Arch Linux** (tested on Dell G15 5530, BIOS `1.36.0`, kernel `7.3.x`, Hyprland/Wayland).

## Applications

| App | Description | Tech |
|---|---|---|
| [`dell-g15-fanctl`](./dell-g15-fanctl) | **G15 Thermal Studio** — Full per-fan speed control, custom drag-and-drop fan curves with hysteresis, platform profiles (`alienware_wmi` WMAX), emergency thermal override, live telemetry charts, systemd daemon, and Hyprland-ready CLI. | Rust, `egui`/`eframe`, systemd |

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
