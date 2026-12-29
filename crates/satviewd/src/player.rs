use crate::config::Config;
use sat_core::error::{Error, Result};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlayerKind {
    Mpv,
    Vlc,
    Custom,
}

impl PlayerKind {
    pub fn from_program(program: &str) -> Self {
        let name = program
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(program)
            .trim_end_matches(".exe")
            .to_lowercase();
        match name.as_str() {
            "mpv" => PlayerKind::Mpv,
            "vlc" | "vlc.exe" => PlayerKind::Vlc,
            _ => PlayerKind::Custom,
        }
    }
}

pub fn build_arguments(program: &str, url: &str, program_number: Option<u16>) -> Vec<String> {
    let kind = PlayerKind::from_program(program);
    let mut arguments = Vec::new();
    match kind {
        PlayerKind::Mpv => {
            arguments.push("--no-terminal".to_string());
            arguments.push("--force-window=yes".to_string());
            arguments.push("--cache=yes".to_string());
            if let Some(number) = program_number {
                arguments.push(format!("--dvbin-prog={number}"));
            }
        }
        PlayerKind::Vlc => {
            arguments.push("--network-caching=1500".to_string());
            if let Some(number) = program_number {
                arguments.push(format!(":program={number}"));
            }
        }
        PlayerKind::Custom => {}
    }
    arguments.push(url.to_string());
    arguments
}

pub fn find_executable(program: &str) -> Option<PathBuf> {
    let candidate = PathBuf::from(program);
    if candidate.components().count() > 1 {
        return candidate.exists().then_some(candidate);
    }
    let path = std::env::var_os("PATH")?;
    let extensions: Vec<String> = if cfg!(windows) {
        vec![
            String::new(),
            ".exe".to_string(),
            ".bat".to_string(),
            ".cmd".to_string(),
        ]
    } else {
        vec![String::new()]
    };
    for directory in std::env::split_paths(&path) {
        for extension in &extensions {
            let full = directory.join(format!("{program}{extension}"));
            if is_executable(&full) {
                return Some(full);
            }
        }
    }
    None
}

fn is_executable(path: &Path) -> bool {
    let Ok(metadata) = std::fs::metadata(path) else {
        return false;
    };
    if !metadata.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

pub fn detect_player(config: &Config) -> Option<String> {
    if let Some(command) = &config.player.command {
        return Some(command.clone());
    }
    for candidate in ["mpv", "vlc"] {
        if find_executable(candidate).is_some() {
            return Some(candidate.to_string());
        }
    }
    None
}

pub fn launch(config: &Config, url: &str, program_number: Option<u16>) -> Result<(String, Child)> {
    let Some(program) = detect_player(config) else {
        return Err(Error::NotFound(
            "Kein Videoplayer gefunden. Installiere mpv oder VLC oder setze player.command in der Konfiguration."
                .to_string(),
        ));
    };
    let executable = find_executable(&program).unwrap_or_else(|| PathBuf::from(&program));
    let arguments = build_arguments(&program, url, program_number);
    let child = Command::new(&executable)
        .args(&arguments)
        .spawn()
        .map_err(|err| Error::Io(std::io::Error::new(err.kind(), format!("{program}: {err}"))))?;
    Ok((program, child))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn player_kind_detection_handles_paths() {
        assert_eq!(PlayerKind::from_program("mpv"), PlayerKind::Mpv);
        assert_eq!(PlayerKind::from_program("/usr/bin/mpv"), PlayerKind::Mpv);
        assert_eq!(
            PlayerKind::from_program("C:\\Tools\\vlc.exe"),
            PlayerKind::Vlc
        );
        assert_eq!(PlayerKind::from_program("smplayer"), PlayerKind::Custom);
    }

    #[test]
    fn mpv_arguments_end_with_url() {
        let arguments = build_arguments("mpv", "http://127.0.0.1:8230/stream/7", Some(2));
        assert_eq!(arguments.last().unwrap(), "http://127.0.0.1:8230/stream/7");
        assert!(arguments
            .iter()
            .any(|argument| argument == "--dvbin-prog=2"));
    }

    #[test]
    fn vlc_arguments_use_input_option() {
        let arguments = build_arguments("vlc", "http://127.0.0.1:8230/stream/7", Some(2));
        assert!(arguments.iter().any(|argument| argument == ":program=2"));
        assert!(arguments
            .iter()
            .any(|argument| argument == "--network-caching=1500"));
    }

    #[test]
    fn custom_player_gets_url_only() {
        let arguments = build_arguments("smplayer", "http://host/stream/1", Some(9));
        assert_eq!(arguments, vec!["http://host/stream/1".to_string()]);
    }

    #[test]
    fn configured_player_wins_over_detection() {
        let mut config = Config::default();
        config.player.command = Some("mpv".to_string());
        assert_eq!(detect_player(&config), Some("mpv".to_string()));
    }
}
