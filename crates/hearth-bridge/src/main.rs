//! hearth-bridge: offers this machine's sound cards, system sound and audio inputs to a Hearth
//! server. What is used is set up in Hearth (Settings → Speakers); the flags here can only
//! restrict what this machine offers.

use clap::Parser;
use tracing_subscriber::EnvFilter;

#[derive(Parser)]
#[command(name = "hearth-bridge", version = hearth_core::version::full(), about = "Offer this machine's sound cards and audio to a Hearth server")]
struct Args {
    /// Server address (host or host:port). Found by broadcast if omitted.
    #[arg(short, long)]
    server: Option<String>,
    /// Name shown in Hearth. Defaults to the host name.
    #[arg(short, long)]
    name: Option<String>,
    /// Stable bridge id. Defaults to one generated on first start and kept in the state file.
    #[arg(long)]
    id: Option<String>,
    /// Access key, if the server requires one (or HEARTH_KEY in the environment).
    #[arg(long, env = "HEARTH_KEY", hide_env_values = true)]
    key: Option<String>,
    /// Offer only this device (repeatable; see --list-devices; `system` for system sound).
    #[arg(long = "only-device", value_name = "ID")]
    only: Vec<String>,
    /// Offer exactly one sound card (any ALSA name, `default`, or `virtual` for a silent test
    /// device), like the old hearth-endpoint. No audio inputs in this mode.
    #[arg(short, long, value_name = "ID")]
    device: Option<String>,
    /// Also list ALSA plugin aliases (plughw, front, surround51, …), not just hw devices.
    #[arg(long)]
    all_devices: bool,
    /// Don't offer audio inputs (line in, microphones).
    #[arg(long)]
    no_inputs: bool,
    /// Don't offer system sound (what this machine plays).
    #[arg(long)]
    no_system_sound: bool,
    /// Don't tell Hearth what the media player plays (MPRIS) while system sound is shared.
    #[arg(long)]
    no_media_info: bool,
    /// Card audio format to ask for when Hearth has no preference: f32, s24, s16 or flac.
    #[arg(long, value_parser = ["f32", "s24", "s16", "flac"])]
    format: Option<String>,
    /// State file (stable id, last server). Default: ~/.local/state/hearth-bridge/state.json
    #[arg(long)]
    state: Option<std::path::PathBuf>,
    /// For a screen showing Hearth (the Pi image's kiosk): write the page to open to this
    /// file, kept up to date (server address, web port, this bridge's zone).
    #[arg(long, value_name = "FILE")]
    kiosk_url_file: Option<std::path::PathBuf>,
    /// This machine's screen shows Hearth and Hearth may set it up (on/off, rotation,
    /// brightness, off when idle): write the wanted state to this file for the screen session.
    #[arg(long, value_name = "FILE")]
    display_file: Option<std::path::PathBuf>,
    /// Hearth may restart or shut down this machine: runs CMD reboot or CMD poweroff.
    #[arg(long, value_name = "CMD")]
    power_cmd: Option<String>,
    /// Hearth may update this bridge: new builds are downloaded, checked and kept in DIR, then
    /// the bridge exits. Whatever starts it must run DIR/hearth-bridge when it exists (the Pi
    /// image's start script does, and goes back to the previous build if a new one fails).
    #[arg(long, value_name = "DIR")]
    update_dir: Option<std::path::PathBuf>,
    /// Buttons, a rotary knob (REL_DIAL), an IR remote and media keys on this machine
    /// (/dev/input) control this bridge's zone in Hearth.
    #[arg(long)]
    controls: bool,
    /// List sound cards and inputs and exit.
    #[arg(long)]
    list_devices: bool,
    /// Write the log to daily files in DIR (kept 7 days). The Windows service passes it.
    #[arg(long, value_name = "DIR")]
    log_dir: Option<std::path::PathBuf>,
    /// Run the bridge as a child and start it again when it ends, the newest build from
    /// --update-dir first (what the Pi's start script does; the Windows service uses it).
    #[arg(long, requires = "update_dir")]
    supervise: bool,
    #[command(subcommand)]
    cmd: Option<Cmd>,
}

#[derive(clap::Subcommand)]
enum Cmd {
    /// The bridge as a system service (Windows; on Linux install.sh sets up systemd).
    Service {
        #[command(subcommand)]
        action: ServiceCmd,
    },
}

#[derive(clap::Subcommand)]
enum ServiceCmd {
    /// Set up the "HearthBridge" service with these bridge flags, e.g.
    /// `service install --name Office --server hearth.local`. Its state, updates and logs go to
    /// %ProgramData%\HearthBridge.
    Install {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        flags: Vec<String>,
    },
    /// Stop and remove the service.
    Uninstall,
    Start,
    Stop,
}

const SERVICE: &str = "HearthBridge";

fn service(action: ServiceCmd) -> anyhow::Result<()> {
    let p = hearth_core::platform::current();
    match action {
        ServiceCmd::Install { flags } => {
            let data = p.system.service_data_dir(SERVICE).ok_or_else(|| anyhow::anyhow!("no folder for the service's data on this system"))?;
            let at = |f: &str| data.join(f).to_string_lossy().into_owned();
            let mut args = flags;
            args.extend(["--state".into(), at("state.json"), "--update-dir".into(), at("update"), "--log-dir".into(), at("logs"), "--supervise".into()]);
            p.service.install(&hearth_core::platform::ServiceSpec {
                name: SERVICE.into(),
                display_name: "Hearth bridge".into(),
                description: "Offers this machine's sound cards and system sound to a Hearth server.".into(),
                args,
                data_dir: Some(data.clone()),
            })?;
            println!("service {SERVICE} installed (data in {}); start it with: hearth-bridge service start", data.display());
        }
        ServiceCmd::Uninstall => p.service.uninstall(SERVICE)?,
        ServiceCmd::Start => p.service.start(SERVICE)?,
        ServiceCmd::Stop => p.service.stop(SERVICE)?,
    }
    Ok(())
}

fn main() {
    let a = Args::parse();
    if let Some(Cmd::Service { action }) = a.cmd {
        if let Err(e) = service(action) {
            eprintln!("{e:#}");
            std::process::exit(1);
        }
        return;
    }
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    match a.log_dir.as_deref().map(|d| hearth_core::logfile::DailyFile::new(d, "hearth-bridge")) {
        Some(Ok(file)) => tracing_subscriber::fmt().with_env_filter(filter).with_ansi(false).with_writer(std::sync::Mutex::new(file)).init(),
        _ => tracing_subscriber::fmt().with_env_filter(filter).init(),
    }
    if a.list_devices {
        hearth_bridge::print_devices(a.all_devices);
        return;
    }
    hearth_core::platform::current().service.run(SERVICE, Box::new(move || start(a)));
}

fn start(a: Args) {
    if a.supervise {
        // the same flags for the child, without this one
        let args: Vec<String> = std::env::args().skip(1).filter(|x| x != "--supervise").collect();
        hearth_bridge::update::supervise(a.update_dir.as_deref().expect("required by clap"), args);
        return;
    }
    hearth_bridge::run(hearth_bridge::Options {
        server: a.server,
        name: a.name,
        id: a.id,
        key: a.key,
        only: a.only,
        single: a.device,
        all_devices: a.all_devices,
        inputs: !a.no_inputs,
        system_sound: !a.no_system_sound,
        no_media_info: a.no_media_info,
        format: a.format.filter(|f| f != "f32"),
        state: a.state,
        kiosk_url_file: a.kiosk_url_file,
        display_file: a.display_file,
        power_cmd: a.power_cmd,
        update_dir: a.update_dir,
        controls: a.controls,
    });
}
