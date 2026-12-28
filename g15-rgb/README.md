# G15 // AURA DECK (`g15-rgb`)

Pure-**Rust** Cyberpunk 2077-themed 4-zone RGB keyboard controller for **Dell G15 5530** (`187c:0551`) and older G15 models (`187c:0550`) using the reverse-engineered **Alienware AW-ELC APIv4** USB HID protocol over `/dev/hidraw*` (`HIDIOCSOUTPUT` 34-byte reports, inverted hardware brightness `0x26`).

## Features
- **Interactive 4-Zone Keyboard Deck**: live glowing Cyberpunk mockup with CRT scanlines, corner brackets, and animated effects matching Static, Breathing, Pulse, Spectrum, Rainbow, Dual Morph, and Off modes.
- **Per-Zone or Linked Color Control**: click any zone directly on the keyboard preview, pick swatches or full RGB color.
- **Built-in & Custom Presets**: `Cyberpunk`, `G-Mode Red`, `Ocean`, `Emerald`, `Sunset`, `Stealth White`, `Rainbow`, plus custom saved presets in `~/.config/g15-rgb/config.toml`.
- **Non-root Access**: ships with `99-alienware-aw-elc.rules` (`GROUP="wheel"`, `TAG+="uaccess"`).
- **Built-in Diagnostics & Zone Probe**: switch between `Standard [0, 1, 2, 3]` and `Offset [0x10..0x13]` zone IDs and flash individual zones to verify your firmware.
- **Built-in CLI** (for Hyprland keybinds or boot restore).

## Install
```bash
chmod +x packaging/install.sh packaging/uninstall.sh
./packaging/install.sh
```

## CLI Usage
```bash
g15-rgb status
g15-rgb set '#00e5ff'
g15-rgb set '#00e5ff' '#8c52ff' '#ff00aa' '#00d2ff'
g15-rgb mode rainbow
g15-rgb brightness 80
g15-rgb cycle       # 0% -> 25% -> 50% -> 75% -> 100% -> 0% (bound to SUPER + F5)
g15-rgb preset Cyberpunk
g15-rgb restore   # Great for Hyprland autostart!
g15-rgb off
```
