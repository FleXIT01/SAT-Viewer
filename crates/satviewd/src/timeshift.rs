//! Keeps the last hours of the running channel on disk.
//!
//! The stream is split into files of equal size. Positions count from the start
//! of the channel, also after the oldest files were deleted.

use sat_core::error::{Error, Result};
use sat_core::ts::TS_PACKET_SIZE;
use std::collections::VecDeque;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// About three minutes of an HD channel.
const PART: u64 = TS_PACKET_SIZE as u64 * 1_000_000;

fn part_path(directory: &Path, index: u64) -> PathBuf {
    directory.join(format!("{index:06}.part"))
}

/// The running channel, shared by the writer and its viewers.
pub struct Timeshift {
    pub service_id: u32,
    directory: PathBuf,
    part: u64,
    /// First and last byte that can be read.
    range: Mutex<(u64, u64)>,
    first_clock: OnceLock<u64>,
    viewers: AtomicUsize,
    last_viewer: Mutex<Instant>,
    stop: AtomicBool,
    finished: AtomicBool,
    pub problem: Mutex<Option<String>>,
}

pub struct Viewer<'a>(&'a Timeshift);

impl Drop for Viewer<'_> {
    fn drop(&mut self) {
        *self.0.last_viewer.lock().unwrap() = Instant::now();
        self.0.viewers.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Timeshift {
    /// Deletes what an earlier channel has left.
    pub fn new(directory: PathBuf, service_id: u32) -> Result<Self> {
        Self::with_part(directory, service_id, PART)
    }

    fn with_part(directory: PathBuf, service_id: u32, part: u64) -> Result<Self> {
        clear(&directory)?;
        std::fs::create_dir_all(&directory)?;
        Ok(Timeshift {
            service_id,
            directory,
            part,
            range: Mutex::new((0, 0)),
            first_clock: OnceLock::new(),
            viewers: AtomicUsize::new(0),
            last_viewer: Mutex::new(Instant::now()),
            stop: AtomicBool::new(false),
            finished: AtomicBool::new(false),
            problem: Mutex::new(None),
        })
    }

    pub fn watch(&self) -> Viewer<'_> {
        self.viewers.fetch_add(1, Ordering::SeqCst);
        Viewer(self)
    }

    pub fn is_running(&self) -> bool {
        !self.stop.load(Ordering::SeqCst) && !self.finished.load(Ordering::SeqCst)
    }

    pub fn is_finished(&self) -> bool {
        self.finished.load(Ordering::SeqCst)
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
    }

    /// Whether the writer should go on. A short gap between two viewers occurs
    /// with every jump.
    pub fn is_wanted(&self) -> bool {
        self.is_running()
            && (self.viewers.load(Ordering::SeqCst) > 0
                || self.last_viewer.lock().unwrap().elapsed() < Duration::from_secs(4))
    }

    /// The writer calls this at its end.
    pub fn finish(&self, problem: Option<String>) {
        *self.problem.lock().unwrap() = problem;
        self.finished.store(true, Ordering::SeqCst);
        clear(&self.directory).ok();
    }

    pub fn range(&self) -> (u64, u64) {
        *self.range.lock().unwrap()
    }

    /// Clock value at position zero, which is kept after that part is deleted.
    pub fn first_clock(&self, find: impl FnOnce() -> Option<u64>) -> Option<u64> {
        if let Some(clock) = self.first_clock.get() {
            return Some(*clock);
        }
        let clock = find()?;
        Some(*self.first_clock.get_or_init(|| clock))
    }
}

/// Removes the directory if it contains nothing but parts.
pub fn clear(directory: &Path) -> Result<()> {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return Ok(());
    };
    for entry in entries.flatten() {
        if entry.path().extension().is_some_and(|kind| kind == "part") {
            std::fs::remove_file(entry.path())?;
        }
    }
    std::fs::remove_dir(directory)?;
    Ok(())
}

pub struct Writer<'a> {
    timeshift: &'a Timeshift,
    keep: Duration,
    /// The start of each part that still exists.
    starts: VecDeque<Instant>,
    file: Option<File>,
    position: u64,
}

impl<'a> Writer<'a> {
    pub fn new(timeshift: &'a Timeshift, keep: Duration) -> Self {
        Writer {
            timeshift,
            keep,
            starts: VecDeque::new(),
            file: None,
            position: 0,
        }
    }

    /// `disk_is_full` lets go of the oldest part before the time is over.
    pub fn write(&mut self, mut data: &[u8], disk_is_full: &dyn Fn() -> bool) -> Result<()> {
        while !data.is_empty() {
            let part = self.timeshift.part;
            let free = (part - self.position % part) as usize;
            if free as u64 == part {
                let path = part_path(&self.timeshift.directory, self.position / part);
                self.file = Some(File::create(path)?);
                self.starts.push_back(Instant::now());
                self.forget_old_parts(disk_is_full)?;
            }
            let (now, later) = data.split_at(free.min(data.len()));
            self.file.as_mut().unwrap().write_all(now)?;
            self.position += now.len() as u64;
            self.timeshift.range.lock().unwrap().1 = self.position;
            data = later;
        }
        Ok(())
    }

    fn forget_old_parts(&mut self, disk_is_full: &dyn Fn() -> bool) -> Result<()> {
        // A part is old when the next one is.
        while self.starts.len() > 2 && (self.starts[1].elapsed() > self.keep || disk_is_full()) {
            self.starts.pop_front();
            let index = {
                let mut range = self.timeshift.range.lock().unwrap();
                let index = range.0 / self.timeshift.part;
                range.0 += self.timeshift.part;
                index
            };
            std::fs::remove_file(part_path(&self.timeshift.directory, index))?;
        }
        if disk_is_full() {
            return Err(Error::Unsupported(crate::backend::DISK_FULL.into()));
        }
        Ok(())
    }
}

/// Reads a single file or the parts of a running channel.
pub enum Source<'a> {
    File(File),
    Parts {
        timeshift: &'a Timeshift,
        position: u64,
        open: Option<(u64, File)>,
    },
}

impl<'a> Source<'a> {
    pub fn parts(timeshift: &'a Timeshift) -> Self {
        Source::Parts {
            timeshift,
            position: 0,
            open: None,
        }
    }

    /// First and last readable byte.
    pub fn range(&self) -> Result<(u64, u64)> {
        match self {
            Source::File(file) => Ok((0, file.metadata()?.len())),
            Source::Parts { timeshift, .. } => Ok(timeshift.range()),
        }
    }

    pub fn jump(&mut self, to: u64) -> Result<()> {
        match self {
            Source::File(file) => {
                file.seek(SeekFrom::Start(to))?;
            }
            Source::Parts { position, .. } => *position = to,
        }
        Ok(())
    }

    /// Returns 0 if nothing more was written yet.
    pub fn read(&mut self, buffer: &mut [u8]) -> Result<usize> {
        let (timeshift, position, open) = match self {
            Source::File(file) => return Ok(file.read(buffer)?),
            Source::Parts {
                timeshift,
                position,
                open,
            } => (timeshift, position, open),
        };
        let (first, last) = timeshift.range();
        if *position < first {
            // The viewer paused for longer than the limit.
            *position = first;
        }
        let index = *position / timeshift.part;
        let offset = *position % timeshift.part;
        let length = (last - (*position).min(last))
            .min(timeshift.part - offset)
            .min(buffer.len() as u64) as usize;
        if length == 0 {
            return Ok(0);
        }
        if open.as_ref().map(|(index, _)| *index) != Some(index) {
            *open = Some((index, File::open(part_path(&timeshift.directory, index))?));
        }
        let (_, file) = open.as_mut().unwrap();
        file.seek(SeekFrom::Start(offset))?;
        let read = file.read(&mut buffer[..length])?;
        *position += read as u64;
        Ok(read)
    }

    pub fn read_at(&mut self, offset: u64, length: usize) -> Result<Vec<u8>> {
        self.jump(offset)?;
        let mut data = vec![0; length];
        let mut filled = 0;
        while filled < length {
            match self.read(&mut data[filled..])? {
                0 => break,
                read => filled += read,
            }
        }
        data.truncate(filled);
        Ok(data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_positions_after_old_parts_are_gone() {
        let directory =
            std::env::temp_dir().join(format!("satviewer-timeshift-{}", std::process::id()));
        let timeshift = Timeshift::with_part(directory.clone(), 1, 1000).unwrap();
        let mut writer = Writer::new(&timeshift, Duration::from_secs(3600));
        let data: Vec<u8> = (0..5500u32).map(|value| (value / 7) as u8).collect();
        for chunk in data.chunks(333) {
            writer.write(chunk, &|| false).unwrap();
        }
        assert_eq!(timeshift.range(), (0, 5500));
        let mut source = Source::parts(&timeshift);
        assert_eq!(source.read_at(900, 2200).unwrap(), data[900..3100]);

        // Nothing is kept longer than needed.
        writer.keep = Duration::ZERO;
        writer.write(&[9; 600], &|| false).unwrap();
        assert_eq!(timeshift.range(), (5000, 6100));
        assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 2);
        assert_eq!(source.read_at(5400, 100).unwrap(), data[5400..]);
        // A viewer that waited too long goes on with the oldest data.
        source.jump(1200).unwrap();
        let mut buffer = [0; 50];
        assert_eq!(source.read(&mut buffer).unwrap(), 50);
        assert_eq!(buffer, data[5000..5050]);

        assert!(timeshift.is_wanted());
        timeshift.stop();
        assert!(!timeshift.is_wanted());
        assert!(writer.write(&[0; 2000], &|| true).is_err());
        timeshift.finish(None);
        assert!(!directory.exists());
    }
}
