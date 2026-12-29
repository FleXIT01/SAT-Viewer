use std::io;

pub const IOC_NRBITS: u64 = 8;
pub const IOC_TYPEBITS: u64 = 8;
pub const IOC_SIZEBITS: u64 = 14;
pub const IOC_NRSHIFT: u64 = 0;
pub const IOC_TYPESHIFT: u64 = IOC_NRSHIFT + IOC_NRBITS;
pub const IOC_SIZESHIFT: u64 = IOC_TYPESHIFT + IOC_TYPEBITS;
pub const IOC_DIRSHIFT: u64 = IOC_SIZESHIFT + IOC_SIZEBITS;

pub const IOC_NONE: u64 = 0;
pub const IOC_WRITE: u64 = 1;
pub const IOC_READ: u64 = 2;

pub const fn ioc(dir: u64, kind: u8, nr: u8, size: usize) -> u64 {
    (dir << IOC_DIRSHIFT)
        | ((size as u64 & ((1 << IOC_SIZEBITS) - 1)) << IOC_SIZESHIFT)
        | ((kind as u64) << IOC_TYPESHIFT)
        | ((nr as u64) << IOC_NRSHIFT)
}

pub const fn io(kind: u8, nr: u8) -> u64 {
    ioc(IOC_NONE, kind, nr, 0)
}

pub const fn ior<T>(kind: u8, nr: u8) -> u64 {
    ioc(IOC_READ, kind, nr, std::mem::size_of::<T>())
}

pub const fn iow<T>(kind: u8, nr: u8) -> u64 {
    ioc(IOC_WRITE, kind, nr, std::mem::size_of::<T>())
}

pub fn read_into<T>(fd: i32, request: u64, value: &mut T) -> io::Result<()> {
    let result = unsafe {
        libc::ioctl(
            fd,
            request as libc::c_ulong,
            value as *mut T as *mut libc::c_void,
        )
    };
    if result < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

pub fn write_from<T>(fd: i32, request: u64, value: &T) -> io::Result<()> {
    let result = unsafe {
        libc::ioctl(
            fd,
            request as libc::c_ulong,
            value as *const T as *mut libc::c_void,
        )
    };
    if result < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

pub fn none(fd: i32, request: u64) -> io::Result<()> {
    let result = unsafe { libc::ioctl(fd, request as libc::c_ulong) };
    if result < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

pub fn set_nonblocking(fd: i32) -> io::Result<()> {
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags < 0 {
        return Err(io::Error::last_os_error());
    }
    let result = unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) };
    if result < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub fn poll_readable(fd: i32, timeout_ms: u64) -> io::Result<bool> {
    let mut pollfd = libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    let result = unsafe { libc::poll(&mut pollfd, 1, timeout_ms.min(i32::MAX as u64) as i32) };
    if result < 0 {
        let error = io::Error::last_os_error();
        if error.kind() == io::ErrorKind::Interrupted {
            return Ok(false);
        }
        return Err(error);
    }
    Ok(result > 0 && pollfd.revents & libc::POLLIN != 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_codes_match_kernel_headers() {
        assert_eq!(ior::<crate::abi::DvbFrontendInfo>(b'o', 61), 2_158_522_173);
        assert_eq!(ior::<u32>(b'o', 69), 2_147_774_277);
        assert_eq!(iow::<crate::abi::DtvProperties>(b'o', 82), 1_074_818_898);
        assert_eq!(ior::<crate::abi::DtvProperties>(b'o', 83), 2_148_560_723);
        assert_eq!(
            iow::<crate::abi::DvbDiseqcMasterCmd>(b'o', 63),
            1_074_229_055
        );
        assert_eq!(io(b'o', 65), 28_481);
        assert_eq!(
            iow::<crate::abi::DmxSctFilterParams>(b'o', 43),
            1_077_702_443
        );
        assert_eq!(
            iow::<crate::abi::DmxPesFilterParams>(b'o', 44),
            1_075_081_004
        );
        assert_eq!(io(b'o', 45), 28_461);
        assert_eq!(io(b'o', 41), 28_457);
        assert_eq!(io(b'o', 42), 28_458);
        assert_eq!(io(b'o', 128), 28_544);
        assert_eq!(ior::<crate::abi::CaCaps>(b'o', 129), 2_148_560_769);
        assert_eq!(ior::<crate::abi::CaSlotInfo>(b'o', 130), 2_148_298_626);
        assert_eq!(ior::<crate::abi::CaDescrInfo>(b'o', 131), 2_148_036_483);
        assert_eq!(ior::<crate::abi::CaMsg>(b'o', 132), 2_165_075_844);
        assert_eq!(iow::<crate::abi::CaMsg>(b'o', 133), 1_091_334_021);
    }

    #[test]
    fn struct_sizes_match_kernel_abi() {
        assert_eq!(std::mem::size_of::<crate::abi::DvbFrontendInfo>(), 168);
        assert_eq!(std::mem::size_of::<crate::abi::DtvProperty>(), 76);
        assert_eq!(std::mem::size_of::<crate::abi::DtvProperties>(), 16);
        assert_eq!(std::mem::size_of::<crate::abi::DmxSctFilterParams>(), 60);
        assert_eq!(std::mem::size_of::<crate::abi::DmxPesFilterParams>(), 20);
        assert_eq!(std::mem::size_of::<crate::abi::CaMsg>(), 268);
        assert_eq!(std::mem::size_of::<crate::abi::CaSlotInfo>(), 12);
        assert_eq!(std::mem::size_of::<crate::abi::CaCaps>(), 16);
        assert_eq!(std::mem::size_of::<crate::abi::CaDescrInfo>(), 8);
        assert_eq!(std::mem::size_of::<crate::abi::DvbDiseqcMasterCmd>(), 7);
    }
}
