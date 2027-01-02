use crate::backend;
use crate::config::Config;
use crate::doctor;
use crate::player;
use crate::timers::{Timer, TimerStatus, TimerStore};
use sat_core::channels::ChannelDatabase;
use sat_core::error::{Error, Result};
use sat_core::model::Service;
use sat_core::scan::ScanOptions;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, TryLockError};
use std::time::Duration;

pub const INDEX_HTML: &str = include_str!("../webui/index.html");
pub const APP_JS: &str = include_str!("../webui/app.js");
pub const STYLE_CSS: &str = include_str!("../webui/style.css");
const MAX_BODY: usize = 256 * 1024;

pub struct ServerState {
    pub config: Mutex<Config>,
    pub config_path: PathBuf,
    pub database: Mutex<ChannelDatabase>,
    streaming: Mutex<()>,
    /// Key of the transponder in use, so that its EPG can be read meanwhile.
    tuned: Mutex<Option<String>>,
    /// Id of the running timer, 0 for a manual recording.
    recording: Mutex<Option<u32>>,
    stop_recording: AtomicBool,
    /// A due timer needs the tuner. Live streams and scans give way.
    timer_waiting: AtomicBool,
    /// Held while timers.json is read, changed and written.
    timers: Mutex<()>,
}

/// Exclusive use of the tuner.
struct TunerGuard<'a> {
    tuned: &'a Mutex<Option<String>>,
    _lock: MutexGuard<'a, ()>,
}

impl Drop for TunerGuard<'_> {
    fn drop(&mut self) {
        *self.tuned.lock().unwrap() = None;
    }
}

impl ServerState {
    pub fn new(config: Config, database: ChannelDatabase, config_path: PathBuf) -> Self {
        ServerState {
            config: Mutex::new(config),
            config_path,
            database: Mutex::new(database),
            streaming: Mutex::new(()),
            tuned: Mutex::new(None),
            recording: Mutex::new(None),
            stop_recording: AtomicBool::new(false),
            timer_waiting: AtomicBool::new(false),
            timers: Mutex::new(()),
        }
    }

    fn lock_tuner(&self, service: Option<&Service>) -> Option<TunerGuard<'_>> {
        let lock = match self.streaming.try_lock() {
            Ok(lock) => lock,
            Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
            Err(TryLockError::WouldBlock) => return None,
        };
        *self.tuned.lock().unwrap() = service.map(|service| service.transponder.key());
        Some(TunerGuard {
            tuned: &self.tuned,
            _lock: lock,
        })
    }

    /// Like `lock_tuner`, but leaves the tuner to a due timer.
    fn use_tuner(&self, service: Option<&Service>) -> Option<TunerGuard<'_>> {
        if self.timer_waiting() {
            return None;
        }
        self.lock_tuner(service)
    }

    fn timer_waiting(&self) -> bool {
        self.timer_waiting.load(Ordering::Relaxed)
    }

    /// Changes the timer list and saves it if `change` returns a value.
    fn update_timers<T>(
        &self,
        change: impl FnOnce(&mut TimerStore) -> Option<T>,
    ) -> Result<Option<T>> {
        let _guard = self.timers.lock().unwrap();
        let path = self.config().timers_path();
        let mut store = TimerStore::load(&path)?;
        let result = change(&mut store);
        if result.is_some() {
            store.save(&path)?;
        }
        Ok(result)
    }

    /// Records while the caller holds the tuner.
    fn record(&self, id: u32, service: &Service, path: &Path, seconds: u64) -> Result<u64> {
        self.stop_recording.store(false, Ordering::Relaxed);
        *self.recording.lock().unwrap() = Some(id);
        let result = backend::record_service(&self.config(), service, path, seconds, &|| {
            self.stop_recording.load(Ordering::Relaxed)
        });
        *self.recording.lock().unwrap() = None;
        result.map(|summary| summary.bytes)
    }

    fn config(&self) -> Config {
        self.config.lock().unwrap().clone()
    }

    pub fn base_url(&self) -> String {
        let config = self.config();
        format!("http://{}:{}", config.http.bind, config.http.port)
    }
}

pub struct Request {
    pub method: String,
    pub path: String,
    pub query: String,
    pub body: String,
    host: Option<String>,
    origin: Option<String>,
    fetch_site: Option<String>,
}

impl Request {
    /// Browsers let any website send requests to local servers. Only the own
    /// interface and programs without browser headers may use the API.
    fn is_trusted(&self, bind: &str) -> bool {
        if let Some(host) = &self.host {
            if !is_local_host(host, bind) {
                return false;
            }
        }
        if let Some(origin) = &self.origin {
            let own = origin
                .strip_prefix("http://")
                .or(origin.strip_prefix("https://"));
            if own.is_none() || own != self.host.as_deref() {
                return false;
            }
        }
        !matches!(self.fetch_site.as_deref(), Some("cross-site" | "same-site"))
    }
}

/// Public domain names could point to this machine through DNS rebinding.
fn is_local_host(host: &str, bind: &str) -> bool {
    let name = match host.strip_prefix('[') {
        Some(rest) => rest.split(']').next().unwrap_or_default(),
        None => host.split(':').next().unwrap_or_default(),
    };
    name == bind
        || name.parse::<IpAddr>().is_ok()
        || (!name.is_empty() && !name.contains('.'))
        || [".localhost", ".local", ".lan", ".home.arpa"]
            .iter()
            .any(|suffix| name.ends_with(suffix))
}

pub fn serve(state: Arc<ServerState>) -> Result<()> {
    let address = {
        let config = state.config();
        format!("{}:{}", config.http.bind, config.http.port)
    };
    let listener = TcpListener::bind(&address)
        .map_err(|err| Error::Io(std::io::Error::new(err.kind(), format!("{address}: {err}"))))?;
    println!("SAT-Viewer-Daemon läuft auf http://{address}");
    println!("Weboberfläche: http://{address}/ – Einstellungen: http://{address}/#einstellungen");
    spawn_timer_worker(Arc::clone(&state));
    for connection in listener.incoming() {
        match connection {
            Ok(stream) => {
                let state = Arc::clone(&state);
                std::thread::spawn(move || {
                    if let Err(error) = handle(&state, stream) {
                        eprintln!("Verbindungsfehler: {error}");
                    }
                });
            }
            Err(error) => eprintln!("Verbindung abgelehnt: {error}"),
        }
    }
    Ok(())
}

fn read_request(stream: &mut TcpStream) -> Result<Option<Request>> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line)? == 0 {
        return Ok(None);
    }
    let mut content_length = 0usize;
    let (mut host, mut origin, mut fetch_site) = (None, None, None);
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header)? == 0 {
            break;
        }
        if header.trim().is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':') {
            let value = value.trim();
            match name.trim().to_ascii_lowercase().as_str() {
                "content-length" => content_length = value.parse().unwrap_or(0),
                "host" => host = Some(value.to_ascii_lowercase()),
                "origin" => origin = Some(value.to_ascii_lowercase()),
                "sec-fetch-site" => fetch_site = Some(value.to_ascii_lowercase()),
                _ => {}
            }
        }
    }
    let mut body = vec![0u8; content_length.min(MAX_BODY)];
    if !body.is_empty() {
        reader.read_exact(&mut body)?;
    }
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or_default().to_string();
    let target = parts.next().unwrap_or("/").to_string();
    let (path, query) = match target.split_once('?') {
        Some((path, query)) => (path.to_string(), query.to_string()),
        None => (target, String::new()),
    };
    Ok(Some(Request {
        method,
        path,
        query,
        body: String::from_utf8_lossy(&body).into_owned(),
        host,
        origin,
        fetch_site,
    }))
}

fn handle(state: &Arc<ServerState>, mut stream: TcpStream) -> Result<()> {
    stream.set_nodelay(true).ok();
    let Some(request) = read_request(&mut stream)? else {
        return Ok(());
    };
    let method = request.method.as_str();
    let is_page = matches!(
        request.path.as_str(),
        "/" | "/index.html" | "/app.js" | "/style.css"
    );
    if !is_page && !request.is_trusted(&state.config().http.bind) {
        return send_text(
            &mut stream,
            403,
            "Zugriff von einer fremden Webseite abgelehnt",
        );
    }
    match request.path.as_str() {
        "/" | "/index.html" => send_bytes(
            &mut stream,
            200,
            "text/html; charset=utf-8",
            INDEX_HTML.as_bytes(),
        ),
        "/app.js" => send_bytes(
            &mut stream,
            200,
            "application/javascript; charset=utf-8",
            APP_JS.as_bytes(),
        ),
        "/style.css" => send_bytes(
            &mut stream,
            200,
            "text/css; charset=utf-8",
            STYLE_CSS.as_bytes(),
        ),
        "/api/status" => {
            let payload = status_json(state);
            send_json(&mut stream, 200, &payload)
        }
        "/api/services" => {
            let exclude_hidden = query_param(&request.query, "all").is_none();
            let database = state.database.lock().unwrap();
            let payload = services_json(&database, exclude_hidden);
            send_json(&mut stream, 200, &payload)
        }
        "/api/service" => {
            if method != "POST" {
                return send_text(&mut stream, 405, "Nur POST");
            }
            let id = query_param(&request.query, "id").and_then(|value| value.parse::<u32>().ok());
            let favorite = query_param(&request.query, "favorite").and_then(parse_bool);
            let hidden = query_param(&request.query, "hidden").and_then(parse_bool);
            let Some(id) = id else {
                return send_text(&mut stream, 400, "Parameter id fehlt");
            };
            let mut database = state.database.lock().unwrap();
            if !database.set_flags(id, favorite, hidden) {
                return send_json(
                    &mut stream,
                    404,
                    &json!({ "ok": false, "error": "Sender unbekannt" }),
                );
            }
            let _ = database.save(&state.config().database_path());
            send_json(&mut stream, 200, &json!({ "ok": true }))
        }
        "/api/scan" => {
            if method != "POST" {
                return send_text(&mut stream, 405, "Nur POST");
            }
            let Some(_guard) = state.use_tuner(None) else {
                return send_json(
                    &mut stream,
                    409,
                    &json!({ "ok": false, "error": "Der Tuner ist bereits belegt." }),
                );
            };
            let mode = query_param(&request.query, "mode").unwrap_or_else(|| "stored".to_string());
            let config = state.config();
            let mut scanned_database = state.database.lock().unwrap().clone();
            let transponders = match mode.as_str() {
                "config" => config.transponders.clone(),
                _ => backend::scan_sources(&config, &scanned_database),
            };
            let options = ScanOptions {
                collect_nit: mode != "config",
                ..ScanOptions::default()
            };
            let report = backend::scan(
                &config,
                &transponders,
                &options,
                &mut scanned_database,
                &|| state.timer_waiting(),
            );
            let mut database = state.database.lock().unwrap();
            for service in &database.services {
                scanned_database.set_flags(
                    service.id,
                    Some(service.favorite),
                    Some(service.hidden),
                );
            }
            if let Err(error) = scanned_database.save(&config.database_path()) {
                return send_json(
                    &mut stream,
                    500,
                    &json!({ "ok": false, "error": error.to_string() }),
                );
            }
            *database = scanned_database;
            send_json(&mut stream, 200, &json!({ "ok": true, "report": report }))
        }
        "/api/epg" => {
            match query_param(&request.query, "id").and_then(|value| value.parse::<u32>().ok()) {
                Some(id) => {
                    let service = {
                        let database = state.database.lock().unwrap();
                        database.by_id(id).cloned()
                    };
                    match service {
                        Some(service) => {
                            let config = state.config();
                            let guard = state.use_tuner(Some(&service));
                            let tuned = guard.is_none()
                                && state.tuned.lock().unwrap().as_ref()
                                    == Some(&service.transponder.key());
                            if guard.is_none() && !tuned {
                                return send_json(
                                    &mut stream,
                                    409,
                                    &json!({ "ok": false, "error": "Tuner ist belegt (Wiedergabe oder Aufnahme läuft)" }),
                                );
                            }
                            let events = if tuned {
                                backend::read_epg(&config, &service)
                            } else {
                                backend::epg_for(&config, &service)
                            };
                            drop(guard);
                            match events {
                                Ok(events) => send_json(
                                    &mut stream,
                                    200,
                                    &json!({ "ok": true, "service": service.display_name(), "events": events }),
                                ),
                                Err(error) => send_json(
                                    &mut stream,
                                    200,
                                    &json!({ "ok": false, "error": error.to_string() }),
                                ),
                            }
                        }
                        None => send_json(
                            &mut stream,
                            404,
                            &json!({ "ok": false, "error": "Sender unbekannt" }),
                        ),
                    }
                }
                None => send_text(&mut stream, 400, "Parameter id fehlt"),
            }
        }
        "/api/play" => {
            if method != "POST" {
                return send_text(&mut stream, 405, "Nur POST");
            }
            match query_param(&request.query, "id").and_then(|value| value.parse::<u32>().ok()) {
                Some(id) => {
                    let service = {
                        let database = state.database.lock().unwrap();
                        database.by_id(id).cloned()
                    };
                    match service {
                        Some(service) => {
                            let url = format!("{}/stream/{id}", state.base_url());
                            let config = state.config();
                            match player::launch(&config, &url, Some(service.service_id)) {
                                Ok((program, mut child)) => {
                                    std::thread::spawn(move || {
                                        let _ = child.wait();
                                    });
                                    send_json(
                                        &mut stream,
                                        200,
                                        &json!({ "ok": true, "player": program, "url": url }),
                                    )
                                }
                                Err(error) => send_json(
                                    &mut stream,
                                    200,
                                    &json!({ "ok": false, "error": error.to_string(), "url": url }),
                                ),
                            }
                        }
                        None => send_json(
                            &mut stream,
                            404,
                            &json!({ "ok": false, "error": "Sender unbekannt" }),
                        ),
                    }
                }
                None => send_text(&mut stream, 400, "Parameter id fehlt"),
            }
        }
        "/api/config" => match method {
            "GET" => {
                let config = state.config();
                send_json(
                    &mut stream,
                    200,
                    &json!({
                        "config": config,
                        "config_path": state.config_path.display().to_string(),
                        "database_path": config.database_path().display().to_string(),
                        "timers_path": config.timers_path().display().to_string(),
                        "recordings_dir": config.recordings_dir().display().to_string()
                    }),
                )
            }
            "PUT" | "POST" => {
                if request.body.trim().is_empty() {
                    return send_text(&mut stream, 400, "Leerer Rumpf");
                }
                let parsed: Config = match serde_json::from_str(&request.body) {
                    Ok(config) => config,
                    Err(error) => {
                        return send_json(
                            &mut stream,
                            400,
                            &json!({ "ok": false, "error": format!("Konfiguration ist ungültig: {error}") }),
                        )
                    }
                };
                if parsed.http.port == 0 {
                    return send_json(
                        &mut stream,
                        400,
                        &json!({ "ok": false, "error": "Port 0 ist nicht zulässig" }),
                    );
                }
                if let Err(error) = parsed.save(&state.config_path) {
                    return send_json(
                        &mut stream,
                        500,
                        &json!({ "ok": false, "error": error.to_string() }),
                    );
                }
                let port_changed = {
                    let current = state.config();
                    current.http.port != parsed.http.port || current.http.bind != parsed.http.bind
                };
                *state.config.lock().unwrap() = parsed.clone();
                send_json(
                    &mut stream,
                    200,
                    &json!({
                        "ok": true,
                        "config": parsed,
                        "restart_required": port_changed
                    }),
                )
            }
            _ => send_text(&mut stream, 405, "Nur GET oder PUT"),
        },
        "/api/doctor" => {
            let report = doctor::run(&state.config(), false);
            send_json(&mut stream, 200, &json!({ "ok": true, "report": report }))
        }
        "/api/timers" => match method {
            "GET" => {
                let path = state.config().timers_path();
                let store = TimerStore::load(&path).unwrap_or_default();
                let timers: Vec<Value> = store
                    .sorted()
                    .into_iter()
                    .map(|timer| {
                        let service = {
                            let database = state.database.lock().unwrap();
                            database
                                .by_id(timer.service_id)
                                .map(|service| service.display_name())
                        };
                        json!({
                            "id": timer.id,
                            "service_id": timer.service_id,
                            "service": service,
                            "name": timer.name,
                            "start_unix": timer.start_unix,
                            "duration_seconds": timer.duration_seconds,
                            "status": timer.status,
                            "file": timer.file,
                            "note": timer.note
                        })
                    })
                    .collect();
                send_json(&mut stream, 200, &json!({ "timers": timers }))
            }
            "POST" => {
                let id =
                    query_param(&request.query, "id").and_then(|value| value.parse::<u32>().ok());
                let start = query_param(&request.query, "start")
                    .and_then(|value| value.parse::<u64>().ok());
                let duration = query_param(&request.query, "duration")
                    .and_then(|value| value.parse::<u64>().ok())
                    .unwrap_or(0);
                let (Some(id), Some(start)) = (id, start) else {
                    return send_text(&mut stream, 400, "Parameter id und start fehlen");
                };
                let service = {
                    let database = state.database.lock().unwrap();
                    database.by_id(id).cloned()
                };
                let Some(service) = service else {
                    return send_json(
                        &mut stream,
                        404,
                        &json!({ "ok": false, "error": "Sender unbekannt" }),
                    );
                };
                let added = state.update_timers(|store| {
                    Some(store.add(id, &service.display_name(), start, duration).id)
                });
                match added {
                    Ok(timer_id) => send_json(
                        &mut stream,
                        200,
                        &json!({ "ok": true, "timer_id": timer_id }),
                    ),
                    Err(error) => send_json(
                        &mut stream,
                        500,
                        &json!({ "ok": false, "error": error.to_string() }),
                    ),
                }
            }
            _ => send_text(&mut stream, 405, "Nur GET oder POST"),
        },
        "/api/timers/delete" => {
            if method != "POST" {
                return send_text(&mut stream, 405, "Nur POST");
            }
            let Some(timer_id) =
                query_param(&request.query, "timer").and_then(|value| value.parse::<u32>().ok())
            else {
                return send_text(&mut stream, 400, "Parameter timer fehlt");
            };
            match state.update_timers(|store| store.remove(timer_id).then_some(())) {
                Ok(removed) => {
                    if *state.recording.lock().unwrap() == Some(timer_id) {
                        state.stop_recording.store(true, Ordering::Relaxed);
                    }
                    send_json(&mut stream, 200, &json!({ "ok": removed.is_some() }))
                }
                Err(error) => send_json(
                    &mut stream,
                    500,
                    &json!({ "ok": false, "error": error.to_string() }),
                ),
            }
        }
        "/api/record" => {
            if method != "POST" {
                return send_text(&mut stream, 405, "Nur POST");
            }
            let id = query_param(&request.query, "id").and_then(|value| value.parse::<u32>().ok());
            let seconds = query_param(&request.query, "seconds")
                .and_then(|value| value.parse::<u64>().ok())
                .unwrap_or(600);
            let Some(id) = id else {
                return send_text(&mut stream, 400, "Parameter id fehlt");
            };
            let service = {
                let database = state.database.lock().unwrap();
                database.by_id(id).cloned()
            };
            let Some(service) = service else {
                return send_json(
                    &mut stream,
                    404,
                    &json!({ "ok": false, "error": "Sender unbekannt" }),
                );
            };
            let config = state.config();
            let name = format!(
                "{}-{}.ts",
                backend::sanitize(&service.display_name()),
                sat_core::scan::now()
            );
            let path = config.recordings_dir().join(&name);
            let state_clone = Arc::clone(state);
            let log_name = name.clone();
            let (started, ready) = std::sync::mpsc::sync_channel(0);
            std::thread::spawn(move || {
                let Some(_guard) = state_clone.use_tuner(Some(&service)) else {
                    return;
                };
                if started.send(()).is_err() {
                    return;
                }
                match state_clone.record(0, &service, &path, seconds) {
                    Ok(bytes) => println!("Aufnahme beendet: {log_name} ({bytes} Bytes)"),
                    Err(error) => eprintln!("Aufnahme fehlgeschlagen: {error}"),
                }
            });
            if ready.recv().is_err() {
                return send_json(
                    &mut stream,
                    409,
                    &json!({ "ok": false, "error": "Der Tuner ist bereits belegt." }),
                );
            }
            send_json(&mut stream, 200, &json!({ "ok": true, "file": name }))
        }
        "/api/record/stop" => {
            if method != "POST" {
                return send_text(&mut stream, 405, "Nur POST");
            }
            let recording = state.recording.lock().unwrap();
            if recording.is_none() {
                return send_json(
                    &mut stream,
                    409,
                    &json!({ "ok": false, "error": "Es läuft keine Aufnahme" }),
                );
            }
            state.stop_recording.store(true, Ordering::Relaxed);
            drop(recording);
            send_json(&mut stream, 200, &json!({ "ok": true }))
        }
        "/api/recordings" => {
            let config = state.config();
            let directory = config.recordings_dir();
            let mut files: Vec<Value> = Vec::new();
            if let Ok(entries) = std::fs::read_dir(&directory) {
                for entry in entries.flatten() {
                    let name = entry.file_name();
                    let Some(name) = name.to_str() else { continue };
                    let Ok(metadata) = entry.path().symlink_metadata() else {
                        continue;
                    };
                    if !metadata.is_file() || !recording_name(name) {
                        continue;
                    }
                    files.push(json!({
                        "name": name,
                        "size": metadata.len(),
                    }));
                }
            }
            send_json(&mut stream, 200, &json!({ "recordings": files }))
        }
        "/api/recordings/download" => {
            if method != "GET" {
                return send_text(&mut stream, 405, "Nur GET");
            }
            let Some(name) =
                query_param(&request.query, "file").filter(|name| recording_name(name))
            else {
                return send_text(&mut stream, 400, "Ungültiger Aufnahmename");
            };
            let file = state.config().recordings_dir().join(name);
            let Ok(metadata) = file.symlink_metadata() else {
                return send_text(&mut stream, 404, "Aufnahme nicht gefunden");
            };
            if !metadata.is_file() {
                return send_text(&mut stream, 404, "Aufnahme nicht gefunden");
            }
            let mut input = std::fs::File::open(file)?.take(metadata.len());
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: video/mp2t\r\nContent-Disposition: attachment\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
                metadata.len()
            )?;
            std::io::copy(&mut input, &mut stream)?;
            Ok(())
        }
        other if other.starts_with("/stream/") => {
            let id = other.trim_start_matches("/stream/").parse::<u32>().ok();
            match id {
                Some(id) => stream_ts(state, &mut stream, id),
                None => send_text(&mut stream, 400, "Ungültige Sender-ID"),
            }
        }
        other if other.starts_with("/mse/") => {
            let id = other.trim_start_matches("/mse/").parse::<u32>().ok();
            match id {
                Some(id) => stream_mse(state, &mut stream, id),
                None => send_text(&mut stream, 400, "Ungültige Sender-ID"),
            }
        }
        _ => send_text(&mut stream, 404, "Nicht gefunden"),
    }
}

fn recording_name(name: &str) -> bool {
    let path = Path::new(name);
    path.file_name().is_some_and(|part| part == name)
        && path.extension().is_some_and(|extension| extension == "ts")
}

fn stream_ts(state: &Arc<ServerState>, stream: &mut TcpStream, id: u32) -> Result<()> {
    let service = {
        let database = state.database.lock().unwrap();
        database.by_id(id).cloned()
    };
    let Some(service) = service else {
        return send_text(stream, 404, "Sender unbekannt");
    };
    let Some(guard) = state.use_tuner(Some(&service)) else {
        return send_text(
            stream,
            409,
            "Der Tuner ist noch belegt. Beende die laufende Wiedergabe oder Aufnahme.",
        );
    };
    let config = state.config();
    let mut started = false;
    let mut failure = None;
    stream.set_write_timeout(Some(Duration::from_secs(3)))?;
    let result = backend::stream_service(&config, &service, &mut |chunk| {
        if state.timer_waiting() {
            return Ok(false);
        }
        if !started {
            if stream
                .write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Type: video/mp2t\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
                )
                .is_err()
            {
                return Ok(false);
            }
            started = true;
        }
        Ok(stream.write_all(chunk).is_ok())
    });
    drop(guard);
    if let Err(error) = result {
        if !started {
            failure = Some(error.to_string());
        } else {
            eprintln!("Stream für {} abgebrochen: {error}", service.display_name());
        }
    }
    match failure {
        Some(error) => send_text(stream, 503, &error),
        None => Ok(()),
    }
}

fn stream_mse(state: &Arc<ServerState>, stream: &mut TcpStream, id: u32) -> Result<()> {
    let service = {
        let database = state.database.lock().unwrap();
        database.by_id(id).cloned()
    };
    let Some(service) = service else {
        return send_text(stream, 404, "Sender unbekannt");
    };
    let Some(guard) = state.use_tuner(Some(&service)) else {
        return send_text(
            stream,
            409,
            "Der Tuner ist noch belegt. Beende die laufende Wiedergabe oder Aufnahme.",
        );
    };
    let config = state.config();
    let mut started = false;
    let mut failure = None;
    stream.set_write_timeout(Some(Duration::from_secs(3)))?;
    let result = backend::stream_mse(&config, &service, &mut |chunk| {
        if state.timer_waiting() {
            return Ok(false);
        }
        if !started {
            if stream
                .write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Type: video/mp4\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
                )
                .is_err()
            {
                return Ok(false);
            }
            started = true;
        }
        Ok(stream.write_all(chunk).is_ok())
    });
    drop(guard);
    if let Err(error) = result {
        if !started {
            failure = Some(error.to_string());
        } else {
            eprintln!(
                "Medienstream für {} abgebrochen: {error}",
                service.display_name()
            );
        }
    }
    match failure {
        Some(error) => send_text(stream, 503, &error),
        None => Ok(()),
    }
}

fn spawn_timer_worker(state: Arc<ServerState>) {
    std::thread::spawn(move || {
        let resumed = state.update_timers(|store| {
            store.resume_interrupted();
            Some(())
        });
        if let Err(error) = resumed {
            eprintln!("Timer nicht lesbar: {error}");
        }
        loop {
            std::thread::sleep(Duration::from_secs(15));
            if let Err(error) = run_due_timer(&state) {
                eprintln!("Timer-Aufnahme fehlgeschlagen: {error}");
            }
        }
    });
}

fn run_due_timer(state: &ServerState) -> Result<()> {
    let now = sat_core::scan::now;
    let due = {
        let mut due = None;
        state.update_timers(|store| {
            let changed = store.expire(now());
            due = store.due(now()).cloned();
            changed.then_some(())
        })?;
        due
    };
    let Some(timer) = due else {
        return Ok(());
    };
    let finish = |change: &dyn Fn(&mut Timer)| {
        state.update_timers(|store| store.get_mut(timer.id).map(change))
    };
    let service = {
        let database = state.database.lock().unwrap();
        database.by_id(timer.service_id).cloned()
    };
    let Some(service) = service else {
        finish(&|timer| timer.fail("Sender unbekannt"))?;
        return Ok(());
    };
    // Live streams and scans stop now. A manual recording keeps the tuner.
    state.timer_waiting.store(true, Ordering::Relaxed);
    let guard = loop {
        let guard = state.lock_tuner(Some(&service));
        if guard.is_some() || timer.remaining(now()).is_none() {
            break guard;
        }
        std::thread::sleep(Duration::from_millis(200));
    };
    state.timer_waiting.store(false, Ordering::Relaxed);
    let (Some(_guard), Some(seconds)) = (guard, timer.remaining(now())) else {
        finish(&|timer| timer.fail("Verpasst, der Tuner war belegt"))?;
        return Ok(());
    };
    let name = format!(
        "{}-{}.ts",
        backend::sanitize(&service.display_name()),
        now()
    );
    let started = finish(&|timer| {
        timer.status = TimerStatus::Running;
        timer.file = Some(name.clone());
    })?;
    if started.is_none() {
        // Deleted while waiting for the tuner.
        return Ok(());
    }
    let path = state.config().recordings_dir().join(&name);
    let result = state.record(timer.id, &service, &path, seconds);
    finish(&|timer| match &result {
        Ok(_) => timer.status = TimerStatus::Done,
        Err(error) => timer.fail(&error.to_string()),
    })?;
    result.map(|_| ())
}

fn status_json(state: &Arc<ServerState>) -> Value {
    let config = state.config();
    let guard = state.lock_tuner(None);
    let (adapters, cam, lock) = if guard.is_some() {
        (
            backend::probe(&config).unwrap_or_default(),
            backend::ci_slots(&config).unwrap_or_default(),
            backend::measure(&config).ok(),
        )
    } else {
        (Vec::new(), Vec::new(), None)
    };
    let streaming = guard.is_none();
    drop(guard);
    let player = player::detect_player(&config);
    let database = state.database.lock().unwrap();
    let recording = state.recording.lock().unwrap().is_some();
    json!({
        "platform": backend::platform(),
        "adapters": adapters,
        "cam": cam,
        "lock": lock,
        "player": player,
        "services": database.services.len(),
        "updated_unix": database.updated_unix,
        "recording": recording,
        "streaming": streaming,
        "config": {
            "adapter": config.adapter,
            "frontend": config.frontend,
            "database": config.database_path().display().to_string(),
            "recordings": config.recordings_dir().display().to_string(),
            "timers": config.timers_path().display().to_string()
        }
    })
}

fn services_json(database: &ChannelDatabase, exclude_hidden: bool) -> Value {
    let source: Vec<&sat_core::model::Service> = if exclude_hidden {
        database.visible()
    } else {
        database.sorted()
    };
    let services: Vec<Value> = source
        .into_iter()
        .map(|service| {
            json!({
                "id": service.id,
                "name": service.display_name(),
                "provider": service.provider,
                "lcn": service.lcn,
                "service_type": service.service_type,
                "tv": service.is_tv(),
                "radio": service.is_radio(),
                "scrambled": service.scrambled,
                "ca_system_ids": service.ca_system_ids,
                "favorite": service.favorite,
                "hidden": service.hidden,
                "transponder": service.transponder.describe(),
                "frequency_hz": service.transponder.frequency_hz,
                "polarization": service.transponder.polarization.name(),
                "has_video": service.video_pid().is_some(),
                "streams": service.streams,
                "last_seen_unix": service.last_seen_unix
            })
        })
        .collect();
    json!({ "services": services })
}

fn parse_bool(value: String) -> Option<bool> {
    match value.as_str() {
        "1" | "true" | "ja" => Some(true),
        "0" | "false" | "nein" => Some(false),
        _ => None,
    }
}

fn send_bytes(stream: &mut TcpStream, status: u16, content_type: &str, body: &[u8]) -> Result<()> {
    let header = format!(
        "HTTP/1.1 {status} {}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        status_text(status),
        body.len()
    );
    stream.write_all(header.as_bytes())?;
    stream.write_all(body)?;
    Ok(())
}

fn send_text(stream: &mut TcpStream, status: u16, body: &str) -> Result<()> {
    send_bytes(stream, status, "text/plain; charset=utf-8", body.as_bytes())
}

fn send_json(stream: &mut TcpStream, status: u16, value: &Value) -> Result<()> {
    let body = serde_json::to_string(value)?;
    send_bytes(
        stream,
        status,
        "application/json; charset=utf-8",
        body.as_bytes(),
    )
}

fn status_text(status: u16) -> &'static str {
    match status {
        200 => "OK",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        409 => "Conflict",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        _ => "OK",
    }
}

pub fn query_param(query: &str, key: &str) -> Option<String> {
    for pair in query.split('&') {
        let Some((name, value)) = pair.split_once('=') else {
            continue;
        };
        if name == key {
            return Some(percent_decode(value));
        }
    }
    None
}

fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'+' => {
                out.push(b' ');
                index += 1;
            }
            b'%' if index + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[index + 1..index + 3]).unwrap_or("");
                match u8::from_str_radix(hex, 16) {
                    Ok(byte) => {
                        out.push(byte);
                        index += 3;
                    }
                    Err(_) => {
                        out.push(bytes[index]);
                        index += 1;
                    }
                }
            }
            byte => {
                out.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_parameters_are_decoded() {
        assert_eq!(query_param("mode=config&id=12", "mode").unwrap(), "config");
        assert_eq!(query_param("id=12", "id").unwrap(), "12");
        assert_eq!(query_param("q=ORF+1", "q").unwrap(), "ORF 1");
        assert_eq!(query_param("q=%C3%96sterreich", "q").unwrap(), "Österreich");
        assert!(query_param("", "id").is_none());
        assert!(query_param("id", "id").is_none());
    }

    #[test]
    fn recordings_can_only_be_downloaded_by_filename() {
        assert!(recording_name("SAT-Viewer Test.ts"));
        assert!(!recording_name("../Test.ts"));
        assert!(!recording_name("/tmp/Test.ts"));
        assert!(!recording_name("Test.json"));
    }

    fn browser_request(host: &str, origin: Option<&str>, fetch_site: Option<&str>) -> Request {
        Request {
            method: "POST".into(),
            path: "/api/config".into(),
            query: String::new(),
            body: String::new(),
            host: Some(host.into()),
            origin: origin.map(Into::into),
            fetch_site: fetch_site.map(Into::into),
        }
    }

    #[test]
    fn foreign_websites_are_rejected() {
        let trusted =
            |host, origin, site| browser_request(host, origin, site).is_trusted("127.0.0.1");
        let own = "127.0.0.1:8230";
        assert!(trusted(own, None, None));
        assert!(trusted(
            own,
            Some("http://127.0.0.1:8230"),
            Some("same-origin")
        ));
        assert!(trusted("[::1]:8230", Some("http://[::1]:8230"), None));
        assert!(trusted("wohnzimmer:8230", None, Some("none")));
        assert!(trusted("sat.lan", None, None));
        assert!(!trusted(own, Some("https://example.com"), None));
        assert!(!trusted(own, Some("http://127.0.0.1:3000"), None));
        assert!(!trusted(own, Some("null"), None));
        assert!(!trusted(own, None, Some("cross-site")));
        assert!(!trusted(
            "example.com:8230",
            Some("http://example.com:8230"),
            Some("same-origin")
        ));
    }

    fn timer_state(name: &str) -> (Arc<ServerState>, PathBuf) {
        let directory =
            std::env::temp_dir().join(format!("satviewer-{name}-{}", std::process::id()));
        let config = Config {
            data_dir: directory.clone(),
            // Keeps the test away from real tuners.
            adapter: 999,
            ..Config::default()
        };
        let state = ServerState::new(
            config,
            ChannelDatabase::default(),
            directory.join("config.json"),
        );
        (Arc::new(state), directory)
    }

    fn sample_service() -> Service {
        Service {
            id: 1,
            name: "ORF 1".to_string(),
            provider: "ORF".to_string(),
            service_id: 0x132F,
            transport_stream_id: 1,
            original_network_id: 1,
            pmt_pid: 0x64,
            pcr_pid: Some(0x65),
            service_type: 0x19,
            scrambled: true,
            ca_system_ids: vec![0x0D95],
            lcn: Some(2),
            transponder: sat_core::model::Transponder::new(
                12_692_000_000,
                sat_core::model::Polarization::Horizontal,
                22_000_000,
            ),
            streams: Vec::new(),
            last_seen_unix: 0,
            favorite: true,
            hidden: false,
        }
    }

    #[test]
    fn due_timer_takes_the_tuner_from_a_live_stream() {
        let (state, directory) = timer_state("timer-live");
        state
            .database
            .lock()
            .unwrap()
            .services
            .push(sample_service());
        let now = sat_core::scan::now();
        state
            .update_timers(|store| Some(store.add(1, "ORF 1", now, 3_600).id))
            .unwrap();
        let live = state.use_tuner(None).unwrap();
        let worker = {
            let state = Arc::clone(&state);
            std::thread::spawn(move || run_due_timer(&state))
        };
        while !state.timer_waiting() {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(state.use_tuner(None).is_none());
        drop(live);
        // The recording itself fails because the adapter does not exist.
        assert!(worker.join().unwrap().is_err());
        assert!(!state.timer_waiting());
        assert!(state.recording.lock().unwrap().is_none());
        let store = TimerStore::load(&state.config().timers_path()).unwrap();
        assert_eq!(store.timers[0].status, TimerStatus::Failed);
        assert!(store.timers[0].file.is_some());
        assert!(state.use_tuner(None).is_some());
        std::fs::remove_dir_all(directory).ok();
    }

    #[test]
    fn missed_timer_does_not_record() {
        let (state, directory) = timer_state("timer-missed");
        state
            .database
            .lock()
            .unwrap()
            .services
            .push(sample_service());
        state
            .update_timers(|store| Some(store.add(1, "ORF 1", 1_000, 60).id))
            .unwrap();
        run_due_timer(&state).unwrap();
        let store = TimerStore::load(&state.config().timers_path()).unwrap();
        assert_eq!(store.timers[0].status, TimerStatus::Failed);
        assert!(store.timers[0].file.is_none());
        std::fs::remove_dir_all(directory).ok();
    }

    #[test]
    fn tuner_remembers_its_transponder_until_released() {
        let (state, _) = timer_state("tuned");
        let service = sample_service();
        let guard = state.use_tuner(Some(&service)).unwrap();
        assert_eq!(
            *state.tuned.lock().unwrap(),
            Some(service.transponder.key())
        );
        drop(guard);
        assert!(state.tuned.lock().unwrap().is_none());
    }

    #[test]
    fn booleans_are_parsed() {
        assert_eq!(parse_bool("true".to_string()), Some(true));
        assert_eq!(parse_bool("1".to_string()), Some(true));
        assert_eq!(parse_bool("0".to_string()), Some(false));
        assert_eq!(parse_bool("vielleicht".to_string()), None);
    }

    #[test]
    fn percent_decoding_is_tolerant() {
        assert_eq!(percent_decode("100%"), "100%");
        assert_eq!(percent_decode("%zz"), "%zz");
    }

    #[test]
    fn status_texts_are_known() {
        assert_eq!(status_text(200), "OK");
        assert_eq!(status_text(404), "Not Found");
        assert_eq!(status_text(409), "Conflict");
        assert_eq!(status_text(503), "Service Unavailable");
    }

    #[test]
    fn embedded_webui_assets_are_present() {
        assert!(INDEX_HTML.contains("SAT-Viewer"));
        assert!(APP_JS.contains("/api/services"));
        assert!(STYLE_CSS.contains("--accent"));
        assert!(APP_JS.contains("MediaSource"));
    }

    #[test]
    fn state_reports_base_url_and_paths() {
        let config = Config::default();
        let state = ServerState::new(
            config.clone(),
            ChannelDatabase::default(),
            PathBuf::from("/tmp/config.json"),
        );
        assert_eq!(state.base_url(), "http://127.0.0.1:8230");
        assert_eq!(state.database.lock().unwrap().services.len(), 0);
        assert!(config.timers_path().ends_with("timers.json"));
        assert!(config.recordings_dir().ends_with("recordings"));
    }

    #[test]
    fn services_json_marks_favorites() {
        let mut database = ChannelDatabase::default();
        let mut service = sample_service();
        database.services.push(service.clone());
        service.id = 2;
        service.name = "versteckt".to_string();
        service.hidden = true;
        database.services.push(service);
        let visible = services_json(&database, true);
        assert_eq!(visible["services"].as_array().unwrap().len(), 1);
        let all = services_json(&database, false);
        assert_eq!(all["services"].as_array().unwrap().len(), 2);
        assert_eq!(all["services"][0]["favorite"], true);
    }
}
