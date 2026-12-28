# `g15-osd` — Cyberpunk × macOS Volume & Brightness HUD

A lightweight, pure-Rust Wayland **`wlr-layer-shell`** on-screen display for **Hyprland**, combining Apple macOS frosted-glass squircle motion with a **Cyberpunk 2077** neon theme, CRT scanlines, corner brackets, and angular SDF icons.

## Features
- **Zero-lag, 0 MB idle RAM**: Spawns on demand via `wl_shm` (no GTK/WebKit/GPU warmup) and exits cleanly after fading out.
- **No stacking**: Rapid key holds communicate over `$XDG_RUNTIME_DIR/g15-osd.sock` to spring-animate the single active card smoothly.
- **Real frosted-glass blur**: Uses `wlr-layer-shell` namespace `g15-osd` (`Layer::Overlay`, click-through, `KeyboardInteractivity::None` — never steals focus!).
- **macOS icons & 16-segment pill bar**:
  - **Volume**: speaker cone + dynamic sound wave arcs (or red diagonal slash when muted)
  - **Brightness**: rotating sun disc + radiating pill rays tied to level
  - **Media**: play / pause glyph

## Install
```bash
chmod +x packaging/install.sh packaging/uninstall.sh
./packaging/install.sh
```

## Hyprland Lua config (`~/.config/hypr/hyprland.lua`)
```lua
-- Frosted-glass blur on the macOS HUD
hl.layer_rule({
    name         = "g15-osd-blur",
    match        = { namespace = "^g15-osd$" },
    blur         = true,
    ignore_alpha = 0.15,
    no_anim      = true,
})

hl.bind("SUPER + F1", hl.dsp.exec_cmd("g15-osd volume mute"),     { locked = true })
hl.bind("SUPER + F2", hl.dsp.exec_cmd("g15-osd volume down"),     { locked = true, repeating = true })
hl.bind("SUPER + F3", hl.dsp.exec_cmd("g15-osd volume up"),       { locked = true, repeating = true })
hl.bind("SUPER + F4", hl.dsp.exec_cmd("g15-osd media play-pause"),{ locked = true })
hl.bind("SUPER + F6", hl.dsp.exec_cmd("g15-osd brightness down"), { locked = true, repeating = true })
hl.bind("SUPER + F7", hl.dsp.exec_cmd("g15-osd brightness up"),   { locked = true, repeating = true })
```

## Quick Preview
```bash
g15-osd test volume 65
g15-osd test brightness 80
g15-osd test media
```
