use crate::abi::*;
use crate::ioctl;
use sat_core::error::{Error, Result};
use sat_core::tuner::CaSlot;
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};

pub struct CaDevice {
    file: File,
    path: PathBuf,
}

impl CaDevice {
    pub fn open(path: &Path) -> Result<Self> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .open(path)
            .map_err(|err| {
                Error::Cam(format!(
                    "CI-Gerät {} lässt sich nicht öffnen: {err}",
                    path.display()
                ))
            })?;
        Ok(CaDevice {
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

    pub fn caps(&self) -> Result<CaCaps> {
        let mut caps = CaCaps::default();
        ioctl::read_into(self.fd(), ioctl::ior::<CaCaps>(b'o', 129), &mut caps)
            .map_err(|err| Error::Cam(format!("CA_GET_CAP fehlgeschlagen: {err}")))?;
        Ok(caps)
    }

    pub fn descr_info(&self) -> Result<CaDescrInfo> {
        let mut info = CaDescrInfo::default();
        ioctl::read_into(self.fd(), ioctl::ior::<CaDescrInfo>(b'o', 131), &mut info)
            .map_err(|err| Error::Cam(format!("CA_GET_DESCR_INFO fehlgeschlagen: {err}")))?;
        Ok(info)
    }

    pub fn slot_info(&self, slot: u8) -> Result<CaSlotInfo> {
        let mut info = CaSlotInfo {
            num: slot as i32,
            ..Default::default()
        };
        ioctl::read_into(self.fd(), ioctl::ior::<CaSlotInfo>(b'o', 130), &mut info)
            .map_err(|err| Error::Cam(format!("CA_GET_SLOT_INFO fehlgeschlagen: {err}")))?;
        Ok(info)
    }

    pub fn slots(&self) -> Result<Vec<CaSlot>> {
        let caps = self.caps()?;
        let mut slots = Vec::new();
        for index in 0..caps.slot_num {
            if let Ok(info) = self.slot_info(index as u8) {
                slots.push(CaSlot {
                    num: info.num as u8,
                    slot_type: info.slot_type as u32,
                    module_present: info.flags & CA_CI_MODULE_PRESENT != 0,
                    module_ready: info.flags & CA_CI_MODULE_READY != 0,
                });
            }
        }
        Ok(slots)
    }

    pub fn reset(&self) -> Result<()> {
        ioctl::none(self.fd(), ioctl::io(b'o', 128))
            .map_err(|err| Error::Cam(format!("CA_RESET fehlgeschlagen: {err}")))
    }

    /// Writes one TPDU. The kernel expects slot and connection in front of it.
    pub fn send(&self, slot: u8, connection: u8, tpdu: &[u8]) -> Result<()> {
        let mut message = vec![slot, connection];
        message.extend_from_slice(tpdu);
        (&self.file)
            .write_all(&message)
            .map_err(|err| Error::Cam(format!("Schreiben an das CI-Modul fehlgeschlagen: {err}")))
    }

    /// Returns slot, connection and TPDU of the next message.
    pub fn receive(&self, timeout_ms: u64) -> Result<Option<(u8, u8, Vec<u8>)>> {
        if !ioctl::poll_readable(self.fd(), timeout_ms)
            .map_err(|err| Error::Cam(format!("poll auf CI-Gerät fehlgeschlagen: {err}")))?
        {
            return Ok(None);
        }
        let mut buffer = vec![0u8; 64 * 1024];
        let read = (&self.file)
            .read(&mut buffer)
            .map_err(|err| Error::Cam(format!("Lesen vom CI-Modul fehlgeschlagen: {err}")))?;
        if read < 2 {
            return Ok(None);
        }
        Ok(Some((buffer[0], buffer[1], buffer[2..read].to_vec())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slot_flags_map_to_module_state() {
        let info = CaSlotInfo {
            num: 0,
            slot_type: CA_CI_LINK,
            flags: CA_CI_MODULE_PRESENT | CA_CI_MODULE_READY,
        };
        assert!(info.flags & CA_CI_MODULE_PRESENT != 0);
        assert!(info.flags & CA_CI_MODULE_READY != 0);
        let empty = CaSlotInfo::default();
        assert!(!(empty.flags & CA_CI_MODULE_PRESENT != 0));
    }
}
