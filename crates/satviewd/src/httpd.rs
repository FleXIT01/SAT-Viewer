use crate::backend;
use crate::config::Config;
use crate::player;
use sat_core::channels::ChannelDatabase;
use sat_core::error::{Error, Result};
use sat_core::scan::ScanOptions;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

pub const INDEX_HTML: &str = include_str!("../webui/index.html");
pub const APP_JS: &str = include_str!("../webui/app.js");
pub const STYLE_CSS: &str = include_str!("../webui/style.css");

pub struct ServerState {
    pub config: Config,
    pub database: Mutex<ChannelDatabase>,
    pub streaming: Mutex<()>,
}

impl ServerState {
    pub fn new(config: Config, database: ChannelDatabase) -> Self {
        ServerState {
            config,
            database: Mutex::new(database),
            streaming: Mutex::new(()),
        }
    }

    pub fn base_url(&self) -> String {
        format!("http://{}:{}", self.config.http.bind, self.config.http.port)
    }
}

pub fn serve(state: Arc<ServerState>) -> Result<()> {
    let address = format!("{}:{}", state.config.http.bind, state.config.http.port);
    let listener = TcpListener::bind(&address)
        .map_err(|err| Error::Io(std::io::Error::new(err.kind(), format!("{address}: {err}"))))?;
    println!("SAT-Viewer-Daemon läuft auf http://{address}");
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

fn handle(state: &Arc<ServerState>, mut stream: TcpStream) -> Result<()> {
    stream.set_nodelay(true).ok();
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line)? == 0 {
        return Ok(());
    }
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header)? == 0 {
            break;
        }
        if header.trim().is_empty() {
            break;
        }
    }
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or_default().to_string();
    let target = parts.next().unwrap_or("/").to_string();
    let (path, query) = match target.split_once('?') {
        Some((path, query)) => (path.to_string(), query.to_string()),
        None => (target.clone(), String::new()),
    };
    if method != "GET" {
        return send_text(&mut stream, 405, "Nur GET wird unterstützt");
    }
    match path.as_str() {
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
        "/api/status" => send_json(&mut stream, &status_json(state)),
        "/api/services" => {
            let database = state.database.lock().unwrap();
            send_json(&mut stream, &services_json(&database))
        }
        "/api/scan" => {
            let mode = query_param(&query, "mode").unwrap_or_else(|| "stored".to_string());
            let mut database = state.database.lock().unwrap();
            let transponders = match mode.as_str() {
                "config" => state.config.transponders.clone(),
                _ => backend::scan_sources(&state.config, &database),
            };
            let report = backend::scan(
                &state.config,
                &transponders,
                &ScanOptions::default(),
                &mut database,
            );
            let _ = database.save(&state.config.database_path());
            send_json(&mut stream, &json!({ "ok": true, "report": report }))
        }
        "/api/play" => {
            match query_param(&query, "id").and_then(|value| value.parse::<u32>().ok()) {
                Some(id) => {
                    let service = {
                        let database = state.database.lock().unwrap();
                        database.by_id(id).cloned()
                    };
                    match service {
                        Some(service) => {
                            let url = format!("{}/stream/{id}", state.base_url());
                            match player::launch(&state.config, &url, Some(service.service_id)) {
                                Ok((program, mut child)) => {
                                    std::thread::spawn(move || {
                                        let _ = child.wait();
                                    });
                                    send_json(
                                        &mut stream,
                                        &json!({ "ok": true, "player": program, "url": url }),
                                    )
                                }
                                Err(error) => send_json(
                                    &mut stream,
                                    &json!({ "ok": false, "error": error.to_string(), "url": url }),
                                ),
                            }
                        }
                        None => send_json(
                            &mut stream,
                            &json!({ "ok": false, "error": "Sender unbekannt" }),
                        ),
                    }
                }
                None => send_text(&mut stream, 400, "Parameter id fehlt"),
            }
        }
        other if other.starts_with("/stream/") => {
            let id = other.trim_start_matches("/stream/").parse::<u32>().ok();
            match id {
                Some(id) => stream_service(state, &mut stream, id),
                None => send_text(&mut stream, 400, "Ungültige Sender-ID"),
            }
        }
        _ => send_text(&mut stream, 404, "Nicht gefunden"),
    }
}

fn stream_service(state: &Arc<ServerState>, stream: &mut TcpStream, id: u32) -> Result<()> {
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
                "Es läuft bereits eine Wiedergabe. Die TBS5580 kann pro Tuner nur einen Transportstrom liefern.",
            )
        }
    };
    stream.write_all(
        b"HTTP/1.1 200 OK\r\nContent-Type: video/mp2t\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
    )?;
    let result = backend::stream_service(&state.config, &service, &mut |chunk| match stream
        .write_all(chunk)
    {
        Ok(()) => Ok(true),
        Err(_) => Ok(false),
    });
    drop(guard);
    match result {
        Ok(_) => Ok(()),
        Err(error) => {
            eprintln!("Stream für {} abgebrochen: {error}", service.display_name());
            Ok(())
        }
    }
}

fn status_json(state: &Arc<ServerState>) -> Value {
    let adapters = backend::probe(&state.config).unwrap_or_default();
    let cam = backend::ci_slots(&state.config).unwrap_or_default();
    let lock = backend::measure(&state.config).ok();
    let player = player::detect_player(&state.config);
    let database = state.database.lock().unwrap();
    json!({
        "platform": backend::platform(),
        "adapters": adapters,
        "cam": cam,
        "lock": lock,
        "player": player,
        "services": database.services.len(),
        "updated_unix": database.updated_unix,
        "config": {
            "adapter": state.config.adapter,
            "frontend": state.config.frontend,
            "database": state.config.database_path().display().to_string(),
        }
    })
}

fn services_json(database: &ChannelDatabase) -> Value {
    let services: Vec<Value> = database
        .sorted()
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
                "transponder": service.transponder.describe(),
                "frequency_hz": service.transponder.frequency_hz,
                "polarization": service.transponder.polarization.name(),
                "streams": service.streams,
                "last_seen_unix": service.last_seen_unix
            })
        })
        .collect();
    json!({ "services": services })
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

fn send_json(stream: &mut TcpStream, value: &Value) -> Result<()> {
    let body = serde_json::to_string(value)?;
    send_bytes(
        stream,
        200,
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
        503 => "Service Unavailable",
        _ => "OK",
    }
}

pub fn query_param(query: &str, key: &str) -> Option<String> {
    for pair in query.split('&') {
        let (name, value) = pair.split_once('=')?;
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
        assert_eq!(status_text(503), "Service Unavailable");
    }

    #[test]
    fn embedded_webui_assets_are_present() {
        assert!(INDEX_HTML.contains("SAT-Viewer"));
        assert!(APP_JS.contains("/api/services"));
        assert!(STYLE_CSS.contains("--accent"));
    }

    #[test]
    fn state_reports_base_url_and_counts() {
        let config = Config::default();
        let state = ServerState::new(config, ChannelDatabase::default());
        assert_eq!(state.base_url(), "http://127.0.0.1:8230");
        assert_eq!(state.database.lock().unwrap().services.len(), 0);
    }
}
