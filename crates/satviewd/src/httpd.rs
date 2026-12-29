use crate::backend;
use crate::config::Config;
use crate::doctor;
use crate::player;
use crate::timers::{TimerStatus, TimerStore};
use sat_core::channels::ChannelDatabase;
use sat_core::error::{Error, Result};
use sat_core::scan::ScanOptions;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const INDEX_HTML: &str = include_str!("../webui/index.html");
pub const APP_JS: &str = include_str!("../webui/app.js");
pub const STYLE_CSS: &str = include_str!("../webui/style.css");
const MAX_BODY: usize = 256 * 1024;

pub struct ServerState {
    pub config: Mutex<Config>,
    pub config_path: PathBuf,
    pub database: Mutex<ChannelDatabase>,
    pub streaming: Mutex<()>,
    pub recording: Mutex<Option<u32>>,
}

impl ServerState {
    pub fn new(config: Config, database: ChannelDatabase, config_path: PathBuf) -> Self {
        ServerState {
            config: Mutex::new(config),
            config_path,
            database: Mutex::new(database),
            streaming: Mutex::new(()),
            recording: Mutex::new(None),
        }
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
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header)? == 0 {
            break;
        }
        if header.trim().is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':') {
            if name.trim().eq_ignore_ascii_case("content-length") {
                content_length = value.trim().parse().unwrap_or(0);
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
    }))
}

fn handle(state: &Arc<ServerState>, mut stream: TcpStream) -> Result<()> {
    stream.set_nodelay(true).ok();
    let Some(request) = read_request(&mut stream)? else {
        return Ok(());
    };
    let method = request.method.as_str();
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
            let mode = query_param(&request.query, "mode").unwrap_or_else(|| "stored".to_string());
            let config = state.config();
            let mut database = state.database.lock().unwrap();
            let transponders = match mode.as_str() {
                "config" => config.transponders.clone(),
                _ => backend::scan_sources(&config, &database),
            };
            let report = backend::scan(
                &config,
                &transponders,
                &ScanOptions::default(),
                &mut database,
            );
            let _ = database.save(&config.database_path());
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
                            let guard = state.streaming.try_lock();
                            if guard.is_err() {
                                return send_json(
                                    &mut stream,
                                    409,
                                    &json!({ "ok": false, "error": "Tuner ist belegt (Wiedergabe oder Aufnahme läuft)" }),
                                );
                            }
                            match backend::epg_for(&config, &service) {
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
                            "file": timer.file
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
                let config = state.config();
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
                let path = config.timers_path();
                let mut store = TimerStore::load(&path).unwrap_or_default();
                let timer = store.add(id, &service.display_name(), start, duration);
                let timer_id = timer.id;
                if let Err(error) = store.save(&path) {
                    return send_json(
                        &mut stream,
                        500,
                        &json!({ "ok": false, "error": error.to_string() }),
                    );
                }
                send_json(
                    &mut stream,
                    200,
                    &json!({ "ok": true, "timer_id": timer_id }),
                )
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
            let path = state.config().timers_path();
            let mut store = TimerStore::load(&path).unwrap_or_default();
            let removed = store.remove(timer_id);
            let _ = store.save(&path);
            send_json(&mut stream, 200, &json!({ "ok": removed }))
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
            if state.recording.lock().unwrap().is_some() {
                return send_json(
                    &mut stream,
                    409,
                    &json!({ "ok": false, "error": "Es läuft bereits eine Aufnahme" }),
                );
            }
            let config = state.config();
            let name = format!(
                "{}-{}.ts",
                backend::sanitize(&service.display_name()),
                sat_core::scan::now()
            );
            let path = config.recordings_dir().join(&name);
            let state_clone = Arc::clone(state);
            *state_clone.recording.lock().unwrap() = Some(0);
            let log_name = name.clone();
            std::thread::spawn(move || {
                let result = backend::record_service(&config, &service, &path, seconds);
                *state_clone.recording.lock().unwrap() = None;
                match result {
                    Ok(summary) => {
                        println!("Aufnahme beendet: {log_name} ({} Bytes)", summary.bytes)
                    }
                    Err(error) => eprintln!("Aufnahme fehlgeschlagen: {error}"),
                }
            });
            send_json(&mut stream, 200, &json!({ "ok": true, "file": name }))
        }
        "/api/recordings" => {
            let config = state.config();
            let directory = config.recordings_dir();
            let mut files: Vec<Value> = Vec::new();
            if let Ok(entries) = std::fs::read_dir(&directory) {
                for entry in entries.flatten() {
                    let metadata = entry.metadata().ok();
                    files.push(json!({
                        "name": entry.file_name().to_string_lossy(),
                        "size": metadata.as_ref().map(|meta| meta.len()).unwrap_or(0)
                    }));
                }
            }
            send_json(&mut stream, 200, &json!({ "recordings": files }))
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

fn stream_ts(state: &Arc<ServerState>, stream: &mut TcpStream, id: u32) -> Result<()> {
    let service = {
        let database = state.database.lock().unwrap();
        database.by_id(id).cloned()
    };
    let Some(service) = service else {
        return send_text(stream, 404, "Sender unbekannt");
    };
    let guard = match state.streaming.try_lock() {
        Ok(guard) => guard,
        Err(_) => {
            return send_text(
                stream,
                503,
                "Es läuft bereits eine Wiedergabe oder Aufnahme. Die TBS5580 liefert pro Tuner einen Transportstrom.",
            )
        }
    };
    let config = state.config();
    let mut started = false;
    let mut failure = None;
    let result = backend::stream_service(&config, &service, &mut |chunk| {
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
    let guard = match state.streaming.try_lock() {
        Ok(guard) => guard,
        Err(_) => {
            return send_text(
                stream,
                503,
                "Es läuft bereits eine Wiedergabe oder Aufnahme. Die TBS5580 liefert pro Tuner einen Transportstrom.",
            )
        }
    };
    let config = state.config();
    let mut started = false;
    let mut failure = None;
    let result = backend::stream_mse(&config, &service, &mut |chunk| {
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
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(15));
        if state.recording.lock().unwrap().is_some() {
            continue;
        }
        let config = state.config();
        let path = config.timers_path();
        let Ok(mut store) = TimerStore::load(&path) else {
            continue;
        };
        let due = store.due(sat_core::scan::now());
        let Some(timer) = due.first().cloned() else {
            continue;
        };
        let service = {
            let database = state.database.lock().unwrap();
            database.by_id(timer.service_id).cloned()
        };
        let Some(service) = service else {
            if let Some(entry) = store.get_mut(timer.id) {
                entry.status = TimerStatus::Failed;
                entry.note = Some("Sender unbekannt".to_string());
            }
            let _ = store.save(&path);
            continue;
        };
        let name = format!(
            "{}-{}.ts",
            backend::sanitize(&service.display_name()),
            timer.start_unix
        );
        let file_path = config.recordings_dir().join(&name);
        if let Some(entry) = store.get_mut(timer.id) {
            entry.status = TimerStatus::Running;
            entry.file = Some(name.clone());
        }
        let _ = store.save(&path);
        *state.recording.lock().unwrap() = Some(timer.id);
        let state_clone = Arc::clone(&state);
        std::thread::spawn(move || {
            let result =
                backend::record_service(&config, &service, &file_path, timer.duration_seconds);
            if let Ok(mut store) = TimerStore::load(&state_clone.config().timers_path()) {
                if let Some(entry) = store.get_mut(timer.id) {
                    match &result {
                        Ok(_) => entry.status = TimerStatus::Done,
                        Err(error) => {
                            entry.status = TimerStatus::Failed;
                            entry.note = Some(error.to_string());
                        }
                    }
                }
                let _ = store.save(&state_clone.config().timers_path());
            }
            *state_clone.recording.lock().unwrap() = None;
            if let Err(error) = result {
                eprintln!("Timer-Aufnahme fehlgeschlagen: {error}");
            }
        });
    });
}

fn status_json(state: &Arc<ServerState>) -> Value {
    let config = state.config();
    let adapters = backend::probe(&config).unwrap_or_default();
    let cam = backend::ci_slots(&config).unwrap_or_default();
    let lock = backend::measure(&config).ok();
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
        "streaming": state.streaming.try_lock().is_err(),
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
        let mut service = sat_core::model::Service {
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
        };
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
