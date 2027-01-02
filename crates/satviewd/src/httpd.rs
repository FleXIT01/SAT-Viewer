use crate::backend;
use crate::config::{Config, RecordingFormat};
use crate::conversion::{self, Job, Queue};
use crate::doctor;
use crate::epg::{self, EpgStore};
use crate::lan;
use crate::library::{Info, Library};
use crate::playback::{self, Playback, StartAt};
use crate::player;
use crate::timers::{Broadcast, Repeat, Series, Timer, TimerStatus, TimerStore};
use crate::timeshift::{self, Timeshift};
use sat_core::channels::ChannelDatabase;
use sat_core::error::{Error, Result};
use sat_core::model::{Service, Transponder};
use sat_core::scan::{EpgEntry, ScanOptions};
use sat_core::ts::StreamCheck;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::{IpAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub const INDEX_HTML: &str = include_str!("../webui/index.html");
pub const APP_JS: &str = include_str!("../webui/app.js");
pub const GUIDE_JS: &str = include_str!("../webui/guide.js");
pub const CUT_JS: &str = include_str!("../webui/cut.js");
pub const TEXT_JS: &str = include_str!("../webui/text.js");
pub const TRACKS_JS: &str = include_str!("../webui/tracks.js");
pub const PICTURE_JS: &str = include_str!("../webui/picture.js");
pub const PICTURES_JS: &str = include_str!("../webui/pictures.js");
pub const REMINDERS_JS: &str = include_str!("../webui/reminders.js");
pub const DEVICES_JS: &str = include_str!("../webui/devices.js");
pub const RECORDINGS_JS: &str = include_str!("../webui/recordings.js");
pub const UPDATE_JS: &str = include_str!("../webui/update.js");
pub const CHANNELS_JS: &str = include_str!("../webui/channels.js");
pub const STYLE_CSS: &str = include_str!("../webui/style.css");
const MAX_BODY: usize = 256 * 1024;

pub struct ServerState {
    pub config: Mutex<Config>,
    pub config_path: PathBuf,
    pub database: Mutex<ChannelDatabase>,
    tuner: Mutex<TunerUse>,
    last_use: Mutex<Instant>,
    /// Number of background tasks that try to hold or hold the tuner.
    background: AtomicUsize,
    /// Number of user requests waiting for a background task to stop.
    wanted: AtomicUsize,
    /// Adapter and CI state from the last time the tuner was free.
    hardware: Mutex<Option<(Instant, Value)>>,
    epg: Mutex<EpgStore>,
    epg_running: AtomicBool,
    /// The user asked for the whole guide, so do not wait for an idle tuner.
    epg_requested: AtomicBool,
    /// Transponder whose programme the user wants to see next.
    epg_next: Mutex<Option<Transponder>>,
    /// Progress of the running scan for the user interface.
    scan: Mutex<Option<Value>>,
    stop_scan: AtomicBool,
    shutting_down: AtomicBool,
    recordings: Mutex<Vec<Recording>>,
    /// Plans of the running recordings that have no timer.
    manual: Mutex<Vec<ManualRecording>>,
    /// Why the last recording ended early.
    recording_problem: Mutex<Option<String>>,
    conversions: Queue,
    library: Library,
    timeshift: Mutex<Option<Arc<Timeshift>>>,
    /// A due timer needs the tuner. Live streams and scans give way.
    timer_waiting: AtomicBool,
    attempts: Mutex<lan::Attempts>,
    /// Address for other devices, or why there is none. The start script sends it.
    lan_state: Mutex<(Option<String>, Option<String>)>,
    /// Timers that record or wait for the tuner.
    active_timers: Mutex<HashSet<u32>>,
    /// Held while timers.json is read, changed and written.
    timers: Mutex<()>,
}

#[derive(Debug, Clone, Serialize)]
struct Recording {
    /// Id of the running timer, 0 for a manual recording.
    timer_id: u32,
    service_id: u32,
    channel: String,
    file: String,
    since_unix: u64,
    until_unix: u64,
    #[serde(skip)]
    stop: Arc<AtomicBool>,
}

/// Saved while it runs.
#[derive(Debug, Clone, Serialize, serde::Deserialize)]
struct ManualRecording {
    service_id: u32,
    title: String,
    text: String,
    end_unix: u64,
}

/// Lets others see the recording as long as it runs.
struct RecordingGuard<'a> {
    state: &'a ServerState,
    file: String,
}

impl Drop for RecordingGuard<'_> {
    fn drop(&mut self) {
        let mut recordings = self.state.recordings.lock().unwrap();
        recordings.retain(|recording| recording.file != self.file);
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Tuned {
    transponder: String,
    since: Instant,
}

/// Who uses the tuner. Streams of one transponder share it, everything else
/// needs it alone.
#[derive(Default)]
struct TunerUse {
    users: usize,
    transponder: Option<Transponder>,
    since: Option<Instant>,
}

impl TunerUse {
    fn fits(&self, service: Option<&Service>) -> bool {
        match (&self.transponder, service) {
            _ if self.users == 0 => true,
            (Some(transponder), Some(service)) => transponder.is_near(&service.transponder),
            _ => false,
        }
    }
}

struct TunerGuard<'a> {
    state: &'a ServerState,
}

impl Drop for TunerGuard<'_> {
    fn drop(&mut self) {
        let mut tuner = self.state.tuner.lock().unwrap();
        tuner.users -= 1;
        if tuner.users == 0 {
            *tuner = TunerUse::default();
        }
    }
}

/// Use of the tuner that ends as soon as somebody else needs it.
struct BackgroundGuard<'a> {
    state: &'a ServerState,
    tuner: Option<TunerGuard<'a>>,
}

impl Drop for BackgroundGuard<'_> {
    fn drop(&mut self) {
        // Free the tuner first. Waiting requests give up when no task is left.
        self.tuner = None;
        self.state.background.fetch_sub(1, Ordering::SeqCst);
    }
}

impl ServerState {
    pub fn new(config: Config, database: ChannelDatabase, config_path: PathBuf) -> Self {
        let epg = EpgStore::load(&config.epg_path());
        let library = Library::load(config.library_path());
        let conversions = Queue::load(config.conversions_path());
        ServerState {
            config: Mutex::new(config),
            config_path,
            database: Mutex::new(database),
            tuner: Mutex::default(),
            last_use: Mutex::new(Instant::now()),
            background: AtomicUsize::new(0),
            wanted: AtomicUsize::new(0),
            hardware: Mutex::new(None),
            epg: Mutex::new(epg),
            epg_running: AtomicBool::new(false),
            epg_requested: AtomicBool::new(false),
            epg_next: Mutex::new(None),
            scan: Mutex::new(None),
            stop_scan: AtomicBool::new(false),
            shutting_down: AtomicBool::new(false),
            recordings: Mutex::default(),
            manual: Mutex::default(),
            active_timers: Mutex::default(),
            attempts: Mutex::default(),
            lan_state: Mutex::default(),
            recording_problem: Mutex::new(None),
            conversions,
            library,
            timeshift: Mutex::new(None),
            timer_waiting: AtomicBool::new(false),
            timers: Mutex::new(()),
        }
    }

    fn lock_tuner(&self, service: Option<&Service>) -> Option<TunerGuard<'_>> {
        let mut tuner = self.tuner.lock().unwrap();
        if !tuner.fits(service) {
            return None;
        }
        if tuner.users == 0 {
            tuner.transponder = service.map(|service| service.transponder.clone());
            tuner.since = Some(Instant::now());
        }
        tuner.users += 1;
        Some(TunerGuard { state: self })
    }

    /// Whether the service can be received without disturbing anyone.
    fn fits(&self, service: Option<&Service>) -> bool {
        self.tuner.lock().unwrap().fits(service)
    }

    /// The transponder in use, so that its EPG can be read meanwhile.
    fn tuned(&self) -> Option<Tuned> {
        let tuner = self.tuner.lock().unwrap();
        Some(Tuned {
            transponder: tuner.transponder.as_ref()?.key(),
            since: tuner.since?,
        })
    }

    /// Like `lock_tuner`, but leaves the tuner to a due timer and waits for
    /// background tasks to give way.
    fn use_tuner(&self, service: Option<&Service>) -> Option<TunerGuard<'_>> {
        if !self.fits(service) {
            if !self.recordings.lock().unwrap().is_empty() {
                return None;
            }
            self.stop_timeshift();
        }
        self.take_tuner(service)
    }

    fn stop_timeshift(&self) {
        let running = self.timeshift.lock().unwrap().take();
        let Some(running) = running else {
            return;
        };
        running.stop();
        let deadline = Instant::now() + Duration::from_secs(8);
        while !running.is_finished() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn take_tuner(&self, service: Option<&Service>) -> Option<TunerGuard<'_>> {
        self.wanted.fetch_add(1, Ordering::SeqCst);
        let deadline = Instant::now() + Duration::from_secs(8);
        let guard = loop {
            if self.timer_waiting() || self.shutting_down() {
                break None;
            }
            // Read the count first: a task frees the tuner before it is counted out.
            let background = self.background.load(Ordering::SeqCst) > 0;
            let guard = self.lock_tuner(service);
            if guard.is_some() || !background || Instant::now() >= deadline {
                break guard;
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        self.wanted.fetch_sub(1, Ordering::SeqCst);
        *self.last_use.lock().unwrap() = Instant::now();
        guard
    }

    fn use_in_background(&self) -> Option<BackgroundGuard<'_>> {
        self.background.fetch_add(1, Ordering::SeqCst);
        let mut guard = BackgroundGuard {
            state: self,
            tuner: None,
        };
        if self.must_give_way() {
            return None;
        }
        guard.tuner = self.lock_tuner(None);
        guard.tuner.is_some().then_some(guard)
    }

    fn must_give_way(&self) -> bool {
        self.wanted.load(Ordering::SeqCst) > 0 || self.timer_waiting() || self.shutting_down()
    }

    fn shutting_down(&self) -> bool {
        self.shutting_down.load(Ordering::SeqCst)
    }

    /// Whether a stream, a recording or a scan holds the tuner.
    fn is_busy(&self) -> bool {
        self.tuner.lock().unwrap().users > 0 && self.background.load(Ordering::SeqCst) == 0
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

    fn announce_recording(
        &self,
        timer_id: u32,
        service: &Service,
        file: &str,
        seconds: u64,
        stop: &Arc<AtomicBool>,
    ) -> RecordingGuard<'_> {
        *self.recording_problem.lock().unwrap() = None;
        self.recordings.lock().unwrap().push(Recording {
            timer_id,
            service_id: service.id,
            channel: service.display_name(),
            file: file.to_string(),
            since_unix: sat_core::scan::now(),
            until_unix: sat_core::scan::now() + seconds,
            stop: Arc::clone(stop),
        });
        RecordingGuard {
            state: self,
            file: file.to_string(),
        }
    }

    /// Lets the chosen recordings end and returns their files.
    fn stop_recordings(&self, choose: impl Fn(&Recording) -> bool) -> Vec<String> {
        let recordings = self.recordings.lock().unwrap();
        recordings
            .iter()
            .filter(|recording| choose(recording))
            .map(|recording| {
                recording.stop.store(true, Ordering::Relaxed);
                recording.file.clone()
            })
            .collect()
    }

    /// Changes the plans of manual recordings, which survive a restart.
    fn change_manual(&self, change: impl FnOnce(&mut Vec<ManualRecording>)) {
        let mut plans = self.manual.lock().unwrap();
        change(&mut plans);
        let path = self.config().manual_recording_path();
        let saved = if plans.is_empty() {
            std::fs::remove_file(path).ok();
            Ok(())
        } else {
            sat_core::channels::save_json(&path, &*plans)
        };
        if let Err(error) = saved {
            eprintln!("Aufnahme nicht vorgemerkt: {error}");
        }
    }

    fn check_space(&self) -> Result<()> {
        let directory = self.config().recordings_dir();
        std::fs::create_dir_all(&directory)?;
        // Leave room for a few minutes at least.
        match backend::free_bytes(&directory) {
            Some(free) if free < 2 * backend::MIN_FREE_BYTES => {
                Err(Error::Unsupported(backend::DISK_FULL.into()))
            }
            _ => Ok(()),
        }
    }

    /// The event that is on air.
    fn current_event(&self, service: &Service) -> Option<EpgEntry> {
        let now = sat_core::scan::now() as i64;
        let epg = self.epg.lock().unwrap();
        epg.events(service, now, now + 1).first().copied().cloned()
    }

    /// Records while the caller holds the tuner.
    fn record(
        &self,
        service: &Service,
        name: &str,
        seconds: u64,
        info: Info,
        stop: &AtomicBool,
    ) -> Result<u64> {
        self.check_space()?;
        let config = self.config();
        let path = config.recordings_dir().join(name);
        self.library.change(name, |entry| *entry = info)?;
        let mut check = StreamCheck::default();
        let result = backend::record_service(
            &config,
            service,
            &path,
            seconds,
            &|| stop.load(Ordering::Relaxed) || self.shutting_down(),
            &mut check,
        );
        if !path.exists() {
            self.library.remove(name)?;
            return result.map(|summary| summary.bytes);
        }
        self.library.change(name, |entry| {
            entry.disturbed_seconds = Some(check.disturbed_seconds);
            entry.scrambled_seconds = check.scrambled_seconds;
        })?;
        if config.recording.format == RecordingFormat::Mp4 {
            self.conversions.add(Job {
                file: name.to_string(),
                keep_original: false,
                parts: Vec::new(),
            })?;
        }
        result.map(|summary| summary.bytes)
    }

    /// Records until the time is over or the user stops. After an interruption
    /// it goes on in a new file.
    fn record_manually(
        &self,
        service: &Service,
        plan: &ManualRecording,
        mut name: String,
        stop: &Arc<AtomicBool>,
    ) {
        let now = sat_core::scan::now;
        let mut interruptions = 0;
        loop {
            let left = plan.end_unix.saturating_sub(now()).max(1);
            let recording = self.announce_recording(0, service, &name, left, stop);
            let info = Info {
                title: plan.title.clone(),
                channel: service.display_name(),
                text: plan.text.clone(),
                ..Info::default()
            };
            let result = self.record(service, &name, left, info, stop);
            if self.shutting_down() {
                // The next start records the rest, if it comes in time.
                return;
            }
            let received = self.config().recordings_dir().join(&name).exists();
            let problem = match result {
                Ok(bytes) => {
                    println!("Aufnahme beendet: {name} ({bytes} Bytes)");
                    break;
                }
                Err(error) => error.to_string(),
            };
            eprintln!("Aufnahme unterbrochen: {problem}");
            interruptions += u32::from(received);
            // Without any reception at the start, trying again is no use.
            let give_up = interruptions == 0
                || interruptions > MAX_INTERRUPTIONS
                || self.check_space().is_err();
            if !give_up {
                std::thread::sleep(Duration::from_secs(3));
            }
            if give_up
                || stop.load(Ordering::Relaxed)
                || self.shutting_down()
                || now() >= plan.end_unix
            {
                let problem = format!("{}: {problem}", service.display_name());
                *self.recording_problem.lock().unwrap() = Some(problem);
                break;
            }
            name = recording_file_name(&plan.title, service);
            drop(recording);
        }
        self.change_manual(|plans| plans.retain(|known| known.service_id != plan.service_id));
    }

    fn running_recordings(&self) -> Vec<Recording> {
        self.recordings.lock().unwrap().clone()
    }

    fn is_recording_to(&self, file: &str) -> bool {
        let recordings = self.recordings.lock().unwrap();
        recordings.iter().any(|recording| recording.file == file)
    }

    /// Tells the user what keeps the tuner on another frequency.
    fn occupied_message(&self) -> String {
        let channels: Vec<String> = self
            .running_recordings()
            .into_iter()
            .map(|recording| recording.channel)
            .collect();
        if channels.is_empty() {
            return "Der Tuner ist noch belegt. Beende die laufende Wiedergabe oder Aufnahme."
                .into();
        }
        format!(
            "Es läuft eine Aufnahme von {}. So lange gehen nur Sender derselben Frequenz und fertige Aufnahmen.",
            channels.join(", ")
        )
    }

    /// Tells whether two channels can be recorded at the same time.
    fn fit_together(&self) -> impl Fn(u32, u32) -> bool {
        let database = self.database.lock().unwrap();
        let transponders: HashMap<u32, Transponder> = database
            .services
            .iter()
            .map(|service| (service.id, service.transponder.clone()))
            .collect();
        move |first, second| match (transponders.get(&first), transponders.get(&second)) {
            (Some(first), Some(second)) => first.is_near(second),
            _ => false,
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
    host: Option<String>,
    origin: Option<String>,
    fetch_site: Option<String>,
    /// Requested part of a file.
    range: Option<String>,
    cookie: Option<String>,
    /// Set by the start script for other devices at home.
    from_lan: bool,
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
/// Checks a request from another device. Answers it if it must not go on.
fn admit(state: &ServerState, stream: &mut TcpStream, request: &Request) -> Result<bool> {
    let lan = state.config().lan;
    if !lan.enabled {
        send_text(stream, 403, "Der Zugriff im Heimnetz ist ausgeschaltet.")?;
        return Ok(false);
    }
    if request.path == "/style.css" {
        return Ok(true);
    }
    let login = |stream: &mut TcpStream, problem: &str| {
        let page = lan::LOGIN_HTML.replace("<!--problem-->", problem);
        send_bytes(stream, 200, "text/html; charset=utf-8", page.as_bytes())
    };
    if request.path == "/login" && request.method == "POST" {
        let blocked = state.attempts.lock().unwrap().blocked();
        if blocked {
            login(stream, "Zu viele Versuche. Warte zehn Minuten.")?;
        } else if lan.accepts(&query_param(&request.body, "code").unwrap_or_default()) {
            write!(
                stream,
                "HTTP/1.1 303 See Other\r\nLocation: /\r\nSet-Cookie: satviewer={}; Path=/; Max-Age=31536000; HttpOnly; SameSite=Strict\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                lan.token
            )?;
        } else {
            state.attempts.lock().unwrap().fail();
            login(stream, "Der Code stimmt nicht.")?;
        }
        return Ok(false);
    }
    if !lan.knows(request.cookie.as_deref()) {
        if matches!(request.path.as_str(), "/" | "/login") {
            login(stream, "")?;
        } else {
            send_text(stream, 401, "Nicht angemeldet")?;
        }
        return Ok(false);
    }
    if asset(&request.path).is_none() && !lan::allowed(&request.method, &request.path) {
        send_text(stream, 403, "Das geht nur am PC.")?;
        return Ok(false);
    }
    Ok(true)
}

/// Serves TVs, which know neither code nor cookie.
fn serve_tv(
    state: &Arc<ServerState>,
    stream: &mut TcpStream,
    request: &Request,
    name: &str,
) -> Result<()> {
    let config = state.config();
    if !(config.lan.enabled && config.lan.dlna) {
        return send_text(
            stream,
            403,
            "Die Wiedergabe am Fernseher ist ausgeschaltet.",
        );
    }
    let host = request.host.as_deref().unwrap_or_default();
    if request.origin.is_some() || !is_local_host(host, &config.http.bind) {
        return send_text(stream, 403, "Zugriff von einer Webseite abgelehnt");
    }
    const XML: &str = "text/xml; charset=\"utf-8\"";
    if let Some(file) = name.strip_prefix("file/").map(percent_decode) {
        let path = config.recordings_dir().join(&file);
        let length = path.symlink_metadata().ok().filter(|data| data.is_file());
        let (Some(data), true) = (length, recording_name(&file)) else {
            return send_text(stream, 404, "Aufnahme nicht gefunden");
        };
        let only_head = request.method == "HEAD";
        return send_file(
            stream,
            &path,
            data.len(),
            request.range.as_deref(),
            only_head,
        );
    }
    if let Some(id) = name.strip_prefix("live/").and_then(|id| id.parse().ok()) {
        if request.method == "HEAD" {
            return send_bytes(stream, 200, "video/mpeg", b"");
        }
        return stream_ts(state, stream, id);
    }
    if name == "device.xml" {
        return send_bytes(stream, 200, XML, lan::device_xml(&config.lan.id).as_bytes());
    }
    if let Some(text) = name.strip_suffix(".xml").and_then(lan::service_xml) {
        return send_bytes(stream, 200, XML, text.as_bytes());
    }
    let list = |folder: &str| tv_folder(state, &config, host, folder);
    match (request.method.as_str(), name) {
        ("POST", "control") => match lan::control(&request.body, &list) {
            Some(answer) => send_bytes(stream, 200, XML, answer.as_bytes()),
            None => send_text(stream, 500, "Unbekannte Anfrage"),
        },
        _ => send_text(stream, 404, "Nicht gefunden"),
    }
}

fn tv_folder(
    state: &ServerState,
    config: &Config,
    host: &str,
    folder: &str,
) -> Option<Vec<lan::Entry>> {
    let folder_entry = |id: &str, title: &str| lan::Entry {
        id: id.into(),
        title: title.into(),
        media: None,
    };
    match folder {
        "0" => Some(vec![
            folder_entry("aufnahmen", "Aufnahmen"),
            folder_entry("sender", "Sender"),
        ]),
        "aufnahmen" => {
            let directory = config.recordings_dir();
            let mut files: Vec<(std::time::SystemTime, lan::Entry)> = std::fs::read_dir(&directory)
                .ok()?
                .flatten()
                .filter_map(|entry| {
                    let name = entry.file_name().into_string().ok()?;
                    let data = entry.path().symlink_metadata().ok()?;
                    if !data.is_file() || !recording_name(&name) {
                        return None;
                    }
                    let info = state.library.get(&name);
                    let title = match info.title.as_str() {
                        "" => name.rsplit_once('.')?.0.to_string(),
                        title => title.to_string(),
                    };
                    let media = lan::Media {
                        address: format!("http://{host}/dlna/file/{}", lan::encode(&name)),
                        mime: if name.ends_with(".mp4") {
                            "video/mp4"
                        } else {
                            "video/mpeg"
                        },
                        size: Some(data.len()),
                        seconds: playback::duration(&entry.path()),
                    };
                    let entry = lan::Entry {
                        id: format!("datei:{name}"),
                        title,
                        media: Some(media),
                    };
                    Some((data.modified().ok()?, entry))
                })
                .collect();
            files.sort_by_key(|(time, _)| std::cmp::Reverse(*time));
            Some(files.into_iter().map(|(_, entry)| entry).collect())
        }
        "sender" => {
            let database = state.database.lock().unwrap();
            let channels = database.visible().into_iter();
            let channels = channels.filter(|service| service.video_pid().is_some());
            Some(
                channels
                    .map(|service| lan::Entry {
                        id: format!("sender:{}", service.id),
                        title: service.display_name(),
                        media: Some(lan::Media {
                            address: format!("http://{host}/dlna/live/{}", service.id),
                            mime: "video/mpeg",
                            size: None,
                            seconds: None,
                        }),
                    })
                    .collect(),
            )
        }
        _ => None,
    }
}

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
    spawn_epg_worker(Arc::clone(&state));
    spawn_conversion_worker(Arc::clone(&state));
    resume_manual_recordings(&state);
    spawn_box_watch(Arc::clone(&state));
    timeshift::clear(&state.config().timeshift_dir()).ok();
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
    let (mut host, mut origin, mut fetch_site, mut range) = (None, None, None, None);
    let (mut cookie, mut from_lan) = (None, false);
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
                "cookie" => cookie = Some(value.to_string()),
                "x-satviewer-lan" => from_lan = true,
                "range" => range = Some(value.to_ascii_lowercase()),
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
        range,
        cookie,
        from_lan,
    }))
}

/// A file of the web interface with its media type.
fn asset(path: &str) -> Option<(&'static str, &'static str)> {
    let script = match path {
        "/" | "/index.html" => return Some(("text/html; charset=utf-8", INDEX_HTML)),
        "/style.css" => return Some(("text/css; charset=utf-8", STYLE_CSS)),
        "/app.js" => APP_JS,
        "/guide.js" => GUIDE_JS,
        "/picture.js" => PICTURE_JS,
        "/cut.js" => CUT_JS,
        "/text.js" => TEXT_JS,
        "/tracks.js" => TRACKS_JS,
        "/reminders.js" => REMINDERS_JS,
        "/devices.js" => DEVICES_JS,
        "/pictures.js" => PICTURES_JS,
        "/recordings.js" => RECORDINGS_JS,
        "/update.js" => UPDATE_JS,
        "/channels.js" => CHANNELS_JS,
        _ => return None,
    };
    Some(("application/javascript; charset=utf-8", script))
}

fn handle(state: &Arc<ServerState>, mut stream: TcpStream) -> Result<()> {
    stream.set_nodelay(true).ok();
    let Some(request) = read_request(&mut stream)? else {
        return Ok(());
    };
    let method = request.method.as_str();
    if let Some(name) = request.path.strip_prefix("/dlna/") {
        return serve_tv(state, &mut stream, &request, name);
    }
    if request.from_lan && !admit(state, &mut stream, &request)? {
        return Ok(());
    }
    if let Some((media_type, body)) = asset(&request.path) {
        return send_bytes(&mut stream, 200, media_type, body.as_bytes());
    }
    if !request.is_trusted(&state.config().http.bind) {
        return send_text(
            &mut stream,
            403,
            "Zugriff von einer fremden Webseite abgelehnt",
        );
    }
    match request.path.as_str() {
        "/api/status" => {
            let mut payload = status_json(state);
            payload["remote"] = request.from_lan.into();
            send_json(&mut stream, 200, &payload)
        }
        "/api/services" => {
            let exclude_hidden = query_param(&request.query, "all").is_none();
            let database = state.database.lock().unwrap();
            let payload = services_json(&database, exclude_hidden);
            send_json(&mut stream, 200, &payload)
        }
        "/api/services/update" => {
            if method != "POST" {
                return send_text(&mut stream, 405, "Nur POST");
            }
            let update: ServiceUpdate = match serde_json::from_str(&request.body) {
                Ok(update) => update,
                Err(error) => {
                    return send_json(
                        &mut stream,
                        400,
                        &json!({ "ok": false, "error": format!("Ungültige Anfrage: {error}") }),
                    )
                }
            };
            let mut database = state.database.lock().unwrap();
            update.apply(&mut database);
            let saved = database.save(&state.config().database_path());
            drop(database);
            match saved {
                Ok(()) => send_json(&mut stream, 200, &json!({ "ok": true })),
                Err(error) => send_json(
                    &mut stream,
                    500,
                    &json!({ "ok": false, "error": error.to_string() }),
                ),
            }
        }
        "/api/scan" => {
            if method != "POST" {
                return send_text(&mut stream, 405, "Nur POST");
            }
            let mode = query_param(&request.query, "mode").unwrap_or_else(|| "stored".to_string());
            // A scan takes longer than browsers wait for an answer. They follow
            // it through the status instead.
            let scanner = Arc::clone(state);
            let (started, ready) = std::sync::mpsc::sync_channel(0);
            std::thread::spawn(move || {
                let Some(_guard) = scanner.use_tuner(None) else {
                    return;
                };
                scanner.stop_scan.store(false, Ordering::SeqCst);
                *scanner.scan.lock().unwrap() = Some(json!({ "running": true }));
                if started.send(()).is_ok() {
                    let result = run_scan(&scanner, &mode);
                    *scanner.scan.lock().unwrap() = Some(match result {
                        Ok(report) => json!({ "running": false, "report": report }),
                        Err(error) => json!({ "running": false, "error": error.to_string() }),
                    });
                }
            });
            if ready.recv().is_err() {
                return send_json(
                    &mut stream,
                    409,
                    &json!({ "ok": false, "error": "Der Tuner ist bereits belegt." }),
                );
            }
            send_json(&mut stream, 200, &json!({ "ok": true }))
        }
        "/api/scan/stop" => {
            if method != "POST" {
                return send_text(&mut stream, 405, "Nur POST");
            }
            state.stop_scan.store(true, Ordering::SeqCst);
            send_json(&mut stream, 200, &json!({ "ok": true }))
        }
        "/api/search" => {
            let query = query_param(&request.query, "q").unwrap_or_default();
            let payload = search_json(state, &query);
            send_json(&mut stream, 200, &payload)
        }
        "/api/series" => {
            if method != "POST" {
                return send_text(&mut stream, 405, "Nur POST");
            }
            let number = |name: &str| {
                query_param(&request.query, name).and_then(|value| value.parse::<u64>().ok())
            };
            let title = query_param(&request.query, "title").unwrap_or_default();
            let title = title.trim();
            let service = match number("id") {
                // A search on all channels
                Some(0) if title.chars().count() >= 3 => Some(0),
                id => id.and_then(|id| {
                    let database = state.database.lock().unwrap();
                    database
                        .by_id(u32::try_from(id).ok()?)
                        .map(|service| service.id)
                }),
            };
            let (Some(service_id), false) = (service, title.is_empty()) else {
                return send_text(&mut stream, 400, "Sender oder Titel fehlt");
            };
            let series = Series {
                id: 0,
                service_id,
                title: title.to_string(),
                before_seconds: number("before").unwrap_or(0).min(7_200),
                after_seconds: number("after").unwrap_or(0).min(14_400),
                skip_repeats: number("skip_repeats") == Some(1),
            };
            let id = state.update_timers(|store| Some(store.add_series(series)))?;
            plan_series(state)?;
            let store = TimerStore::load(&state.config().timers_path())?;
            let planned = store
                .timers
                .iter()
                .filter(|timer| timer.series == id && timer.status == TimerStatus::Planned)
                .count();
            send_json(
                &mut stream,
                200,
                &json!({ "ok": true, "series_id": id, "planned": planned }),
            )
        }
        "/api/series/delete" => {
            if method != "POST" {
                return send_text(&mut stream, 405, "Nur POST");
            }
            let Some(id) =
                query_param(&request.query, "series").and_then(|value| value.parse::<u32>().ok())
            else {
                return send_text(&mut stream, 400, "Parameter series fehlt");
            };
            let removed = state.update_timers(|store| store.remove_series(id).then_some(()))?;
            send_json(&mut stream, 200, &json!({ "ok": removed.is_some() }))
        }
        "/api/epg" => {
            let id = query_param(&request.query, "id").and_then(|value| value.parse::<u32>().ok());
            let service = id.and_then(|id| state.database.lock().unwrap().by_id(id).cloned());
            let Some(service) = service else {
                return send_json(
                    &mut stream,
                    404,
                    &json!({ "ok": false, "error": "Sender unbekannt" }),
                );
            };
            let now = sat_core::scan::now();
            let transponder = service.transponder.key();
            let epg = state.epg.lock().unwrap();
            let events = epg.events(&service, now as i64, i64::MAX);
            // Ask again only after a while if the transponder sent nothing.
            let loading = events.is_empty() && epg.is_stale(&transponder, 600, now);
            if loading {
                *state.epg_next.lock().unwrap() = Some(service.transponder.clone());
            }
            let payload = json!({
                "ok": true,
                "service": service.display_name(),
                "events": events,
                "loading": loading
            });
            drop(epg);
            send_json(&mut stream, 200, &payload)
        }
        "/api/epg/refresh" => {
            if method != "POST" {
                return send_text(&mut stream, 405, "Nur POST");
            }
            state.epg.lock().unwrap().expire();
            state.epg_requested.store(true, Ordering::SeqCst);
            send_json(&mut stream, 200, &json!({ "ok": true }))
        }
        "/api/guide" => {
            let time = |name: &str| {
                query_param(&request.query, name).and_then(|value| value.parse::<i64>().ok())
            };
            let (Some(from), Some(until)) = (time("from"), time("until")) else {
                return send_text(&mut stream, 400, "Parameter from und until fehlen");
            };
            let payload = guide_json(state, from, until);
            send_json(&mut stream, 200, &payload)
        }
        "/api/shutdown" => {
            if method != "POST" {
                return send_text(&mut stream, 405, "Nur POST");
            }
            send_json(&mut stream, 200, &json!({ "ok": true }))?;
            drop(stream);
            shut_down(state);
            // The user wants no more recordings. Updates and crashes resume them.
            std::fs::remove_file(state.config().manual_recording_path()).ok();
            std::process::exit(0);
        }
        "/api/update" => {
            if method != "POST" {
                return send_text(&mut stream, 405, "Nur POST");
            }
            if !updater_available() {
                return send_json(
                    &mut stream,
                    409,
                    &json!({ "ok": false, "error": "SAT-Viewer wurde nicht über scripts/sat-viewer.sh gestartet." }),
                );
            }
            send_json(&mut stream, 200, &json!({ "ok": true }))?;
            drop(stream);
            shut_down(state);
            std::process::exit(EXIT_FOR_UPDATE);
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
                let mut config = state.config();
                if request.from_lan {
                    config.lan = Default::default();
                }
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
                let mut parsed: Config = match serde_json::from_str(&request.body) {
                    Ok(config) => config,
                    Err(error) => {
                        return send_json(
                            &mut stream,
                            400,
                            &json!({ "ok": false, "error": format!("Konfiguration ist ungültig: {error}") }),
                        )
                    }
                };
                // A page opened earlier must not bring back an old code.
                parsed.lan = state.config().lan;
                if parsed.lnb.unicable.as_ref().is_some_and(|unicable| {
                    let slots = if unicable.jess { 32 } else { 8 };
                    !(1..=slots).contains(&unicable.slot)
                        || !(950..=2150).contains(&unicable.frequency_mhz)
                }) {
                    return send_json(
                        &mut stream,
                        400,
                        &json!({ "ok": false, "error": "Unicable: Der Platz geht von 1 bis 8 (EN 50607: bis 32), die Frequenz von 950 bis 2150 MHz." }),
                    );
                }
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
        "/api/lan" => {
            if method != "POST" {
                return send_text(&mut stream, 405, "Nur POST");
            }
            let wanted = |name: &str| query_param(&request.query, name).map(|value| value == "1");
            let mut config = state.config();
            let lan = &mut config.lan;
            lan.enabled = wanted("enabled").unwrap_or(lan.enabled);
            lan.dlna = wanted("dlna").unwrap_or(lan.dlna);
            if lan.code.is_empty() || wanted("renew") == Some(true) {
                lan.renew()?;
            }
            config.save(&state.config_path)?;
            let code = config.lan.code.clone();
            *state.config.lock().unwrap() = config;
            send_json(&mut stream, 200, &json!({ "ok": true, "code": code }))
        }
        "/api/lan/address" => {
            if method != "POST" {
                return send_text(&mut stream, 405, "Nur POST");
            }
            let value =
                |name: &str| query_param(&request.query, name).filter(|value| !value.is_empty());
            *state.lan_state.lock().unwrap() = (value("address"), value("problem"));
            send_json(&mut stream, 200, &json!({ "ok": true }))
        }
        "/api/doctor" => {
            let report = doctor::run(&state.config(), false);
            send_json(&mut stream, 200, &json!({ "ok": true, "report": report }))
        }
        "/api/timers" => match method {
            "GET" => {
                let path = state.config().timers_path();
                let store = TimerStore::load(&path).unwrap_or_default();
                let fit = state.fit_together();
                let timers: Vec<Value> = store
                    .sorted()
                    .into_iter()
                    .filter(|timer| timer.status != TimerStatus::Cancelled)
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
                            "note": timer.note,
                            "repeat": timer.repeat,
                            "series": timer.series,
                            "conflicts": match timer.status {
                                TimerStatus::Planned => store.conflicts(timer.id, &fit),
                                _ => Vec::new(),
                            },
                        })
                    })
                    .collect();
                send_json(
                    &mut stream,
                    200,
                    &json!({ "timers": timers, "series": store.series }),
                )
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
                let title = query_param(&request.query, "title")
                    .map(|title| title.trim().to_string())
                    .filter(|title| !title.is_empty())
                    .unwrap_or_else(|| service.display_name());
                if duration > 0 && start.saturating_add(duration) <= sat_core::scan::now() {
                    return send_json(
                        &mut stream,
                        400,
                        &json!({ "ok": false, "error": "Die Aufnahmezeit ist schon vorbei" }),
                    );
                }
                let repeat = query_param(&request.query, "repeat")
                    .and_then(|name| Repeat::from_name(&name))
                    .filter(|_| duration > 0)
                    .unwrap_or_default();
                let mut conflicts = Vec::new();
                let fit = state.fit_together();
                let added = state.update_timers(|store| {
                    let id = store.add(id, &title, start, duration).id;
                    if let Some(timer) = store.get_mut(id) {
                        timer.repeat = repeat;
                    }
                    conflicts = store.conflicts(id, &fit);
                    Some(id)
                });
                match added {
                    Ok(timer_id) => send_json(
                        &mut stream,
                        200,
                        &json!({ "ok": true, "timer_id": timer_id, "conflicts": conflicts }),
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
                    state.stop_recordings(|recording| recording.timer_id == timer_id);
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
            if let Err(error) = state.check_space() {
                return send_json(
                    &mut stream,
                    507,
                    &json!({ "ok": false, "error": error.to_string() }),
                );
            }
            let event = state.current_event(&service);
            let (title, text) =
                event.map_or_else(Default::default, |event| (event.name, event.text));
            let name = recording_file_name(&title, &service);
            let plan = ManualRecording {
                service_id: id,
                title,
                text,
                end_unix: sat_core::scan::now() + seconds,
            };
            let mut is_new = false;
            state.change_manual(|plans| {
                is_new = !plans.iter().any(|known| known.service_id == id);
                if is_new {
                    plans.push(plan.clone());
                }
            });
            if !is_new {
                return send_json(
                    &mut stream,
                    400,
                    &json!({ "ok": false, "error": "Dieser Sender wird schon aufgenommen." }),
                );
            }
            let recorder = Arc::clone(state);
            let file = name.clone();
            let (started, ready) = std::sync::mpsc::sync_channel(0);
            std::thread::spawn(move || {
                let Some(_guard) = recorder.use_tuner(Some(&service)) else {
                    recorder.change_manual(|plans| plans.retain(|known| known.service_id != id));
                    return;
                };
                let stop = Arc::new(AtomicBool::new(false));
                let recording = recorder.announce_recording(0, &service, &file, seconds, &stop);
                started.send(()).ok();
                drop(recording);
                recorder.record_manually(&service, &plan, file, &stop);
            });
            if ready.recv().is_err() {
                return send_json(
                    &mut stream,
                    409,
                    &json!({ "ok": false, "error": state.occupied_message() }),
                );
            }
            send_json(&mut stream, 200, &json!({ "ok": true, "file": name }))
        }
        "/api/record/stop" => {
            if method != "POST" {
                return send_text(&mut stream, 405, "Nur POST");
            }
            let file = query_param(&request.query, "file");
            let stopped = state.stop_recordings(|recording| {
                file.as_ref().map_or(true, |file| *file == recording.file)
            });
            if stopped.is_empty() {
                return send_json(
                    &mut stream,
                    409,
                    &json!({ "ok": false, "error": "Es läuft keine Aufnahme" }),
                );
            }
            let deadline = Instant::now() + Duration::from_secs(5);
            while stopped.iter().any(|file| state.is_recording_to(file))
                && Instant::now() < deadline
            {
                std::thread::sleep(Duration::from_millis(20));
            }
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
                    let modified = metadata
                        .modified()
                        .ok()
                        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                        .map(|age| age.as_secs());
                    files.push(json!({
                        "name": name,
                        "size": metadata.len(),
                        "modified_unix": modified,
                        "duration_seconds": playback::duration(&entry.path()),
                        "interlaced": playback::read_mp4(&entry.path())
                            .is_some_and(|info| info.interlaced),
                        "converting": state.conversions.progress(name),
                        "info": state.library.get(name),
                        "running": state.is_recording_to(name),
                    }));
                }
            }
            files.sort_by_key(|file| std::cmp::Reverse(file["modified_unix"].as_u64()));
            let free = backend::free_bytes(&directory);
            send_json(
                &mut stream,
                200,
                &json!({ "recordings": files, "free_bytes": free }),
            )
        }
        "/api/recordings/delete" => {
            if method != "POST" {
                return send_text(&mut stream, 405, "Nur POST");
            }
            let Some(name) =
                query_param(&request.query, "file").filter(|name| recording_name(name))
            else {
                return send_text(&mut stream, 400, "Ungültiger Aufnahmename");
            };
            if let Some(reason) = in_use(state, &name) {
                return send_text(&mut stream, 409, reason);
            }
            let directory = state.config().recordings_dir();
            match std::fs::remove_file(directory.join(&name)) {
                Ok(()) => {
                    let other = Path::new(&name);
                    if !["ts", "mp4"]
                        .iter()
                        .any(|format| directory.join(other.with_extension(format)).exists())
                    {
                        state.library.remove(&name)?;
                    }
                    send_json(&mut stream, 200, &json!({ "ok": true }))
                }
                Err(error) => send_text(&mut stream, 500, &format!("Nicht gelöscht: {error}")),
            }
        }
        "/api/recordings/preview" => {
            let Some(name) = query_param(&request.query, "file")
                .filter(|name| recording_name(name) && name.ends_with(".ts"))
            else {
                return send_text(&mut stream, 400, "Ungültiger Aufnahmename");
            };
            match playback::preview(&state.config().recordings_dir().join(name)) {
                Ok(data) => send_bytes(&mut stream, 200, "video/mp4", &data),
                Err(error) => send_text(&mut stream, 404, &error.to_string()),
            }
        }
        "/api/recordings/position" => {
            if method != "POST" {
                return send_text(&mut stream, 405, "Nur POST");
            }
            let file = query_param(&request.query, "file").filter(|name| recording_name(name));
            let second = query_param(&request.query, "second")
                .and_then(|value| value.parse::<f64>().ok())
                .filter(|second| second.is_finite() && *second >= 0.0);
            let (Some(file), Some(second)) = (file, second) else {
                return send_text(&mut stream, 400, "Aufnahme oder Stelle fehlt");
            };
            if !state.config().recordings_dir().join(&file).is_file() {
                return send_text(&mut stream, 404, "Aufnahme nicht gefunden");
            }
            state.library.change(&file, |info| info.position = second)?;
            send_json(&mut stream, 200, &json!({ "ok": true }))
        }
        "/api/recordings/convert" => {
            if method != "POST" {
                return send_text(&mut stream, 405, "Nur POST");
            }
            let Some(name) = query_param(&request.query, "file")
                .filter(|name| recording_name(name) && name.ends_with(".ts"))
            else {
                return send_text(&mut stream, 400, "Ungültiger Aufnahmename");
            };
            let path = state.config().recordings_dir().join(&name);
            if let Some(reason) = in_use(state, &name) {
                return send_text(&mut stream, 409, reason);
            }
            if !path.is_file() {
                return send_text(&mut stream, 404, "Aufnahme nicht gefunden");
            }
            if conversion::target(&path).exists() {
                return send_text(&mut stream, 409, "Diese Aufnahme gibt es schon als MP4");
            }
            state.conversions.add(Job {
                file: name,
                keep_original: true,
                parts: Vec::new(),
            })?;
            send_json(&mut stream, 200, &json!({ "ok": true }))
        }
        "/api/recordings/cut" => {
            if method != "POST" {
                return send_text(&mut stream, 405, "Nur POST");
            }
            let Some(name) =
                query_param(&request.query, "file").filter(|name| recording_name(name))
            else {
                return send_text(&mut stream, 400, "Ungültiger Aufnahmename");
            };
            if let Some(reason) = in_use(state, &name) {
                return send_text(&mut stream, 409, reason);
            }
            let path = state.config().recordings_dir().join(&name);
            let Some(duration) = playback::duration(&path) else {
                return send_text(&mut stream, 404, "Aufnahme nicht lesbar");
            };
            let Ok(removed) = serde_json::from_str::<Vec<(f64, f64)>>(&request.body) else {
                return send_text(&mut stream, 400, "Schnitte nicht lesbar");
            };
            if removed.iter().any(|(from, until)| from > until) {
                return send_text(&mut stream, 400, "Ein Schnitt endet vor seinem Beginn");
            }
            let parts = conversion::remaining_parts(&removed, duration);
            if parts.is_empty() {
                return send_text(&mut stream, 400, "Es bleibt nichts übrig");
            }
            if let Err(error) = state.check_space() {
                return send_text(&mut stream, 507, &error.to_string());
            }
            state.conversions.add(Job {
                file: name,
                keep_original: true,
                parts,
            })?;
            send_json(&mut stream, 200, &json!({ "ok": true }))
        }
        "/api/recordings/rename" => {
            if method != "POST" {
                return send_text(&mut stream, 405, "Nur POST");
            }
            let Some(name) =
                query_param(&request.query, "file").filter(|name| recording_name(name))
            else {
                return send_text(&mut stream, 400, "Ungültiger Aufnahmename");
            };
            let title = query_param(&request.query, "title").unwrap_or_default();
            if title.trim().is_empty() {
                return send_text(&mut stream, 400, "Der Name ist leer");
            }
            if let Some(reason) = in_use(state, &name) {
                return send_text(&mut stream, 409, reason);
            }
            let directory = state.config().recordings_dir();
            let renamed = renamed_recording(&name, &title);
            if renamed != name && directory.join(&renamed).exists() {
                return send_text(&mut stream, 409, "Diesen Namen gibt es schon");
            }
            match std::fs::rename(directory.join(&name), directory.join(&renamed)) {
                Ok(()) => {
                    state.library.copy(&name, &renamed)?;
                    state
                        .library
                        .change(&renamed, |info| info.title = title.trim().to_string())?;
                    send_json(&mut stream, 200, &json!({ "ok": true, "file": renamed }))
                }
                Err(error) => send_text(&mut stream, 500, &format!("Nicht umbenannt: {error}")),
            }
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
            send_file(
                &mut stream,
                &file,
                metadata.len(),
                request.range.as_deref(),
                false,
            )
        }
        other if other.starts_with("/stream/") => {
            let id = other.trim_start_matches("/stream/").parse::<u32>().ok();
            match id {
                Some(id) => stream_ts(state, &mut stream, id),
                None => send_text(&mut stream, 400, "Ungültige Sender-ID"),
            }
        }
        "/mse/recording" => {
            let Some(name) =
                query_param(&request.query, "file").filter(|name| recording_name(name))
            else {
                return send_text(&mut stream, 400, "Ungültiger Aufnahmename");
            };
            let start = query_param(&request.query, "start")
                .and_then(|value| value.parse::<f64>().ok())
                .filter(|start| start.is_finite())
                .unwrap_or(0.0);
            // The player stops reading while it has enough, so writing may take long.
            play_file(
                state,
                &mut stream,
                &name,
                StartAt::Second(start),
                Some(audio_param(&request.query)),
            )
        }
        "/mse/timeshift" => {
            let id = query_param(&request.query, "id").and_then(|id| id.parse().ok());
            let service = id.and_then(|id| state.database.lock().unwrap().by_id(id).cloned());
            let hours = state.config().recording.timeshift_hours;
            let Some(service) = service.filter(|_| hours > 0) else {
                return send_text(&mut stream, 404, "Sender unbekannt");
            };
            let audio = audio_param(&request.query);
            let from = query_param(&request.query, "start")
                .and_then(|value| value.parse::<f64>().ok())
                .filter(|start| start.is_finite())
                .map_or(StartAt::Live, StartAt::Second);
            let kept = state.timeshift.lock().unwrap().clone();
            let is_kept =
                kept.is_some_and(|kept| kept.service_id == service.id && kept.is_wanted());
            if !is_kept && watch_recording(state, &mut stream, &service, from, Some(audio))? {
                return Ok(());
            }
            watch_timeshift(state, &mut stream, &service, hours, from, audio)
        }
        other if other.starts_with("/mse/") => {
            let id = other.trim_start_matches("/mse/").parse::<u32>().ok();
            match id {
                Some(id) => stream_mse(state, &mut stream, id, audio_param(&request.query)),
                None => send_text(&mut stream, 400, "Ungültige Sender-ID"),
            }
        }
        _ => send_text(&mut stream, 404, "Nicht gefunden"),
    }
}

fn recording_name(name: &str) -> bool {
    let path = Path::new(name);
    path.file_name().is_some_and(|part| part == name)
        && path
            .extension()
            .is_some_and(|extension| extension == "ts" || extension == "mp4")
}

fn in_use(state: &ServerState, name: &str) -> Option<&'static str> {
    if state.is_recording_to(name) {
        Some("Diese Aufnahme läuft noch")
    } else if state.conversions.contains(name) {
        Some("Diese Aufnahme wird gerade umgewandelt oder geschnitten")
    } else {
        None
    }
}

/// Changes the title and keeps the start time and the format.
fn renamed_recording(name: &str, title: &str) -> String {
    let (stem, extension) = name.rsplit_once('.').unwrap_or((name, "ts"));
    let time = stem
        .rsplit_once('-')
        .map(|(_, time)| time)
        .filter(|time| time.len() > 8 && time.bytes().all(|digit| digit.is_ascii_digit()));
    let title = backend::sanitize(title.trim());
    match time {
        Some(time) => format!("{title}-{time}.{extension}"),
        None => format!("{title}.{extension}"),
    }
}

/// First and last byte of a range like `bytes=100-`, or `None` if it does not
/// lie in the file.
fn parse_range(range: &str, length: u64) -> Option<(u64, u64)> {
    let (first, last) = range.strip_prefix("bytes=")?.split_once('-')?;
    let end = length.checked_sub(1)?;
    let (first, last) = match (first.trim(), last.trim()) {
        ("", last) => (length.saturating_sub(last.parse().ok()?), end),
        (first, "") => (first.parse().ok()?, end),
        (first, last) => (first.parse().ok()?, last.parse::<u64>().ok()?.min(end)),
    };
    (first <= last).then_some((first, last))
}

/// Players ask for parts of an MP4 file to jump to a position.
fn send_file(
    stream: &mut TcpStream,
    path: &Path,
    length: u64,
    range: Option<&str>,
    only_head: bool,
) -> Result<()> {
    let media = match path.extension().is_some_and(|extension| extension == "mp4") {
        true => "video/mp4",
        false => "video/mp2t",
    };
    let (status, first, size, extra) = match range.map(|range| parse_range(range, length)) {
        None => ("200 OK", 0, length, String::new()),
        Some(Some((first, last))) => (
            "206 Partial Content",
            first,
            last - first + 1,
            format!("Content-Range: bytes {first}-{last}/{length}\r\n"),
        ),
        Some(None) => (
            "416 Range Not Satisfiable",
            0,
            0,
            format!("Content-Range: bytes */{length}\r\n"),
        ),
    };
    let mut input = std::fs::File::open(path)?;
    input.seek(SeekFrom::Start(first))?;
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: {media}\r\nContent-Disposition: attachment\r\nAccept-Ranges: bytes\r\n{extra}Content-Length: {size}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n"
    )?;
    if only_head {
        return Ok(());
    }
    // The browser closes the connection when it jumps to another position.
    std::io::copy(&mut input.take(size), stream).ok();
    Ok(())
}

fn recording_file_name(title: &str, service: &Service) -> String {
    let channel = service.display_name();
    let title = if title.is_empty() || title == channel {
        channel
    } else {
        format!("{title}-{channel}")
    };
    format!("{}-{}.ts", backend::sanitize(&title), sat_core::scan::now())
}

fn audio_param(query: &str) -> Option<u16> {
    query_param(query, "audio").and_then(|pid| pid.parse().ok())
}

/// Sends a recording as transport stream, or for the browser. Then `media`
/// contains the PID of the wanted sound.
fn play_file(
    state: &ServerState,
    stream: &mut TcpStream,
    name: &str,
    from: StartAt,
    media: Option<Option<u16>>,
) -> Result<()> {
    let path = state.config().recordings_dir().join(name);
    let is_growing = || state.is_recording_to(name) && !state.shutting_down();
    let playback = match Playback::open(&path, from, &is_growing) {
        Ok(playback) => playback,
        Err(error) => return send_text(stream, 503, &error.to_string()),
    };
    play(state, stream, playback, &is_growing, media)
}

fn play(
    state: &ServerState,
    stream: &mut TcpStream,
    mut playback: Playback<'_>,
    is_growing: &dyn Fn() -> bool,
    media: Option<Option<u16>>,
) -> Result<()> {
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: {}\r\nX-Start: {:.3}\r\nX-Duration: {:.3}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        if media.is_some() { "video/mp4" } else { "video/mp2t" },
        playback.start,
        playback.duration,
    );
    let mut started = false;
    let mut sink = |chunk: &[u8]| {
        if !started && stream.write_all(head.as_bytes()).is_err() {
            return Ok(false);
        }
        started = true;
        Ok(!state.shutting_down() && stream.write_all(chunk).is_ok())
    };
    let result = if let Some(audio) = media {
        playback.select_audio(audio);
        playback.media(is_growing, &mut sink)
    } else {
        playback.packets(is_growing, &mut sink)
    };
    match result {
        Err(error) if !started => send_text(stream, 503, &error.to_string()),
        Ok(()) if !started => send_text(
            stream,
            503,
            "Die Aufnahme enthält kein Bild und keinen Ton.",
        ),
        _ => Ok(()),
    }
}

/// Starts keeping a channel on disk, or goes on with the running one. Returns
/// `None` while somebody else uses the tuner.
fn start_timeshift(
    state: &Arc<ServerState>,
    service: &Service,
    hours: u8,
) -> Result<Option<Arc<Timeshift>>> {
    let running = state.timeshift.lock().unwrap().clone();
    if let Some(running) = running {
        if running.service_id == service.id && running.is_wanted() {
            return Ok(Some(running));
        }
    }
    state.stop_timeshift();
    if !state.fits(Some(service)) && state.is_busy() {
        return Ok(None);
    }
    let directory = state.config().timeshift_dir();
    let timeshift = Arc::new(Timeshift::new(directory, service.id)?);
    *state.timeshift.lock().unwrap() = Some(Arc::clone(&timeshift));
    let (state, service, writing) = (Arc::clone(state), service.clone(), Arc::clone(&timeshift));
    std::thread::spawn(move || {
        let problem = match state.take_tuner(Some(&service)) {
            Some(_guard) => keep_on_disk(&state, &service, &writing, hours)
                .err()
                .map(|error| error.to_string()),
            None => Some("Der Tuner ist noch belegt.".into()),
        };
        if let Some(problem) = &problem {
            eprintln!("Zeitversatz für {}: {problem}", service.display_name());
        }
        writing.finish(problem);
    });
    Ok(Some(timeshift))
}

fn keep_on_disk(
    state: &ServerState,
    service: &Service,
    timeshift: &Timeshift,
    hours: u8,
) -> Result<()> {
    let config = state.config();
    let directory = config.recordings_dir();
    let keep = Duration::from_secs(u64::from(hours) * 3600);
    let mut writer = timeshift::Writer::new(timeshift, keep);
    // Planned recordings need space, too.
    let disk_is_full =
        || backend::free_bytes(&directory).is_some_and(|free| free < 5 * backend::MIN_FREE_BYTES);
    backend::stream_service(&config, service, &mut |chunk| {
        writer.write(chunk, &disk_is_full)?;
        Ok(timeshift.is_wanted() && !state.timer_waiting() && !state.shutting_down())
    })?;
    Ok(())
}

/// Shows a channel from the disk, so that the user can go back in time.
fn watch_timeshift(
    state: &Arc<ServerState>,
    stream: &mut TcpStream,
    service: &Service,
    hours: u8,
    from: StartAt,
    audio: Option<u16>,
) -> Result<()> {
    let Some(timeshift) = start_timeshift(state, service, hours)? else {
        return send_text(stream, 409, &state.occupied_message());
    };
    let _viewer = timeshift.watch();
    match Playback::open_timeshift(&timeshift, from) {
        Ok(playback) => {
            let is_growing = || timeshift.is_running() && !state.shutting_down();
            play(state, stream, playback, &is_growing, Some(audio))
        }
        Err(error) => {
            // The reason for missing data is known only to the writer.
            let deadline = Instant::now() + Duration::from_secs(3);
            while timeshift.is_running() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(50));
            }
            let problem = timeshift.problem.lock().unwrap().clone();
            timeshift.stop();
            send_text(stream, 503, &problem.unwrap_or_else(|| error.to_string()))
        }
    }
}

/// While a channel is recorded, its picture comes from the recording. Returns
/// `false` if the tuner can provide the picture.
fn watch_recording(
    state: &ServerState,
    stream: &mut TcpStream,
    service: &Service,
    from: StartAt,
    media: Option<Option<u16>>,
) -> Result<bool> {
    let recordings = state.running_recordings();
    let own = recordings
        .iter()
        .find(|recording| recording.service_id == service.id);
    if let Some(recording) = own {
        if from == StartAt::Live {
            stream.set_write_timeout(Some(Duration::from_secs(3)))?;
        }
        play_file(state, stream, &recording.file, from, media)?;
    } else if !recordings.is_empty() && !state.fits(Some(service)) {
        send_text(stream, 503, &state.occupied_message())?;
    } else {
        return Ok(false);
    }
    Ok(true)
}

fn stream_ts(state: &Arc<ServerState>, stream: &mut TcpStream, id: u32) -> Result<()> {
    let service = {
        let database = state.database.lock().unwrap();
        database.by_id(id).cloned()
    };
    let Some(service) = service else {
        return send_text(stream, 404, "Sender unbekannt");
    };
    if watch_recording(state, stream, &service, StartAt::Live, None)? {
        return Ok(());
    }
    let Some(guard) = state.use_tuner(Some(&service)) else {
        return send_text(stream, 409, &state.occupied_message());
    };
    let config = state.config();
    let mut started = false;
    let mut failure = None;
    stream.set_write_timeout(Some(Duration::from_secs(3)))?;
    let result = backend::stream_service(&config, &service, &mut |chunk| {
        if state.timer_waiting() || state.shutting_down() {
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

fn stream_mse(
    state: &Arc<ServerState>,
    stream: &mut TcpStream,
    id: u32,
    audio: Option<u16>,
) -> Result<()> {
    let service = {
        let database = state.database.lock().unwrap();
        database.by_id(id).cloned()
    };
    let Some(service) = service else {
        return send_text(stream, 404, "Sender unbekannt");
    };
    if watch_recording(state, stream, &service, StartAt::Live, Some(audio))? {
        return Ok(());
    }
    let Some(guard) = state.use_tuner(Some(&service)) else {
        return send_text(stream, 409, &state.occupied_message());
    };
    let config = state.config();
    let mut started = false;
    let mut failure = None;
    stream.set_write_timeout(Some(Duration::from_secs(3)))?;
    let result = backend::stream_mse(&config, &service, audio, &mut |chunk| {
        if state.timer_waiting() || state.shutting_down() {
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
            if let Err(error) = plan_series(&state) {
                eprintln!("Serien nicht geplant: {error}");
            }
            if let Err(error) = start_due_timers(&state) {
                eprintln!("Timer-Aufnahme fehlgeschlagen: {error}");
            }
        }
    });
}

fn run_scan(state: &ServerState, mode: &str) -> Result<backend::ScanReport> {
    let config = state.config();
    let mut scanned = state.database.lock().unwrap().clone();
    let transponders = match mode {
        "config" => config.transponders.clone(),
        _ => backend::scan_sources(&config, &scanned),
    };
    let options = ScanOptions {
        collect_nit: mode != "config",
        ..ScanOptions::default()
    };
    let report = backend::scan(
        &config,
        &transponders,
        &options,
        &mut scanned,
        &|| {
            state.timer_waiting() || state.shutting_down() || state.stop_scan.load(Ordering::SeqCst)
        },
        &mut |report, total| {
            *state.scan.lock().unwrap() = Some(json!({
                "running": true,
                "done": report.scanned_transponders,
                "total": total,
                "services": report.discovered_services,
                "added": report.merge.added,
            }));
        },
    );
    let mut database = state.database.lock().unwrap();
    scanned.keep_user_settings(&database);
    scanned.save(&config.database_path())?;
    *database = scanned;
    Ok(report)
}

/// Looks for new events of the recorded series in the programme guide.
fn plan_series(state: &ServerState) -> Result<()> {
    let now = sat_core::scan::now();
    let store = TimerStore::load(&state.config().timers_path())?;
    let mut found = Vec::new();
    for series in &store.series {
        let database = state.database.lock().unwrap();
        let services = match series.service_id {
            0 => database.visible(),
            id => database.by_id(id).into_iter().collect(),
        };
        let epg = state.epg.lock().unwrap();
        let mut events = Vec::new();
        for service in services {
            let fitting = epg
                .events(service, now as i64, i64::MAX)
                .into_iter()
                .filter(|event| series.includes(&event.name));
            events.extend(fitting.map(|event| Broadcast {
                service_id: service.id,
                start_unix: u64::try_from(event.start_unix).unwrap_or(0),
                duration_seconds: u64::from(event.duration_seconds),
                title: event.name.clone(),
                text: event.text.clone(),
            }));
        }
        // At the same time, the channel further up in the list wins.
        events.sort_by_key(|event| event.start_unix);
        found.push((series.id, events));
    }
    if found.is_empty() {
        return Ok(());
    }
    state.update_timers(|store| {
        let mut changed = false;
        for (id, events) in &found {
            changed |= store.plan_series(*id, events, now);
        }
        changed.then_some(())
    })?;
    Ok(())
}

/// A timer without reception must not keep others from watching for its whole time.
const MAX_INTERRUPTIONS: u32 = 10;

/// Starts all due recordings. Those of one transponder run at the same time.
fn start_due_timers(state: &Arc<ServerState>) -> Result<Vec<JoinHandle<Result<()>>>> {
    let now = sat_core::scan::now();
    let mut due = Vec::new();
    state.update_timers(|store| {
        let expired = store.expire(now);
        let changed = store.renew(now) || expired;
        due = store.due(now).cloned().collect();
        changed.then_some(())
    })?;
    due.retain(|timer: &Timer| state.active_timers.lock().unwrap().insert(timer.id));
    let start = |timer: Timer| {
        let state = Arc::clone(state);
        std::thread::spawn(move || {
            let result = run_timer(&state, &timer);
            state.active_timers.lock().unwrap().remove(&timer.id);
            if let Err(error) = &result {
                eprintln!("Aufnahme {}: {error}", timer.name);
            }
            result
        })
    };
    Ok(due.into_iter().map(start).collect())
}

fn run_timer(state: &ServerState, timer: &Timer) -> Result<()> {
    let now = sat_core::scan::now;
    let finish = |change: &dyn Fn(&mut Timer)| {
        state.update_timers(|store| {
            store
                .get_mut(timer.id)
                .filter(|timer| timer.status != TimerStatus::Cancelled)
                .map(change)
        })
    };
    let service = {
        let database = state.database.lock().unwrap();
        database.by_id(timer.service_id).cloned()
    };
    let Some(service) = service else {
        finish(&|timer| timer.fail("Sender unbekannt"))?;
        return Ok(());
    };
    let guard = loop {
        let guard = state.lock_tuner(Some(&service));
        if guard.is_some() || timer.remaining(now()).is_none() || state.shutting_down() {
            break guard;
        }
        // Live streams and scans stop now. Other recordings keep the tuner.
        let no_recording = state.recordings.lock().unwrap().is_empty();
        state.timer_waiting.store(no_recording, Ordering::Relaxed);
        std::thread::sleep(Duration::from_millis(200));
    };
    state.timer_waiting.store(false, Ordering::Relaxed);
    if state.shutting_down() {
        return Ok(());
    }
    let (Some(_guard), Some(seconds)) = (guard, timer.remaining(now())) else {
        finish(&|timer| timer.fail("Verpasst, der Tuner war belegt"))?;
        return Ok(());
    };
    let name = recording_file_name(&timer.name, &service);
    let started = finish(&|timer| {
        timer.status = TimerStatus::Running;
        timer.file = Some(name.clone());
    })?;
    if started.is_none() {
        // Deleted while waiting for the tuner.
        return Ok(());
    }
    let stop = Arc::new(AtomicBool::new(false));
    let recording = state.announce_recording(timer.id, &service, &name, seconds, &stop);
    let info = Info {
        title: timer.name.clone(),
        channel: service.display_name(),
        text: if timer.episode.is_empty() {
            state
                .current_event(&service)
                .map(|event| event.text)
                .unwrap_or_default()
        } else {
            timer.episode.clone()
        },
        ..Info::default()
    };
    let result = state.record(&service, &name, seconds, info, &stop);
    drop(recording);
    if state.shutting_down() {
        // Keep it as running, so that the next start records the rest.
        return result.map(|_| ());
    }
    finish(&|timer| match &result {
        Ok(_) => timer.status = TimerStatus::Done,
        // Reception may return, for example after moving the box to another port.
        Err(error)
            if timer.remaining(now()).is_some() && timer.interruptions < MAX_INTERRUPTIONS =>
        {
            timer.status = TimerStatus::Planned;
            timer.interruptions += 1;
            timer.note = Some(format!("Unterbrochen: {error}"));
        }
        Err(error) => timer.fail(&error.to_string()),
    })?;
    result.map(|_| ())
}

/// The start script connects a hanging box again.
fn spawn_box_watch(state: Arc<ServerState>) {
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(5));
        if backend::box_hangs() && (updater_available() || autostarted()) {
            eprintln!("Die Box liefert trotz Signal keine Daten. Neustart.");
            shut_down(&state);
            std::process::exit(EXIT_FOR_RESTART);
        }
    });
}

/// Goes on with the manual recordings that a crash or an update has interrupted.
fn resume_manual_recordings(state: &Arc<ServerState>) {
    let path = state.config().manual_recording_path();
    let plans = std::fs::read_to_string(path).unwrap_or_default();
    let mut plans: Vec<ManualRecording> = serde_json::from_str(&plans)
        // Earlier versions saved the only one.
        .or_else(|_| serde_json::from_str(&plans).map(|plan| vec![plan]))
        .unwrap_or_default();
    plans.retain(|plan| plan.end_unix > sat_core::scan::now() + 10);
    let services: Vec<Option<Service>> = {
        let database = state.database.lock().unwrap();
        plans
            .iter()
            .map(|plan| database.by_id(plan.service_id).cloned())
            .collect()
    };
    state.change_manual(|known| known.clone_from(&plans));
    for (plan, service) in plans.into_iter().zip(services) {
        let state = Arc::clone(state);
        std::thread::spawn(move || {
            let Some(service) = service else {
                return;
            };
            if let Some(_guard) = state.use_tuner(Some(&service)) {
                println!("Aufnahme von {} geht weiter.", service.display_name());
                let name = recording_file_name(&plan.title, &service);
                state.record_manually(&service, &plan, name, &Arc::default());
            }
        });
    }
}

fn spawn_conversion_worker(state: Arc<ServerState>) {
    std::thread::spawn(move || {
        while !state.shutting_down() {
            let result = match state.conversions.first() {
                Some(job) => convert_recording(&state, &job),
                None => Ok(()),
            };
            if let Err(error) = result {
                eprintln!("Umwandlung: {error}");
            }
            std::thread::sleep(Duration::from_secs(1));
        }
    });
}

/// A free name for the shorter version, with the same start time at its end.
fn cut_file(source: &Path) -> std::path::PathBuf {
    let stem = source.file_stem().unwrap_or_default().to_string_lossy();
    let (title, time) = stem.rsplit_once('-').unwrap_or((&stem, "0"));
    (1..)
        .map(|number: u32| {
            let number = if number == 1 {
                String::new()
            } else {
                number.to_string()
            };
            source.with_file_name(format!("{title}-Schnitt{number}-{time}.mp4"))
        })
        .find(|path| !path.exists())
        .unwrap()
}

fn convert_recording(state: &ServerState, job: &Job) -> Result<()> {
    let source = state.config().recordings_dir().join(&job.file);
    let target = if job.parts.is_empty() {
        conversion::target(&source)
    } else {
        cut_file(&source)
    };
    let unfinished = target.with_extension("mp4.part");
    let mut block = Instant::now();
    let mut go_on = |progress: f64| {
        state.conversions.set_percent((progress * 100.0) as u8);
        // Leave enough computing time for a running picture or recording.
        if state.is_busy() {
            std::thread::sleep(block.elapsed());
        }
        block = Instant::now();
        !state.shutting_down()
    };
    let is_cut = !job.parts.is_empty();
    let finished = if !is_cut {
        playback::convert(&source, &unfinished, &mut go_on)
    } else if job.file.ends_with(".mp4") {
        playback::cut(&source, &unfinished, &job.parts, &mut go_on)
    } else {
        let whole = source.with_extension("whole.part");
        let result = playback::convert(&source, &whole, &mut |part| go_on(part / 2.0)).and_then(
            |finished| {
                Ok(finished
                    && playback::cut(&whole, &unfinished, &job.parts, &mut |part| {
                        go_on(0.5 + part / 2.0)
                    })?)
            },
        );
        std::fs::remove_file(whole).ok();
        result
    };
    let result = match finished {
        // The next start begins anew.
        Ok(false) => return Ok(()),
        Ok(true) => std::fs::rename(&unfinished, &target).map_err(Error::Io),
        Err(error) => Err(error),
    };
    if let (true, true, Some(name)) = (
        is_cut,
        result.is_ok(),
        target.file_name().and_then(|name| name.to_str()),
    ) {
        state.library.copy(&job.file, name)?;
        state.library.change(name, |info| info.position = 0.0)?;
    }
    let problem = result.err().map(|error| error.to_string());
    match &problem {
        Some(problem) => {
            std::fs::remove_file(&unfinished).ok();
            eprintln!("{} bleibt unverändert: {problem}", job.file);
        }
        None => println!("Fertig umgewandelt: {}", target.display()),
    }
    let converted = problem.is_none();
    state.conversions.finish(&job.file, problem)?;
    if converted && !job.keep_original {
        std::fs::remove_file(&source)?;
    }
    Ok(())
}

fn spawn_epg_worker(state: Arc<ServerState>) {
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(1));
        if let Err(error) = collect_next_epg(&state) {
            eprintln!("Programmdaten: {error}");
        }
    });
}

/// Reads the programme of the received transponder, or of the next one while
/// nobody uses the tuner.
fn collect_next_epg(state: &ServerState) -> Result<()> {
    let now = sat_core::scan::now();
    let config = state.config();
    let tuned = state.tuned();
    if let Some(tuned) = tuned {
        let key = &tuned.transponder;
        // Give the picture time to start.
        if tuned.since.elapsed() < Duration::from_secs(4)
            || !state.epg.lock().unwrap().is_stale(key, 1_800, now)
        {
            return Ok(());
        }
        let is_over = || state.tuned().as_ref() != Some(&tuned);
        return collect_epg(state, &config, key, None, &is_over);
    }

    let requested = state.epg_requested.load(Ordering::SeqCst);
    let idle = state.last_use.lock().unwrap().elapsed() > Duration::from_secs(60);
    let next = match state.epg_next.lock().unwrap().take() {
        Some(transponder) => Some(transponder),
        None if requested || idle => pending_transponders(state).into_iter().next(),
        None => None,
    };
    let Some(transponder) = next else {
        state.epg_requested.store(false, Ordering::SeqCst);
        return Ok(());
    };
    let Some(_guard) = state.use_in_background() else {
        return Ok(());
    };
    let give_way = || state.must_give_way();
    collect_epg(
        state,
        &config,
        &transponder.key(),
        Some(&transponder),
        &give_way,
    )
}

fn collect_epg(
    state: &ServerState,
    config: &Config,
    key: &str,
    transponder: Option<&Transponder>,
    should_stop: &dyn Fn() -> bool,
) -> Result<()> {
    state.epg_running.store(true, Ordering::SeqCst);
    let result = backend::collect_epg(config, transponder, should_stop, &mut |eit| {
        state.epg.lock().unwrap().merge(eit);
    });
    state.epg_running.store(false, Ordering::SeqCst);
    let mut epg = state.epg.lock().unwrap();
    // Also count failures, so that a weak transponder does not block the others.
    if !should_stop() {
        epg.finish_collection(key, sat_core::scan::now());
    }
    let text = epg.to_json()?;
    // The guide can take megabytes. Requests may read it while it is written.
    drop(epg);
    sat_core::channels::save_text(&config.epg_path(), &text)?;
    result
}

/// Transponders with outdated programme data, those with favourites first.
fn pending_transponders(state: &ServerState) -> Vec<Transponder> {
    let now = sat_core::scan::now();
    let database = state.database.lock().unwrap();
    let epg = state.epg.lock().unwrap();
    let mut pending: Vec<(Transponder, usize, usize)> = Vec::new();
    for service in &database.services {
        if service.hidden || !(service.is_tv() || service.is_radio()) {
            continue;
        }
        let key = service.transponder.key();
        if !epg.is_stale(&key, epg::REFRESH_SECONDS, now) {
            continue;
        }
        let favorite = usize::from(service.favorite);
        match pending.iter_mut().find(|entry| entry.0.key() == key) {
            Some(entry) => {
                entry.1 += favorite;
                entry.2 += 1;
            }
            None => pending.push((service.transponder.clone(), favorite, 1)),
        }
    }
    pending.sort_by_key(|entry| std::cmp::Reverse((entry.1, entry.2)));
    pending.into_iter().map(|entry| entry.0).collect()
}

fn search_json(state: &ServerState, query: &str) -> Value {
    let database = state.database.lock().unwrap();
    let epg = state.epg.lock().unwrap();
    let services = database.visible();
    let now = sat_core::scan::now() as i64;
    let results: Vec<Value> = epg
        .search(&services, query, now, 200)
        .into_iter()
        .map(|(service, event)| json!({ "id": service, "event": event }))
        .collect();
    json!({ "results": results })
}

fn guide_json(state: &ServerState, from: i64, until: i64) -> Value {
    let database = state.database.lock().unwrap();
    let epg = state.epg.lock().unwrap();
    let services: Vec<Value> = database
        .visible()
        .into_iter()
        .filter_map(|service| {
            let events = epg.events(service, from, until);
            (!events.is_empty()).then(|| json!({ "id": service.id, "events": events }))
        })
        .collect();
    json!({ "services": services })
}

#[derive(serde::Deserialize)]
struct ServiceUpdate {
    /// Services to change.
    #[serde(default)]
    ids: Vec<u32>,
    favorite: Option<bool>,
    hidden: Option<bool>,
    /// An empty name restores the received one.
    name: Option<String>,
    /// New order of the list. An empty list restores the default order.
    order: Option<Vec<u32>>,
}

impl ServiceUpdate {
    fn apply(self, database: &mut ChannelDatabase) {
        for id in self.ids {
            database.set_flags(id, self.favorite, self.hidden);
            let service = database.services.iter_mut().find(|item| item.id == id);
            if let (Some(service), Some(name)) = (service, &self.name) {
                let name = name.trim();
                service.custom_name = (!name.is_empty()).then(|| name.to_string());
            }
        }
        if let Some(order) = self.order {
            database.set_order(&order);
        }
    }
}

/// Asks scripts/sat-viewer.sh to load the new version and start again.
const EXIT_FOR_UPDATE: i32 = 10;
const EXIT_FOR_RESTART: i32 = 11;

fn updater_available() -> bool {
    std::env::var_os("SATVIEWER_UPDATER").is_some()
}

/// Whether SAT-Viewer started together with the PC.
fn autostarted() -> bool {
    std::env::var_os("SATVIEWER_AUTOSTARTED").is_some()
}

/// Ends streams and recordings and waits until the files are complete.
fn shut_down(state: &ServerState) {
    state.shutting_down.store(true, Ordering::SeqCst);
    let deadline = Instant::now() + Duration::from_secs(8);
    while state.tuner.lock().unwrap().users > 0 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    // Wait for writers of these files.
    let _database = state.database.lock();
    let _timers = state.timers.lock();
    let _epg = state.epg.lock();
    println!("SAT-Viewer beendet.");
}

/// Adapters and CI state. They can only be read while the tuner is free.
fn hardware_json(state: &ServerState, config: &Config) -> Value {
    let cached = state.hardware.lock().unwrap().clone();
    if let Some((time, hardware)) = &cached {
        if time.elapsed() < Duration::from_secs(15) {
            return hardware.clone();
        }
    }
    let Some(_guard) = state.use_in_background() else {
        return cached.map(|(_, hardware)| hardware).unwrap_or(json!({}));
    };
    let hardware = json!({
        "adapters": backend::probe(config).unwrap_or_default(),
        "cam": backend::ci_slots(config).unwrap_or_default(),
    });
    *state.hardware.lock().unwrap() = Some((Instant::now(), hardware.clone()));
    hardware
}

/// Tells the start script when the PC must not sleep and when to wake it.
fn awake_json(state: &ServerState, config: &Config) -> Value {
    let now = sat_core::scan::now();
    let next = TimerStore::load(&config.timers_path())
        .ok()
        .and_then(|store| {
            store
                .sorted()
                .iter()
                .find(|timer| {
                    timer.status == TimerStatus::Planned && timer.remaining(now).is_some()
                })
                .map(|timer| timer.start_unix)
        });
    let soon = next.is_some_and(|start| start < now + 600);
    json!({
        "needed": soon || !state.running_recordings().is_empty() || state.conversions.first().is_some(),
        "wake_unix": next.filter(|_| config.recording.wake),
    })
}

fn status_json(state: &Arc<ServerState>) -> Value {
    let config = state.config();
    let hardware = hardware_json(state, &config);
    let streaming = state.is_busy();
    let lock = streaming.then(|| backend::measure(&config).ok()).flatten();
    let epg_pending = pending_transponders(state).len();
    let player = player::detect_player(&config);
    let database = state.database.lock().unwrap();
    let recordings = state.running_recordings();
    let (lan_address, lan_problem) = state.lan_state.lock().unwrap().clone();
    json!({
        "platform": backend::platform(),
        "version": env!("CARGO_PKG_VERSION"),
        "commit": env!("SATVIEWER_COMMIT"),
        "can_update": updater_available(),
        "autostarted": autostarted(),
        "adapters": hardware["adapters"],
        "cam": hardware["cam"],
        "lock": lock,
        "epg": {
            "running": state.epg_running.load(Ordering::SeqCst),
            "pending": epg_pending,
        },
        "player": player,
        "services": database.services.len(),
        "updated_unix": database.updated_unix,
        "recordings": recordings,
        "timeshift_hours": config.recording.timeshift_hours,
        "awake": awake_json(state, &config),
        "lan": {
            "enabled": config.lan.enabled,
            "dlna": config.lan.enabled && config.lan.dlna,
            "id": config.lan.id,
            "address": lan_address,
            "problem": lan_problem,
        },
        "recording_problem": *state.recording_problem.lock().unwrap(),
        "conversion_problem": state.conversions.problem(),
        "scan": *state.scan.lock().unwrap(),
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
                "received_name": service.name,
                "position": service.position,
                "video_type": service.streams.iter().find(|item| Some(item.pid) == service.video_pid()).map(|item| item.stream_type),
                "playable": !service.streams.is_empty(),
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
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        409 => "Conflict",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        507 => "Insufficient Storage",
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
        assert!(recording_name("SAT-Viewer Test.mp4"));
        assert!(!recording_name("SAT-Viewer Test.mp4.part"));
        assert!(!recording_name("../Test.ts"));
        assert!(!recording_name("/tmp/Test.ts"));
        assert!(!recording_name("Test.json"));
    }

    #[test]
    fn ranges_lie_within_the_file() {
        assert_eq!(parse_range("bytes=0-", 1000), Some((0, 999)));
        assert_eq!(parse_range("bytes=100-199", 1000), Some((100, 199)));
        assert_eq!(parse_range("bytes=900-5000", 1000), Some((900, 999)));
        assert_eq!(parse_range("bytes=-100", 1000), Some((900, 999)));
        assert_eq!(parse_range("bytes=1000-", 1000), None);
        assert_eq!(parse_range("bytes=0-", 0), None);
        assert_eq!(parse_range("items=0-1", 1000), None);
    }

    #[test]
    fn renaming_keeps_start_time_and_format() {
        let renamed = |name| renamed_recording(name, " ../Mein Film ");
        let title = backend::sanitize("../Mein Film");
        assert!(!title.contains('/'));
        assert_eq!(
            renamed("ORF-1798910824.ts"),
            format!("{title}-1798910824.ts")
        );
        assert_eq!(renamed("Alt-2.mp4"), format!("{title}.mp4"));
        assert!(recording_name(&renamed("ORF-1798910824.ts")));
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
            range: None,
            cookie: None,
            from_lan: false,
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
            custom_name: None,
            position: None,
        }
    }

    /// Runs the due timers one after the other.
    fn run_due_timer(state: &Arc<ServerState>) -> Result<()> {
        for timer in start_due_timers(state)? {
            timer.join().unwrap()?;
        }
        Ok(())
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
        assert!(state.running_recordings().is_empty());
        let store = TimerStore::load(&state.config().timers_path()).unwrap();
        assert_eq!(store.timers[0].status, TimerStatus::Planned);
        assert_eq!(store.timers[0].interruptions, 1);
        assert!(store.timers[0].file.is_some());
        // It gives up after several attempts.
        state
            .update_timers(|store| {
                store.timers[0].interruptions = MAX_INTERRUPTIONS;
                Some(())
            })
            .unwrap();
        assert!(run_due_timer(&state).is_err());
        let store = TimerStore::load(&state.config().timers_path()).unwrap();
        assert_eq!(store.timers[0].status, TimerStatus::Failed);
        assert!(state.use_tuner(None).is_some());
        std::fs::remove_dir_all(directory).ok();
    }

    #[test]
    fn running_recording_provides_the_live_picture() {
        let (state, directory) = timer_state("watch-recording");
        let recordings = state.config().recordings_dir();
        std::fs::create_dir_all(&recordings).unwrap();
        let data = crate::playback::tests::sample(6, 0);
        std::fs::write(recordings.join("Test-1.ts"), &data).unwrap();
        let service = sample_service();
        let request = |id: u32| {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
            let (mut server, _) = listener.accept().unwrap();
            let mut service = service.clone();
            service.id = id;
            if id != 1 {
                service.transponder.frequency_hz += 100_000_000;
            }
            let watched =
                watch_recording(&state, &mut server, &service, StartAt::Live, None).unwrap();
            drop(server);
            let mut answer = Vec::new();
            client.read_to_end(&mut answer).unwrap();
            (watched, answer)
        };
        // Without a recording, the tuner provides the picture.
        assert_eq!(request(service.id), (false, Vec::new()));

        let recording = state.announce_recording(0, &service, "Test-1.ts", 60, &Arc::default());
        let guard = state.use_tuner(Some(&service)).unwrap();
        assert!(state.is_recording_to("Test-1.ts"));
        let (watched, answer) = request(service.id + 1);
        assert!(watched && answer.starts_with(b"HTTP/1.1 503"));
        let (watched, answer) = std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(300));
                drop(recording);
            });
            request(service.id)
        });
        assert!(watched && answer.starts_with(b"HTTP/1.1 200"));
        // It starts near the end and passes on everything up to there.
        assert!(answer.len() > data.len() / 3 && answer.len() < data.len() * 2 / 3);
        assert!(answer.ends_with(&data[data.len() - 188 * 50..]));
        drop(guard);
        assert!(state.running_recordings().is_empty());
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
            .update_timers(|store| Some(store.add(1, "ORF 1", sat_core::scan::now() - 600, 60).id))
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
        let tuned = state.tuned();
        assert_eq!(tuned.unwrap().transponder, service.transponder.key());
        // Other channels of the transponder share the tuner.
        let mut other = Service {
            id: 2,
            ..service.clone()
        };
        let second = state.use_tuner(Some(&other)).unwrap();
        assert!(state.use_tuner(None).is_none());
        other.transponder.frequency_hz += 100_000_000;
        assert!(state.use_tuner(Some(&other)).is_none());
        drop(guard);
        assert!(state.tuned().is_some());
        drop(second);
        assert!(state.tuned().is_none());
        assert!(state.use_tuner(Some(&other)).is_some());
    }

    #[test]
    fn background_work_gives_way_to_the_user() {
        let (state, _) = timer_state("background");
        let background = state.use_in_background().unwrap();
        assert!(!state.is_busy());
        let user = {
            let state = Arc::clone(&state);
            std::thread::spawn(move || state.use_tuner(None).is_some())
        };
        while !state.must_give_way() {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(state.use_in_background().is_none());
        drop(background);
        assert!(user.join().unwrap());
        let live = state.use_tuner(None).unwrap();
        assert!(state.is_busy());
        assert!(state.use_tuner(None).is_none());
        drop(live);
    }

    #[test]
    fn service_updates_change_names_visibility_and_order() {
        let mut database = ChannelDatabase::default();
        let first = sample_service();
        let second = Service {
            id: 2,
            name: "ZDF".into(),
            lcn: None,
            ..first.clone()
        };
        database.services = vec![first, second];
        let update = |database: &mut ChannelDatabase, body: &str| {
            serde_json::from_str::<ServiceUpdate>(body)
                .unwrap()
                .apply(database)
        };
        update(
            &mut database,
            r#"{"ids":[2],"name":" Zwei ","hidden":true,"order":[2,1]}"#,
        );
        assert_eq!(database.sorted()[0].display_name(), "Zwei");
        assert_eq!(database.visible().len(), 1);
        update(&mut database, r#"{"ids":[2],"name":"","order":[]}"#);
        assert_eq!(database.sorted()[1].display_name(), "ZDF");
        assert!(database.services[1].hidden);
    }

    #[test]
    fn transponders_with_favourites_are_read_first() {
        let (state, _) = timer_state("epg-order");
        let favorite = sample_service();
        let mut other = favorite.clone();
        other.favorite = false;
        other.transponder.frequency_hz += 100_000_000;
        let keys = [favorite.transponder.key(), other.transponder.key()];
        state.database.lock().unwrap().services = vec![other.clone(), other, favorite];
        let pending = |state: &ServerState| -> Vec<String> {
            pending_transponders(state)
                .iter()
                .map(Transponder::key)
                .collect()
        };
        assert_eq!(pending(&state), keys);
        let now = sat_core::scan::now();
        state.epg.lock().unwrap().finish_collection(&keys[0], now);
        assert_eq!(pending(&state), keys[1..]);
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
