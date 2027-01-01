//! Windows 上的伪终端：ConPTY（`CreatePseudoConsole`）和在其中运行的进程。

#![allow(unsafe_code)]

#[path = "conpty/api.rs"]
mod api;

use std::collections::VecDeque;
use std::ffi::c_void;
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use windows_sys::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0};
use windows_sys::Win32::System::Console::{COORD, HPCON, SetConsoleCtrlHandler};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT, JOB_OBJECT_LIMIT_BREAKAWAY_OK,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JobObjectBasicProcessIdList, JobObjectExtendedLimitInformation, QueryInformationJobObject,
    SetInformationJobObject, TerminateJobObject,
};
use windows_sys::Win32::System::Pipes::CreatePipe;
use windows_sys::Win32::System::Threading::{
    CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT, CreateProcessW, DeleteProcThreadAttributeList,
    EXTENDED_STARTUPINFO_PRESENT, GetExitCodeProcess, GetProcessId, INFINITE,
    InitializeProcThreadAttributeList, OpenProcess, PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE,
    PROCESS_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    ResumeThread, STARTF_USESTDHANDLES, STARTUPINFOEXW, TerminateProcess,
    UpdateProcThreadAttribute, WaitForSingleObject,
};

use winc_pty::protocol::{RAW_CMD_TAIL, Size};

pub type Pid = u32;
pub const FALLBACK_SHELL: &[u8] = b"cmd.exe";
pub const HOME: &[u8] = b"USERPROFILE";

pub struct Command<'a> {
    pub program: &'a [u8],
    #[allow(dead_code)]
    pub argv0: &'a [u8],
    pub args: &'a [Vec<u8>],
    pub cwd: &'a [u8],
    pub env: &'a [(Vec<u8>, Vec<u8>)],
    pub size: Size,
}

const PENDING_MAX: usize = 4 << 20;
const WRITE_CHUNK: usize = 64 << 10;

#[derive(Default)]
struct Pending {
    bytes: VecDeque<u8>,
    closed: bool,
    abandoned: bool,
}

#[derive(Default)]
struct Buffer {
    pending: Mutex<Pending>,
    room: Condvar,
}

impl Buffer {
    fn lock(&self) -> std::sync::MutexGuard<'_, Pending> {
        self.pending.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[derive(Default)]
struct Outgoing {
    chunk: Mutex<(Option<Vec<u8>>, bool)>,
    ready: Condvar,
}

pub struct Pty {
    api: &'static api::Api,
    console: Mutex<Option<HPCON>>,
    input: Arc<Outgoing>,
    output: Arc<Buffer>,
    process: OwnedHandle,
    job: OwnedHandle,
    all: AtomicBool,
}

impl Pty {
    pub fn spawn(command: &Command<'_>) -> io::Result<Pty> {
        let (input_read, input) = pipe()?;
        let (output, output_write) = pipe()?;
        // SAFETY: input_read and output_write are valid pipes until dropped below.
        let created = unsafe {
            api::create(
                coord(command.size),
                input_read.as_raw_handle() as HANDLE,
                output_write.as_raw_handle() as HANDLE,
            )
        };
        drop((input_read, output_write));
        let (api, console) = created?;
        let pty = start(command, console).map(|(process, job)| Pty {
            api,
            console: Mutex::new(Some(console)),
            input: write_in_background(File::from(input)),
            output: Arc::default(),
            process,
            job,
            all: AtomicBool::new(false),
        });
        let pty = match pty {
            Ok(pty) => pty,
            Err(error) => {
                // SAFETY: console was created by api and is not shared with any other owner.
                unsafe { close_in_background(api, console) };
                return Err(error);
            }
        };
        read_in_background(File::from(output), pty.output.clone());
        watch_exit(&pty.process);
        Ok(pty)
    }

    pub fn read(&self, buf: &mut [u8]) -> io::Result<usize> {
        take(&self.output, buf)
    }

    pub fn has_output(&self) -> bool {
        let pending = self.output.lock();
        !pending.bytes.is_empty() || pending.closed
    }

    pub fn abandon_output(&self) {
        self.output.lock().abandoned = true;
        self.output.room.notify_all();
    }

    pub fn write(&self, buf: &[u8]) -> io::Result<usize> {
        let mut chunk = (self.input.chunk.lock()).unwrap_or_else(PoisonError::into_inner);
        match &*chunk {
            (_, true) => Err(io::ErrorKind::BrokenPipe.into()),
            (Some(_), false) => Err(io::ErrorKind::WouldBlock.into()),
            (None, false) => {
                let n = buf.len().min(WRITE_CHUNK);
                chunk.0 = Some(buf[..n].to_vec());
                self.input.ready.notify_one();
                Ok(n)
            }
        }
    }

    pub fn resize(&self, size: Size) {
        if let Some(console) = *self.console.lock().unwrap_or_else(PoisonError::into_inner) {
            // SAFETY: mutex guards console against concurrent close by hang_up.
            unsafe { (self.api.resize)(console, coord(size)) };
        }
    }

    pub fn hang_up(&self) {
        let console = self
            .console
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(console) = console {
            if !self.all.load(Ordering::Relaxed)
                && let Err(error) = set_limits(&self.job, limit_flags(false))
            {
                eprintln!("terminal helper: {error}");
            }
            // SAFETY: console was taken from the mutex and is closed exactly once.
            unsafe { close_in_background(self.api, console) };
        }
    }

    pub fn hang_up_group(&self) {
        self.hang_up();
    }

    pub fn stop_all(&self) {
        self.all.store(true, Ordering::Relaxed);
    }

    pub fn kill(&self, _reaped: bool) {
        if self.all.load(Ordering::Relaxed) {
            // SAFETY: job handle is owned and open.
            unsafe { TerminateJobObject(self.job.as_raw_handle() as HANDLE, 1) };
        }
        // SAFETY: process handle is owned and open.
        unsafe { TerminateProcess(self.process.as_raw_handle() as HANDLE, 1) };
    }

    pub fn try_wait(&self) -> Option<(i32, Option<u8>)> {
        let handle = self.process.as_raw_handle() as HANDLE;
        // SAFETY: handle is valid and timeout 0 polls without blocking.
        if unsafe { WaitForSingleObject(handle, 0) } != WAIT_OBJECT_0 {
            return None;
        }
        let closed = self.output.lock().closed;
        if !closed {
            self.hang_up();
            self.kill(true);
            return None;
        }
        let mut code = 0;
        // SAFETY: handle is valid and code points to a local u32.
        unsafe { GetExitCodeProcess(handle, &mut code) };
        Some((code as i32, None))
    }

    pub fn foreground_group(&self) -> Option<Pid> {
        None
    }

    pub fn session(&self) -> Pid {
        // SAFETY: The handle of the process is open.
        unsafe { GetProcessId(self.process.as_raw_handle() as HANDLE) }
    }

    /// The program the shell has started last, or the shell.
    pub fn foreground(&self) -> Option<(Pid, String)> {
        #[repr(C)]
        struct Ids {
            assigned: u32,
            listed: u32,
            ids: [usize; 64],
        }
        // SAFETY: Zeros are valid in a struct of integers.
        let mut found: Ids = unsafe { std::mem::zeroed() };
        // SAFETY: The handle is open and the size is that of the struct. A list that is too short
        // is filled as far as it goes.
        unsafe {
            QueryInformationJobObject(
                self.job.as_raw_handle() as HANDLE,
                JobObjectBasicProcessIdList,
                (&raw mut found).cast(),
                size_of::<Ids>() as u32,
                std::ptr::null_mut(),
            )
        };
        let (shell, listed) = (self.session(), (found.listed as usize).min(found.ids.len()));
        let mut ids = found.ids[..listed].iter().map(|&id| id as Pid);
        let pid = ids.rfind(|&id| id != shell).unwrap_or(shell);
        Some((pid, program_name(pid)))
    }
}

impl Drop for Pty {
    fn drop(&mut self) {
        self.hang_up();
        (self.input.chunk.lock())
            .unwrap_or_else(PoisonError::into_inner)
            .1 = true;
        self.input.ready.notify_one();
        self.abandon_output();
    }
}

fn program_name(pid: Pid) -> String {
    let (mut path, mut size) = ([0; 1024], 1024);
    // SAFETY: The buffer has the given size, and the handle is closed by its owner.
    let known = unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        !process.is_null() && {
            let process = OwnedHandle::from_raw_handle(process);
            let handle = process.as_raw_handle() as HANDLE;
            QueryFullProcessImageNameW(handle, 0, path.as_mut_ptr(), &mut size) != 0
        }
    };
    let path = String::from_utf16_lossy(&path[..if known { size as usize } else { 0 }]);
    let name = Path::new(&path).file_stem();
    name.map_or_else(
        || pid.to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

pub fn hang_up_job(_job: Pid) {}
pub fn kill_job(_job: Pid, _session: Option<Pid>) {}
pub fn job_alive(_job: Pid) -> bool {
    false
}

pub fn user_shell(env: &[(Vec<u8>, Vec<u8>)]) -> Option<Vec<u8>> {
    let var = |name: &str| {
        env.iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name.as_bytes()))
            .map(|(_, v)| String::from_utf8_lossy(v).into_owned())
    };
    let path = var("PATH").unwrap_or_default();
    let pwsh = (path.split(';'))
        .filter(|dir| !dir.is_empty())
        .map(|dir| Path::new(dir).join("pwsh.exe"))
        .find(|candidate| candidate.is_file());
    let root = var("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    let builtin = Path::new(&root).join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    pwsh.or_else(|| builtin.is_file().then_some(builtin))
        .map(|found| found.to_string_lossy().into_owned().into_bytes())
}

fn waker() -> &'static (Mutex<bool>, Condvar) {
    static WAKER: OnceLock<(Mutex<bool>, Condvar)> = OnceLock::new();
    WAKER.get_or_init(|| (Mutex::new(false), Condvar::new()))
}

pub fn wake() {
    let (flag, condvar) = waker();
    *flag.lock().unwrap_or_else(PoisonError::into_inner) = true;
    condvar.notify_one();
}

pub fn wait(timeout: Option<Duration>) {
    let (flag, condvar) = waker();
    let mut woken = flag.lock().unwrap_or_else(PoisonError::into_inner);
    match timeout {
        Some(timeout) => {
            woken = condvar
                .wait_timeout_while(woken, timeout, |woken| !*woken)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        None => {
            woken = condvar
                .wait_while(woken, |woken| !*woken)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }
    *woken = false;
}

fn stdin() -> &'static Arc<Buffer> {
    static STDIN: OnceLock<Arc<Buffer>> = OnceLock::new();
    STDIN.get_or_init(Arc::default)
}

pub fn restore_ctrl_c() {
    // SAFETY: passing null handler with 0 restores default Ctrl+C handling.
    unsafe { SetConsoleCtrlHandler(None, 0) };
}

pub fn read_stdin_in_background() {
    read_in_background(io::stdin(), stdin().clone());
}

pub fn stdin_pending() -> bool {
    let pending = stdin().lock();
    !pending.bytes.is_empty() || pending.closed
}

pub fn read_stdin(buf: &mut [u8]) -> io::Result<usize> {
    take(stdin(), buf)
}

fn take(buffer: &Buffer, buf: &mut [u8]) -> io::Result<usize> {
    let mut pending = buffer.lock();
    if pending.bytes.is_empty() {
        return if pending.closed {
            Ok(0)
        } else {
            Err(io::ErrorKind::WouldBlock.into())
        };
    }
    let n = pending.bytes.read(buf)?;
    buffer.room.notify_all();
    Ok(n)
}

fn read_in_background(mut source: impl Read + Send + 'static, buffer: Arc<Buffer>) {
    std::thread::spawn(move || {
        let mut buf = vec![0; 64 << 10];
        loop {
            let read = source.read(&mut buf);
            let mut shared = buffer.lock();
            match read {
                Ok(n) if n > 0 && !shared.abandoned => shared.bytes.extend(&buf[..n]),
                Ok(n) if n > 0 => continue,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                _ => {
                    shared.closed = true;
                    drop(shared);
                    wake();
                    break;
                }
            }
            drop(shared);
            wake();
            let full =
                |pending: &mut Pending| pending.bytes.len() >= PENDING_MAX && !pending.abandoned;
            let waited = buffer.room.wait_while(buffer.lock(), full);
            drop(waited.unwrap_or_else(PoisonError::into_inner));
        }
    });
}

fn write_in_background(mut pipe: File) -> Arc<Outgoing> {
    let outgoing = Arc::<Outgoing>::default();
    let shared = Arc::clone(&outgoing);
    std::thread::spawn(move || {
        loop {
            let chunk = {
                let waiting = |chunk: &mut (Option<Vec<u8>>, bool)| chunk.0.is_none() && !chunk.1;
                let held = shared.chunk.lock().unwrap_or_else(PoisonError::into_inner);
                let mut held = (shared.ready.wait_while(held, waiting))
                    .unwrap_or_else(PoisonError::into_inner);
                match held.0.clone() {
                    Some(chunk) if !held.1 => chunk,
                    _ => {
                        held.1 = true;
                        return;
                    }
                }
            };
            let written = pipe.write_all(&chunk);
            let mut held = shared.chunk.lock().unwrap_or_else(PoisonError::into_inner);
            held.0 = None;
            held.1 |= written.is_err();
            drop(held);
            wake();
        }
    });
    outgoing
}

unsafe fn close_in_background(api: &'static api::Api, console: HPCON) {
    let close = move || {
        // SAFETY: caller guarantees console is uniquely owned and open.
        unsafe { (api.close)(console) };
    };
    if std::thread::Builder::new().spawn(close).is_err() {
        close();
    }
}

fn watch_exit(process: &OwnedHandle) {
    let Ok(process) = process.try_clone() else {
        return;
    };
    std::thread::spawn(move || {
        // SAFETY: cloned process handle stays valid for the duration of the wait.
        unsafe { WaitForSingleObject(process.as_raw_handle() as HANDLE, INFINITE) };
        wake();
    });
}

fn pipe() -> io::Result<(OwnedHandle, OwnedHandle)> {
    let (mut read, mut write): (HANDLE, HANDLE) = (std::ptr::null_mut(), std::ptr::null_mut());
    // SAFETY: read and write point to valid local handles.
    if unsafe { CreatePipe(&mut read, &mut write, std::ptr::null(), 0) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: CreatePipe returned two newly created handles owned here.
    Ok(unsafe {
        (
            OwnedHandle::from_raw_handle(read),
            OwnedHandle::from_raw_handle(write),
        )
    })
}

fn start(command: &Command<'_>, console: HPCON) -> io::Result<(OwnedHandle, OwnedHandle)> {
    let mut line = command_line(command);
    let env = environment_block(command.env);
    let cwd = wide(&String::from_utf8_lossy(command.cwd));

    let mut size = 0;
    // SAFETY: queries required attribute list size into local size.
    unsafe { InitializeProcThreadAttributeList(std::ptr::null_mut(), 1, 0, &mut size) };
    let mut attributes = vec![0u8; size];
    let list = attributes.as_mut_ptr().cast::<c_void>();
    // SAFETY: attributes has the exact size returned above and lives until DeleteProcThreadAttributeList.
    let ready = unsafe {
        InitializeProcThreadAttributeList(list, 1, 0, &mut size) != 0
            && UpdateProcThreadAttribute(
                list,
                0,
                PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE as usize,
                console as *const c_void,
                size_of::<HPCON>(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            ) != 0
    };
    if !ready {
        return Err(io::Error::last_os_error());
    }

    // SAFETY: zeroed STARTUPINFOEXW is valid before setting cb and fields.
    let mut startup: STARTUPINFOEXW = unsafe { std::mem::zeroed() };
    startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
    startup.lpAttributeList = list;
    startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    startup.StartupInfo.hStdInput = INVALID_HANDLE_VALUE;
    startup.StartupInfo.hStdOutput = INVALID_HANDLE_VALUE;
    startup.StartupInfo.hStdError = INVALID_HANDLE_VALUE;
    // SAFETY: zeroed PROCESS_INFORMATION is valid output storage for CreateProcessW.
    let mut info: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: line, env, cwd, and startup are NUL-terminated and live for the call.
    let created = unsafe {
        CreateProcessW(
            std::ptr::null(),
            line.as_mut_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            0,
            EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT | CREATE_SUSPENDED,
            env.as_ptr().cast(),
            cwd.as_ptr(),
            &startup.StartupInfo,
            &mut info,
        )
    };
    // SAFETY: list was initialized above and is no longer needed.
    unsafe { DeleteProcThreadAttributeList(list) };
    if created == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: CreateProcessW returned owned process and thread handles.
    let (process, thread) = unsafe {
        (
            OwnedHandle::from_raw_handle(info.hProcess),
            OwnedHandle::from_raw_handle(info.hThread),
        )
    };
    let job = new_job();
    let assigned = job.as_ref().is_ok_and(|job| {
        // SAFETY: job and process are valid owned handles.
        unsafe {
            AssignProcessToJobObject(
                job.as_raw_handle() as HANDLE,
                process.as_raw_handle() as HANDLE,
            ) != 0
        }
    });
    // SAFETY: thread is a valid suspended thread handle.
    unsafe { ResumeThread(thread.as_raw_handle() as HANDLE) };
    if !assigned {
        eprintln!("terminal helper: failed to assign process to job object");
    }
    Ok((process, job?))
}

fn new_job() -> io::Result<OwnedHandle> {
    // SAFETY: CreateJobObjectW with null pointers creates an anonymous job object.
    let job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
    if job.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: job is a valid newly created handle owned here.
    let job = unsafe { OwnedHandle::from_raw_handle(job) };
    set_limits(&job, limit_flags(true))?;
    Ok(job)
}

fn limit_flags(kill_on_close: bool) -> JOB_OBJECT_LIMIT {
    if kill_on_close {
        JOB_OBJECT_LIMIT_BREAKAWAY_OK | JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
    } else {
        JOB_OBJECT_LIMIT_BREAKAWAY_OK
    }
}

fn set_limits(job: &OwnedHandle, flags: JOB_OBJECT_LIMIT) -> io::Result<()> {
    // SAFETY: zeroed JOBOBJECT_EXTENDED_LIMIT_INFORMATION is valid before setting LimitFlags.
    let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
    limits.BasicLimitInformation.LimitFlags = flags;
    // SAFETY: job is valid and limits points to a local struct of exact size.
    let set = unsafe {
        SetInformationJobObject(
            job.as_raw_handle() as HANDLE,
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        )
    };
    if set == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn coord(size: Size) -> COORD {
    COORD {
        X: size.cols.min(i16::MAX as u16) as i16,
        Y: size.rows.min(i16::MAX as u16) as i16,
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn command_line(command: &Command<'_>) -> Vec<u16> {
    let mut line = quote(&String::from_utf8_lossy(command.program));
    let (args, raw) = match command.args {
        [args @ .., marker, script] if marker == RAW_CMD_TAIL => (args, Some(script)),
        args => (args, None),
    };
    for arg in args {
        line.push(' ');
        line.push_str(&quote(&String::from_utf8_lossy(arg)));
    }
    if let Some(script) = raw {
        line.push(' ');
        line.push_str(&String::from_utf8_lossy(script));
    }
    wide(&line)
}

pub(crate) fn quote(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains([' ', '\t', '\n', '\x0b', '"']) {
        return arg.to_owned();
    }
    let mut out = String::from('"');
    let mut backslashes = 0;
    for c in arg.chars() {
        match c {
            '\\' => backslashes += 1,
            '"' => {
                out.extend(std::iter::repeat_n('\\', backslashes * 2 + 1));
                out.push('"');
                backslashes = 0;
            }
            c => {
                out.extend(std::iter::repeat_n('\\', backslashes));
                out.push(c);
                backslashes = 0;
            }
        }
    }
    out.extend(std::iter::repeat_n('\\', backslashes * 2));
    out.push('"');
    out
}

fn environment_block(env: &[(Vec<u8>, Vec<u8>)]) -> Vec<u16> {
    let mut pairs: Vec<(String, String)> = env
        .iter()
        .map(|(k, v)| {
            let end = v.iter().position(|&b| b == 0).unwrap_or(v.len());
            (
                String::from_utf8_lossy(k).into_owned(),
                String::from_utf8_lossy(&v[..end]).into_owned(),
            )
        })
        .filter(|(k, _)| !k.is_empty() && !k.contains(['=', '\0']))
        .collect();
    pairs.sort_by_key(|(k, _)| k.to_uppercase());
    let mut block: Vec<u16> = Vec::new();
    for (k, v) in pairs {
        block.extend(format!("{k}={v}").encode_utf16());
        block.push(0);
    }
    if block.is_empty() {
        block.push(0);
    }
    block.push(0);
    block
}
