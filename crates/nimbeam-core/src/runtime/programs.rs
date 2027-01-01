//! The programs that run in a shell of a terminal.

use std::time::Duration;

/// Whether a shell has a program in front, or one in the background that began within this time.
/// What began before belongs to the prompt of the shell.
pub fn runs_programs(shell: system::Pid, within: Duration) -> bool {
    // The clocks of the processes are coarse.
    let within = within + Duration::from_millis(50);
    system::in_front(shell) || system::ages(shell).any(|age| age <= within)
}

/// A process whose age is not readable counts as new.
#[cfg(unix)]
mod system {
    use std::{io, time::Duration};

    pub type Pid = i32;

    /// The ages of the other processes in the session of the shell.
    pub fn ages(shell: Pid) -> impl Iterator<Item = Duration> {
        // SAFETY: The call only reads the session of a process.
        let inside =
            move |&pid: &i32| pid > 1 && pid != shell && unsafe { libc::getsid(pid) } == shell;
        all()
            .into_iter()
            .filter(inside)
            .filter_map(|pid| match look(pid) {
                Ok(Look { ended: true, .. }) => None,
                Ok(look) => Some(look.age),
                Err(e) => (e.kind() == io::ErrorKind::PermissionDenied).then_some(Duration::ZERO),
            })
    }

    pub fn in_front(shell: Pid) -> bool {
        look(shell).is_ok_and(|look| look.front > 0 && look.front != look.group)
    }

    struct Look {
        group: i32,
        /// The group in front on the terminal.
        front: i32,
        age: Duration,
        ended: bool,
    }

    #[cfg(target_os = "macos")]
    fn all() -> Vec<i32> {
        let mut all = vec![0; 4096];
        loop {
            let size = std::mem::size_of_val(&all[..]) as i32;
            // SAFETY: The pointer and the size describe the vector.
            let count = unsafe { libc::proc_listallpids(all.as_mut_ptr().cast(), size) };
            let count = count.max(0) as usize;
            if count < all.len() {
                all.truncate(count);
                return all;
            }
            all.resize(all.len() * 2, 0)
        }
    }

    #[cfg(target_os = "macos")]
    fn look(pid: i32) -> io::Result<Look> {
        let mut info = std::mem::MaybeUninit::<libc::proc_bsdinfo>::uninit();
        let size = std::mem::size_of_val(&info) as i32;
        // SAFETY: The pointer and the size describe the structure, which is read only when filled.
        let info = unsafe {
            let at = info.as_mut_ptr().cast();
            if libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, at, size) != size {
                return Err(io::Error::last_os_error());
            }
            info.assume_init()
        };
        let start = Duration::new(info.pbi_start_tvsec, info.pbi_start_tvusec as u32 * 1000);
        let now = std::time::UNIX_EPOCH.elapsed().unwrap_or_default();
        Ok(Look {
            group: info.pbi_pgid as i32,
            front: info.e_tpgid as i32,
            age: now.saturating_sub(start),
            ended: info.pbi_status == libc::SZOMB,
        })
    }

    #[cfg(not(target_os = "macos"))]
    fn all() -> Vec<i32> {
        let all = std::fs::read_dir("/proc").into_iter().flatten().flatten();
        all.filter_map(|entry| entry.file_name().to_str()?.parse().ok())
            .collect()
    }

    #[cfg(not(target_os = "macos"))]
    fn look(pid: i32) -> io::Result<Look> {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat"))?;
        // The other values follow the name in brackets.
        let (_, rest) = stat.rsplit_once(')').ok_or(io::ErrorKind::InvalidData)?;
        let parts: Vec<_> = rest.split_whitespace().collect();
        let number = |at: usize| parts.get(at).and_then(|part| part.parse::<i64>().ok());
        let mut now = std::mem::MaybeUninit::<libc::timespec>::zeroed();
        // SAFETY: The call fills the structure, which is valid with zeros too.
        let (now, second) = unsafe {
            libc::clock_gettime(libc::CLOCK_BOOTTIME, now.as_mut_ptr());
            (now.assume_init(), libc::sysconf(libc::_SC_CLK_TCK).max(1))
        };
        let now = Duration::new(now.tv_sec as u64, now.tv_nsec as u32);
        let start = number(19).unwrap_or_default() as f64 / second as f64;
        Ok(Look {
            group: number(2).unwrap_or_default() as i32,
            front: number(5).unwrap_or_default() as i32,
            age: now.saturating_sub(Duration::from_secs_f64(start.max(0.))),
            ended: matches!(parts.first(), Some(&("Z" | "X"))),
        })
    }
}

#[cfg(windows)]
mod system {
    use std::{
        os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
        time::{Duration, UNIX_EPOCH},
    };
    use windows_sys::Win32::{
        Foundation::{FILETIME, INVALID_HANDLE_VALUE},
        System::{
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
                TH32CS_SNAPPROCESS,
            },
            Threading::{GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
        },
    };

    pub type Pid = u32;

    /// The ages of the programs that the shell has started.
    pub fn ages(shell: Pid) -> impl Iterator<Item = Duration> {
        let children = all().into_iter().filter(move |found| found.1 == shell);
        children.map(|(pid, _)| age(pid).unwrap_or_default())
    }

    /// Windows has no group in front.
    pub fn in_front(_: Pid) -> bool {
        false
    }

    /// Each process with its parent, without the consoles.
    fn all() -> Vec<(u32, u32)> {
        let mut found = Vec::new();
        // SAFETY: The entry has its size set, and the handle is closed by its owner.
        unsafe {
            let all = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if all == INVALID_HANDLE_VALUE {
                return found;
            }
            let all = OwnedHandle::from_raw_handle(all);
            let mut entry: PROCESSENTRY32W = std::mem::zeroed();
            entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
            let mut more = Process32FirstW(all.as_raw_handle(), &mut entry);
            while more != 0 {
                let name = entry
                    .szExeFile
                    .split(|&c| c == 0)
                    .next()
                    .unwrap_or_default();
                if !String::from_utf16_lossy(name).eq_ignore_ascii_case("conhost.exe") {
                    found.push((entry.th32ProcessID, entry.th32ParentProcessID))
                }
                more = Process32NextW(all.as_raw_handle(), &mut entry)
            }
        }
        found
    }

    fn age(pid: u32) -> Option<Duration> {
        /// The seconds between the first day of this clock and that of Unix.
        const FIRST: u64 = 11_644_473_600;
        let mut times = [FILETIME::default(); 4];
        // SAFETY: The handle is closed by its owner, and each pointer names one of the times.
        unsafe {
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if process.is_null() {
                return None;
            }
            let process = OwnedHandle::from_raw_handle(process);
            let [start, end, kernel, user] = &mut times;
            if GetProcessTimes(process.as_raw_handle(), start, end, kernel, user) == 0 {
                return None;
            }
        }
        let start = u64::from(times[0].dwHighDateTime) << 32 | u64::from(times[0].dwLowDateTime);
        let start = Duration::from_micros(start / 10).checked_sub(Duration::from_secs(FIRST))?;
        Some(UNIX_EPOCH.elapsed().ok()?.saturating_sub(start))
    }
}
