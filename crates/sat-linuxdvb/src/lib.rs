#![cfg(target_os = "linux")]

pub mod abi;
pub mod adapter;
pub mod ca;
pub mod cam;
pub mod demux;
pub mod dvr;
pub mod frontend;
pub mod ioctl;

/// Free space for normal users on the disk that contains `path`.
pub fn free_bytes(path: &std::path::Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut info = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: the path ends with a zero byte and the call fills `info` if it returns 0.
    let info = unsafe {
        if libc::statvfs(path.as_ptr(), info.as_mut_ptr()) != 0 {
            return None;
        }
        info.assume_init()
    };
    #[allow(clippy::unnecessary_cast)]
    Some(info.f_bavail as u64 * info.f_frsize as u64)
}

pub use adapter::{
    adapter_path, enumerate_adapters, AdapterLayout, LinuxDvr, LinuxSectionSource, LinuxTuner,
    DEFAULT_ROOT,
};
pub use ca::CaDevice;
pub use cam::CamController;
pub use demux::{Demux, PidStream};
pub use dvr::DvrStream;
pub use frontend::{build_tune_properties, Frontend, FrontendInfo, Lnb, Unicable};
