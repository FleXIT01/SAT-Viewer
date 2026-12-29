use crate::abi::*;
use crate::ioctl;
use sat_core::error::{Error, Result};
use sat_core::tuner::CaSlot;
use std::fs::{File, OpenOptions};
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

    pub fn send(&self, index: u8, data: &[u8]) -> Result<()> {
        if data.len() > 256 {
            return Err(Error::Cam("CAM-Nachricht länger als 256 Bytes".into()));
        }
        let mut message = CaMsg {
            index: index as u32,
            length: data.len() as u32,
            ..Default::default()
        };
        message.msg[..data.len()].copy_from_slice(data);
        ioctl::write_from(self.fd(), ioctl::iow::<CaMsg>(b'o', 133), &message)
            .map_err(|err| Error::Cam(format!("CA_SEND_MSG fehlgeschlagen: {err}")))
    }

    pub fn receive(&self, index: u8, timeout_ms: u64) -> Result<Option<Vec<u8>>> {
        if !ioctl::poll_readable(self.fd(), timeout_ms)
            .map_err(|err| Error::Cam(format!("poll auf CI-Gerät fehlgeschlagen: {err}")))?
        {
            return Ok(None);
        }
        let mut message = CaMsg {
            index: index as u32,
            ..Default::default()
        };
        ioctl::read_into(self.fd(), ioctl::ior::<CaMsg>(b'o', 132), &mut message)
            .map_err(|err| Error::Cam(format!("CA_GET_MSG fehlgeschlagen: {err}")))?;
        let length = (message.length as usize).min(message.msg.len());
        Ok(Some(message.msg[..length].to_vec()))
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

    #[test]
    fn cam_message_payload_is_copied() {
        let payload = [0x00, 0x01, 0xA0, 0x04, 0x9F, 0x80, 0x30, 0x00];
        let mut message = CaMsg {
            index: 0,
            length: payload.len() as u32,
            ..Default::default()
        };
        message.msg[..payload.len()].copy_from_slice(&payload);
        assert_eq!(message.length, 8);
        assert_eq!(&message.msg[..4], &payload[..4]);
    }
}
