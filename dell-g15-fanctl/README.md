# G15 Thermal Studio (`dell-g15-fanctl`)

A native **Rust** fan speed, custom curve, and thermal profile controller built specifically for **Dell G15** laptops (tested against Dell G15 5530, BIOS 1.36.0, Arch Linux kernel `7.3.x`).

## Architecture

| Crate | Binary / Role |
|---|---|
| `g15-core` | Dynamic `alienware_wmi` / `platform-profile` / telemetry sysfs layer, fan curve engine with asymmetric hysteresis & safety override, TOML config, IPC protocol |
| `g15-fand` | Lightweight root systemd daemon owning sysfs writes, running custom fan curves even when the UI is closed, restoring BIOS Auto cleanly on shutdown |
| `g15-ui` | Native Wayland/X11 GUI (`egui`/`eframe`) with radial spinning fan gauges, live multi-series chart, interactive drag-and-drop curve editor, full sensor view & diagnostics |
| `g15-cli` | Fast CLI client for scripts, Waybar modules, and Hyprland keybinds |

### Why `alienware_wmi` instead of `dell_smm_hwmon`?
On the Dell G15 5530, `dell_smm_hwmon` exposes `pwm*` files, but the embedded controller typically ignores writes to them. The upstream Linux **`alienware_wmi` (WMAX / AWCC)** driver provides real per-fan control via `fan1_boost` / `fan2_boost` (`0–255`, where `0` hands control back to BIOS) and platform profiles (`low-power`, `quiet`, `balanced`, `balanced-performance`, `performance`, `custom`).

## Quick Install

```bash
chmod +x packaging/install.sh packaging/uninstall.sh
./packaging/install.sh
```

Then launch the GUI from your app launcher (**G15 Thermal Studio**) or run:
```bash
g15-ui
```

## Preview Without Installing / Root

Run the GUI immediately with simulated hardware:
```bash
cargo run -p g15-ui -- --mock
```
Or run without `--mock` to view **real live read-only temperatures and fan RPMs** from your laptop before starting the daemon.

## CLI & Hyprland Keybinds

```bash
g15-cli status                 # Live RPM, temps, mode, profile
g15-cli status --json          # JSON output for Waybar / scripts
g15-cli g-mode                 # Toggle G-Mode (performance + 100% fans)
g15-cli auto                   # Restore BIOS automatic control
g15-cli set 60 80              # Set CPU fan 60%, GPU fan 80%
g15-cli preset Gaming          # Apply a saved fan curve preset
g15-cli profile quiet          # Set platform thermal profile
```

Example Hyprland bind (`~/.config/hypr/hyprland.conf`):
```ini
bind = , XF86Launch1, exec, g15-cli g-mode
```

## Safety Features

- **Emergency thermal override**: forces 100% fan boost if CPU ≥ 95°C or GPU ≥ 88°C (configurable in Settings), regardless of active mode.
- **Clean shutdown**: on `SIGTERM` / `SIGINT` or daemon stop, `fan1_boost` and `fan2_boost` are reset to `0` and the configured shutdown profile (`balanced`) is restored so fans never get stuck.
- **No root GUI**: `g15-ui` and `g15-cli` talk to `g15-fand` over `/run/g15-fand/control.sock` (`0660`, group `wheel`).
