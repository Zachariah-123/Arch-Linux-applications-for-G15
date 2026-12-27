use anyhow::{anyhow, Context, Result};
use clap::{Parser, Subcommand};
use g15_core::{DaemonStatus, Request, Response, DEFAULT_SOCKET_PATH};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};

#[derive(Parser, Debug)]
#[command(name = "g15-cli", about = "CLI control client for Dell G15 fan daemon")]
struct Args {
    #[arg(long, default_value = DEFAULT_SOCKET_PATH)]
    socket: PathBuf,

    /// Emit raw JSON response for scripts/Waybar modules.
    #[arg(long)]
    json: bool,

    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand, Debug)]
enum Cmd {
    /// Show live temperatures, fan RPMs, mode, and profile.
    Status,
    /// Hand fan control back to BIOS auto mode.
    Auto,
    /// Toggle G-Mode (performance profile + 100% fans).
    GMode,
    /// Set platform profile (e.g. quiet, balanced, performance, custom).
    Profile { name: String },
    /// Set manual fan boost percentage (0..100).
    Set {
        cpu_pct: u8,
        gpu_pct: Option<u8>,
    },
    /// Activate a saved fan curve preset (e.g. Silent, Balanced, Gaming, "Max Cool").
    Preset { name: String },
}

fn send_request(socket: &Path, req: &Request) -> Result<Response> {
    let mut stream = UnixStream::connect(socket).with_context(|| {
        format!(
            "cannot connect to {} — is g15-fand running? (`sudo systemctl start g15-fand`)",
            socket.display()
        )
    })?;
    let mut payload = serde_json::to_vec(req)?;
    payload.push(b'\n');
    stream.write_all(&payload)?;
    stream.flush()?;

    let mut line = String::new();
    BufReader::new(stream).read_line(&mut line)?;
    let resp: Response = serde_json::from_str(&line).context("invalid daemon response")?;
    Ok(resp)
}

fn print_status(st: &DaemonStatus) {
    println!(
        "Dell G15 Thermal Studio v{}  [{}]",
        st.version, st.backend_name
    );
    println!(
        "Mode: {:<12} | Profile: {:<20} | Preset: {}",
        st.mode.label(),
        st.active_profile,
        st.active_preset.as_deref().unwrap_or("—")
    );
    if st.safety_active {
        println!(
            "SAFETY OVERRIDE ACTIVE: {}",
            st.safety_reason.as_deref().unwrap_or("thermal limit")
        );
    }
    println!(
        "Temps: CPU {:5.1}°C  |  GPU {:5.1}°C",
        st.cpu_temp_c, st.gpu_temp_c
    );
    for fan in &st.fans {
        println!(
            "  {:<10} {:4} RPM (target {:5.1}%, boost raw={}/applied={})",
            fan.label, fan.rpm, fan.target_pct, fan.raw_boost, fan.applied_boost
        );
    }
    if let Some(err) = &st.last_error {
        println!("Last warning: {err}");
    }
}

fn main() -> Result<()> {
    let args = Args::parse();
    let req = match args.cmd {
        Cmd::Status => Request::GetStatus,
        Cmd::Auto => Request::ResetToBios,
        Cmd::GMode => Request::ToggleGMode,
        Cmd::Profile { name } => Request::SetProfile(name),
        Cmd::Set { cpu_pct, gpu_pct } => Request::SetManualBoost {
            cpu_pct,
            gpu_pct: gpu_pct.unwrap_or(cpu_pct),
        },
        Cmd::Preset { name } => Request::ApplyPreset(name),
    };

    match send_request(&args.socket, &req)? {
        Response::Status(st) => {
            if args.json {
                println!("{}", serde_json::to_string_pretty(&st)?);
            } else {
                print_status(&st);
            }
            Ok(())
        }
        Response::Ok(msg) => {
            println!("{msg}");
            Ok(())
        }
        Response::Error(err) => Err(anyhow!("{err}")),
    }
}
