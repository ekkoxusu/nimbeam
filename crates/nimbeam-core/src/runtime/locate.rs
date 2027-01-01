use crate::{Agent, DEEPSEEK_VARIABLE, GO_VARIABLE, Member, data_dir};
use std::{
    cell::RefCell,
    env, fs, io,
    path::{Path, PathBuf},
    process::Command,
    sync::OnceLock,
};

thread_local! {
    static PATH: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// Apply the login PATH to program searches on this thread without changing the process environment.
pub fn with_path<T>(path: Option<&str>, run: impl FnOnce() -> T) -> T {
    struct Restore(Option<String>);
    impl Drop for Restore {
        fn drop(&mut self) {
            PATH.set(self.0.take());
        }
    }
    let _restore = Restore(PATH.replace(path.map(str::to_owned)));
    run()
}

/// The file of this program. The first call keeps the path, as Linux reports another one after the
/// file is replaced.
pub fn own_program() -> io::Result<PathBuf> {
    static PROGRAM: OnceLock<PathBuf> = OnceLock::new();
    if let Some(path) = PROGRAM.get() {
        return Ok(path.clone());
    }
    let path = env::current_exe()?;
    Ok(PROGRAM.get_or_init(|| path).clone())
}

pub(super) fn dirs() -> Vec<PathBuf> {
    PATH.with_borrow(|path| {
        if path.is_some() {
            search_dirs(path.as_deref())
        } else {
            search_dirs(env::var("PATH").ok().as_deref())
        }
    })
}

pub(crate) fn home_dir() -> Option<String> {
    #[cfg(windows)]
    if let Ok(home) = env::var("USERPROFILE")
        && !home.is_empty()
    {
        return Some(home);
    }
    env::var("HOME").ok().filter(|h| !h.is_empty())
}

pub(crate) fn search_dirs(path: Option<&str>) -> Vec<PathBuf> {
    let home = home_dir();
    #[cfg(windows)]
    {
        windows_dirs(
            path.unwrap_or_default(),
            home.as_deref(),
            env::var("APPDATA").ok().as_deref(),
        )
    }
    #[cfg(not(windows))]
    {
        posix_dirs(path, home.as_deref())
    }
}

#[cfg(any(not(windows), test))]
pub(super) fn posix_dirs(path: Option<&str>, home: Option<&str>) -> Vec<PathBuf> {
    let path = path.filter(|p| !p.is_empty()).unwrap_or("/usr/bin:/bin");
    let mut dirs: Vec<_> = path
        .split(':')
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .collect();
    if let Some(home) = home {
        for dir in [
            ".local/bin",
            ".bun/bin",
            ".opencode/bin",
            ".grok/bin",
            ".kimi-code/bin",
            ".minimax-code/current/bin",
            ".volta/bin",
            ".npm-global/bin",
        ] {
            dirs.push(Path::new(home).join(dir));
        }
    }
    dirs.extend([
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
    ]);
    dirs
}

#[cfg(any(windows, test))]
pub(super) fn windows_dirs(path: &str, home: Option<&str>, data: Option<&str>) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let mut quoted = false;
    let mut dir = String::new();
    for ch in path.chars() {
        match ch {
            '"' => quoted = !quoted,
            ';' if !quoted => {
                if fully_qualified(&dir) {
                    dirs.push(PathBuf::from(&dir))
                }
                dir.clear();
            }
            _ => dir.push(ch),
        }
    }
    if fully_qualified(&dir) {
        dirs.push(PathBuf::from(dir))
    }
    let join = |base: &str, tail: &str| {
        PathBuf::from(format!("{}\\{tail}", base.trim_end_matches(['\\', '/'])))
    };
    if let Some(home) = home {
        dirs.push(join(home, r".local\bin"));
        dirs.push(join(home, r".bun\bin"));
    }
    if let Some(data) = data.filter(|s| !s.is_empty()) {
        dirs.push(join(data, "npm"))
    }
    dirs
}

#[cfg(any(windows, test))]
fn fully_qualified(path: &str) -> bool {
    if matches!(path.as_bytes(), [drive, b':', b'/' | b'\\', ..] if drive.is_ascii_alphabetic()) {
        return true;
    }
    if !matches!(path.as_bytes(), [b'/' | b'\\', b'/' | b'\\', ..]) {
        return false;
    }
    let mut parts = path.split(['\\', '/']).skip(2);
    let Some(first) = parts.next().filter(|s| !s.is_empty()) else {
        return false;
    };
    if matches!(first, "." | "?") {
        let Some(prefix) = parts.next().filter(|s| !s.is_empty()) else {
            return false;
        };
        if !prefix.eq_ignore_ascii_case("UNC") {
            return !prefix.ends_with(':') || parts.next().is_some();
        }
        if parts.next().is_none_or(str::is_empty) {
            return false;
        }
    }
    parts.next().is_some_and(|p| !p.is_empty())
}

pub fn locate(program: &str) -> Option<String> {
    locate_in(program, &dirs())
}

/// Whether WSL shows this folder of a Windows drive. The programs in it are for Windows.
fn on_windows_drive(dir: &Path) -> bool {
    let mut parts = dir.to_str().unwrap_or_default().split('/');
    parts.next() == Some("")
        && parts.next() == Some("mnt")
        && parts
            .next()
            .is_some_and(|drive| drive.len() == 1 && drive.as_bytes()[0].is_ascii_alphabetic())
        && env::var_os("WSL_DISTRO_NAME").is_some()
}

pub(crate) fn locate_in(program: &str, dirs: &[PathBuf]) -> Option<String> {
    if program == "git" {
        let joined = env::join_paths(dirs.iter().filter(|d| !d.as_os_str().is_empty())).ok()?;
        let found = nimbeam_git::git::find_git_in_path(Some(&joined))?;
        return found.into_os_string().into_string().ok();
    }
    #[cfg(windows)]
    let names = if Path::new(program).extension().is_some_and(|e| {
        ["exe", "cmd", "bat"]
            .iter()
            .any(|known| e.eq_ignore_ascii_case(known))
    }) {
        vec![program.to_owned()]
    } else {
        vec![format!("{program}.exe"), format!("{program}.cmd")]
    };
    #[cfg(not(windows))]
    let names = [program];
    let usable = |dir: &&PathBuf| !dir.as_os_str().is_empty() && !on_windows_drive(dir);
    for dir in dirs.iter().filter(usable) {
        for name in &names {
            let path = dir.join(name);
            if nimbeam_git::shell::is_executable(&path) {
                return path.into_os_string().into_string().ok();
            }
        }
    }
    None
}

pub(crate) fn command(
    program: &str,
    args: Vec<String>,
    folder: &str,
    direct: bool,
) -> io::Result<Command> {
    let dirs = dirs();
    let path = locate_in(program, &dirs).unwrap_or_else(|| program.into());
    if direct && !Path::new(&path).is_absolute() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    #[cfg(windows)]
    let mut cmd = windows_command(&path, args, direct)?;
    #[cfg(not(windows))]
    let mut cmd = {
        let mut cmd = Command::new(path);
        cmd.args(args);
        cmd
    };
    if !folder.is_empty() {
        cmd.current_dir(folder);
    }
    cmd.env_remove(DEEPSEEK_VARIABLE).env_remove(GO_VARIABLE);
    let path = dirs
        .iter()
        .filter_map(|p| p.to_str())
        .collect::<Vec<_>>()
        .join(if cfg!(windows) { ";" } else { ":" });
    cmd.env("PATH", path);
    super::use_proxy(&mut cmd);
    Ok(cmd)
}

pub(crate) fn account_dir(m: Member) -> Option<String> {
    (m.account != 0).then(|| format!("{}/accounts/{}", data_dir(), m.account))
}

pub(crate) fn member_command(m: Member, args: Vec<String>, folder: &str) -> io::Result<Command> {
    let profile = m.agent.profile();
    let mut cmd = command(profile.program, args, folder, false)?;
    if let Some(dir) = account_dir(m) {
        fs::create_dir_all(&dir)?;
        if profile.account_var.is_empty() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        for var in profile.token_vars {
            cmd.env_remove(var);
        }
        cmd.env(profile.account_var, dir);
    }
    Ok(cmd)
}

#[cfg(test)]
pub(super) fn is_path_entry(windows: bool, entry: &str) -> bool {
    let name = entry.split('=').next().unwrap_or_default();
    if windows {
        name.eq_ignore_ascii_case("PATH")
    } else {
        name == "PATH"
    }
}

#[cfg(any(windows, test))]
pub(super) fn batch_line(path: &str, args: &[String]) -> io::Result<String> {
    let mut line = String::new();
    for word in std::iter::once(path).chain(args.iter().map(String::as_str)) {
        if word.contains(['"', '%', '\r', '\n']) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        if !line.is_empty() {
            line.push(' ')
        }
        line.push('"');
        line.push_str(word);
        line.push('"');
    }
    Ok(line)
}

#[cfg(windows)]
pub(super) fn windows_shell() -> PathBuf {
    env::var("ComSpec")
        .ok()
        .filter(|p| fully_qualified(p))
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let root = env::var("SystemRoot")
                .ok()
                .filter(|p| fully_qualified(p))
                .unwrap_or_else(|| r"C:\Windows".into());
            Path::new(&root).join(r"System32\cmd.exe")
        })
}

#[cfg(windows)]
fn windows_command(path: &str, args: Vec<String>, direct: bool) -> io::Result<Command> {
    use std::os::windows::process::CommandExt;
    if !is_batch(path) {
        let mut cmd = Command::new(path);
        cmd.args(args);
        return Ok(cmd);
    }
    if direct {
        return crate::deepseek_node(path, args);
    }
    let mut cmd = Command::new(windows_shell());
    cmd.raw_arg(format!("/d /s /c \"{}\"", batch_line(path, &args)?));
    Ok(cmd)
}

#[cfg(windows)]
pub(crate) fn is_batch(path: &str) -> bool {
    path.trim_end_matches([' ', '.'])
        .rsplit_once('.')
        .is_some_and(|(_, s)| s.eq_ignore_ascii_case("cmd") || s.eq_ignore_ascii_case("bat"))
}

/// Whether a folder has a network path. There cmd.exe works in the folder of Windows instead.
#[cfg(windows)]
pub fn network_folder(folder: &Path) -> bool {
    use std::path::{Component, Prefix};
    let Some(Component::Prefix(prefix)) = folder.components().next() else {
        return false;
    };
    matches!(prefix.kind(), Prefix::UNC(..) | Prefix::VerbatimUNC(..))
}

/// Refuses a batch program for an agent that learns the folder only from its process.
#[cfg(windows)]
pub(crate) fn check_folder(agent: Agent, folder: &str) -> io::Result<()> {
    if matches!(agent, Agent::Claude | Agent::Pi)
        && network_folder(Path::new(folder))
        && locate(agent.program()).is_some_and(|path| is_batch(&path))
    {
        return Err(io::Error::other(nimbeam_locale::t!(
            "a program installed with npm cannot work in a network folder"
        )));
    }
    Ok(())
}

/// The agents whose program is on this computer.
pub fn installed(agents: Vec<Agent>) -> Vec<Agent> {
    let dirs = dirs();
    agents
        .into_iter()
        .filter(|a| locate_in(a.program(), &dirs).is_some())
        .collect()
}
