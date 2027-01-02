use crate::ca::CaDevice;
use sat_core::ci::{CaPmt, CamSession, ProgramState, CONNECTION_ID};
use sat_core::error::Result;
use sat_core::tuner::CaSlot;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const SLOT: u8 = 0;
const SLOT_INTERVAL: Duration = Duration::from_millis(500);
const POLL_INTERVAL: Duration = Duration::from_millis(100);
const REPLY_TIMEOUT: Duration = Duration::from_secs(5);
/// A module takes several seconds to start after the initial reset.
const ABSENT_TIMEOUT: Duration = Duration::from_secs(8);

trait CaLink {
    fn slots(&self) -> Result<Vec<CaSlot>>;
    fn reset(&self) -> Result<()>;
    fn send(&self, tpdu: &[u8]) -> Result<()>;
    fn receive(&self, timeout_ms: u64) -> Result<Option<Vec<u8>>>;
}

struct DeviceLink {
    device: CaDevice,
    path: PathBuf,
    inode: u64,
}

impl DeviceLink {
    fn open(path: &Path) -> Result<Self> {
        Ok(DeviceLink {
            device: CaDevice::open(path)?,
            path: path.to_path_buf(),
            inode: std::fs::metadata(path)?.ino(),
        })
    }
}

impl CaLink for DeviceLink {
    fn slots(&self) -> Result<Vec<CaSlot>> {
        // An open handle of an unplugged box only reports an empty slot. The
        // box gets a new device file when it returns.
        if std::fs::metadata(&self.path)?.ino() != self.inode {
            return Err(sat_core::error::Error::Tuner(
                "Das CI-Gerät wurde getrennt".into(),
            ));
        }
        self.device.slots()
    }

    fn reset(&self) -> Result<()> {
        self.device.reset()
    }

    fn send(&self, tpdu: &[u8]) -> Result<()> {
        self.device.send(SLOT, CONNECTION_ID, tpdu)
    }

    fn receive(&self, timeout_ms: u64) -> Result<Option<Vec<u8>>> {
        Ok(self
            .device
            .receive(timeout_ms)?
            .filter(|(slot, connection, _)| (*slot, *connection) == (SLOT, CONNECTION_ID))
            .map(|(_, _, tpdu)| tpdu))
    }
}

#[derive(Default)]
struct State {
    slots: Vec<CaSlot>,
    ca_system_ids: Vec<u16>,
    /// Programmes with the number of the stream that needs them, newest last.
    programs: Vec<(u64, CaPmt)>,
    program_changed: bool,
    program_state: ProgramState,
}

/// Talks to the module in the first CI slot for as long as the value exists.
/// The kernel allows one open handle, so slot queries go through here as well.
pub struct CamController {
    path: PathBuf,
    state: Arc<Mutex<State>>,
    stop: Arc<AtomicBool>,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl CamController {
    /// Returns `None` without a module in the first slot.
    pub fn start(path: &Path) -> Result<Option<Self>> {
        let device = DeviceLink::open(path)?;
        let slots = device.slots()?;
        let usable = slots.iter().any(|slot| {
            slot.num == SLOT
                && slot.module_present
                && slot.slot_type & crate::abi::CA_CI_LINK as u32 != 0
        });
        if !usable {
            return Ok(None);
        }
        // An earlier process may have left a connection open in the module.
        device.reset()?;
        let state = Arc::new(Mutex::new(State {
            slots,
            ..Default::default()
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let worker = {
            let (state, stop) = (Arc::clone(&state), Arc::clone(&stop));
            std::thread::spawn(move || drive(&device, &state, &stop))
        };
        Ok(Some(CamController {
            path: path.to_path_buf(),
            state,
            stop,
            worker: Some(worker),
        }))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// False after the device has disappeared.
    pub fn is_alive(&self) -> bool {
        self.worker
            .as_ref()
            .is_some_and(|worker| !worker.is_finished())
    }

    pub fn slots(&self) -> Vec<CaSlot> {
        self.state.lock().unwrap().slots.clone()
    }

    pub fn ca_system_ids(&self) -> Vec<u16> {
        self.state.lock().unwrap().ca_system_ids.clone()
    }

    /// Selects a programme in addition to those of other streams.
    pub fn set_program(&self, stream: u64, program: CaPmt) {
        set_program(&self.state, stream, program);
    }

    /// The module hears about it with the next change. Telling it at once could
    /// disturb the programmes that go on.
    pub fn remove_program(&self, stream: u64) {
        let mut state = self.state.lock().unwrap();
        state.programs.retain(|(owner, _)| *owner != stream);
    }

    /// Waits until the module has received the program or cannot handle it.
    pub fn wait_for_program(&self, timeout: Duration) -> ProgramState {
        wait_for_program(&self.state, timeout)
    }
}

impl Drop for CamController {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn set_program(state: &Mutex<State>, stream: u64, program: CaPmt) {
    let mut state = state.lock().unwrap();
    state.programs.retain(|(owner, _)| *owner != stream);
    let known = state.programs.iter().any(|(_, known)| *known == program);
    state.programs.push((stream, program));
    if known && state.program_state == ProgramState::Sent {
        return;
    }
    state.program_changed = true;
    state.program_state = ProgramState::Waiting;
}

fn wait_for_program(state: &Mutex<State>, timeout: Duration) -> ProgramState {
    let started = Instant::now();
    let mut last_present = started;
    loop {
        {
            let state = state.lock().unwrap();
            if state.program_state != ProgramState::Waiting {
                return state.program_state;
            }
            if state.slots.iter().any(|slot| slot.module_present) {
                last_present = Instant::now();
            }
        }
        if started.elapsed() >= timeout || last_present.elapsed() >= ABSENT_TIMEOUT {
            return ProgramState::Waiting;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn drive(link: &impl CaLink, state: &Mutex<State>, stop: &AtomicBool) {
    let mut session: Option<CamSession> = None;
    let mut next_slot_check = Instant::now();
    let mut last_sent = Instant::now();
    while !stop.load(Ordering::Relaxed) {
        if Instant::now() >= next_slot_check {
            next_slot_check = Instant::now() + SLOT_INTERVAL;
            let Ok(slots) = link.slots() else {
                // The box was unplugged. A new controller opens the new device.
                let mut state = state.lock().unwrap();
                state.slots.clear();
                state.ca_system_ids.clear();
                state.program_state = ProgramState::Waiting;
                return;
            };
            let ready = slots
                .iter()
                .any(|slot| slot.num == SLOT && slot.module_ready);
            let mut state = state.lock().unwrap();
            state.slots = slots;
            if !ready {
                session = None;
                state.ca_system_ids.clear();
                state.program_state = ProgramState::Waiting;
            } else if session.is_none() {
                session = Some(CamSession::new());
                state.program_changed = !state.programs.is_empty();
            }
        }
        let Some(cam) = &mut session else {
            std::thread::sleep(Duration::from_millis(50));
            continue;
        };
        if let Err(error) = step(link, cam, state, &mut last_sent) {
            eprintln!("CI-Modul wird neu gestartet: {error}");
            session = None;
            if let Err(error) = link.reset() {
                eprintln!("{error}");
            }
            next_slot_check = Instant::now() + SLOT_INTERVAL;
        }
    }
}

fn step(
    link: &impl CaLink,
    cam: &mut CamSession,
    state: &Mutex<State>,
    last_sent: &mut Instant,
) -> Result<()> {
    if let Some(message) = link.receive(20)? {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_secs());
        cam.on_tpdu(&message, now)?;
    }
    {
        let mut state = state.lock().unwrap();
        if std::mem::take(&mut state.program_changed) {
            let mut programs: Vec<CaPmt> = Vec::new();
            for (_, program) in &state.programs {
                programs.retain(|known| known.program_number != program.program_number);
                programs.push(program.clone());
            }
            if !programs.is_empty() {
                cam.set_programs(programs);
            }
        }
        state.program_state = cam.program_state();
        state.ca_system_ids = cam.ca_system_ids().to_vec();
    }
    let message = match cam.next_tpdu() {
        Some(message) => message,
        None if cam.awaiting_reply() => {
            if last_sent.elapsed() >= REPLY_TIMEOUT {
                return Err(sat_core::error::Error::Timeout(
                    "Das CI-Modul antwortet nicht".into(),
                ));
            }
            return Ok(());
        }
        None if last_sent.elapsed() >= POLL_INTERVAL => cam.poll_tpdu(),
        None => return Ok(()),
    };
    *last_sent = Instant::now();
    link.send(&message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sat_core::psi::{build_section, Section, TABLE_ID_PMT};
    use std::collections::VecDeque;

    /// Minimal module: opens resource manager and CA support like real ones do.
    #[derive(Default)]
    struct FakeModule {
        pending: Mutex<VecDeque<Vec<u8>>>,
        replies: Mutex<VecDeque<Vec<u8>>>,
        programs: Mutex<Vec<Vec<u8>>>,
        resets: Mutex<u32>,
        silent: AtomicBool,
        unplugged: AtomicBool,
    }

    impl CaLink for FakeModule {
        fn slots(&self) -> Result<Vec<CaSlot>> {
            if self.unplugged.load(Ordering::Relaxed) {
                return Err(sat_core::error::Error::Tuner("weg".into()));
            }
            Ok(vec![CaSlot {
                num: 0,
                slot_type: 2,
                module_present: true,
                module_ready: true,
            }])
        }

        fn reset(&self) -> Result<()> {
            *self.resets.lock().unwrap() += 1;
            Ok(())
        }

        fn send(&self, tpdu: &[u8]) -> Result<()> {
            if self.silent.load(Ordering::Relaxed) {
                return Ok(());
            }
            let mut pending = self.pending.lock().unwrap();
            let mut reply = Vec::new();
            match tpdu[0] {
                0x82 => {
                    reply.extend_from_slice(&[0x83, 1, 1]);
                    pending.push_back(vec![0x91, 4, 0, 1, 0, 0x41]);
                }
                0x81 => {
                    let data = pending.pop_front().unwrap();
                    reply.extend_from_slice(&[0xA0, data.len() as u8 + 1, 1]);
                    reply.extend_from_slice(&data);
                }
                _ => {
                    let spdu = &tpdu[3..];
                    if spdu.starts_with(&[0x90]) {
                        let session = spdu[3];
                        let answer = |tag: u8, body: &[u8]| {
                            let mut out = vec![0x90, 2, 0, session, 0x9F, 0x80, tag];
                            out.push(body.len() as u8);
                            out.extend_from_slice(body);
                            out
                        };
                        match spdu[6] {
                            0x10 => pending.push_back(answer(0x11, &[])),
                            0x12 => pending.push_back(answer(0x10, &[])),
                            0x11 => pending.push_back(vec![0x91, 4, 0, 3, 0, 0x41]),
                            0x30 => pending.push_back(answer(0x31, &[0x0D, 0x95])),
                            0x32 => self.programs.lock().unwrap().push(spdu[8..].to_vec()),
                            _ => {}
                        }
                    }
                }
            }
            let status = if pending.is_empty() { 0 } else { 0x80 };
            reply.extend_from_slice(&[0x80, 2, 1, status]);
            self.replies.lock().unwrap().push_back(reply);
            Ok(())
        }

        fn receive(&self, _timeout_ms: u64) -> Result<Option<Vec<u8>>> {
            let reply = self.replies.lock().unwrap().pop_front();
            if reply.is_none() {
                std::thread::sleep(Duration::from_millis(1));
            }
            Ok(reply)
        }
    }

    fn program(number: u16, system: u8) -> CaPmt {
        let payload = [
            0xE1, 1, 0xF0, 6, 9, 4, 0x0D, system, 0xE0, 0x64, 0x1B, 0xE1, 1, 0xF0, 0,
        ];
        let data = build_section(TABLE_ID_PMT, number, 0, 0, 0, &payload).unwrap();
        CaPmt::from_section(&Section::parse(0x64, &data).unwrap()).unwrap()
    }

    #[test]
    fn worker_ends_when_the_box_is_unplugged() {
        let module = FakeModule::default();
        module.unplugged.store(true, Ordering::Relaxed);
        drive(
            &module,
            &Mutex::new(State::default()),
            &AtomicBool::new(false),
        );
    }

    #[test]
    fn module_receives_each_selected_program() {
        let module = FakeModule::default();
        let state = Mutex::new(State::default());
        let stop = AtomicBool::new(false);
        std::thread::scope(|scope| {
            scope.spawn(|| drive(&module, &state, &stop));
            let mut results = Vec::new();
            for (number, system) in [(1, 0x95), (2, 0x95), (3, 0x01)] {
                set_program(&state, 1, program(number, system));
                results.push(wait_for_program(&state, Duration::from_secs(5)));
            }
            std::thread::sleep(Duration::from_millis(300));
            stop.store(true, Ordering::Relaxed);
            assert_eq!(
                results,
                [
                    ProgramState::Sent,
                    ProgramState::Sent,
                    ProgramState::Unsupported
                ]
            );
        });
        let programs = module.programs.lock().unwrap();
        assert_eq!(programs.len(), 2);
        assert_eq!(programs[0][..3], [3, 0, 1]);
        assert_eq!(programs[1][..3], [3, 0, 2]);
        assert_eq!(state.lock().unwrap().ca_system_ids, [0x0D95]);
        assert_eq!(*module.resets.lock().unwrap(), 0);
    }

    #[test]
    fn streams_share_the_module() {
        let module = FakeModule::default();
        let state = Mutex::new(State::default());
        let stop = AtomicBool::new(false);
        std::thread::scope(|scope| {
            scope.spawn(|| drive(&module, &state, &stop));
            for (stream, number) in [(1, 7), (2, 8), (3, 7)] {
                set_program(&state, stream, program(number, 0x95));
                wait_for_program(&state, Duration::from_secs(5));
            }
            std::thread::sleep(Duration::from_millis(300));
            stop.store(true, Ordering::Relaxed);
        });
        // The second one is sent together with the first one, which the third one shares.
        let programs = module.programs.lock().unwrap();
        let sent: Vec<&[u8]> = programs.iter().map(|program| &program[..3]).collect();
        assert_eq!(sent, [[3, 0, 7], [1, 0, 7], [2, 0, 8]]);
    }

    #[test]
    fn silent_module_is_reset() {
        let module = FakeModule::default();
        module.silent.store(true, Ordering::Relaxed);
        let mut cam = CamSession::new();
        let state = Mutex::new(State::default());
        let mut last_sent = Instant::now();
        step(&module, &mut cam, &state, &mut last_sent).unwrap();
        last_sent -= REPLY_TIMEOUT;
        assert!(step(&module, &mut cam, &state, &mut last_sent).is_err());
    }
}
