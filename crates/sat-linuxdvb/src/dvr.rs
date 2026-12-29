use crate::ioctl;
use sat_core::error::{Error, Result};
use std::fs::{File, OpenOptions};
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};

pub struct DvrStream {
    file: File,
    path: PathBuf,
}

impl DvrStream {
    pub fn open(path: &Path) -> Result<Self> {
        let file = OpenOptions::new().read(true).open(path).map_err(|err| {
            Error::Tuner(format!(
                "DVR-Gerät {} lässt sich nicht öffnen: {err}",
                path.display()
            ))
        })?;
        ioctl::set_nonblocking(file.as_raw_fd()).ok();
        Ok(DvrStream {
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

    pub fn read_available(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        use std::io::Read;
        match self.file.read(buffer) {
            Ok(read) => Ok(read),
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => Ok(0),
            Err(err) => Err(err),
        }
    }

    pub fn wait_readable(&self, timeout_ms: u64) -> Result<bool> {
        ioctl::poll_readable(self.fd(), timeout_ms)
            .map_err(|err| Error::Tuner(format!("poll auf DVR fehlgeschlagen: {err}")))
    }
}

impl sat_core::tuner::TransportStream for DvrStream {
    fn read_chunk(&mut self, buffer: &mut [u8]) -> Result<usize> {
        let read = self.read_available(buffer)?;
        if read > 0 {
            return Ok(read);
        }
        if !self.wait_readable(500)? {
            return Ok(0);
        }
        Ok(self.read_available(buffer)?)
    }
}
