use anyhow::{Context, Result};
use image::{ImageFormat, RgbaImage};
use std::io::{Cursor, Write};
use std::process::{Command, Stdio};

pub fn copy_image(img: &RgbaImage) -> Result<&'static str> {
    // Prefer wl-copy when available so image remains in clipboard after app exits
    if which_exists("wl-copy") {
        let mut png_bytes = Vec::new();
        img.write_to(&mut Cursor::new(&mut png_bytes), ImageFormat::Png)
            .context("failed to encode PNG for wl-copy")?;
        let mut child = Command::new("wl-copy")
            .args(["--type", "image/png"])
            .stdin(Stdio::piped())
            .spawn()
            .context("failed to launch wl-copy")?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(&png_bytes)?;
        }
        let status = child.wait()?;
        if status.success() {
            return Ok("Copied to Wayland clipboard (wl-copy)");
        }
    }

    // Native Rust fallback via arboard
    let (w, h) = img.dimensions();
    let mut cb = arboard::Clipboard::new().context("failed to open clipboard")?;
    cb.set_image(arboard::ImageData {
        width: w as usize,
        height: h as usize,
        bytes: std::borrow::Cow::Borrowed(img.as_raw()),
    })
    .context("failed to copy image via arboard")?;
    Ok("Copied to clipboard (keep window open to paste without wl-clipboard)")
}

pub fn copy_text(text: &str) -> Result<()> {
    if which_exists("wl-copy") {
        let mut child = Command::new("wl-copy")
            .stdin(Stdio::piped())
            .spawn()
            .context("failed to launch wl-copy")?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(text.as_bytes())?;
        }
        let _ = child.wait();
        return Ok(());
    }
    let mut cb = arboard::Clipboard::new().context("failed to open clipboard")?;
    cb.set_text(text.to_string())?;
    Ok(())
}

fn which_exists(bin: &str) -> bool {
    Command::new("which")
        .arg(bin)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}
