//! What is known about the recordings besides their files.

use sat_core::channels::save_json;
use sat_core::error::Result;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Info {
    pub title: String,
    pub channel: String,
    pub text: String,
    /// Where the user stopped watching, in seconds.
    pub position: f64,
    /// Seconds with lost or damaged packets, `None` if it was not checked.
    pub disturbed_seconds: Option<u64>,
    /// Seconds that the CI module did not decrypt.
    pub scrambled_seconds: u64,
}

/// Entries by file name without extension, so that TS and MP4 share them.
pub struct Library {
    path: PathBuf,
    entries: Mutex<BTreeMap<String, Info>>,
}

fn key(file: &str) -> &str {
    file.rsplit_once('.').map_or(file, |(stem, _)| stem)
}

impl Library {
    pub fn load(path: PathBuf) -> Self {
        let entries = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        Library {
            path,
            entries: Mutex::new(entries),
        }
    }

    pub fn get(&self, file: &str) -> Info {
        let entries = self.entries.lock().unwrap();
        entries.get(key(file)).cloned().unwrap_or_default()
    }

    pub fn change(&self, file: &str, change: impl FnOnce(&mut Info)) -> Result<()> {
        let mut entries = self.entries.lock().unwrap();
        change(entries.entry(key(file).to_string()).or_default());
        save_json(&self.path, &*entries)
    }

    pub fn copy(&self, from: &str, to: &str) -> Result<()> {
        let info = self.get(from);
        self.change(to, |entry| *entry = info)
    }

    pub fn remove(&self, file: &str) -> Result<()> {
        let mut entries = self.entries.lock().unwrap();
        if entries.remove(key(file)).is_some() {
            save_json(&self.path, &*entries)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_share_an_entry_that_survives_a_restart() {
        let path =
            std::env::temp_dir().join(format!("satviewer-library-{}.json", std::process::id()));
        let library = Library::load(path.clone());
        library
            .change("a-1.ts", |info| info.position = 12.5)
            .unwrap();
        library.copy("a-1.ts", "b-1.mp4").unwrap();
        library.remove("a-1.ts").unwrap();

        let library = Library::load(path.clone());
        assert_eq!(library.get("a-1.mp4"), Info::default());
        assert_eq!(library.get("b-1.ts").position, 12.5);
        std::fs::remove_file(path).ok();
    }
}
