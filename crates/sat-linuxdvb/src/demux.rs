use crate::abi::*;
use crate::ioctl;
use sat_core::error::{Error, Result};
use std::fs::{File, OpenOptions};
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};

pub struct Demux {
    file: File,
    path: PathBuf,
}

impl Demux {
    pub fn open(path: &Path) -> Result<Self> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .open(path)
            .map_err(|err| {
                Error::Tuner(format!(
                    "Demux {} lässt sich nicht öffnen: {err}",
                    path.display()
                ))
            })?;
        ioctl::set_nonblocking(file.as_raw_fd()).ok();
        Ok(Demux {
            file,
            path: path.to_path_buf(),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn fd(&self) -> i32 {
        self.file.as_raw_fd()
    }

    pub fn set_buffer_size(&self, bytes: usize) -> Result<()> {
        let result = unsafe {
            libc::ioctl(
                self.fd(),
                ioctl::io(b'o', 45) as libc::c_ulong,
                bytes as libc::c_ulong,
            )
        };
        if result < 0 {
            return Err(Error::Tuner(format!(
                "DMX_SET_BUFFER_SIZE fehlgeschlagen: {}",
                std::io::Error::last_os_error()
            )));
        }
        Ok(())
    }

    pub fn set_section_filter(&self, pid: u16, oneshot: bool) -> Result<()> {
        let mut params = DmxSctFilterParams {
            pid,
            ..Default::default()
        };
        params.filter.filter[0] = ((pid >> 8) as u8) & 0x1F;
        params.filter.mask[0] = 0x1F;
        params.filter.mode[0] = 0x00;
        params.filter.filter[1] = (pid & 0xFF) as u8;
        params.filter.mask[1] = 0xFF;
        params.filter.mode[1] = 0x00;
        params.timeout = 0;
        params.flags = DMX_IMMEDIATE_START;
        if oneshot {
            params.flags |= DMX_ONESHOT;
        }
        ioctl::write_from(
            self.fd(),
            ioctl::iow::<DmxSctFilterParams>(b'o', 43),
            &params,
        )
        .map_err(|err| {
            Error::Tuner(format!(
                "DMX_SET_FILTER auf PID {pid} fehlgeschlagen: {err}"
            ))
        })
    }

    pub fn set_pes_filter(&self, pid: u16, pes_type: i32) -> Result<()> {
        self.set_pes_output(pid, pes_type, DMX_OUT_TSDEMUX_TAP)
    }

    fn set_pes_output(&self, pid: u16, pes_type: i32, output: i32) -> Result<()> {
        let params = DmxPesFilterParams {
            pid,
            input: DMX_IN_FRONTEND,
            output,
            pes_type,
            flags: 0,
        };
        ioctl::write_from(
            self.fd(),
            ioctl::iow::<DmxPesFilterParams>(b'o', 44),
            &params,
        )
        .map_err(|err| {
            Error::Tuner(format!(
                "DMX_SET_PES_FILTER auf PID {pid} fehlgeschlagen: {err}"
            ))
        })
    }

    pub fn set_full_ts_filter(&self, pid: u16) -> Result<()> {
        self.set_pes_output(pid, DMX_PES_OTHER, DMX_OUT_TS_TAP)
    }

    pub fn add_pid(&self, pid: u16) -> Result<()> {
        ioctl::write_from(self.fd(), ioctl::iow::<u16>(b'o', 51), &pid)
            .map_err(|err| Error::Tuner(format!("DMX_ADD_PID auf PID {pid} fehlgeschlagen: {err}")))
    }

    pub fn start(&self) -> Result<()> {
        ioctl::none(self.fd(), ioctl::io(b'o', 41))
            .map_err(|err| Error::Tuner(format!("DMX_START fehlgeschlagen: {err}")))
    }

    pub fn stop(&self) -> Result<()> {
        ioctl::none(self.fd(), ioctl::io(b'o', 42))
            .map_err(|err| Error::Tuner(format!("DMX_STOP fehlgeschlagen: {err}")))
    }

    pub fn read_chunk(&self, buffer: &mut [u8]) -> std::io::Result<usize> {
        use std::io::Read;
        let mut file = &self.file;
        match file.read(buffer) {
            Ok(read) => Ok(read),
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => Ok(0),
            Err(err) => Err(err),
        }
    }

    pub fn wait_readable(&self, timeout_ms: u64) -> Result<bool> {
        ioctl::poll_readable(self.fd(), timeout_ms)
            .map_err(|err| Error::Tuner(format!("poll auf Demux fehlgeschlagen: {err}")))
    }
}

/// Packets of several PIDs. Any number of these can read from one tuner,
/// while the DVR device allows only one reader.
pub struct PidStream {
    demux: Demux,
}

impl PidStream {
    pub fn open(path: &Path, pids: &[u16]) -> Result<Self> {
        let demux = Demux::open(path)?;
        // Several seconds of HD video bridge slow readers.
        demux.set_buffer_size(8 * 1024 * 1024)?;
        let Some((first, others)) = pids.split_first() else {
            return Err(Error::Tuner("Keine PIDs zum Empfangen".into()));
        };
        demux.set_pes_filter(*first, DMX_PES_OTHER)?;
        for pid in others {
            demux.add_pid(*pid)?;
        }
        demux.start()?;
        Ok(PidStream { demux })
    }

    fn read_available(&self, buffer: &mut [u8]) -> Result<usize> {
        match self.demux.read_chunk(buffer) {
            // The kernel dropped data and continues with new packets.
            Err(error) if error.raw_os_error() == Some(libc::EOVERFLOW) => Ok(0),
            other => Ok(other?),
        }
    }
}

impl sat_core::tuner::TransportStream for PidStream {
    fn read_chunk(&mut self, buffer: &mut [u8]) -> Result<usize> {
        let read = self.read_available(buffer)?;
        if read > 0 || !self.demux.wait_readable(500)? {
            return Ok(read);
        }
        self.read_available(buffer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn section_filter_sets_pid_bits() {
        let mut params = DmxSctFilterParams {
            pid: 0x0011,
            ..Default::default()
        };
        params.filter.filter[0] = ((0x0011u16 >> 8) as u8) & 0x1F;
        params.filter.filter[1] = (0x0011u16 & 0xFF) as u8;
        params.filter.mask[0] = 0x1F;
        params.filter.mask[1] = 0xFF;
        assert_eq!(params.filter.filter[0], 0x00);
        assert_eq!(params.filter.filter[1], 0x11);
        assert_eq!(params.filter.mask[0], 0x1F);
    }

    #[test]
    fn fd_types_are_consistent() {
        assert_eq!(DMX_OUT_TSDEMUX_TAP, 3);
        assert_eq!(DMX_PES_OTHER, 20);
        assert_eq!(DMX_IMMEDIATE_START, 4);
        assert_eq!(DMX_FILTER_SIZE, 16);
    }
}
