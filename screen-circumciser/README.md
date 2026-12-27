# Screen Circumciser

A native **Rust** Windows 11 **Snipping Tool** clone for **Arch Linux / Hyprland** — focused on fast, clean screenshot capture and full markup editing.

## Features

- **Capture Modes** (with built-in fullscreen overlay, just like `Win+Shift+S`):
  - **Rectangle** — crosshair drag with live `W × H` pixel badge
  - **Freeform (Lasso)** — arbitrary polygon capture with transparent PNG background
  - **Window** — highlights open Hyprland windows via `hyprctl clients -j`
  - **Fullscreen** — instant full monitor capture via `grim`
- **Delay Timer**: `No delay`, `3 sec`, `5 sec`, `10 sec` with countdown screen
- **Windows 11 Snipping Tool Markup Toolbar**:
  - **Ballpoint Pen** (8 swatches + full RGB picker + stroke width)
  - **Highlighter** (translucent chisel colors + width)
  - **Eraser** (click or drag to remove strokes/shapes/text)
  - **Shapes** (`Rectangle`, `Ellipse`, `Line`, `Arrow`, optional fill)
  - **Text Tool** (crisp anti-aliased TrueType rendering via `ab_glyph`)
  - **Redact** (`Pixelate` with adjustable block size & `Blackout`)
  - **Crop**, **Rotate 90° CW/CCW**, **Flip Horizontal**
  - **Eyedropper Color Picker** (copies `#RRGGBB` hex to clipboard)
  - **Undo / Redo** (`Ctrl+Z` / `Ctrl+Y`) and **Zoom** (`-`, `%`, `+`, `Fit`)
- **Export & Clipboard**:
  - Instant copy to clipboard (`wl-copy` if installed, native `arboard` fallback)
  - Save as PNG (preserves freeform transparency) or JPEG
  - Optional auto-copy, auto-save, outline border, and recent snips home screen

## Install

```bash
chmod +x packaging/install.sh packaging/uninstall.sh
./packaging/install.sh
```

Recommended optional package so copied images persist after closing the window:
```bash
sudo pacman -S --needed wl-clipboard
```

## CLI Flags & Hyprland Keybinds

```bash
screen-circumciser              # Open main window
screen-circumciser --rect       # Jump straight into Rectangle snip overlay
screen-circumciser --freeform   # Jump straight into Freeform lasso overlay
screen-circumciser --window     # Jump straight into Window snip overlay
screen-circumciser --full       # Capture fullscreen straight into editor
screen-circumciser --open img.png
screen-circumciser --demo       # Launch with simulated desktop screenshot
```

Example Hyprland config (`~/.config/hypr/hyprland.conf`):
```ini
bind = SUPER SHIFT, S, exec, screen-circumciser --rect
bind = , Print, exec, screen-circumciser --full
```
