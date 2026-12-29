use fake_moonraker::access::AccessConfig;
use fake_moonraker::machine::{MachineProfile, SpoolmanMode};
use fake_moonraker::server::{ServerConfig, serve};
use fake_moonraker::sliced_file::SlicedFile;
use fake_moonraker::tls::TlsIdentity;
use std::path::PathBuf;
use std::process::ExitCode;
use tokio::net::TcpListener;

const DEFAULT_PORT: u16 = 7125;
const DEFAULT_TIME_SCALE: f64 = 10.0;
const DEFAULT_MMU_GATES: usize = 4;
const USAGE: &str = "Usage: fake-moonraker [--port <port>] [--time-scale <factor>] \
    [--profile basic|voron|happy-hare|ercf|happy-hare-encoder|happy-hare-co|happy-hare-to|toolchanger|toolchanger-required|happy-hare-units|toolchanger-mmu|toolchanger-mixed|afc|afc-toolchanger|bltouch|load-cell] \
    [--gates <1-16>, only for the Happy Hare profiles] [--auth <user>:<password>] [--tls] [--no-history] [--no-gcode-help] [--eddy-tap, --eddy-fresh and --eddy-z-endstop, only for the profile voron] [--load-cell-fresh, only for the profile load-cell] [--round-bed] \
    [--benchy-file <path>, a real benchy sliced with PrusaSlicer or preFlight as benchy.gcode] \
    [--long-names, long but realistic names and texts, with every profile] \
    [--spoolman-mode off|readonly|push|pull, only for the Happy Hare profiles] \
    [--no-spoolman, only for the profiles afc, afc-toolchanger, toolchanger and toolchanger-required]";

enum Profile {
    Basic,
    Voron,
    HappyHare,
    Ercf,
    HappyHareEncoder,
    HappyHareCompression,
    HappyHareTension,
    Toolchanger,
    ToolchangerRequired,
    HappyHareUnits,
    ToolchangerMmu,
    ToolchangerMixed,
    Afc,
    AfcToolchanger,
    Bltouch,
    LoadCell,
}

struct Options {
    port: u16,
    time_scale: f64,
    profile: Profile,
    gates: usize,
    access: Option<AccessConfig>,
    tls: bool,
    no_history: bool,
    no_gcode_help: bool,
    round_bed: bool,
    spoolman_mode: Option<SpoolmanMode>,
    no_spoolman: bool,
    long_names: bool,
    benchy_file: Option<PathBuf>,
    eddy_tap: bool,
    eddy_fresh: bool,
    eddy_z_endstop: bool,
    load_cell_fresh: bool,
}

impl Options {
    fn machine_profile(&self) -> Result<MachineProfile, String> {
        let profile = self.base_profile();
        let profile = if self.no_history { profile.without_history() } else { profile };
        let profile = if self.no_gcode_help { profile.without_gcode_help() } else { profile };
        let profile = if self.round_bed { profile.with_round_bed() } else { profile };
        let profile = if self.long_names { profile.with_long_names() } else { profile };
        let profile = match (self.eddy_tap, &self.profile) {
            (true, Profile::Voron) => profile.with_eddy_tap()?,
            (true, _) => return Err("--eddy-tap only applies to the profile voron".to_owned()),
            (false, _) => profile,
        };
        let profile = match (self.eddy_fresh, &self.profile) {
            (true, Profile::Voron) => profile.with_eddy_fresh()?,
            (true, _) => return Err("--eddy-fresh only applies to the profile voron".to_owned()),
            (false, _) => profile,
        };
        let profile = match (self.eddy_z_endstop, &self.profile) {
            (true, Profile::Voron) => profile.with_eddy_z_endstop()?,
            (true, _) => return Err("--eddy-z-endstop only applies to the profile voron".to_owned()),
            (false, _) => profile,
        };
        let profile = match (self.load_cell_fresh, &self.profile) {
            (true, Profile::LoadCell) => profile.with_load_cell_fresh()?,
            (true, _) => return Err("--load-cell-fresh only applies to the profile load-cell".to_owned()),
            (false, _) => profile,
        };
        let profile = match self.spoolman_mode {
            Some(mode) => profile.with_spoolman_mode(mode)?,
            None => profile,
        };
        if self.no_spoolman { profile.without_spoolman() } else { Ok(profile) }
    }

    fn base_profile(&self) -> MachineProfile {
        match self.profile {
            Profile::Basic => MachineProfile::basic(),
            Profile::Voron => MachineProfile::voron(),
            Profile::HappyHare => MachineProfile::happy_hare(self.gates),
            Profile::Ercf => MachineProfile::ercf(self.gates),
            Profile::HappyHareEncoder => MachineProfile::happy_hare_encoder(self.gates),
            Profile::HappyHareCompression => MachineProfile::happy_hare_compression(self.gates),
            Profile::HappyHareTension => MachineProfile::happy_hare_tension(self.gates),
            Profile::Toolchanger => MachineProfile::toolchanger(),
            Profile::ToolchangerRequired => MachineProfile::toolchanger_required(),
            Profile::HappyHareUnits => MachineProfile::happy_hare_units(),
            Profile::ToolchangerMmu => MachineProfile::toolchanger_mmu(),
            Profile::ToolchangerMixed => MachineProfile::toolchanger_mixed(),
            Profile::Afc => MachineProfile::afc(),
            Profile::AfcToolchanger => MachineProfile::afc_toolchanger(),
            Profile::Bltouch => MachineProfile::bltouch(),
            Profile::LoadCell => MachineProfile::load_cell(),
        }
    }
}

fn parse_options(mut args: impl Iterator<Item = String>) -> Result<Options, String> {
    let mut options = Options {
        port: DEFAULT_PORT,
        time_scale: DEFAULT_TIME_SCALE,
        profile: Profile::Voron,
        gates: DEFAULT_MMU_GATES,
        access: None,
        tls: false,
        no_history: false,
        no_gcode_help: false,
        round_bed: false,
        spoolman_mode: None,
        no_spoolman: false,
        long_names: false,
        benchy_file: None,
        eddy_tap: false,
        eddy_fresh: false,
        eddy_z_endstop: false,
        load_cell_fresh: false,
    };

    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--tls" => {
                options.tls = true;
                continue;
            }
            "--no-history" => {
                options.no_history = true;
                continue;
            }
            "--round-bed" => {
                options.round_bed = true;
                continue;
            }
            "--no-gcode-help" => {
                options.no_gcode_help = true;
                continue;
            }
            "--no-spoolman" => {
                options.no_spoolman = true;
                continue;
            }
            "--eddy-tap" => {
                options.eddy_tap = true;
                continue;
            }
            "--eddy-fresh" => {
                options.eddy_fresh = true;
                continue;
            }
            "--eddy-z-endstop" => {
                options.eddy_z_endstop = true;
                continue;
            }
            "--load-cell-fresh" => {
                options.load_cell_fresh = true;
                continue;
            }
            "--long-names" => {
                options.long_names = true;
                continue;
            }
            _ => {}
        }
        let value = args.next().ok_or_else(|| format!("missing value for {flag}"))?;
        match flag.as_str() {
            "--port" => options.port = value.parse().map_err(|_| format!("invalid port '{value}'"))?,
            "--time-scale" => options.time_scale = parse_time_scale(&value)?,
            "--profile" => options.profile = parse_profile(&value)?,
            "--gates" => options.gates = parse_gates(&value)?,
            "--spoolman-mode" => {
                options.spoolman_mode =
                    Some(SpoolmanMode::parse(&value).ok_or_else(|| format!("invalid spoolman mode '{value}'"))?);
            }
            "--benchy-file" => options.benchy_file = Some(value.into()),
            "--auth" => options.access = Some(parse_access(&value)?),
            _ => return Err(format!("unknown option '{flag}'")),
        }
    }
    Ok(options)
}

fn parse_access(value: &str) -> Result<AccessConfig, String> {
    match value.split_once(':') {
        Some((username, password)) if !username.is_empty() => Ok(AccessConfig::new(username, password)),
        _ => Err(format!("invalid login '{value}', expected <user>:<password>")),
    }
}

fn parse_profile(value: &str) -> Result<Profile, String> {
    match value {
        "basic" => Ok(Profile::Basic),
        "voron" => Ok(Profile::Voron),
        "happy-hare" => Ok(Profile::HappyHare),
        "ercf" => Ok(Profile::Ercf),
        "happy-hare-encoder" => Ok(Profile::HappyHareEncoder),
        "happy-hare-co" => Ok(Profile::HappyHareCompression),
        "happy-hare-to" => Ok(Profile::HappyHareTension),
        "toolchanger" => Ok(Profile::Toolchanger),
        "toolchanger-required" => Ok(Profile::ToolchangerRequired),
        "happy-hare-units" => Ok(Profile::HappyHareUnits),
        "toolchanger-mmu" => Ok(Profile::ToolchangerMmu),
        "toolchanger-mixed" => Ok(Profile::ToolchangerMixed),
        "afc" => Ok(Profile::Afc),
        "afc-toolchanger" => Ok(Profile::AfcToolchanger),
        "bltouch" => Ok(Profile::Bltouch),
        "load-cell" => Ok(Profile::LoadCell),
        _ => Err(format!("unknown profile '{value}'")),
    }
}

fn parse_gates(value: &str) -> Result<usize, String> {
    value
        .parse::<usize>()
        .ok()
        .filter(|gates| (1..=MachineProfile::MAX_MMU_GATES).contains(gates))
        .ok_or_else(|| format!("invalid gate count '{value}'"))
}

fn parse_time_scale(value: &str) -> Result<f64, String> {
    value
        .parse::<f64>()
        .ok()
        .filter(|scale| scale.is_finite() && *scale > 0.0)
        .ok_or_else(|| format!("invalid time scale '{value}'"))
}

async fn run() -> Result<(), String> {
    let options = parse_options(std::env::args().skip(1))?;
    let profile = options.machine_profile()?;
    let benchy = options.benchy_file.as_deref().map(SlicedFile::read).transpose()?;
    let benchy = benchy.map(|file| &*Box::leak(Box::new(file)));
    let listener = TcpListener::bind(("127.0.0.1", options.port))
        .await
        .map_err(|error| format!("cannot listen on port {}: {error}", options.port))?;

    let tls = options
        .tls
        .then(TlsIdentity::generate)
        .transpose()
        .map_err(|error| format!("cannot create certificate: {error}"))?;
    println!("Fake-Moonraker listening. Start sailhand with:");
    match &tls {
        Some(identity) => {
            println!("  cargo run -p sailhand -- --moonraker https://127.0.0.1:{}", options.port);
            println!("certificate SHA-256 fingerprint: {}", identity.fingerprint());
        }
        None => println!("  cargo run -p sailhand -- --moonraker http://127.0.0.1:{}", options.port),
    }
    if let Some(access) = &options.access {
        println!("Login required: user '{}', API key '{}'", access.username, access.api_key);
    }

    let config = ServerConfig {
        time_scale: options.time_scale,
        profile,
        access: options.access.clone(),
        tls,
        benchy,
        ..ServerConfig::default()
    };
    serve(listener, config).await.map_err(|error| error.to_string())
}

#[tokio::main]
async fn main() -> ExitCode {
    match run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}\n{USAGE}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile_of(args: &[&str]) -> Result<MachineProfile, String> {
        parse_options(args.iter().map(|arg| (*arg).to_owned()))?.machine_profile()
    }

    #[test]
    fn eddy_tap_is_valid_for_the_voron_profile_only() {
        assert!(profile_of(&["--profile", "voron", "--eddy-tap"]).unwrap().eddy_tap);
        assert!(profile_of(&["--eddy-tap"]).unwrap().eddy_tap);
        assert!(!profile_of(&["--profile", "voron"]).unwrap().eddy_tap);
        for profile in ["basic", "happy-hare", "toolchanger", "afc"] {
            assert!(profile_of(&["--profile", profile, "--eddy-tap"]).is_err(), "{profile}");
        }
    }

    #[test]
    fn eddy_fresh_is_valid_for_the_voron_profile_only() {
        assert!(profile_of(&["--eddy-fresh"]).unwrap().eddy_fresh);
        assert!(!profile_of(&["--profile", "voron"]).unwrap().eddy_fresh);
        for profile in ["basic", "happy-hare", "toolchanger", "afc"] {
            assert!(profile_of(&["--profile", profile, "--eddy-fresh"]).is_err(), "{profile}");
        }
    }
}
