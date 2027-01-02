use crate::config::Config;
use sat_core::channels::{ChannelDatabase, MergeStats};
use sat_core::error::{Error, Result};
use sat_core::model::{LockInfo, Service, Transponder};
use sat_core::psi;
use sat_core::remux::pes::PidDemuxer;
use sat_core::remux::{Output, Remuxer, StreamDescription, TrackKind};
use sat_core::scan::{scan_transponder, ScanOptions, ScanOutcome};
use sat_core::tracks::{self, Track, TrackType};
use sat_core::ts::{StreamCheck, TsSectionReader};
use serde::Serialize;
use std::sync::atomic::{AtomicU32, Ordering};

#[derive(Debug, Clone, Serialize)]
pub struct LockReport {
    pub lock: bool,
    pub has_signal: bool,
    pub has_carrier: bool,
    pub has_sync: bool,
    pub signal_strength: Option<f32>,
    pub snr: Option<f32>,
    pub uncorrected_blocks: Option<u32>,
}

impl From<LockInfo> for LockReport {
    fn from(info: LockInfo) -> Self {
        LockReport {
            lock: info.lock,
            has_signal: info.has_signal,
            has_carrier: info.has_carrier,
            has_sync: info.has_sync,
            signal_strength: info.signal_strength,
            snr: info.snr,
            uncorrected_blocks: info.uncorrected_blocks,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct CamReport {
    pub slot: u8,
    pub module_present: bool,
    pub module_ready: bool,
    pub slot_type: u32,
    pub ca_system_ids: Vec<u16>,
}

#[derive(Debug, Clone, Serialize)]
pub struct FrontendReport {
    pub index: u32,
    pub name: String,
    pub delivery_systems: Vec<String>,
    pub frequency_min_hz: u64,
    pub frequency_max_hz: u64,
    pub symbol_rate_min: u32,
    pub symbol_rate_max: u32,
    pub lock: Option<LockReport>,
    pub cam: Vec<CamReport>,
}

#[derive(Debug, Clone, Serialize)]
pub struct AdapterReport {
    pub index: u32,
    pub name: String,
    pub frontend_count: usize,
    pub demux_count: usize,
    pub dvr_count: usize,
    pub ca_slot_count: usize,
    pub frontends: Vec<FrontendReport>,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct ScanReport {
    pub scanned_transponders: usize,
    pub locked_transponders: usize,
    pub discovered_services: usize,
    pub discovered_transponders: usize,
    pub merge: MergeSummary,
    pub errors: Vec<String>,
    pub network_names: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct MergeSummary {
    pub added: usize,
    pub updated: usize,
    pub unchanged: usize,
}

impl From<MergeStats> for MergeSummary {
    fn from(stats: MergeStats) -> Self {
        MergeSummary {
            added: stats.added,
            updated: stats.updated,
            unchanged: stats.unchanged,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct StreamSummary {
    pub service_id: u32,
    pub bytes: u64,
    pub filtered_pids: Vec<u16>,
}

pub type StreamSink<'a> = dyn FnMut(&[u8]) -> Result<bool> + 'a;

pub const MAX_STREAM_PIDS: usize = 24;

pub fn stream_pids(service: &Service) -> Vec<u16> {
    let mut pids = Vec::new();
    pids.push(0x0000);
    pids.push(service.pmt_pid);
    if let Some(pcr) = service.pcr_pid {
        if !pids.contains(&pcr) {
            pids.push(pcr);
        }
    }
    for stream in &service.streams {
        // The files of HbbTV pages take much space and no player shows them.
        let is_data = matches!(stream.stream_type, 0x0a..=0x0d);
        if !is_data && !pids.contains(&stream.pid) {
            pids.push(stream.pid);
        }
    }
    pids.truncate(MAX_STREAM_PIDS);
    pids
}

pub fn scan_sources(config: &Config, database: &ChannelDatabase) -> Vec<Transponder> {
    let mut transponders: Vec<Transponder> = database.transponders();
    // Older configuration files lack later additions to the start list.
    let start_list = sat_core::presets::startup_transponders();
    for transponder in config.transponders.iter().chain(&start_list) {
        if transponders.iter().all(|known| !known.is_near(transponder)) {
            transponders.push(transponder.clone());
        }
    }
    transponders
}

pub fn sanitize(text: &str) -> String {
    text.chars()
        .map(|character| {
            if character.is_alphanumeric() || character == '-' || character == '_' {
                character
            } else {
                '-'
            }
        })
        .collect()
}

pub fn base64_encode(data: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let first = chunk[0] as u32;
        let second = chunk.get(1).copied().unwrap_or(0) as u32;
        let third = chunk.get(2).copied().unwrap_or(0) as u32;
        let triple = (first << 16) | (second << 8) | third;
        out.push(ALPHABET[(triple >> 18) as usize & 0x3F] as char);
        out.push(ALPHABET[(triple >> 12) as usize & 0x3F] as char);
        out.push(if chunk.len() > 1 {
            ALPHABET[(triple >> 6) as usize & 0x3F] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            ALPHABET[triple as usize & 0x3F] as char
        } else {
            '='
        });
    }
    out
}

pub fn media_header(
    description: &StreamDescription,
    video_init: Option<&[u8]>,
    audio_init: Option<&[u8]>,
) -> String {
    let video = match (description.video.as_ref(), video_init) {
        (Some(video), Some(init)) => serde_json::json!({
            "mime": description.video_mime().unwrap_or_default(),
            "width": video.width,
            "height": video.height,
            "interlaced": video.interlaced,
            "init": base64_encode(init)
        }),
        _ => serde_json::Value::Null,
    };
    let audio = match (description.audio.as_ref(), audio_init) {
        (Some(audio), Some(init)) => serde_json::json!({
            "mime": description.audio_mime().unwrap_or_default(),
            "sample_rate": audio.sample_rate,
            "channels": audio.channels,
            "init": base64_encode(init)
        }),
        _ => serde_json::Value::Null,
    };
    format!(
        "{}\n",
        serde_json::json!({ "video": video, "audio": audio })
    )
}

pub fn media_frame(track: TrackKind, data: &[u8]) -> Vec<u8> {
    frame(track.tag(), data)
}

fn frame(tag: u8, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(5 + data.len());
    out.push(tag);
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(data);
    out
}

/// How often in a row the locked tuner delivered no data at all.
static STALLS: AtomicU32 = AtomicU32::new(0);

/// A box in this state works again after it was connected anew.
pub fn box_hangs() -> bool {
    STALLS.load(Ordering::Relaxed) >= 3
}

/// A recording ends before the disk is completely full.
pub const MIN_FREE_BYTES: u64 = 1_000_000_000;
pub const DISK_FULL: &str = "Die Festplatte ist fast voll. Lösche alte Aufnahmen.";

/// Converts a transport stream for the browser player: one header line, then
/// the media segments.
pub struct MediaStream {
    remuxer: Remuxer,
    need_video: bool,
    need_audio: bool,
    video_init: Option<Vec<u8>>,
    audio_init: Option<Vec<u8>>,
    /// Finished frames that wait for the header.
    queued: Vec<Vec<u8>>,
    extras: Option<Extras>,
    pub header_sent: bool,
    /// Number of segments passed on so far.
    pub segments: u64,
}

/// Tags of frames that contain neither picture nor sound.
const TAG_TEXT: u8 = 2;
const TAG_TRACKS: u8 = 3;

/// Finds teletext, subtitles and the list of tracks.
struct Extras {
    pmt_pid: u16,
    sections: TsSectionReader,
    ait_pid: Option<u16>,
    tracks: Vec<Track>,
    hbbtv: Option<String>,
    text: PidDemuxer,
}

impl Extras {
    fn new(pmt_pid: u16) -> Self {
        Extras {
            pmt_pid,
            sections: TsSectionReader::new([pmt_pid]),
            ait_pid: None,
            tracks: Vec::new(),
            hbbtv: None,
            text: PidDemuxer::new([]),
        }
    }

    fn push(&mut self, data: &[u8], remuxer: &Remuxer) -> Vec<Vec<u8>> {
        let mut frames = Vec::new();
        let mut changed = false;
        for raw in self.sections.feed(data) {
            let Some(section) = raw.parse() else { continue };
            if raw.pid == self.pmt_pid && section.table_id == psi::TABLE_ID_PMT {
                let Some(pmt) = psi::parse_pmt(section.payload) else {
                    continue;
                };
                let found = tracks::tracks(&pmt);
                if found != self.tracks {
                    self.text = PidDemuxer::new(
                        found
                            .iter()
                            .filter(|track| track.kind != TrackType::Audio)
                            .map(|track| track.pid),
                    );
                    self.tracks = found;
                    changed = true;
                }
                self.ait_pid = tracks::application_pid(&pmt);
                if let Some(pid) = self.ait_pid {
                    self.sections.watch_pid(pid);
                }
            } else if Some(raw.pid) == self.ait_pid && section.table_id == tracks::TABLE_ID_AIT {
                let address = tracks::parse_ait(section.payload);
                if address.is_some() && address != self.hbbtv {
                    self.hbbtv = address;
                    changed = true;
                }
            }
        }
        if changed {
            let list = serde_json::json!({ "tracks": self.tracks, "hbbtv": self.hbbtv });
            frames.push(frame(TAG_TRACKS, list.to_string().as_bytes()));
        }
        for packet in self.text.feed(data) {
            // Text before the first picture belongs to it.
            let time = remuxer.media_time(packet.pts).unwrap_or(0.0).max(0.0);
            let mut body = time.to_be_bytes().to_vec();
            body.extend_from_slice(&packet.pid.to_be_bytes());
            body.extend_from_slice(&packet.payload);
            frames.push(frame(TAG_TEXT, &body));
        }
        frames
    }
}

/// Picks the sound: the wanted track, otherwise German, otherwise the first one.
pub fn choose_audio<'a>(
    tracks: impl Iterator<Item = (u16, u8, Option<&'a str>)> + Clone,
    wanted: Option<u16>,
) -> Option<(u16, u8)> {
    let mut playable =
        tracks.filter(|(_, stream_type, _)| matches!(stream_type, 0x03 | 0x04 | 0x0f));
    let german = |language: Option<&str>| {
        language.is_some_and(|language| {
            ["deu", "ger"].contains(&language.to_lowercase().get(..3).unwrap_or_default())
        })
    };
    let first = playable.clone().next();
    playable
        .clone()
        .find(|(pid, ..)| Some(*pid) == wanted)
        .or_else(|| playable.find(|(.., language)| german(*language)))
        .or(first)
        .map(|(pid, stream_type, _)| (pid, stream_type))
}

/// H.264 and H.265. Others, such as MPEG-2, would have to be converted.
pub fn is_modern_video(stream_type: u8) -> bool {
    matches!(stream_type, 0x1b | 0x24)
}

/// Each track is given by its PID and stream type.
pub fn new_remuxer(video: Option<(u16, u8)>, audio: Option<(u16, u8)>) -> Result<Remuxer> {
    let mut remuxer = Remuxer::new(video.map(|(pid, _)| pid), audio.map(|(pid, _)| pid));
    if audio.is_some_and(|(_, stream_type)| matches!(stream_type, 0x03 | 0x04)) {
        remuxer.enable_mpeg_audio()?;
    }
    if video.is_some_and(|(_, stream_type)| stream_type == 0x24) {
        remuxer.enable_hevc();
    }
    Ok(remuxer)
}

impl MediaStream {
    /// Each track is given by its PID and stream type.
    pub fn new(
        video: Option<(u16, u8)>,
        audio: Option<(u16, u8)>,
        pmt_pid: Option<u16>,
    ) -> Result<Self> {
        if video.is_some_and(|(_, stream_type)| !is_modern_video(stream_type)) {
            return Err(Error::Unsupported(
                "Der Browser kann das alte Bildformat dieses Senders nicht abspielen. Wähle „Im externen Player“ für den Originalstream."
                    .into(),
            ));
        }
        if video.is_none() && audio.is_none() {
            return Err(Error::Tuner(
                "Für diesen Sender sind weder Video- noch Audio-PIDs bekannt; bitte Sendersuchlauf wiederholen."
                    .to_string(),
            ));
        }
        Ok(MediaStream {
            remuxer: new_remuxer(video, audio)?,
            need_video: video.is_some(),
            need_audio: audio.is_some(),
            video_init: None,
            audio_init: None,
            queued: Vec::new(),
            extras: pmt_pid.map(Extras::new),
            header_sent: false,
            segments: 0,
        })
    }

    /// Returns `false` if the sink wants no more data.
    pub fn push(
        &mut self,
        data: &[u8],
        one_track_is_enough: bool,
        sink: &mut StreamSink<'_>,
    ) -> Result<bool> {
        let mut outputs = Vec::new();
        self.remuxer.push_ts(data, &mut outputs);
        if !self.pass_on(outputs, one_track_is_enough, sink)? {
            return Ok(false);
        }
        let extras = self.extras.as_mut();
        for frame in extras.map_or_else(Vec::new, |extras| extras.push(data, &self.remuxer)) {
            if !self.send(frame, sink)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn send(&mut self, frame: Vec<u8>, sink: &mut StreamSink<'_>) -> Result<bool> {
        if self.header_sent {
            return sink(&frame);
        }
        if self.queued.len() < 400 {
            self.queued.push(frame);
        }
        Ok(true)
    }

    /// Passes on what is left at the end of a recording.
    pub fn finish(&mut self, sink: &mut StreamSink<'_>) -> Result<bool> {
        let mut outputs = Vec::new();
        self.remuxer.flush(&mut outputs);
        self.pass_on(outputs, true, sink)
    }

    fn pass_on(
        &mut self,
        outputs: Vec<Output>,
        one_track_is_enough: bool,
        sink: &mut StreamSink<'_>,
    ) -> Result<bool> {
        for output in outputs {
            match output {
                Output::Init { track, data } => match track {
                    TrackKind::Video => self.video_init = Some(data),
                    TrackKind::Audio => self.audio_init = Some(data),
                },
                Output::Segment { track, data } => {
                    self.segments += u64::from(self.header_sent);
                    if !self.send(media_frame(track, &data), sink)? {
                        return Ok(false);
                    }
                }
            }
        }
        let (video, audio) = (self.video_init.is_some(), self.audio_init.is_some());
        let complete = (!self.need_video || video) && (!self.need_audio || audio);
        if self.header_sent || !(complete || one_track_is_enough && (video || audio)) {
            return Ok(true);
        }
        let header = media_header(
            self.remuxer.description(),
            self.video_init.as_deref(),
            self.audio_init.as_deref(),
        );
        if !sink(header.as_bytes())? {
            return Ok(false);
        }
        self.header_sent = true;
        self.segments += 1;
        for frame in self.queued.drain(..) {
            if !sink(&frame)? {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use super::*;
    use sat_core::ci::{CaPmt, ProgramState};
    use sat_core::tuner::SectionSource;
    use sat_linuxdvb::{
        AdapterLayout, CamController, Frontend, LinuxSectionSource, LinuxTuner, Lnb, PidStream,
        Unicable, DEFAULT_ROOT,
    };
    use std::collections::HashSet;
    use std::io::Write;
    use std::path::Path;
    use std::sync::atomic::AtomicU64;
    use std::sync::{Arc, Mutex, Weak};
    use std::time::{Duration, Instant};

    /// Stays connected after the first encrypted service. Starting a module takes
    /// seconds, and the kernel allows only one open handle per CI device.
    static CAM: Mutex<Option<Arc<CamController>>> = Mutex::new(None);

    pub fn check_dvb_access() -> Result<()> {
        check_tbs_driver(
            Path::new("/sys/module/dvb_usb_tbs5580"),
            Path::new("/run/satviewer-tuner-guest"),
        )
    }

    fn check_tbs_driver(module: &Path, guest_marker: &Path) -> Result<()> {
        if module.try_exists()? && !guest_marker.is_file() {
            return Err(Error::Unsupported(
                "TBS5580-Treiber im Host geladen. DVB-Zugriff nach einem Host-Stillstand gesperrt."
                    .into(),
            ));
        }
        Ok(())
    }

    #[test]
    fn blocks_loaded_host_driver_but_allows_tuner_guest() {
        let module = Path::new(env!("CARGO_MANIFEST_DIR"));
        let missing = module.join("missing-tbs-test-path");
        assert!(check_tbs_driver(&missing, &missing).is_ok());
        assert!(check_tbs_driver(module, &missing).is_err());
        assert!(check_tbs_driver(module, &module.join("Cargo.toml")).is_ok());
    }

    pub fn probe(_config: &Config) -> Result<Vec<AdapterReport>> {
        check_dvb_access()?;
        let root = Path::new(DEFAULT_ROOT);
        let mut reports = Vec::new();
        for adapter in sat_linuxdvb::enumerate_adapters(root) {
            let layout = AdapterLayout::new(root, adapter.index);
            let mut frontends = Vec::new();
            for index in 0..adapter.frontend_count as u32 {
                let path = layout.frontend(index);
                let Ok(frontend) = Frontend::open_read_only(&path) else {
                    continue;
                };
                let Ok(info) = frontend.info() else {
                    continue;
                };
                let cam = cam_reports(&layout).unwrap_or_default();
                let lock = frontend.lock_info().ok().map(LockReport::from);
                frontends.push(FrontendReport {
                    index,
                    name: info.name,
                    delivery_systems: info
                        .delivery_systems
                        .iter()
                        .map(|system| system.name().to_string())
                        .collect(),
                    frequency_min_hz: info.frequency_min_hz,
                    frequency_max_hz: info.frequency_max_hz,
                    symbol_rate_min: info.symbol_rate_min,
                    symbol_rate_max: info.symbol_rate_max,
                    lock,
                    cam,
                });
            }
            reports.push(AdapterReport {
                index: adapter.index,
                name: adapter.name,
                frontend_count: adapter.frontend_count,
                demux_count: adapter.demux_count,
                dvr_count: adapter.dvr_count,
                ca_slot_count: adapter.ca_slot_count,
                frontends,
            });
        }
        Ok(reports)
    }

    pub fn measure(config: &Config) -> Result<LockReport> {
        check_dvb_access()?;
        let layout = AdapterLayout::new(Path::new(DEFAULT_ROOT), config.adapter);
        let frontend = Frontend::open_read_only(&layout.frontend(config.frontend))?;
        frontend.lock_info().map(LockReport::from)
    }

    pub fn tune(config: &Config, transponder: &Transponder) -> Result<LockReport> {
        check_dvb_access()?;
        let layout = AdapterLayout::new(Path::new(DEFAULT_ROOT), config.adapter);
        let mut tuner = LinuxTuner::open(&layout.frontend(config.frontend), lnb(config))?;
        tune_for_lock(&mut tuner, transponder).map(LockReport::from)
    }

    fn tune_for_lock(tuner: &mut LinuxTuner, transponder: &Transponder) -> Result<LockInfo> {
        let options = ScanOptions::default();
        sat_core::tuner::lock_with_retries(
            tuner,
            transponder,
            options.lock_attempts,
            options.lock_poll,
        )
    }

    /// Opens the tuner again if the first attempt finds no signal.
    fn open_tuned(
        config: &Config,
        layout: &AdapterLayout,
        transponder: &Transponder,
    ) -> Result<LinuxTuner> {
        for candidate in [transponder, transponder, &transponder.shifted()] {
            let mut tuner = LinuxTuner::open(&layout.frontend(config.frontend), lnb(config))?;
            if tune_for_lock(&mut tuner, candidate)?.lock {
                return Ok(tuner);
            }
        }
        Err(Error::Tuner(format!(
            "Kein Signal auf {}. Prüfe Antennenkabel und Empfang.",
            transponder.describe()
        )))
    }

    /// The tuner while it receives a transponder. Streams of that transponder share it.
    struct Reception {
        transponder: Transponder,
        _tuner: LinuxTuner,
    }

    static RECEPTION: Mutex<Weak<Reception>> = Mutex::new(Weak::new());

    fn receive(
        config: &Config,
        layout: &AdapterLayout,
        transponder: &Transponder,
    ) -> Result<Arc<Reception>> {
        let mut shared = RECEPTION.lock().unwrap();
        if let Some(reception) = shared.upgrade() {
            if reception.transponder.is_near(transponder) {
                return Ok(reception);
            }
            return Err(Error::Tuner(
                "Der Tuner empfängt gerade eine andere Frequenz".into(),
            ));
        }
        let reception = Arc::new(Reception {
            transponder: transponder.clone(),
            _tuner: open_tuned(config, layout, transponder)?,
        });
        *shared = Arc::downgrade(&reception);
        Ok(reception)
    }

    /// The tuner delivers nothing any more, so the next stream opens it again.
    fn stalled(reception: &Arc<Reception>) {
        let mut shared = RECEPTION.lock().unwrap();
        // Several streams notice the same problem.
        if std::ptr::eq(shared.as_ptr(), Arc::as_ptr(reception)) {
            *shared = Weak::new();
            STALLS.fetch_add(1, Ordering::Relaxed);
        }
    }

    pub fn ci_slots(config: &Config) -> Result<Vec<CamReport>> {
        check_dvb_access()?;
        let layout = AdapterLayout::new(Path::new(DEFAULT_ROOT), config.adapter);
        cam_reports(&layout)
    }

    fn cam_reports(layout: &AdapterLayout) -> Result<Vec<CamReport>> {
        let cam = CAM.lock().unwrap();
        let (slots, ca_system_ids) = match cam.as_ref().filter(|cam| cam.path() == layout.ca(0)) {
            Some(cam) => (cam.slots(), cam.ca_system_ids()),
            None => (layout.ci_slots()?, Vec::new()),
        };
        Ok(slots
            .into_iter()
            .map(|slot| CamReport {
                slot: slot.num,
                module_present: slot.module_present,
                module_ready: slot.module_ready,
                slot_type: slot.slot_type,
                ca_system_ids: if slot.num == 0 {
                    ca_system_ids.clone()
                } else {
                    Vec::new()
                },
            })
            .collect())
    }

    /// Keeps the module informed about the PMT of the service being received.
    struct CamProgram {
        stream: u64,
        source: LinuxSectionSource,
        program_number: u16,
        current: CaPmt,
        next_check: Instant,
    }

    impl CamProgram {
        fn read(source: &mut LinuxSectionSource, program_number: u16) -> Result<Option<CaPmt>> {
            let Some(raw) = source.next_section(Duration::from_millis(1))? else {
                return Ok(None);
            };
            Ok(raw
                .parse()
                .and_then(|section| CaPmt::from_section(&section))
                .filter(|pmt| pmt.program_number == program_number))
        }

        fn follow(&mut self) {
            if Instant::now() < self.next_check {
                return;
            }
            self.next_check = Instant::now() + Duration::from_millis(500);
            if let Ok(Some(pmt)) = Self::read(&mut self.source, self.program_number) {
                if pmt != self.current {
                    if let Some(cam) = CAM.lock().unwrap().as_ref() {
                        cam.set_program(self.stream, pmt.clone());
                    }
                    self.current = pmt;
                }
            }
        }
    }

    impl Drop for CamProgram {
        fn drop(&mut self) {
            if let Some(cam) = CAM.lock().unwrap().as_ref() {
                cam.remove_program(self.stream);
            }
        }
    }

    /// Selects an encrypted service in the CI module. Reception continues without
    /// a usable module, the caller then reports missing media.
    fn select_in_cam(
        config: &Config,
        layout: &AdapterLayout,
        service: &Service,
    ) -> Option<CamProgram> {
        let path = layout.ca(0);
        if !service.requires_cam() || !path.exists() {
            return None;
        }
        match try_select_in_cam(config, layout, service) {
            Ok(program) => program,
            Err(error) => {
                eprintln!("CI-Modul für {}: {error}", service.display_name());
                None
            }
        }
    }

    fn try_select_in_cam(
        config: &Config,
        layout: &AdapterLayout,
        service: &Service,
    ) -> Result<Option<CamProgram>> {
        let path = layout.ca(0);
        {
            let mut cam = CAM.lock().unwrap();
            if !cam
                .as_ref()
                .is_some_and(|cam| cam.path() == path && cam.is_alive())
            {
                *cam = None;
                *cam = CamController::start(&path)?.map(Arc::new);
            }
            if cam.is_none() {
                return Ok(None);
            }
        }
        let mut source = LinuxSectionSource::open(&layout.demux(config.demux_base))?;
        source.watch_pid(service.pmt_pid)?;
        let deadline = Instant::now() + Duration::from_secs(5);
        let current = loop {
            if let Some(pmt) = CamProgram::read(&mut source, service.service_id)? {
                break pmt;
            }
            if Instant::now() >= deadline {
                return Err(Error::Timeout("Keine PMT empfangen".into()));
            }
        };
        static NEXT_STREAM: AtomicU64 = AtomicU64::new(1);
        let program = CamProgram {
            stream: NEXT_STREAM.fetch_add(1, Ordering::Relaxed),
            source,
            program_number: service.service_id,
            current,
            next_check: Instant::now(),
        };
        // Other streams go on while this one waits.
        let cam = CAM.lock().unwrap().clone();
        if let Some(cam) = cam {
            cam.set_program(program.stream, program.current.clone());
            match cam.wait_for_program(Duration::from_secs(20)) {
                ProgramState::Sent => {}
                ProgramState::Waiting => eprintln!("Das CI-Modul ist nicht bereit."),
                ProgramState::Unsupported => eprintln!(
                    "Das CI-Modul unterstützt die Verschlüsselung von {} nicht.",
                    service.display_name()
                ),
            }
        }
        Ok(Some(program))
    }

    pub fn scan(
        config: &Config,
        transponders: &[Transponder],
        options: &ScanOptions,
        database: &mut ChannelDatabase,
        should_stop: &dyn Fn() -> bool,
        on_progress: &mut dyn FnMut(&ScanReport, usize),
    ) -> ScanReport {
        let mut report = ScanReport::default();
        if let Err(error) = check_dvb_access() {
            report.errors.push(error.to_string());
            return report;
        }
        let layout = AdapterLayout::new(Path::new(DEFAULT_ROOT), config.adapter);
        let now = sat_core::scan::now();
        let mut pending = std::collections::VecDeque::from(transponders.to_vec());
        let mut known = transponders.to_vec();
        let mut scan_options = options.clone();
        while let Some(transponder) = pending.pop_front() {
            if should_stop() {
                report.errors.push("Suchlauf vorzeitig beendet".into());
                break;
            }
            on_progress(&report, report.scanned_transponders + pending.len() + 1);
            report.scanned_transponders += 1;
            let outcome = scan_one(config, &layout, &transponder, &scan_options)
                .or_else(|_| scan_one(config, &layout, &transponder.shifted(), &scan_options))
                .or_else(|_| scan_one(config, &layout, &transponder, &scan_options));
            match outcome {
                Ok(outcome) => {
                    report.locked_transponders += 1;
                    report.discovered_services += outcome.services.len();
                    for discovered in &outcome.discovered_transponders {
                        if discovered.orbital_position_tenths != transponder.orbital_position_tenths
                            || !(10_700_000_000..=12_750_000_000).contains(&discovered.frequency_hz)
                            || !(1_000_000..=45_000_000).contains(&discovered.symbol_rate)
                            || known.len() >= 256
                            || known.iter().any(|known| known.is_near(discovered))
                        {
                            continue;
                        }
                        known.push(discovered.clone());
                        pending.push_back(discovered.clone());
                        report.discovered_transponders += 1;
                    }
                    if !outcome.discovered_transponders.is_empty() {
                        scan_options.collect_nit = false;
                    }
                    if let Some(name) = &outcome.network_name {
                        if !report.network_names.iter().any(|known| known == name) {
                            report.network_names.push(name.clone());
                        }
                    }
                    let stats = database.merge_outcome(&outcome, now);
                    report.merge.added += stats.added;
                    report.merge.updated += stats.updated;
                    report.merge.unchanged += stats.unchanged;
                }
                Err(error) => report
                    .errors
                    .push(format!("{}: {error}", transponder.describe())),
            }
        }
        report
    }

    fn scan_one(
        config: &Config,
        layout: &AdapterLayout,
        transponder: &Transponder,
        options: &ScanOptions,
    ) -> Result<ScanOutcome> {
        let mut tuner = LinuxTuner::open(&layout.frontend(config.frontend), lnb(config))?;
        let mut source = LinuxSectionSource::open(&layout.demux(config.demux_base))?;
        let outcome = scan_transponder(&mut tuner, &mut source, transponder, options)?;
        Ok(outcome)
    }

    pub fn stream_service(
        config: &Config,
        service: &Service,
        sink: &mut StreamSink<'_>,
    ) -> Result<StreamSummary> {
        check_dvb_access()?;
        let layout = AdapterLayout::new(Path::new(DEFAULT_ROOT), config.adapter);
        let reception = receive(config, &layout, &service.transponder)?;
        let pids = stream_pids(service);
        let mut cam = select_in_cam(config, &layout, service);
        let mut packets = PidStream::open(&layout.demux(config.demux_base), &pids)?;
        let mut buffer = vec![0u8; 188 * 512];
        let mut total = 0u64;
        let mut last_packet = Instant::now();
        loop {
            if let Some(cam) = &mut cam {
                cam.follow();
            }
            let read = {
                use sat_core::tuner::TransportStream;
                packets.read_chunk(&mut buffer)?
            };
            if read == 0 {
                if last_packet.elapsed() >= Duration::from_secs(5) {
                    stalled(&reception);
                    return Err(Error::Tuner("Keine Transportpakete vom DVB-Gerät".into()));
                }
                continue;
            }
            last_packet = Instant::now();
            STALLS.store(0, Ordering::Relaxed);
            total += read as u64;
            if !sink(&buffer[..read])? {
                break;
            }
        }
        Ok(StreamSummary {
            service_id: service.id,
            bytes: total,
            filtered_pids: pids,
        })
    }

    /// Passes on all programme data of a transponder. Without `transponder`
    /// it reads from the one that is already tuned.
    pub fn collect_epg(
        config: &Config,
        transponder: Option<&Transponder>,
        should_stop: &dyn Fn() -> bool,
        on_events: &mut dyn FnMut(&psi::EitInfo<'_>),
    ) -> Result<()> {
        check_dvb_access()?;
        let layout = AdapterLayout::new(Path::new(DEFAULT_ROOT), config.adapter);
        let _tuner = match transponder {
            Some(transponder) => Some(open_tuned(config, &layout, transponder)?),
            None => None,
        };
        let mut source = LinuxSectionSource::open(&layout.demux(config.demux_base))?;
        source.watch_pid(psi::PID_EIT)?;
        let started = Instant::now();
        let mut last_new = started;
        let mut seen = HashSet::new();
        while started.elapsed() < Duration::from_secs(40)
            && last_new.elapsed() < Duration::from_secs(10)
            && !should_stop()
        {
            // A full buffer loses sections, but the tables repeat.
            let Ok(Some(raw)) = source.next_section(Duration::from_millis(300)) else {
                continue;
            };
            if seen.contains(&raw.data) {
                continue;
            }
            if let Some(eit) = raw.parse().and_then(|section| psi::parse_eit(&section)) {
                on_events(&eit);
                last_new = Instant::now();
                seen.insert(raw.data);
            }
        }
        Ok(())
    }

    pub fn stream_mse(
        config: &Config,
        service: &Service,
        audio_pid: Option<u16>,
        sink: &mut StreamSink<'_>,
    ) -> Result<StreamSummary> {
        check_dvb_access()?;
        let layout = AdapterLayout::new(Path::new(DEFAULT_ROOT), config.adapter);
        let video_pid = service.video_pid();
        let video = service
            .streams
            .iter()
            .find(|stream| Some(stream.pid) == video_pid)
            .map(|stream| (stream.pid, stream.stream_type));
        let audio = choose_audio(
            service
                .streams
                .iter()
                .map(|stream| (stream.pid, stream.stream_type, stream.language.as_deref())),
            audio_pid,
        );
        let mut media = MediaStream::new(video, audio, Some(service.pmt_pid))?;
        let reception = receive(config, &layout, &service.transponder)?;
        let mut pids: Vec<u16> = video.iter().chain(&audio).map(|(pid, _)| *pid).collect();
        pids.push(service.pmt_pid);
        // Teletext, subtitles and the HbbTV address.
        let text = service
            .streams
            .iter()
            .filter(|stream| matches!(stream.stream_type, 0x05 | 0x06));
        pids.extend(text.map(|stream| stream.pid));
        pids.truncate(MAX_STREAM_PIDS);
        let mut cam = select_in_cam(config, &layout, service);
        let mut packets = PidStream::open(&layout.demux(config.demux_base), &pids)?;
        let mut buffer = vec![0u8; 188 * 512];
        let mut total = 0u64;
        let wait_started = Instant::now();
        let mut last_media = wait_started;
        let mut segments = 0;
        loop {
            if let Some(cam) = &mut cam {
                cam.follow();
            }
            if media.header_sent && last_media.elapsed() >= Duration::from_secs(5) {
                return Err(Error::Timeout(
                    "Der Sender liefert keine abspielbaren Mediensegmente mehr".into(),
                ));
            }
            if !media.header_sent && wait_started.elapsed() >= Duration::from_secs(10) {
                return Err(Error::Timeout(format!(
                    "Kein abspielbares Bild oder Ton für {}. Prüfe Empfang, Medienformat und bei verschlüsselten Sendern das CI/CAM-Modul.",
                    service.display_name()
                )));
            }
            let read = {
                use sat_core::tuner::TransportStream;
                packets.read_chunk(&mut buffer)?
            };
            total += read as u64;
            if read > 0 {
                STALLS.store(0, Ordering::Relaxed);
            } else if total == 0
                && !media.header_sent
                && wait_started.elapsed() > Duration::from_secs(9)
            {
                stalled(&reception);
                return Err(Error::Tuner("Keine Transportpakete vom DVB-Gerät".into()));
            }
            let one_track_is_enough = wait_started.elapsed() > Duration::from_secs(4);
            if !media.push(&buffer[..read], one_track_is_enough, sink)? {
                break;
            }
            if media.segments != segments {
                segments = media.segments;
                last_media = Instant::now();
            }
        }
        Ok(StreamSummary {
            service_id: service.id,
            bytes: total,
            filtered_pids: pids,
        })
    }

    pub fn record_service(
        config: &Config,
        service: &Service,
        path: &Path,
        max_seconds: u64,
        should_stop: &dyn Fn() -> bool,
        check: &mut StreamCheck,
    ) -> Result<StreamSummary> {
        if let Some(parent) = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
        {
            std::fs::create_dir_all(parent)?;
        }
        let mut output = None;
        let mut next_space_check = 0;
        stream_service(config, service, &mut |chunk| {
            if should_stop() {
                return Ok(false);
            }
            if output.is_none() {
                output = Some((std::fs::File::create(path)?, Instant::now()));
            }
            let (file, started) = output.as_mut().unwrap();
            file.write_all(chunk)?;
            let second = started.elapsed().as_secs();
            check.feed(chunk, second);
            if second >= next_space_check {
                next_space_check = second + 5;
                if free_bytes(path).is_some_and(|free| free < MIN_FREE_BYTES) {
                    return Err(Error::Unsupported(DISK_FULL.into()));
                }
            }
            Ok(max_seconds == 0 || started.elapsed().as_secs() < max_seconds)
        })
    }

    pub fn lnb(config: &Config) -> Lnb {
        Lnb {
            low_local_oscillator_hz: config.lnb.low_band_hz,
            high_local_oscillator_hz: config.lnb.high_band_hz,
            band_threshold_hz: config.lnb.switch_hz,
            unicable: config.lnb.unicable.as_ref().map(|unicable| Unicable {
                slot: unicable.slot.saturating_sub(1),
                frequency_hz: u64::from(unicable.frequency_mhz) * 1_000_000,
                jess: unicable.jess,
            }),
        }
    }

    pub fn free_bytes(path: &Path) -> Option<u64> {
        sat_linuxdvb::free_bytes(path)
    }

    pub fn platform() -> &'static str {
        "linux"
    }
}

#[cfg(not(target_os = "linux"))]
mod imp {
    use super::*;

    const MESSAGE: &str = "Dieses Backend ist auf diesem Betriebssystem noch nicht implementiert. \
                           Der Daemon läuft, Senderverwaltung und Weboberfläche funktionieren, \
                           die Tuner-Anbindung fehlt.";

    pub fn probe(_config: &Config) -> Result<Vec<AdapterReport>> {
        #[cfg(windows)]
        return Ok(sat_bda::try_enumerate_adapters()?
            .into_iter()
            .map(|adapter| AdapterReport {
                index: adapter.index,
                name: adapter.name,
                frontend_count: adapter.frontend_count,
                demux_count: adapter.demux_count,
                dvr_count: adapter.dvr_count,
                ca_slot_count: adapter.ca_slot_count,
                frontends: Vec::new(),
            })
            .collect());
        #[cfg(not(windows))]
        Ok(Vec::new())
    }

    pub fn measure(_config: &Config) -> Result<LockReport> {
        Err(Error::Unsupported(MESSAGE.to_string()))
    }

    pub fn tune(_config: &Config, _transponder: &Transponder) -> Result<LockReport> {
        Err(Error::Unsupported(MESSAGE.to_string()))
    }

    pub fn ci_slots(_config: &Config) -> Result<Vec<CamReport>> {
        Err(Error::Unsupported(MESSAGE.to_string()))
    }

    pub fn scan(
        _config: &Config,
        transponders: &[Transponder],
        _options: &ScanOptions,
        _database: &mut ChannelDatabase,
        _should_stop: &dyn Fn() -> bool,
        _on_progress: &mut dyn FnMut(&ScanReport, usize),
    ) -> ScanReport {
        let mut report = ScanReport::default();
        report.scanned_transponders = transponders.len();
        report.errors.push(MESSAGE.to_string());
        report
    }

    pub fn stream_service(
        _config: &Config,
        _service: &Service,
        _sink: &mut StreamSink<'_>,
    ) -> Result<StreamSummary> {
        Err(Error::Unsupported(MESSAGE.to_string()))
    }

    pub fn collect_epg(
        _config: &Config,
        _transponder: Option<&Transponder>,
        _should_stop: &dyn Fn() -> bool,
        _on_events: &mut dyn FnMut(&sat_core::psi::EitInfo<'_>),
    ) -> Result<()> {
        Err(Error::Unsupported(MESSAGE.to_string()))
    }

    pub fn stream_mse(
        _config: &Config,
        _service: &Service,
        _audio_pid: Option<u16>,
        _sink: &mut StreamSink<'_>,
    ) -> Result<StreamSummary> {
        Err(Error::Unsupported(MESSAGE.to_string()))
    }

    pub fn record_service(
        _config: &Config,
        _service: &Service,
        _path: &std::path::Path,
        _max_seconds: u64,
        _should_stop: &dyn Fn() -> bool,
        _check: &mut StreamCheck,
    ) -> Result<StreamSummary> {
        Err(Error::Unsupported(MESSAGE.to_string()))
    }

    pub fn free_bytes(_path: &std::path::Path) -> Option<u64> {
        None
    }

    pub fn platform() -> &'static str {
        "unknown"
    }
}

pub use imp::*;

#[cfg(test)]
mod tests {
    use super::*;
    use sat_core::model::{Polarization, StreamKind};

    fn service() -> Service {
        Service {
            id: 7,
            name: "ORF 1".to_string(),
            provider: "ORF".to_string(),
            service_id: 0x132F,
            transport_stream_id: 1,
            original_network_id: 1,
            pmt_pid: 0x0064,
            pcr_pid: Some(0x0065),
            service_type: 0x19,
            scrambled: true,
            ca_system_ids: vec![0x0D95],
            lcn: Some(2),
            transponder: Transponder::new(12_692_000_000, Polarization::Horizontal, 22_000_000),
            streams: vec![
                sat_core::model::ElementaryStream {
                    pid: 0x0065,
                    stream_type: 0x1B,
                    language: None,
                    description: None,
                    kind: StreamKind::Video,
                },
                sat_core::model::ElementaryStream {
                    pid: 0x0066,
                    stream_type: 0x03,
                    language: Some("deu".to_string()),
                    description: None,
                    kind: StreamKind::Audio,
                },
            ],
            last_seen_unix: 0,
            favorite: false,
            hidden: false,
            custom_name: None,
            position: None,
        }
    }

    #[test]
    fn stream_pids_contain_pat_pmt_and_elementary_streams() {
        let pids = stream_pids(&service());
        assert_eq!(pids[0], 0x0000);
        assert_eq!(pids[1], 0x0064);
        assert!(pids.contains(&0x0065));
        assert!(pids.contains(&0x0066));
        assert!(pids.len() <= MAX_STREAM_PIDS);
    }

    #[test]
    fn duplicate_pcr_pid_is_not_repeated() {
        let pids = stream_pids(&service());
        assert_eq!(pids.iter().filter(|pid| **pid == 0x0065).count(), 1);
    }

    #[test]
    fn scan_sources_merge_database_and_config() {
        let config = Config::default();
        let mut database = ChannelDatabase::default();
        let mut db_service = service();
        db_service.transponder =
            Transponder::new(11_000_000_000, Polarization::Vertical, 27_500_000);
        let outcome_services = vec![db_service];
        let mut outcome = ScanOutcome {
            transponder: Transponder::new(11_000_000_000, Polarization::Vertical, 27_500_000),
            transport_stream_id: 1,
            original_network_id: 1,
            network_name: None,
            services: Vec::new(),
            discovered_transponders: Vec::new(),
            epg: Vec::new(),
        };
        outcome.services = outcome_services;
        database.merge_outcome(&outcome, 0);
        let sources = scan_sources(&config, &database);
        assert!(sources.iter().any(|tp| tp.frequency_hz == 11_000_000_000));
        assert!(sources.iter().any(|tp| tp.frequency_hz == 12_692_000_000));
    }
}

#[cfg(test)]
mod protocol_tests {
    use super::*;
    use sat_core::remux::{AudioDescription, StreamDescription, TrackKind, VideoDescription};

    #[test]
    fn base64_matches_rfc_vectors() {
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foo"), "Zm9v");
        assert_eq!(base64_encode(b"foob"), "Zm9vYg==");
        assert_eq!(base64_encode(b"fooba"), "Zm9vYmE=");
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
        assert_eq!(base64_encode(&[1, 2, 3]), "AQID");
    }

    #[test]
    fn media_frame_prefixes_track_and_length() {
        let frame = media_frame(TrackKind::Audio, &[4, 5, 6]);
        assert_eq!(frame[0], 1);
        assert_eq!(&frame[1..5], &[0, 0, 0, 3]);
        assert_eq!(&frame[5..], &[4, 5, 6]);
        assert_eq!(TrackKind::Video.tag(), 0);
        assert_eq!(TrackKind::Audio.tag(), 1);
    }

    #[test]
    fn media_header_carries_codecs_and_init_segments() {
        let description = StreamDescription {
            video: Some(VideoDescription {
                codec: "avc1.4d401f".to_string(),
                width: 1280,
                height: 720,
                interlaced: false,
            }),
            audio: Some(AudioDescription {
                codec: "mp4a.40.2".to_string(),
                sample_rate: 48_000,
                channels: 2,
            }),
        };
        let header = media_header(&description, Some(&[1, 2, 3]), None);
        assert!(header.ends_with('\n'));
        assert!(header.contains("avc1.4d401f"));
        assert!(header.contains("AQID"));
        assert!(header.contains("\"audio\":null"));
        let parsed: serde_json::Value = serde_json::from_str(header.trim_end()).unwrap();
        assert_eq!(parsed["video"]["width"], 1280);
        assert!(parsed["video"]["mime"]
            .as_str()
            .unwrap()
            .starts_with("video/mp4"));
    }

    #[test]
    fn media_header_reports_radio_streams() {
        let description = StreamDescription {
            video: None,
            audio: Some(AudioDescription {
                codec: "mp4a.40.2".to_string(),
                sample_rate: 44_100,
                channels: 2,
            }),
        };
        let header = media_header(&description, None, Some(&[9, 9]));
        let parsed: serde_json::Value = serde_json::from_str(header.trim_end()).unwrap();
        assert_eq!(parsed["video"], serde_json::Value::Null);
        assert_eq!(parsed["audio"]["sample_rate"], 44_100);
    }

    #[test]
    fn sanitize_builds_file_names() {
        assert_eq!(sanitize("ORF 1 HD"), "ORF-1-HD");
        assert_eq!(sanitize("ServusTV/AT"), "ServusTV-AT");
    }
}
