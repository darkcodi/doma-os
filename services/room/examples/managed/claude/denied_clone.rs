//! One scalar from the verified guest thread. A seccomp refusal can skip
//! sys_enter, so ask perf for just DI (clone flags on x86-64) at sys_exit.
use std::{
    ffi::CString,
    fs, io,
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
};

const PAGE: usize = 4096;
const ENABLE: libc::c_ulong = libc::_IO(b'$' as u32, 0);
const SET_FILTER: libc::c_ulong = libc::_IOW::<*const libc::c_char>(b'$' as u32, 6);

pub(super) struct Sample {
    event: OwnedFd,
    map: *mut u64,
}

impl Sample {
    pub(super) fn watch(trace: &Path, pid: i32) -> io::Result<Self> {
        let filter = CString::new(format!(
            "common_pid == {pid} && id == {} && ret == -{}",
            libc::SYS_clone,
            libc::EPERM
        ))?;
        // perf_event_attr v3. No inheritance, raw events, stack or other registers.
        let mut attr = [0u64; 12];
        attr[0] = 2 | (96 << 32); // PERF_TYPE_TRACEPOINT, size
        attr[1] = fs::read_to_string(trace.join("id"))?
            .trim()
            .parse()
            .map_err(io::Error::other)?;
        attr[2] = 1; // every matching event
        attr[3] = 1 << 12; // PERF_SAMPLE_REGS_USER
        attr[5] = 1; // disabled until filtered
        attr[10] = 1 << 5; // PERF_REG_X86_DI
        // SAFETY: The kernel reads the 96-byte structure during the call.
        let fd = unsafe { libc::syscall(libc::SYS_perf_event_open, &attr, pid, -1, -1, 8) };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: A successful open returns one new close-on-exec descriptor.
        let event = unsafe { OwnedFd::from_raw_fd(fd as i32) };
        // SAFETY: The filter is NUL terminated and remains live for the call.
        if unsafe { libc::ioctl(event.as_raw_fd(), SET_FILTER, filter.as_ptr()) } < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: A writable mapping with an untouched tail means the kernel
        // cannot overwrite unread records. One metadata page and one data page.
        let map = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                2 * PAGE,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                event.as_raw_fd(),
                0,
            )
        };
        if map == libc::MAP_FAILED {
            return Err(io::Error::last_os_error());
        }
        let sample = Self {
            event,
            map: map.cast(),
        };
        // SAFETY: PERF_EVENT_IOC_ENABLE takes integer flags.
        if unsafe { libc::ioctl(sample.event.as_raw_fd(), ENABLE, 0) } < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(sample)
    }

    pub(super) fn flags(self) -> Option<u32> {
        // SAFETY: The perf metadata's data_head at offset 1024 publishes
        // the first complete record. The page is aligned and lives until drop.
        unsafe {
            let head = (&*self.map.add(128).cast::<AtomicU64>()).load(Ordering::Acquire);
            if head < 24
                || self.map.add(130).read_volatile() != PAGE as u64
                || self.map.add(131).read_volatile() != PAGE as u64
            {
                return None;
            }
            let data = self.map.byte_add(PAGE);
            decode(data.cast::<[u64; 3]>().read_volatile())
        }
    }
}

impl Drop for Sample {
    fn drop(&mut self) {
        // SAFETY: Only this instance owns these two pages.
        unsafe {
            libc::munmap(self.map.cast(), 2 * PAGE);
        }
    }
}

fn decode([header, abi, flags]: [u64; 3]) -> Option<u32> {
    // PERF_RECORD_SAMPLE, one 64-bit register, PERF_SAMPLE_REGS_ABI_64.
    if header as u32 != 9 || header >> 48 != 24 || abi != 2 {
        return None;
    }
    u32::try_from(flags).ok()
}

#[test]
fn only_one_complete_clone_flag_word_is_reported() {
    let header = (24 << 48) | 9;
    assert_eq!(decode([header, 2, 0x10000011]), Some(0x10000011));
    assert_eq!(decode([header, 2, 1 << 40]), None);
    assert_eq!(decode([header, 1, 17]), None);
    assert_eq!(decode([(32 << 48) | 9, 2, 17]), None);
    assert_eq!(decode([(24 << 48) | 2, 2, 17]), None);
}
