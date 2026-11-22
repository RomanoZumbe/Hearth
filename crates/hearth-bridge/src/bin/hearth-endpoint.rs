//! hearth-endpoint: the old single-card program, kept for one release. It runs the bridge in
//! single-card mode with the old flags; use `hearth-bridge` instead.

use clap::Parser;
use tracing_subscriber::EnvFilter;

#[derive(Parser)]
#[command(name = "hearth-endpoint", version, about = "Deprecated: use hearth-bridge (this runs it in single-card mode)")]
struct Args {
    #[arg(short, long)]
    server: Option<String>,
    #[arg(short, long)]
    name: Option<String>,
    #[arg(short, long, default_value = "default")]
    device: String,
    #[arg(long)]
    id: Option<String>,
    /// Offer this machine's system audio as a live input.
    #[arg(long)]
    capture: bool,
    #[arg(long, default_value = "f32", value_parser = ["f32", "s24", "s16", "flac"])]
    format: String,
    #[arg(long, env = "HEARTH_KEY", hide_env_values = true)]
    key: Option<String>,
    #[arg(long)]
    list_devices: bool,
}

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")))
        .init();
    let a = Args::parse();
    if a.list_devices {
        hearth_bridge::print_devices(true);
        return;
    }
    tracing::warn!("hearth-endpoint is deprecated and will be removed; use hearth-bridge --device {} instead", a.device);
    let host = hearth_core::hostname("endpoint");
    hearth_bridge::run(hearth_bridge::Options {
        server: a.server,
        id: Some(a.id.unwrap_or_else(|| format!("{host}-{}", a.device))),
        name: a.name,
        key: a.key,
        single: Some(a.device),
        system_sound: a.capture,
        inputs: false,
        format: Some(a.format).filter(|f| f != "f32"),
        ..Default::default()
    });
}
