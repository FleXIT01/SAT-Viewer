mod backend;
mod config;
mod conversion;
mod doctor;
mod epg;
mod httpd;
mod lan;
mod library;
mod playback;
mod player;
mod timers;
mod timeshift;

use config::Config;
use sat_core::channels::ChannelDatabase;
use sat_core::error::{Error, Result};
use sat_core::model::{Polarization, Transponder};
use sat_core::scan::ScanOptions;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn main() {
    if let Err(error) = run() {
        eprintln!("Fehler: {error}");
        std::process::exit(1);
    }
}

#[derive(Debug, Default)]
struct Options {
    flags: Vec<String>,
    values: HashMap<String, String>,
    positional: Vec<String>,
}

impl Options {
    fn parse(args: &[String]) -> Self {
        let mut options = Options::default();
        for argument in args {
            if let Some(rest) = argument.strip_prefix("--") {
                match rest.split_once('=') {
                    Some((key, value)) => {
                        options.values.insert(key.to_string(), value.to_string());
                    }
                    None => options.flags.push(rest.to_string()),
                }
            } else {
                options.positional.push(argument.clone());
            }
        }
        options
    }

    fn has(&self, flag: &str) -> bool {
        self.flags.iter().any(|known| known == flag)
    }

    fn value(&self, key: &str) -> Option<&str> {
        self.values.get(key).map(|value| value.as_str())
    }

    fn positional(&self, index: usize) -> Option<&str> {
        self.positional.get(index).map(|value| value.as_str())
    }

    fn number(&self, index: usize) -> Result<u32> {
        let value = self.positional(index).ok_or_else(|| {
            Error::InvalidConfig(format!("Argument {index} fehlt (erwartet: Zahl)"))
        })?;
        value
            .parse::<u32>()
            .map_err(|_| Error::InvalidConfig(format!("„{value}“ ist keine Zahl")))
    }
}

fn run() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (command, rest) = match args.split_first() {
        Some((command, rest)) => (command.clone(), rest.to_vec()),
        None => ("help".to_string(), Vec::new()),
    };
    let options = Options::parse(&rest);
    if command == "help" || command == "--help" || command == "-h" {
        print_help();
        return Ok(());
    }
    if command == "version" || command == "--version" || command == "-V" {
        println!("satviewd {VERSION} (Backend: {})", backend::platform());
        return Ok(());
    }
    let config_path = options
        .value("config")
        .map(PathBuf::from)
        .unwrap_or_else(Config::default_path);
    let mut config = Config::load(&config_path)?;
    if let Some(frontend) = options.value("frontend") {
        config.frontend = frontend
            .parse()
            .map_err(|_| Error::InvalidConfig(format!("Ungültiges Frontend: {frontend}")))?;
    }
    if let Some(port) = options.value("port") {
        config.http.port = port
            .parse()
            .map_err(|_| Error::InvalidConfig(format!("Ungültiger Port: {port}")))?;
    }
    if let Some(bind) = options.value("bind") {
        config.http.bind = bind.to_string();
    }
    let database_path = config.database_path();
    let mut database = ChannelDatabase::load(&database_path)?;

    match command.as_str() {
        "probe" => command_probe(&config, &options)?,
        "doctor" => println!("{}", doctor::run(&config, options.has("verbose"))),
        "drivers" => command_drivers(&options)?,
        "services" => command_services(&config, &database, &options)?,
        "scan" => command_scan(&config, &mut database, &options)?,
        "status" => command_status(&config),
        "tune" => command_tune(&config, &options)?,
        "serve" => command_serve(config, database, config_path)?,
        "play" => command_play(&config, &database, &options)?,
        "record" => command_record(&config, &database, &options)?,
        "ci" => command_ci(&config),
        "remove" => command_remove(&mut database, &options)?,
        "config" => command_config(&config, &options)?,
        other => {
            print_help();
            return Err(Error::InvalidConfig(format!("Unbekannter Befehl: {other}")));
        }
    }
    Ok(())
}

fn print_help() {
    println!(
        "satviewd {VERSION} – SAT-Viewer-Daemon (Backend: {})\n\
         \n\
         Aufruf: satviewd <Befehl> [--schlüssel=wert …]\n\
         \n\
         Befehle:\n\
           doctor              Treiber, Firmware, Geräte und Rechte prüfen\n\
           drivers [--script]  Treiber- und Firmware-Skript für die TBS5580\n\
           probe               Tuner, Frontends und CI-Slots auflisten\n\
           services [--json]   Sender aus der Datenbank anzeigen\n\
           scan                Sendersuchlauf (--mode=stored|config)\n\
           status              Empfangsstatus und CI-Modul anzeigen\n\
           tune <MHz> <H|V> <kSym>  Transponder direkt anfahren\n\
           serve               HTTP-API und Weboberfläche starten\n\
           play <id>           Sender im externen Player starten\n\
           record <id>         Sender aufnehmen (--seconds=N --out=datei.ts)\n\
           ci                  CI/CAM-Status anzeigen\n\
           remove <id>         Sender aus der Datenbank entfernen\n\
           config [--show]     Konfiguration anzeigen und anlegen\n\
         \n\
         Optionen:\n\
           --config=<pfad>     Konfigurationsdatei (Standard: {})\n\
           --port=<port>       HTTP-Port (Standard: 8230)\n\
           --bind=<adresse>    Bind-Adresse (Standard: 127.0.0.1)\n\
           --frontend=<nr>     DVB-Frontend für diesen Aufruf\n\
         \n\
         Nach „cargo build --release“ liegt das Programm unter ./target/release/satviewd.\n\
         Alternativ immer: cargo run --release -- <Befehl>\n",
        backend::platform(),
        Config::default_path().display()
    );
}

fn command_drivers(options: &Options) -> Result<()> {
    let kernel = std::fs::read_to_string("/proc/sys/kernel/osrelease")
        .ok()
        .and_then(|text| doctor::parse_kernel_version(&text));
    if options.has("script") {
        print!("{}", doctor::driver_script());
    } else {
        print!("{}", doctor::driver_summary(kernel));
    }
    Ok(())
}

fn command_probe(config: &Config, options: &Options) -> Result<()> {
    let adapters = backend::probe(config)?;
    if options.has("json") {
        println!("{}", serde_json::to_string_pretty(&adapters)?);
        return Ok(());
    }
    if adapters.is_empty() {
        println!("Keine LinuxDVB-Adapter gefunden ({}).", sat_linux_root());
        println!(
            "Prüfe, ob der TBS-Treiber geladen ist (lsmod | grep -i tbs, dmesg | grep -i dvb)."
        );
        return Ok(());
    }
    for adapter in adapters {
        println!(
            "Adapter {}: {} ({} Frontend, {} Demux, {} DVR, {} CI-Slot)",
            adapter.index,
            adapter.name,
            adapter.frontend_count,
            adapter.demux_count,
            adapter.dvr_count,
            adapter.ca_slot_count
        );
        for frontend in adapter.frontends {
            println!(
                "  Frontend {}: {} ({}, {:.0}–{:.0} MHz)",
                frontend.index,
                frontend.name,
                if frontend.delivery_systems.is_empty() {
                    "unbekannt".to_string()
                } else {
                    frontend.delivery_systems.join("/")
                },
                frontend.frequency_min_hz as f64 / 1e6,
                frontend.frequency_max_hz as f64 / 1e6
            );
            if let Some(lock) = frontend.lock {
                println!(
                    "    Lock: {}, Signal: {}",
                    if lock.lock { "ja" } else { "nein" },
                    lock.signal_strength
                        .map(|value| format!("{value:.0} %"))
                        .or_else(|| lock.snr.map(|value| format!("{value:.1} dB")))
                        .unwrap_or_else(|| "unbekannt".to_string())
                );
            }
            for cam in frontend.cam {
                println!(
                    "    CI-Slot {}: Modul {}, {}",
                    cam.slot,
                    if cam.module_present {
                        "gesteckt"
                    } else {
                        "leer"
                    },
                    if cam.module_ready {
                        "bereit"
                    } else {
                        "nicht bereit"
                    }
                );
            }
        }
    }
    Ok(())
}

fn sat_linux_root() -> &'static str {
    if cfg!(target_os = "linux") {
        "/dev/dvb"
    } else {
        "nicht verfügbar"
    }
}

fn command_services(config: &Config, database: &ChannelDatabase, options: &Options) -> Result<()> {
    if options.has("json") {
        println!("{}", serde_json::to_string_pretty(&database.services)?);
        return Ok(());
    }
    if database.services.is_empty() {
        println!("Keine Sender in der Datenbank. Starte: satviewd scan");
        return Ok(());
    }
    println!(
        "{:>4}  {:<28} {:<16} {:<18} {:<26} Flags",
        "LCN", "Sender", "Anbieter", "Satellit", "Transponder"
    );
    for service in database.sorted() {
        let lcn = service
            .lcn
            .map(|value| value.to_string())
            .unwrap_or_else(|| "-".to_string());
        let mut flags = Vec::new();
        if service.is_radio() {
            flags.push("Radio");
        }
        if service.requires_cam() {
            flags.push("CAM");
        }
        if service.has_teletext() {
            flags.push("Teletext");
        }
        let satellite = service
            .transponder
            .orbital_position_tenths
            .and_then(|position| config.satellite_for(position))
            .map(|satellite| satellite.orbital_label())
            .unwrap_or_else(|| "-".to_string());
        println!(
            "{:>4}  {:<28} {:<16} {:<18} {:<26} {}",
            lcn,
            truncate(&service.display_name(), 28),
            truncate(&service.provider, 16),
            satellite,
            service.transponder.describe(),
            flags.join(", ")
        );
    }
    println!(
        "\n{} Sender, Datenbank vom {}",
        database.services.len(),
        format_timestamp(database.updated_unix)
    );
    Ok(())
}

fn command_scan(config: &Config, database: &mut ChannelDatabase, options: &Options) -> Result<()> {
    let mode = options.value("mode").unwrap_or("stored");
    let transponders = match mode {
        "config" => config.transponders.clone(),
        "stored" => backend::scan_sources(config, database),
        other => {
            return Err(Error::InvalidConfig(format!(
                "Unbekannter Modus „{other}“ (erwartet: stored|config)"
            )))
        }
    };
    if transponders.is_empty() {
        println!("Keine Transponder bekannt. Prüfe die Konfiguration (--config=…).");
        return Ok(());
    }
    println!("Scanne {} Transponder …", transponders.len());
    let options = ScanOptions {
        collect_nit: mode != "config",
        ..ScanOptions::default()
    };
    let report = backend::scan(
        config,
        &transponders,
        &options,
        database,
        &|| false,
        &mut |report, total| {
            eprintln!("{} von {total} Transpondern", report.scanned_transponders);
        },
    );
    database.save(&config.database_path())?;
    println!(
        "Transponder mit Lock: {}/{}",
        report.locked_transponders, report.scanned_transponders
    );
    println!("Gefundene Sender: {}", report.discovered_services);
    println!(
        "Datenbank: {} neu, {} aktualisiert, {} unverändert",
        report.merge.added, report.merge.updated, report.merge.unchanged
    );
    if !report.network_names.is_empty() {
        println!("Netzwerke: {}", report.network_names.join(", "));
    }
    if !report.errors.is_empty() {
        println!("\nFehler:");
        for error in report.errors {
            println!("  - {error}");
        }
    }
    Ok(())
}

fn command_status(config: &Config) {
    match backend::measure(config) {
        Ok(lock) => {
            println!(
                "Lock: {}",
                if lock.lock { "vorhanden" } else { "kein Lock" }
            );
            if let Some(strength) = lock.signal_strength {
                println!("Signal: {strength:.0} %");
            }
            if let Some(snr) = lock.snr {
                println!("SNR: {snr:.1} dB");
            }
            if let Some(blocks) = lock.uncorrected_blocks {
                println!("Fehlerhafte Blöcke: {blocks}");
            }
        }
        Err(error) => println!("Empfangsstatus nicht abrufbar: {error}"),
    }
    command_ci(config);
    match player::detect_player(config) {
        Some(player) => println!("Player: {player}"),
        None => println!("Player: nicht gefunden (mpv oder VLC installieren)"),
    }
}

fn command_tune(config: &Config, options: &Options) -> Result<()> {
    let frequency_mhz: f64 = options
        .positional(0)
        .ok_or_else(|| Error::InvalidConfig("Frequenz in MHz fehlt".to_string()))?
        .replace(',', ".")
        .parse()
        .map_err(|_| Error::InvalidConfig("Frequenz ist keine Zahl".to_string()))?;
    let polarization = match options
        .positional(1)
        .ok_or_else(|| Error::InvalidConfig("Polarisation fehlt (H/V)".to_string()))?
        .to_uppercase()
        .as_str()
    {
        "H" => Polarization::Horizontal,
        "V" => Polarization::Vertical,
        other => {
            return Err(Error::InvalidConfig(format!(
                "Unbekannte Polarisation „{other}“"
            )))
        }
    };
    let symbol_rate_ksym: f64 = options
        .positional(2)
        .ok_or_else(|| Error::InvalidConfig("Symbolrate in kSym/s fehlt".to_string()))?
        .replace(',', ".")
        .parse()
        .map_err(|_| Error::InvalidConfig("Symbolrate ist keine Zahl".to_string()))?;
    let mut transponder = Transponder::new(
        (frequency_mhz * 1e6) as u64,
        polarization,
        (symbol_rate_ksym * 1000.0) as u32,
    );
    transponder.orbital_position_tenths = Some(192);
    println!("Fahre {} an …", transponder.describe());
    let lock = backend::tune(config, &transponder)?;
    println!(
        "Lock: {}",
        if lock.lock { "vorhanden" } else { "kein Lock" }
    );
    if let Some(snr) = lock.snr {
        println!("SNR: {snr:.1} dB");
    }
    Ok(())
}

fn command_serve(config: Config, database: ChannelDatabase, config_path: PathBuf) -> Result<()> {
    let state = Arc::new(httpd::ServerState::new(config, database, config_path));
    httpd::serve(state)
}

fn command_play(config: &Config, database: &ChannelDatabase, options: &Options) -> Result<()> {
    let id = options.number(0)?;
    let service = database
        .by_id(id)
        .ok_or_else(|| Error::NotFound(format!("Sender mit ID {id} ist nicht in der Datenbank")))?;
    let base_url = format!("http://{}:{}", config.http.bind, config.http.port);
    let stream_url = format!("{base_url}/stream/{id}");
    if !daemon_reachable(config) {
        println!("Daemon läuft nicht, starte ihn im Hintergrund …");
        start_daemon_in_background(config)?;
        std::thread::sleep(std::time::Duration::from_millis(400));
    }
    if service.requires_cam() {
        println!(
            "Hinweis: {} ist verschlüsselt und benötigt ein CI/CAM-Modul mit gültiger Karte.",
            service.display_name()
        );
    }
    let (player, mut child) = player::launch(config, &stream_url, Some(service.service_id))?;
    println!(
        "Wiedergabe von „{}“ in {player} – Stream: {stream_url}",
        service.display_name()
    );
    let _ = child.wait();
    Ok(())
}

fn daemon_reachable(config: &Config) -> bool {
    let address = format!("{}:{}", config.http.bind, config.http.port);
    std::net::TcpStream::connect_timeout(
        &match address.parse() {
            Ok(address) => address,
            Err(_) => return false,
        },
        std::time::Duration::from_millis(300),
    )
    .is_ok()
}

fn start_daemon_in_background(config: &Config) -> Result<()> {
    let executable = std::env::current_exe()?;
    std::process::Command::new(executable)
        .arg("serve")
        .arg(format!("--port={}", config.http.port))
        .arg(format!("--bind={}", config.http.bind))
        .spawn()?;
    Ok(())
}

fn command_record(config: &Config, database: &ChannelDatabase, options: &Options) -> Result<()> {
    let id = options.number(0)?;
    let service = database
        .by_id(id)
        .ok_or_else(|| Error::NotFound(format!("Sender mit ID {id} ist nicht in der Datenbank")))?;
    let seconds: u64 = options
        .value("seconds")
        .unwrap_or("0")
        .parse()
        .map_err(|_| Error::InvalidConfig("--seconds erwartet eine Zahl".to_string()))?;
    let path = PathBuf::from(
        options
            .value("out")
            .map(|value| value.to_string())
            .unwrap_or_else(|| format!("{}-{}.ts", sanitize(&service.display_name()), service.id)),
    );
    println!(
        "Aufnahme von „{}“ nach {} ({} s) …",
        service.display_name(),
        path.display(),
        if seconds == 0 {
            "unbegrenzt".to_string()
        } else {
            seconds.to_string()
        }
    );
    let summary = backend::record_service(
        config,
        service,
        &path,
        seconds,
        &|| false,
        &mut Default::default(),
    )?;
    println!("Fertig: {} Bytes geschrieben", summary.bytes);
    Ok(())
}

fn command_ci(config: &Config) {
    match backend::ci_slots(config) {
        Ok(slots) if slots.is_empty() => {
            println!("Kein CI-Slot gefunden ({}).", sat_linux_root());
        }
        Ok(slots) => {
            for slot in slots {
                println!(
                    "CI-Slot {}: Modul {}, {}, Typ {}",
                    slot.slot,
                    if slot.module_present {
                        "gesteckt"
                    } else {
                        "leer"
                    },
                    if slot.module_ready {
                        "bereit"
                    } else {
                        "nicht bereit"
                    },
                    slot.slot_type
                );
                if !slot.ca_system_ids.is_empty() {
                    let ids: Vec<String> = slot
                        .ca_system_ids
                        .iter()
                        .map(|id| format!("{id:04X}"))
                        .collect();
                    println!("  CA-Systeme: {}", ids.join(", "));
                }
            }
            println!(
                "Entschlüsselung erfolgt ausschließlich über das gesteckte CAM-Modul mit gültiger Karte."
            );
        }
        Err(error) => println!("CI-Status nicht abrufbar: {error}"),
    }
}

fn command_remove(database: &mut ChannelDatabase, options: &Options) -> Result<()> {
    let id = options.number(0)?;
    if database.remove_service(id) {
        println!("Sender {id} entfernt.");
        Ok(())
    } else {
        Err(Error::NotFound(format!("Sender {id} unbekannt")))
    }
}

fn command_config(config: &Config, options: &Options) -> Result<()> {
    let path = Config::default_path();
    if !path.exists() {
        config.save(&path)?;
        println!("Konfiguration angelegt: {}", path.display());
    }
    if options.has("show") || path.exists() {
        println!("{}", serde_json::to_string_pretty(config)?);
    }
    println!("Datenbank: {}", config.database_path().display());
    Ok(())
}

fn truncate(text: &str, width: usize) -> String {
    if text.chars().count() <= width {
        return text.to_string();
    }
    let mut out: String = text.chars().take(width.saturating_sub(1)).collect();
    out.push('…');
    out
}

fn sanitize(text: &str) -> String {
    backend::sanitize(text)
}

fn format_timestamp(unix: u64) -> String {
    if unix == 0 {
        return "unbekannt".to_string();
    }
    format!("Unix-Zeit {unix}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| value.to_string()).collect()
    }

    #[test]
    fn options_split_flags_values_and_positionals() {
        let options = Options::parse(&args(&["--json", "--mode=config", "42"]));
        assert!(options.has("json"));
        assert_eq!(options.value("mode"), Some("config"));
        assert_eq!(options.positional(0), Some("42"));
        assert!(options.positional(1).is_none());
    }

    #[test]
    fn numbers_are_parsed_or_reported() {
        let options = Options::parse(&args(&["7"]));
        assert_eq!(options.number(0).unwrap(), 7);
        let empty = Options::parse(&[]);
        assert!(empty.number(0).is_err());
        let invalid = Options::parse(&args(&["abc"]));
        assert!(invalid.number(0).is_err());
    }

    #[test]
    fn truncate_keeps_width() {
        assert_eq!(truncate("ORF 1", 10), "ORF 1");
        assert_eq!(truncate("Österreich 1", 6), "Öster…");
        assert_eq!(truncate("ORF", 3), "ORF");
    }

    #[test]
    fn sanitize_builds_file_names() {
        assert_eq!(sanitize("ORF 1 HD"), "ORF-1-HD");
        assert_eq!(sanitize("ServusTV/AT"), "ServusTV-AT");
    }
}
