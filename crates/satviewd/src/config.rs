use crate::lan::LanConfig;
use sat_core::error::{Error, Result};
use sat_core::model::{Satellite, Transponder};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LnbConfig {
    pub low_band_hz: u64,
    pub high_band_hz: u64,
    pub switch_hz: u64,
    /// A single cable for several receivers.
    #[serde(default)]
    pub unicable: Option<UnicableConfig>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UnicableConfig {
    /// As printed on the LNB, counted from 1.
    pub slot: u8,
    pub frequency_mhz: u32,
    /// EN 50607 instead of EN 50494
    #[serde(default)]
    pub jess: bool,
}

impl Default for LnbConfig {
    fn default() -> Self {
        LnbConfig {
            low_band_hz: 9_750_000_000,
            high_band_hz: 10_600_000_000,
            switch_hz: 11_700_000_000,
            unicable: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HttpConfig {
    pub bind: String,
    pub port: u16,
}

impl Default for HttpConfig {
    fn default() -> Self {
        HttpConfig {
            bind: "127.0.0.1".to_string(),
            port: 8230,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PlayerConfig {
    #[serde(default)]
    pub command: Option<String>,
}

/// Recordings are always written as transport stream, which survives a crash.
/// MP4 files are made from it afterwards.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RecordingFormat {
    #[default]
    Ts,
    Mp4,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RecordingConfig {
    #[serde(default)]
    pub format: RecordingFormat,
    /// Wake a sleeping PC for planned recordings.
    #[serde(default)]
    pub wake: bool,
    /// Hours of the running channel that stay on disk, 0 for none.
    #[serde(default)]
    pub timeshift_hours: u8,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub adapter: u32,
    #[serde(default)]
    pub frontend: u32,
    #[serde(default)]
    pub demux_base: u32,
    #[serde(default)]
    pub dvr: u32,
    #[serde(default)]
    pub ca: u32,
    #[serde(default)]
    pub lnb: LnbConfig,
    #[serde(default = "default_data_dir")]
    pub data_dir: PathBuf,
    #[serde(default)]
    pub http: HttpConfig,
    #[serde(default)]
    pub player: PlayerConfig,
    #[serde(default)]
    pub recording: RecordingConfig,
    #[serde(default)]
    pub lan: LanConfig,
    #[serde(default)]
    pub satellites: Vec<Satellite>,
    #[serde(default)]
    pub transponders: Vec<Transponder>,
}

fn default_data_dir() -> PathBuf {
    data_home().join("satviewer")
}

pub fn config_home() -> PathBuf {
    if let Some(value) = std::env::var_os("XDG_CONFIG_HOME") {
        return PathBuf::from(value);
    }
    if let Some(home) = std::env::var_os("HOME") {
        return PathBuf::from(home).join(".config");
    }
    if let Some(appdata) = std::env::var_os("APPDATA") {
        return PathBuf::from(appdata);
    }
    PathBuf::from(".")
}

pub fn data_home() -> PathBuf {
    if let Some(value) = std::env::var_os("XDG_DATA_HOME") {
        return PathBuf::from(value);
    }
    if let Some(home) = std::env::var_os("HOME") {
        return PathBuf::from(home).join(".local").join("share");
    }
    if let Some(appdata) = std::env::var_os("APPDATA") {
        return PathBuf::from(appdata);
    }
    PathBuf::from(".")
}

impl Default for Config {
    fn default() -> Self {
        Config {
            adapter: 0,
            frontend: 0,
            demux_base: 0,
            dvr: 0,
            ca: 0,
            lnb: LnbConfig::default(),
            data_dir: default_data_dir(),
            http: HttpConfig::default(),
            player: PlayerConfig::default(),
            recording: RecordingConfig::default(),
            lan: LanConfig::default(),
            satellites: sat_core::presets::satellites(),
            transponders: sat_core::presets::startup_transponders(),
        }
    }
}

impl Config {
    pub fn default_path() -> PathBuf {
        config_home().join("satviewer").join("config.json")
    }

    pub fn load(path: &Path) -> Result<Self> {
        match std::fs::read_to_string(path) {
            Ok(text) => serde_json::from_str(&text)
                .map_err(|err| Error::InvalidConfig(format!("{}: {err}", path.display()))),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
            Err(err) => Err(Error::Io(err)),
        }
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        sat_core::channels::save_json(path, self)
    }

    pub fn database_path(&self) -> PathBuf {
        self.data_dir.join("channels.json")
    }

    pub fn timers_path(&self) -> PathBuf {
        self.data_dir.join("timers.json")
    }

    pub fn epg_path(&self) -> PathBuf {
        self.data_dir.join("epg.json")
    }

    pub fn library_path(&self) -> PathBuf {
        self.data_dir.join("library.json")
    }

    /// The running manual recording, so that it goes on after a crash.
    pub fn manual_recording_path(&self) -> PathBuf {
        self.data_dir.join("recording.json")
    }

    pub fn conversions_path(&self) -> PathBuf {
        self.data_dir.join("conversions.json")
    }

    pub fn recordings_dir(&self) -> PathBuf {
        self.data_dir.join("recordings")
    }

    pub fn timeshift_dir(&self) -> PathBuf {
        self.recordings_dir().join(".timeshift")
    }

    pub fn satellite_for(&self, orbital_position_tenths: u16) -> Option<&Satellite> {
        self.satellites
            .iter()
            .find(|satellite| satellite.orbital_position_tenths == orbital_position_tenths)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_is_self_consistent() {
        let config = Config::default();
        assert!(config.http.port > 1024);
        assert_eq!(config.http.bind, "127.0.0.1");
        assert!(!config.transponders.is_empty());
        assert!(config.database_path().ends_with("channels.json"));
    }

    #[test]
    fn roundtrip_through_disk() {
        let directory =
            std::env::temp_dir().join(format!("satviewer-config-{}", std::process::id()));
        let path = directory.join("config.json");
        let config = Config::default();
        config.save(&path).unwrap();
        let loaded = Config::load(&path).unwrap();
        assert_eq!(loaded.http.port, config.http.port);
        assert_eq!(loaded.transponders.len(), config.transponders.len());
        std::fs::remove_dir_all(&directory).ok();
    }

    #[test]
    fn missing_config_falls_back_to_defaults() {
        let path = std::env::temp_dir().join("satviewer-config-missing.json");
        let loaded = Config::load(&path).unwrap();
        assert_eq!(loaded.adapter, 0);
    }

    #[test]
    fn satellite_lookup_by_position() {
        let config = Config::default();
        assert!(config.satellite_for(192).is_some());
        assert!(config.satellite_for(4000).is_none());
    }
}
