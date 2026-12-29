use crate::config::Config;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Ok,
    Warn,
    Fail,
}

impl Level {
    pub fn marker(self) -> &'static str {
        match self {
            Level::Ok => "[ok]",
            Level::Warn => "[!] ",
            Level::Fail => "[x] ",
        }
    }

    pub fn is_problem(self) -> bool {
        matches!(self, Level::Warn | Level::Fail)
    }
}

#[derive(Debug, Clone)]
pub struct Check {
    pub title: &'static str,
    pub level: Level,
    pub detail: String,
}

impl Check {
    pub fn ok(title: &'static str, detail: impl Into<String>) -> Self {
        Check {
            title,
            level: Level::Ok,
            detail: detail.into(),
        }
    }

    pub fn warn(title: &'static str, detail: impl Into<String>) -> Self {
        Check {
            title,
            level: Level::Warn,
            detail: detail.into(),
        }
    }

    pub fn fail(title: &'static str, detail: impl Into<String>) -> Self {
        Check {
            title,
            level: Level::Fail,
            detail: detail.into(),
        }
    }

    pub fn line(&self) -> String {
        format!("{} {:<14}{}", self.level.marker(), self.title, self.detail)
    }
}

pub const TBS_USB_VENDOR_ID: &str = "734c";
pub const TBS_PCI_VENDOR_ID: &str = "544d";
pub const CYPRESS_FX2_VENDOR_ID: &str = "04b4";
pub const CYPRESS_FX2_PRODUCT_ID: &str = "8613";
pub const TBS5580_USB_ID: &str = "734c:5580";
pub const TBS_DRIVER_MIN_KERNEL: (u32, u32) = (4, 19);
pub const TBS_DRIVER_MAX_KERNEL: (u32, u32) = (6, 14);
pub const TBS5580_FIRMWARE: [&str; 2] = ["dvb-usb-id5580.fw", "dvb-demod-si2183-b60-01.fw"];
pub const MINIMAL_CONFIG: &str = "CONFIG_MODULES=y\n\
CONFIG_MEDIA_SUPPORT=m\n\
CONFIG_MEDIA_DIGITAL_TV_SUPPORT=y\n\
CONFIG_MEDIA_USB_SUPPORT=y\n\
CONFIG_MEDIA_SUBDRV_AUTOSELECT=n\n\
CONFIG_DVB_CORE=m\n\
CONFIG_DVB_USB=m\n\
CONFIG_DVB_SI2183=m\n\
CONFIG_MEDIA_TUNER_AV201X=m\n\
CONFIG_DVB_USB_TBS5580=m\n";
pub const FIRMWARE_URL: &str =
    "http://www.tbsdtv.com/download/document/linux/tbs-tuner-firmwares_v1.0.tar.bz2";
pub const EASY_INSTALL_URL: &str = "https://www.tbsdtv.com/download/document/linux/drv-tbs.sh";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BusDevice {
    pub vendor: String,
    pub product: String,
    pub name: String,
}

impl BusDevice {
    pub fn id(&self) -> String {
        format!(
            "{}:{}",
            self.vendor.trim_start_matches("0x").to_lowercase(),
            self.product.trim_start_matches("0x").to_lowercase()
        )
    }

    pub fn label(&self) -> String {
        let name = self.name.trim();
        if name.is_empty() {
            format!("{}:{}", self.vendor, self.product)
        } else {
            format!("{}:{} {}", self.vendor, self.product, name)
        }
    }
}

pub fn parse_kernel_version(text: &str) -> Option<(u32, u32)> {
    let mut parts = text.trim().split('.');
    let major = parts.next()?.parse::<u32>().ok()?;
    let minor = parts.next()?.parse::<u32>().ok()?;
    Some((major, minor))
}

pub fn kernel_supported(version: (u32, u32)) -> bool {
    version >= TBS_DRIVER_MIN_KERNEL && version <= TBS_DRIVER_MAX_KERNEL
}

pub fn kernel_too_new(version: (u32, u32)) -> bool {
    version > TBS_DRIVER_MAX_KERNEL
}

pub fn module_names(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|line| line.split_whitespace().next())
        .map(|name| name.replace('-', "_"))
        .collect()
}

pub fn matching_modules(names: &[String]) -> Vec<String> {
    let mut found: Vec<String> = names
        .iter()
        .filter(|name| {
            let lower = name.to_lowercase();
            lower.contains("tbs")
                || lower.contains("dvb")
                || lower.contains("si2183")
                || lower.contains("m88ds")
                || lower.contains("av201x")
                || lower.contains("cx23885")
        })
        .cloned()
        .collect();
    found.sort();
    found.dedup();
    found
}

pub fn tbs_devices(devices: &[BusDevice]) -> Vec<BusDevice> {
    devices
        .iter()
        .filter(|device| {
            let vendor = device.vendor.trim_start_matches("0x").to_lowercase();
            vendor == TBS_USB_VENDOR_ID || vendor == TBS_PCI_VENDOR_ID
        })
        .cloned()
        .collect()
}

pub fn tbs5580(devices: &[BusDevice]) -> Option<BusDevice> {
    devices
        .iter()
        .find(|device| device.id() == TBS5580_USB_ID)
        .cloned()
}

pub fn cypress_bootloader(devices: &[BusDevice]) -> Option<BusDevice> {
    let wanted = format!("{CYPRESS_FX2_VENDOR_ID}:{CYPRESS_FX2_PRODUCT_ID}");
    devices.iter().find(|device| device.id() == wanted).cloned()
}

pub fn bus_listing(devices: &[BusDevice]) -> String {
    let mut lines: Vec<String> = devices
        .iter()
        .map(|device| {
            let name = device.name.trim();
            if name.is_empty() {
                device.id()
            } else {
                format!("{} {}", device.id(), name)
            }
        })
        .collect();
    lines.sort();
    lines.dedup();
    if lines.is_empty() {
        return "  (keine USB-Geräte gefunden)\n".to_string();
    }
    lines.iter().map(|line| format!("  {line}\n")).collect()
}

pub fn missing_firmware(present: &[String]) -> Vec<&'static str> {
    TBS5580_FIRMWARE
        .iter()
        .filter(|wanted| !present.iter().any(|name| name == *wanted))
        .copied()
        .collect()
}

pub fn secure_boot_enabled(value: &[u8]) -> Option<bool> {
    value.get(4).map(|byte| *byte == 1)
}

pub fn user_in_group(group_file: &str, group: &str, user: &str) -> bool {
    group_file.lines().any(|line| {
        let mut fields = line.split(':');
        let name = fields.next().unwrap_or_default();
        fields.next();
        fields.next();
        let members = fields.next().unwrap_or_default();
        name == group && members.split(',').any(|member| member.trim() == user)
    })
}

pub fn render(checks: &[Check], steps: &[String]) -> String {
    let mut out = String::new();
    out.push_str("SAT-Viewer – Umgebungsprüfung\n\n");
    for check in checks {
        out.push_str(&check.line());
        out.push('\n');
    }
    let problems: Vec<&Check> = checks
        .iter()
        .filter(|check| check.level.is_problem())
        .collect();
    out.push('\n');
    if problems.is_empty() {
        out.push_str("Ergebnis: alles vorhanden, SAT-Viewer sollte den Tuner sehen.\n");
    } else {
        let label = if problems.len() == 1 {
            "1 offener Punkt".to_string()
        } else {
            format!("{} offene Punkte", problems.len())
        };
        out.push_str(&format!("Ergebnis: {label}.\n"));
    }
    if !steps.is_empty() {
        out.push_str("\nNächste Schritte:\n");
        for (index, step) in steps.iter().enumerate() {
            out.push_str(&format!("  {}. {step}\n", index + 1));
        }
    }
    out
}

pub fn driver_steps(kernel: Option<(u32, u32)>) -> Vec<String> {
    let mut steps = Vec::new();
    let version = kernel
        .map(|(major, minor)| format!("{major}.{minor}"))
        .unwrap_or_else(|| "unbekannt".to_string());
    if kernel.map(kernel_too_new).unwrap_or(false) {
        steps.push(format!(
            "Kernel {version}: TBS nennt drv-tbs.sh selbst für 6.8 bis 7.0 – der Fehler „Unable to find a matching file on the page“ kommt aus dem TBS-Skript, nicht aus dem Kernel. Erst damit versuchen: curl -sSf {EASY_INSTALL_URL} | sh, bei Fehlschlag Diagnose mit sh -x /tmp/drv-tbs.sh, danach der Quellbau (dokumentiert bis {}.{})",
            TBS_DRIVER_MAX_KERNEL.0,
            TBS_DRIVER_MAX_KERNEL.1
        ));
    } else if kernel.map(kernel_supported).unwrap_or(true) {
        steps.push(format!(
            "TBS-Treiber installieren (Kernel {version}) – Kurzweg mit Root-Rechten: curl -sSf {EASY_INSTALL_URL} | sh"
        ));
    }
    steps.push(
        "Aus den Quellen (auf einem passenden Kernel): git clone https://github.com/tbsdtv/media_build.git && git clone --depth=1 https://github.com/tbsdtv/linux_media.git -b latest ./media && cd media_build && make dir DIR=../media && make -j4 && sudo make install"
            .to_string(),
    );
    steps.push(format!(
        "Firmware nach /lib/firmware entpacken: wget {FIRMWARE_URL} && sudo tar jxvf tbs-tuner-firmwares_v1.0.tar.bz2 -C /lib/firmware/"
    ));
    steps.push(
        "Modul laden und neu starten: sudo depmod -a && sudo modprobe dvb_usb_tbs5580 && sudo reboot"
            .to_string(),
    );
    steps.push(format!(
        "Danach prüfen: lsusb -d {TBS5580_USB_ID}, ls -l /dev/dvb/adapter0/ und satviewd doctor erneut"
    ));
    steps
}

#[cfg(target_os = "linux")]
mod collect {
    use super::*;
    use std::fs;
    use std::path::{Path, PathBuf};

    fn read_text(path: &Path) -> Option<String> {
        fs::read_to_string(path).ok()
    }

    fn read_trimmed(path: &Path) -> Option<String> {
        read_text(path).map(|text| text.trim().to_string())
    }

    fn bus_devices(root: &Path) -> Vec<BusDevice> {
        let mut devices = Vec::new();
        let Ok(entries) = fs::read_dir(root) else {
            return devices;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(vendor) = read_trimmed(&path.join("idVendor")) else {
                continue;
            };
            let product = read_trimmed(&path.join("idProduct")).unwrap_or_default();
            let name = read_trimmed(&path.join("product"))
                .or_else(|| read_trimmed(&path.join("manufacturer")))
                .unwrap_or_default();
            devices.push(BusDevice {
                vendor,
                product,
                name,
            });
        }
        devices
    }

    fn firmware_names(directory: &Path) -> Vec<String> {
        let mut names = Vec::new();
        let Ok(entries) = fs::read_dir(directory) else {
            return names;
        };
        for entry in entries.flatten() {
            names.push(entry.file_name().to_string_lossy().into_owned());
        }
        names
    }

    fn adapters(root: &Path) -> Vec<u32> {
        let mut found = Vec::new();
        let Ok(entries) = fs::read_dir(root) else {
            return found;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if let Some(rest) = name.strip_prefix("adapter") {
                if let Ok(index) = rest.parse::<u32>() {
                    found.push(index);
                }
            }
        }
        found.sort_unstable();
        found
    }

    fn dmesg_lines() -> Option<Vec<String>> {
        let output = std::process::Command::new("dmesg").output().ok()?;
        if !output.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&output.stdout).into_owned();
        let relevant: Vec<String> = text
            .lines()
            .filter(|line| {
                let lower = line.to_lowercase();
                lower.contains("tbs")
                    || lower.contains("dvb")
                    || lower.contains("si2183")
                    || lower.contains("5580")
            })
            .map(|line| line.trim().to_string())
            .collect();
        Some(relevant)
    }

    pub fn checks(config: &Config) -> (Vec<Check>, Vec<String>, Vec<BusDevice>) {
        let mut checks = Vec::new();
        let mut steps: Vec<String> = Vec::new();

        let kernel = read_trimmed(Path::new("/proc/sys/kernel/osrelease"));
        let version = kernel.as_deref().and_then(parse_kernel_version);
        checks.push(match (&kernel, version) {
            (Some(text), Some(version)) if kernel_supported(version) => Check::ok(
                "Kernel",
                format!(
                    "{text} (TBS-Treiber unterstützt {}.{} – {}.{})",
                    TBS_DRIVER_MIN_KERNEL.0,
                    TBS_DRIVER_MIN_KERNEL.1,
                    TBS_DRIVER_MAX_KERNEL.0,
                    TBS_DRIVER_MAX_KERNEL.1
                ),
            ),
            (Some(text), Some(_)) => Check::warn(
                "Kernel",
                format!(
                    "{text} – außerhalb des offiziellen Bereichs {}.{} – {}.{}, der TBS-Treiber kann scheitern",
                    TBS_DRIVER_MIN_KERNEL.0,
                    TBS_DRIVER_MIN_KERNEL.1,
                    TBS_DRIVER_MAX_KERNEL.0,
                    TBS_DRIVER_MAX_KERNEL.1
                ),
            ),
            _ => Check::warn("Kernel", "Version nicht lesbar"),
        });

        let usb = bus_devices(Path::new("/sys/bus/usb/devices"));
        let tbs_usb = tbs_devices(&usb);
        let box5580 = tbs5580(&usb);
        if let Some(device) = &box5580 {
            checks.push(Check::ok(
                "USB-Gerät",
                format!("TBS 5580 erkannt ({})", device.label()),
            ));
        } else if let Some(device) = cypress_bootloader(&usb) {
            checks.push(Check::fail(
                "USB-Gerät",
                format!(
                    "nur Cypress-FX2-Bootloader {} – die Box ist da, aber ohne geladene Firmware und ohne Treiber nutzlos",
                    device.id()
                ),
            ));
        } else if tbs_usb.is_empty() {
            checks.push(Check::fail(
                "USB-Gerät",
                format!(
                    "kein TBS-Gerät am USB-Bus, weder {TBS5580_USB_ID} noch Cypress {CYPRESS_FX2_VENDOR_ID}:{CYPRESS_FX2_PRODUCT_ID} ({} USB-Geräte geprüft)",
                    usb.len()
                ),
            ));
        } else {
            checks.push(Check::warn(
                "USB-Gerät",
                format!(
                    "TBS-Gerät, aber keine 5580: {}",
                    tbs_usb
                        .iter()
                        .map(|device| device.label())
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            ));
        }

        let pci = bus_devices(Path::new("/sys/bus/pci/devices"));
        let tbs_pci = tbs_devices(&pci);
        if !tbs_pci.is_empty() {
            checks.push(Check::ok(
                "PCI-Gerät",
                tbs_pci
                    .iter()
                    .map(|device| device.label())
                    .collect::<Vec<_>>()
                    .join(", "),
            ));
        }

        let modules = read_text(Path::new("/proc/modules"))
            .map(|text| matching_modules(&module_names(&text)))
            .unwrap_or_default();
        let driver_loaded = modules
            .iter()
            .any(|name| name.contains("tbs5580") || name.contains("dvb_usb"));
        if modules.is_empty() {
            checks.push(Check::fail(
                "Kernelmodul",
                "kein DVB-Modul geladen (lsmod | grep -i dvb ist leer)",
            ));
        } else if driver_loaded {
            checks.push(Check::ok("Kernelmodul", modules.join(", ")));
        } else {
            checks.push(Check::warn(
                "Kernelmodul",
                format!("{} geladen, aber kein TBS-USB-Treiber", modules.join(", ")),
            ));
        }

        let firmware_dir = Path::new("/lib/firmware");
        let present = firmware_names(firmware_dir);
        let missing = missing_firmware(&present);
        if missing.is_empty() {
            checks.push(Check::ok(
                "Firmware",
                format!("{} vorhanden", TBS5580_FIRMWARE.join(", ")),
            ));
        } else {
            checks.push(Check::fail(
                "Firmware",
                format!("{} fehlt in /lib/firmware", missing.join(", ")),
            ));
        }

        let root = PathBuf::from(sat_linuxdvb::DEFAULT_ROOT);
        let adapter_list = adapters(&root);
        if adapter_list.is_empty() {
            checks.push(Check::fail(
                "Gerätedateien",
                format!("kein /dev/dvb/adapter* vorhanden ({})", root.display()),
            ));
        } else {
            let layout = sat_linuxdvb::AdapterLayout::new(&root, adapter_list[0]);
            let frontends = sat_linuxdvb::adapter::enumerate_adapters(&root);
            let names: Vec<String> = frontends
                .iter()
                .map(|adapter| {
                    format!(
                        "{}: {} Frontend, {} DVR, {} CI",
                        adapter.name,
                        adapter.frontend_count,
                        adapter.dvr_count,
                        adapter.ca_slot_count
                    )
                })
                .collect();
            checks.push(Check::ok("Gerätedateien", names.join(" | ")));

            let first = layout.frontend(0);
            match std::fs::File::open(&first) {
                Ok(_) => checks.push(Check::ok(
                    "Zugriff",
                    format!("{} ist lesbar", first.display()),
                )),
                Err(error) => {
                    let user = std::env::var("USER").unwrap_or_default();
                    let groups = read_text(Path::new("/etc/group")).unwrap_or_default();
                    let in_video = user_in_group(&groups, "video", &user);
                    checks.push(Check::fail(
                        "Zugriff",
                        format!(
                            "{} nicht lesbar ({error}); Benutzer {user} ist {}der Gruppe video",
                            first.display(),
                            if in_video { "in " } else { "nicht in " }
                        ),
                    ));
                    steps.push(format!(
                        "Benutzer zur Gruppe video hinzufügen: sudo usermod -aG video {user} (danach neu anmelden)"
                    ));
                }
            }

            if config.adapter != adapter_list[0] && !adapter_list.contains(&config.adapter) {
                checks.push(Check::warn(
                    "Konfiguration",
                    format!(
                        "adapter = {} ist nicht vorhanden (gefunden: {:?})",
                        config.adapter, adapter_list
                    ),
                ));
            }
        }

        let efivars =
            Path::new("/sys/firmware/efi/efivars/SecureBoot-8be4df61-93ca-11d2-aa0d-00e098032b8c");
        if let Ok(bytes) = fs::read(efivars) {
            match secure_boot_enabled(&bytes) {
                Some(true) => {
                    checks.push(Check::warn(
                        "Secure Boot",
                        "aktiv – selbst gebaute TBS-Module müssen signiert sein, sonst lädt der Kernel sie nicht",
                    ));
                    steps.push(
                        "Secure Boot: Module mit MOK signieren oder im BIOS deaktivieren (mokutil --sb-state zeigt den Zustand)"
                            .to_string(),
                    );
                }
                Some(false) => checks.push(Check::ok("Secure Boot", "aus, Module werden geladen")),
                None => checks.push(Check::warn("Secure Boot", "Zustand nicht lesbar")),
            }
        }

        if let Some(lines) = dmesg_lines() {
            if lines.is_empty() {
                checks.push(Check::ok("Kernel-Log", "keine TBS-/DVB-Meldungen"));
            } else {
                let tail: Vec<String> = lines.iter().rev().take(5).rev().cloned().collect();
                checks.push(Check::warn("Kernel-Log", tail.join(" / ")));
            }
        }

        let needs_driver = checks
            .iter()
            .any(|check| check.title == "Gerätedateien" && check.level == Level::Fail)
            || checks
                .iter()
                .any(|check| check.title == "Kernelmodul" && check.level.is_problem());
        if needs_driver {
            steps.extend(driver_steps(version));
        }
        if missing.is_empty() {
            steps.retain(|step| !step.contains("tbs-tuner-firmwares"));
        }
        if box5580.is_none() {
            steps.insert(
                0,
                format!(
                    "Box am USB-Bus prüfen: lsusb -d {TBS5580_USB_ID} (die TBS5580 meldet sich als {TBS5580_USB_ID}). Steht nichts an: anderes Kabel und einen Port direkt am Mainboard nehmen, Netzteil der Box anschließen, dann satviewd doctor --verbose"
                ),
            );
        }
        (checks, steps, usb)
    }
}

#[cfg(not(target_os = "linux"))]
mod collect {
    use super::*;

    pub fn checks(config: &Config) -> (Vec<Check>, Vec<String>, Vec<BusDevice>) {
        let checks = vec![
            Check::warn(
                "Plattform",
                "Windows: die Tuner-Anbindung über BDA ist noch ein Gerüst",
            ),
            Check::warn(
                "Treiber",
                "TBS5580 unter Windows: BDA-Treiber von tbsdtv.com installieren, danach Geräte-Manager prüfen",
            ),
            Check::warn(
                "Konfiguration",
                format!("adapter = {} (wird unter Windows noch nicht verwendet)", config.adapter),
            ),
        ];
        let steps = vec![
            "Windows-Treiber von https://www.tbsdtv.com/download/ installieren und neu starten"
                .to_string(),
            "Windows-Unterstützung steht in docs/ROADMAP.md (M3)".to_string(),
        ];
        (checks, steps, Vec::new())
    }
}

pub fn run(config: &Config, verbose: bool) -> String {
    let (checks, steps, devices) = collect::checks(config);
    let mut text = render(&checks, &steps);
    if verbose {
        text.push_str(&format!(
            "\nUSB-Geräte am Bus ({}):\n{}",
            devices.len(),
            bus_listing(&devices)
        ));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(vendor: &str, product: &str, name: &str) -> BusDevice {
        BusDevice {
            vendor: vendor.to_string(),
            product: product.to_string(),
            name: name.to_string(),
        }
    }

    #[test]
    fn kernel_version_is_parsed() {
        assert_eq!(parse_kernel_version("6.14.2-arch1-1"), Some((6, 14)));
        assert_eq!(parse_kernel_version("5.15"), Some((5, 15)));
        assert_eq!(parse_kernel_version("unbekannt"), None);
    }

    #[test]
    fn kernel_range_is_respected() {
        assert!(kernel_supported((4, 19)));
        assert!(kernel_supported((6, 14)));
        assert!(!kernel_supported((4, 18)));
        assert!(!kernel_supported((6, 15)));
        assert!(kernel_too_new((6, 15)));
        assert!(!kernel_too_new((6, 14)));
    }

    #[test]
    fn module_list_is_read_from_proc_shape() {
        let text = "dvb_core 155648 2 dvb_usb_tbs5580,si2183\nsi2183 24576 1\n";
        let names = module_names(text);
        assert_eq!(names, vec!["dvb_core", "si2183"]);
        assert_eq!(matching_modules(&names), vec!["dvb_core", "si2183"]);
    }

    #[test]
    fn dash_module_names_are_normalised() {
        let names = module_names("dvb-usb-tbs5580 1234 0\n");
        assert_eq!(names[0], "dvb_usb_tbs5580");
    }

    #[test]
    fn unrelated_modules_are_filtered_out() {
        let names = module_names("snd_hda_intel 1 0\nnvidia 2 0\n");
        assert!(matching_modules(&names).is_empty());
    }

    #[test]
    fn tbs_devices_match_both_vendor_ids() {
        let devices = vec![
            device("1d6b", "0002", "Linux Foundation"),
            device("734c", "5580", "TBS 5580"),
            device("0x544D", "6903", "TBS 6903"),
        ];
        let found = tbs_devices(&devices);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].label(), "734c:5580 TBS 5580");
    }

    #[test]
    fn tbs5580_is_recognised_by_usb_ids() {
        let devices = vec![
            device("1d6b", "0002", "Linux Foundation"),
            device("734c", "5580", "TBS 5580se"),
        ];
        let found = tbs5580(&devices).expect("5580");
        assert_eq!(found.id(), "734c:5580");
        assert!(tbs5580(&devices[..1]).is_none());
    }

    #[test]
    fn pci_card_is_not_taken_for_the_usb_box() {
        let devices = vec![device("544d", "5580", "TBS 5580 PCI")];
        assert!(tbs5580(&devices).is_none());
        assert_eq!(tbs_devices(&devices).len(), 1);
    }

    #[test]
    fn cypress_bootloader_is_detected() {
        let devices = vec![device("04b4", "8613", "Cypress FX2")];
        assert_eq!(cypress_bootloader(&devices).unwrap().id(), "04b4:8613");
        assert!(cypress_bootloader(&devices[..0]).is_none());
    }

    #[test]
    fn bus_listing_is_sorted_and_indented() {
        let devices = vec![
            device("1d6b", "0002", "Linux Foundation"),
            device("734c", "5580", ""),
        ];
        let listing = bus_listing(&devices);
        let lines: Vec<&str> = listing.lines().collect();
        assert_eq!(lines[0].trim(), "1d6b:0002 Linux Foundation");
        assert_eq!(lines[1].trim(), "734c:5580");
        assert_eq!(bus_listing(&[]).trim(), "(keine USB-Geräte gefunden)");
    }

    #[test]
    fn firmware_gap_is_reported() {
        let present = vec!["dvb-usb-id5580.fw".to_string(), "other.fw".to_string()];
        assert_eq!(
            missing_firmware(&present),
            vec!["dvb-demod-si2183-b60-01.fw"]
        );
        let complete: Vec<String> = TBS5580_FIRMWARE
            .iter()
            .map(|name| name.to_string())
            .collect();
        assert!(missing_firmware(&complete).is_empty());
    }

    #[test]
    fn secure_boot_byte_is_interpreted() {
        assert_eq!(secure_boot_enabled(&[6, 0, 0, 0, 1]), Some(true));
        assert_eq!(secure_boot_enabled(&[6, 0, 0, 0, 0]), Some(false));
        assert_eq!(secure_boot_enabled(&[6, 0]), None);
    }

    #[test]
    fn user_group_membership_is_detected() {
        let group = "video:x:44:felix\nwheel:x:10:felix,root\n";
        assert!(user_in_group(group, "video", "felix"));
        assert!(!user_in_group(group, "video", "root"));
        assert!(user_in_group(group, "wheel", "root"));
    }

    #[test]
    fn level_markers_are_stable() {
        assert_eq!(Level::Ok.marker(), "[ok]");
        assert_eq!(Level::Warn.marker(), "[!] ");
        assert_eq!(Level::Fail.marker(), "[x] ");
        assert!(!Level::Ok.is_problem());
        assert!(Level::Fail.is_problem());
    }

    #[test]
    fn render_lists_problems_and_steps() {
        let checks = vec![
            Check::ok("Kernel", "6.14"),
            Check::fail("Firmware", "dvb-usb-id5580.fw fehlt"),
        ];
        let text = render(&checks, &["sudo modprobe dvb_usb_tbs5580".to_string()]);
        assert!(text.contains("Kernel"));
        assert!(text.contains("1 offener Punkt"));
        assert!(text.contains("1. sudo modprobe dvb_usb_tbs5580"));
    }

    #[test]
    fn render_without_problems_says_all_good() {
        let text = render(&[Check::ok("Kernel", "6.14")], &[]);
        assert!(text.contains("alles vorhanden"));
        assert!(!text.contains("Nächste Schritte"));
    }

    #[test]
    fn driver_steps_point_to_the_installer_on_new_kernels() {
        let steps = driver_steps(Some((7, 0)));
        assert!(steps[0].contains("drv-tbs.sh"));
        assert!(steps[0].contains("6.8"));
        assert!(steps
            .iter()
            .any(|step| step.contains("tbs-tuner-firmwares")));
    }

    #[test]
    fn driver_steps_use_the_script_inside_the_supported_range() {
        let steps = driver_steps(Some((6, 14)));
        assert!(steps[0].contains("drv-tbs.sh"));
    }

    #[test]
    fn driver_steps_mention_sources_too() {
        let steps = driver_steps(Some((5, 10)));
        assert!(steps.iter().any(|step| step.contains("media_build")));
    }
}

pub fn driver_script(kernel: Option<(u32, u32)>) -> String {
    let version = kernel
        .map(|(major, minor)| format!("{major}.{minor}"))
        .unwrap_or_else(|| "unbekannt".to_string());
    let mut out = String::new();
    out.push_str("#!/bin/sh\n");
    out.push_str("# SAT-Viewer: TBS5580-Treiber und Firmware installieren\n");
    out.push_str("# Aufruf: satviewd drivers --script | sudo sh\n");
    out.push_str("set -eu\n\n");
    out.push_str("INSTALLED=0\n");
    out.push_str("echo \"Kernel: ${KERNEL:-$(uname -r)}\"\n");
    out.push_str(&format!(
        "echo \"SAT-Viewer: TBS5580 ({TBS5580_USB_ID})\"\n\n"
    ));

    out.push_str("# 1. TBS-Installer. TBS deckt damit laut eigener Doku Kernel 6.8 bis 7.0 ab.\n");
    out.push_str("echo '== 1. TBS-Installer (drv-tbs.sh) =='\n");
    out.push_str(&format!(
        "if curl -sSf {EASY_INSTALL_URL} -o /tmp/drv-tbs.sh; then\n"
    ));
    out.push_str("  if sh /tmp/drv-tbs.sh; then\n");
    out.push_str("    INSTALLED=1\n");
    out.push_str("    echo 'TBS-Installer war erfolgreich.'\n");
    out.push_str("  else\n");
    out.push_str("    echo 'TBS-Installer ist gescheitert, weiter mit dem Quellbau.' >&2\n");
    out.push_str("    echo 'Diagnose des Skripts: sh -x /tmp/drv-tbs.sh' >&2\n");
    out.push_str("  fi\n");
    out.push_str("else\n");
    out.push_str("  echo 'drv-tbs.sh liess sich nicht laden, weiter mit dem Quellbau.' >&2\n");
    out.push_str("fi\n\n");

    out.push_str("# 2. Quellbau, falls der Installer nicht greift.\n");
    out.push_str("# Nur DVB und die TBS-Module bauen: ein allyesconfig zieht alle V4L2-Kamera-\n");
    out.push_str("# Treiber mit, die gegen neue Kernel brechen, und braucht Minuten mehr.\n");
    out.push_str("if [ \"$INSTALLED\" != 1 ]; then\n");
    out.push_str("  echo '== 2. Treiber aus den TBS-Quellen bauen (nur DVB) =='\n");
    if kernel.map(kernel_too_new).unwrap_or(false) {
        out.push_str(&format!(
            "  echo 'Hinweis: Kernel {version} liegt ausserhalb des dokumentierten Quellbereichs {}.{} bis {}.{}; der Bau kann an geaenderten Kernel-Schnittstellen scheitern.' >&2\n",
            TBS_DRIVER_MIN_KERNEL.0,
            TBS_DRIVER_MIN_KERNEL.1,
            TBS_DRIVER_MAX_KERNEL.0,
            TBS_DRIVER_MAX_KERNEL.1
        ));
    }
    out.push_str(
        "  if [ ! -d \"/lib/modules/$(uname -r)/build\" ]; then\n    echo 'Kernel-Header fehlen: apt install build-essential linux-headers-$(uname -r)' >&2\n    exit 1\n  fi\n",
    );
    out.push_str("  WORK=/usr/src/tbsdriver\n");
    out.push_str("  mkdir -p \"$WORK\" && cd \"$WORK\"\n");
    out.push_str("  [ -d media_build ] || git clone https://github.com/tbsdtv/media_build.git\n");
    out.push_str("  [ -d media ] || git clone --depth=1 https://github.com/tbsdtv/linux_media.git -b latest ./media\n");
    out.push_str("  cd media_build\n");
    out.push_str("  make dir DIR=../media\n");
    out.push_str("  cd v4l\n");
    out.push_str(&format!(
        "  cat > .config <<'SATVIEWER_CONFIG'\n{}SATVIEWER_CONFIG\n",
        MINIMAL_CONFIG
    ));
    out.push_str("  make -j\"$(nproc)\"\n");
    out.push_str("  make install\n");
    out.push_str("fi\n\n");

    out.push_str("# 3. Firmware\n");
    out.push_str(&format!(
        "if [ ! -f /lib/firmware/{} ] || [ ! -f /lib/firmware/{} ]; then\n  cd /tmp\n  wget -O tbs-firmwares.tar.bz2 {FIRMWARE_URL}\n  tar jxvf tbs-firmwares.tar.bz2 -C /lib/firmware/\nfi\n\n",
        TBS5580_FIRMWARE[0], TBS5580_FIRMWARE[1]
    ));

    out.push_str("# 4. Modul laden\n");
    out.push_str("depmod -a\n");
    out.push_str("modprobe dvb_usb_tbs5580 || true\n\n");
    out.push_str("echo\n");
    out.push_str(&format!("lsusb -d {TBS5580_USB_ID} || true\n"));
    out.push_str(
        "ls -l /dev/dvb/adapter0/ 2>/dev/null || echo 'noch kein /dev/dvb - bitte neu starten'\n",
    );
    out.push_str("echo 'Fertig. Danach: satviewd doctor'\n");
    out
}

pub fn driver_summary(kernel: Option<(u32, u32)>) -> String {
    let mut out = String::new();
    out.push_str("SAT-Viewer: Treiber fuer die TBS5580\n\n");
    out.push_str(&format!(
        "Die Box meldet sich als {TBS5580_USB_ID} und braucht den TBS-Treiber (nicht im Mainline-Kernel)\n"
    ));
    out.push_str(&format!(
        "sowie die Firmware {}. Der TBS-Treiber deckt Kernel {}.{} bis {}.{} ab.\n\n",
        TBS5580_FIRMWARE.join(" und "),
        TBS_DRIVER_MIN_KERNEL.0,
        TBS_DRIVER_MIN_KERNEL.1,
        TBS_DRIVER_MAX_KERNEL.0,
        TBS_DRIVER_MAX_KERNEL.1
    ));
    match kernel {
        Some(version) if kernel_too_new(version) => out.push_str(&format!(
            "Kernel {}.{}: TBS nennt den Installer drv-tbs.sh fuer 6.8 bis 7.0. Scheitert der mit\n\
             \"Unable to find a matching file on the page\", ist das ein Fehler im TBS-Skript und nicht\n\
             im Kernel; das Skript unten baut dann aus den Quellen weiter (dokumentiert bis {}.{}).\n\
             Klappt beides nicht, hilft ein aelterer Kernel (6.14 oder 6.8) oder der Userspace-Weg.\n\n",
            version.0,
            version.1,
            TBS_DRIVER_MAX_KERNEL.0,
            TBS_DRIVER_MAX_KERNEL.1
        )),
        Some(version) if kernel_supported(version) => out.push_str(&format!(
            "Kernel {}.{} liegt im unterstuetzten Bereich, das Skript kann direkt laufen.\n\n",
            version.0, version.1
        )),
        _ => out.push_str("Kernelversion unbekannt, das Skript prueft die Header selbst.\n\n"),
    }
    out.push_str("Skript ausgeben und ausfuehren:\n  satviewd drivers --script | sudo sh\n\n");
    out.push_str(&driver_script(kernel));
    out
}

#[cfg(test)]
mod driver_tests {
    use super::*;

    #[test]
    fn script_tries_the_tbs_installer_first() {
        let script = driver_script(Some((7, 0)));
        let installer = script.find("drv-tbs.sh").expect("installer");
        let sources = script.find("media_build").expect("sources");
        assert!(installer < sources);
        assert!(script.contains("sh -x /tmp/drv-tbs.sh"));
        assert!(script.contains("6.14"));
    }

    #[test]
    fn script_builds_on_supported_kernels() {
        let script = driver_script(Some((6, 8)));
        assert!(script.contains("git clone https://github.com/tbsdtv/media_build.git"));
        assert!(script.contains("make install"));
        assert!(script.contains("CONFIG_DVB_USB_TBS5580=m"));
        assert!(!script.contains("make allyesconfig"));
        assert!(script.contains("tbs-tuner-firmwares"));
        assert!(script.contains("modprobe dvb_usb_tbs5580"));
        assert!(script.contains("734c:5580"));
        assert!(script.contains("INSTALLED"));
    }

    #[cfg(target_os = "linux")]
    fn shell_syntax_ok(script: &str) -> bool {
        let path = std::env::temp_dir().join("satviewer-driver-script.sh");
        if std::fs::write(&path, script).is_err() {
            return false;
        }
        let status = std::process::Command::new("sh")
            .arg("-n")
            .arg(&path)
            .status();
        let _ = std::fs::remove_file(&path);
        status.map(|status| status.success()).unwrap_or(false)
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn generated_scripts_are_valid_shell() {
        assert!(shell_syntax_ok(&driver_script(Some((6, 8)))));
        assert!(shell_syntax_ok(&driver_script(Some((7, 0)))));
    }

    #[test]
    fn summary_mentions_the_kernel_gap() {
        let text = driver_summary(Some((7, 0)));
        assert!(text.contains("Unable to find a matching file"));
        assert!(text.contains("satviewd drivers --script"));
        let supported = driver_summary(Some((6, 8)));
        assert!(supported.contains("unterstuetzten Bereich"));
    }
}
