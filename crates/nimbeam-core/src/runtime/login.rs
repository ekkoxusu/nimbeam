/// The login shell started after the first frame.
pub struct Login {
    child: super::process::Process,
    out: super::keys::Secret,
    pub until_ns: u64,
}

pub(crate) const PATH_BEGIN: &str = "__NIMBEAM_PATH_BEGIN__";
pub(crate) const PATH_END: &str = "__NIMBEAM_PATH_END__";
pub(crate) const LOGIN_NS: u64 = 10000000000;
pub(crate) const LOGIN_BYTES: u64 = 1048576;

use super::{
    Wake,
    keys::Secret,
    process::{Message, Output, Process},
};
use crate::{Usage, valid_token};
use std::{env, path::Path, process::Command};

pub(super) fn login_shell() -> String {
    if let Ok(shell) = env::var("SHELL")
        && Path::new(&shell).is_absolute()
        && Path::new(&shell).is_file()
    {
        return shell;
    }
    if cfg!(target_os = "macos") {
        "/bin/zsh"
    } else {
        "/bin/sh"
    }
    .into()
}

/// Reads the PATH that the login shell has printed and joins it with the inherited one.
/// `terminal` is whether this process was started from a terminal.
pub(super) fn login_path(text: &str, inherited: Option<&str>, terminal: bool) -> Option<String> {
    let (_, rest) = text.split_once(&format!("\n{PATH_BEGIN}\n"))?;
    let (path, _) = rest.split_once(&format!("\n{PATH_END}\n"))?;
    if path.contains(['\n', '\r', '\0']) {
        return None;
    }
    let dirs = path
        .split(':')
        .filter(|p| p.starts_with('/'))
        .collect::<Vec<_>>();
    if dirs.is_empty() {
        return None;
    }
    let login = dirs.join(":");
    let inherited = inherited
        .filter(|s| !s.is_empty())
        .unwrap_or("/usr/bin:/bin");
    let system = |p: &str| {
        ["/usr/", "/bin", "/sbin", "/snap/"]
            .iter()
            .any(|s| p.starts_with(s))
    };
    Some(if !terminal || inherited.split(':').all(system) {
        format!("{login}:{inherited}")
    } else {
        format!("{inherited}:{login}")
    })
}

/// The variables of the login shell, for those this process was started without.
#[derive(Default)]
pub struct Environment(Secret);

impl Environment {
    pub(crate) fn login(&self, name: &str) -> Option<&str> {
        let bytes = &self.0.0;
        let end = if bytes.contains(&0) { 0 } else { b'\n' };
        bytes.split(|&b| b == end).find_map(|line| {
            let value = std::str::from_utf8(line).ok()?.strip_prefix(name)?;
            value.strip_prefix('=').filter(|v| !v.is_empty())
        })
    }

    pub fn get(&self, name: &str) -> Option<String> {
        let own = env::var(name).ok().filter(|v| !v.is_empty());
        own.or_else(|| self.login(name).map(Into::into))
    }
}

/// An interactive shell stops when it reaches for a terminal it does not control.
#[cfg(unix)]
pub(super) fn leave_terminal(cmd: &mut Command) {
    use std::os::unix::process::CommandExt;
    // SAFETY: Between fork and exec the closure only calls open, ioctl and close.
    unsafe {
        cmd.pre_exec(|| {
            let tty = libc::open(c"/dev/tty".as_ptr(), libc::O_RDWR | libc::O_CLOEXEC);
            if tty >= 0 {
                libc::ioctl(tty, libc::TIOCNOTTY as _, 0);
                libc::close(tty);
            }
            Ok(())
        });
    }
}

pub fn poll_login(
    pending: Option<Login>,
    now_ns: u64,
    path: &mut Option<String>,
    usage: &mut Usage,
    environment: &mut Environment,
    wake: &Wake,
) -> Option<Login> {
    let mut login = match pending {
        Some(login) => login,
        None => {
            let mut cmd = Command::new(login_shell());
            let read = format!(
                "printf '\\n{PATH_BEGIN}\\n' && /usr/bin/printenv PATH && printf '{PATH_END}\\n\\000' && /usr/bin/env -0 || /usr/bin/printenv || true"
            );
            cmd.args(["-ilc", &read])
                .env_remove(crate::DEEPSEEK_VARIABLE)
                .env_remove(crate::GO_VARIABLE);
            #[cfg(unix)]
            leave_terminal(&mut cmd);
            let child = Process::spawn(
                cmd,
                false,
                Output::Capture(LOGIN_BYTES as usize),
                false,
                &[],
                wake,
            )
            .ok()?;
            Login {
                child,
                out: Secret::default(),
                until_ns: now_ns.saturating_add(LOGIN_NS),
            }
        }
    };
    if now_ns >= login.until_ns {
        return None;
    }
    while let Some(msg) = login.child.receive() {
        match msg {
            Message::Failed => return None,
            Message::Out(bytes) => login.out = bytes,
            _ => {}
        }
    }
    if !login.child.eof || !login.child.exited {
        return Some(login);
    }
    if login.child.code == Some(0) {
        let bytes = &login.out.0;
        let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
        // A desktop started from a text console passes on "linux".
        let terminal = env::var("TERM").is_ok_and(|t| !matches!(t.as_str(), "" | "dumb" | "linux"));
        *path = login_path(
            std::str::from_utf8(&bytes[..end]).unwrap_or_default(),
            env::var("PATH").ok().as_deref(),
            terminal,
        );
        if end < bytes.len() {
            *environment = Environment(Secret(bytes[end + 1..].to_vec()));
        }
        if usage.deepseek.environment.is_empty()
            && let Some(key) = environment.login(crate::DEEPSEEK_VARIABLE)
            && valid_token(key.as_bytes())
        {
            usage.deepseek.environment = key.into();
        }
        if usage.go_key.environment.is_empty()
            && let Some(key) = environment.login(crate::GO_VARIABLE)
            && valid_token(key.as_bytes())
        {
            usage.go_key.environment = key.into();
        }
    }
    None
}

/// A program on Windows starts with the variables that a login shell gives elsewhere.
#[cfg(windows)]
pub(crate) fn read_login() -> Vec<(String, String)> {
    env::vars_os()
        .filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?)))
        .filter(|(name, _)| !name.starts_with('='))
        .collect()
}

/// Waits for the variables of the login shell. The list is empty when it gives none.
#[cfg(not(windows))]
pub(crate) fn read_login() -> Vec<(String, String)> {
    let (tx, rx) = std::sync::mpsc::channel();
    let notify = std::sync::Arc::new(move || {
        let _ = tx.send(());
    });
    let wake = Wake::new(notify, 0);
    let mut path = None;
    let mut environment = Environment::default();
    let start = std::time::Instant::now();
    let mut login = None;
    loop {
        let now = start.elapsed().as_nanos() as u64;
        wake.begin_pass();
        let usage = &mut Usage::default();
        login = poll_login(login, now, &mut path, usage, &mut environment, &wake);
        let Some(login) = &login else { break };
        let rest = std::time::Duration::from_nanos(login.until_ns.saturating_sub(now));
        let _ = rx.recv_timeout(rest);
    }
    let lines = environment.0.0.split(|&b| b == 0);
    let mut all: Vec<_> = lines
        .filter_map(|line| {
            let (name, value) = std::str::from_utf8(line).ok()?.split_once('=')?;
            let own = matches!(name, "" | "PATH" | "PWD" | "OLDPWD" | "SHLVL" | "_");
            (!own).then(|| (name.into(), value.into()))
        })
        .collect();
    all.extend(path.map(|path| ("PATH".into(), path)));
    all
}
