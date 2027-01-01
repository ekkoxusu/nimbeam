//! Project folders on other computers, reached over SSH.
//! A small program on the host runs the code of this library there.

mod askpass;
pub(crate) mod call;
mod connect;
mod gate;
pub(crate) mod held;
mod keep;
mod line;
mod serve;
mod shell;
mod wsl;

pub use askpass::*;
pub(crate) use call::{
    Call, Prepare, Run as AgentRun, call, git, open, pull, server_program, there, with_proxy,
};
pub use call::{hang_up_stalled, is_connected, list_remote_folders, upload};
pub use connect::*;
pub use held::{end_with_connection, parted_hosts};
pub use serve::serve;
pub use shell::{shell_name, watch_shell};
pub use wsl::*;

use gate::Gate;

use serde::{Deserialize, Serialize};
use std::{
    borrow::Cow,
    collections::HashMap,
    path::Path,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};
pub use winc_backend::Target;
use winc_backend::{
    Location,
    host_path::{from_windows_text, windows_text},
    remote::{self as link, encode_powershell},
};

/// What is known about a connected host.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Host {
    pub home: String,
    /// The folder for the data of Nimbeam.
    data: String,
    /// The program of Nimbeam there.
    program: String,
    /// The variables of the login shell that Nimbeam needs itself.
    variables: Vec<(String, String)>,
    agents: Vec<String>,
    /// Whether the host reaches the network through a proxy of its own.
    proxy: bool,
    /// Whether this belongs to the present connection.
    #[serde(skip)]
    ready: bool,
    /// The way back to this computer, for the proxy and the tools of agents.
    #[serde(skip)]
    gate: Option<Gate>,
}

static HOSTS: Mutex<Option<HashMap<Target, Arc<Host>>>> = Mutex::new(None);

fn hosts() -> MutexGuard<'static, Option<HashMap<Target, Arc<Host>>>> {
    HOSTS.lock().unwrap_or_else(PoisonError::into_inner)
}

fn known(target: &Target) -> Option<Arc<Host>> {
    hosts().as_ref()?.get(target).cloned()
}

/// Drops the variables of a host whose connection has ended.
fn forget(target: &Target) {
    if let Some(host) = hosts().as_mut().and_then(|all| all.get_mut(target)) {
        *host = Arc::new(Host {
            home: host.home.clone(),
            data: host.data.clone(),
            agents: host.agents.clone(),
            proxy: host.proxy,
            ..Host::default()
        })
    }
}

/// The host that holds a folder, or `None` for one of this computer.
pub fn host_of(folder: &str) -> Option<Target> {
    winc_backend::locate(Path::new(folder)).map(|at| at.target)
}

pub fn is_remote(folder: &str) -> bool {
    winc_backend::is_remote(Path::new(folder))
}

/// The path as Windows writes it, or `None` for one of another system.
fn windows_path(at: &Location) -> Option<String> {
    let other = link::host(&at.target).is_some_and(|host| !host.is_windows());
    let text = windows_text(&at.path).filter(|_| !other)?;
    Some(text.replace('/', "\\"))
}

/// The path of a folder as programs on its computer know it.
pub fn own_path(folder: &str) -> Cow<'_, str> {
    match winc_backend::locate(Path::new(folder)) {
        Some(at) => windows_path(&at)
            .unwrap_or_else(|| String::from_utf8_lossy(&at.path).into_owned())
            .into(),
        None => folder.into(),
    }
}

/// Shortens the paths in a text to those inside the folder.
pub(crate) fn inside(folder: &str, text: &str) -> String {
    let folder = own_path(folder);
    let mark = if folder.contains('\\') { '\\' } else { '/' };
    text.replace(&format!("{folder}{mark}"), "")
}

/// The name under which a path of a host is stored.
pub fn remote_folder(target: &Target, given: &str) -> String {
    // Only paths of Windows begin with a drive or a backslash.
    let windows = Some(given).filter(|p| !p.starts_with('/'));
    let path = windows.and_then(from_windows_text);
    let path = path.unwrap_or_else(|| given.into());
    let path = winc_backend::virtual_path(target, &path);
    path.to_string_lossy().into_owned()
}

/// The folder as the user reads it, with its host.
pub fn shown_folder(folder: &str) -> Cow<'_, str> {
    match host_of(folder) {
        Some(host) => format!("{}:{}", host.display_name(), own_path(folder)).into(),
        None => folder.into(),
    }
}

/// A variable of the computer that holds the folder.
pub(crate) fn variable(folder: &str, name: &str) -> Option<String> {
    let Some(target) = host_of(folder) else {
        return std::env::var(name).ok();
    };
    let host = known(&target)?;
    let found = host.variables.iter().find(|(known, _)| known == name);
    found.map(|(_, value)| value.clone())
}

/// The program on the host of the folder that offers the tools of Nimbeam there, and the port on
/// which it reaches this computer.
pub(crate) fn tool_place(folder: &str) -> Option<(String, u16)> {
    let host = known(&host_of(folder)?)?;
    Some((host.program.clone(), host.gate.as_ref()?.programs()))
}

/// Whether a program can be started on the computer that holds the folder.
pub(crate) fn finds(folder: &str, agent: crate::Agent) -> bool {
    match host_of(folder) {
        // Without a connection, or for an added agent, its start tells the reason.
        Some(target) => {
            matches!(agent, crate::Agent::Custom(_))
                || known(&target)
                    .is_none_or(|host| host.agents.iter().any(|name| name == agent.program()))
        }
        None => crate::locate(agent.program()).is_some(),
    }
}

/// An error of the connection as the user reads it.
pub(crate) fn sentence(text: &str) -> String {
    let mut chars = text.chars();
    let first = chars.next().map(|c| c.to_ascii_uppercase());
    let end = if text.ends_with(['.', '\n']) { "" } else { "." };
    first.into_iter().chain(chars).collect::<String>() + end
}

/// The host that a user has typed, as `user@host` or `user@host:port`.
pub fn ssh_target(text: &str) -> Option<Target> {
    Target::new(text).filter(Target::is_ssh)
}

/// Whether the agent may be installed on a host that was connected.
pub fn on_a_host(agent: crate::Agent) -> bool {
    let hosts = hosts();
    let mut all = hosts.iter().flat_map(HashMap::values);
    let added = matches!(agent, crate::Agent::Custom(_));
    all.any(|host| added || host.agents.iter().any(|name| name == agent.program()))
}

/// A PowerShell script that runs a command line in cmd and ends with its exit code.
/// It fails when the folder does not exist.
fn run_on_windows(folder: &str, run: &str) -> String {
    let folder = powershell_text(folder);
    let line = powershell_text(&format!("/d /s /c \"{run}\""));
    format!(
        "$ErrorActionPreference='Stop'
$s=New-Object Diagnostics.ProcessStartInfo 'cmd.exe',{line}
$s.UseShellExecute=$false
$s.WorkingDirectory={folder}
$p=[Diagnostics.Process]::Start($s)
$p.WaitForExit()
exit $p.ExitCode"
    )
}

/// A text as PowerShell reads it, which also takes curved quotes as quotes.
fn powershell_text(text: &str) -> String {
    let mut out = String::from("'");
    for c in text.chars() {
        out.push(c);
        if "'‘’‚‛".contains(c) {
            out.push(c)
        }
    }
    out.push('\'');
    out
}

/// The program for a terminal in a folder of a host, with a shell or with one command line. The
/// host notes the process of a shell with a name.
pub fn terminal_command(
    folder: &str,
    run: Option<&str>,
    name: Option<&str>,
) -> Option<(String, Vec<String>)> {
    let at = winc_backend::locate(Path::new(folder))?;
    let host = known(&at.target).filter(|host| !host.program.is_empty());
    let named = name.zip(host.as_deref());
    let quoted = |text: &str| format!("'{}'", text.replace('\'', r"'\''"));
    let unix = || {
        let path = quoted(&String::from_utf8_lossy(&at.path));
        let shell = match (run, named) {
            (Some(run), _) => format!("$SHELL -ilc {}", quoted(run)),
            (None, None) => "$SHELL -l".into(),
            (None, Some((name, host))) => {
                let (program, data) = (quoted(&host.program), quoted(&host.data));
                format!("{program} shell {data} {name}")
            }
        };
        format!("cd {path} && exec {shell}")
    };
    if let Some(distro) = at.target.distro() {
        let args = ["~", "-d", distro, "--exec", "sh", "-c", &unix()].map(String::from);
        return Some(("wsl.exe".into(), args.into()));
    }
    let mut args: Vec<String> = winc_backend::remote::shared(&at.target)
        .into_iter()
        .flatten()
        .collect();
    if let Some(port) = at.target.port() {
        args.extend(["-p".into(), port.to_string()])
    }
    let command = match windows_path(&at) {
        Some(path) => {
            let (option, script) = match run {
                Some(run) => ("-NoProfile", run_on_windows(&path, run)),
                None => {
                    let mut script =
                        format!("Set-Location -LiteralPath {}", powershell_text(&path));
                    if let Some((name, host)) = named {
                        let file = powershell_text(&format!("{}/shells/{name}", host.data));
                        script += &format!("\nSet-Content -LiteralPath {file} $PID")
                    }
                    ("-NoExit", script)
                }
            };
            let script = encode_powershell(&script);
            format!("powershell -NoLogo {option} -EncodedCommand {script}")
        }
        None => unix(),
    };
    args.extend([
        "-t".into(),
        "--".into(),
        at.target.host().into_owned(),
        command,
    ]);
    let program = crate::locate("ssh").unwrap_or_else(|| "ssh".into());
    Some((program, args))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_keeps_its_host_and_path() {
        let target = Target::new("me@dev:2222").unwrap();
        let folder = remote_folder(&target, "/srv/my app");
        assert!(is_remote(&folder));
        assert_eq!(own_path(&folder), "/srv/my app");
        assert_eq!(host_of(&folder), Some(target));
        assert_eq!(own_path("/srv/my app"), "/srv/my app");
        for path in [r"C:\Users\me\app", r"\\nas\share\app"] {
            let folder = remote_folder(&Target::new("pc").unwrap(), path);
            assert_eq!(own_path(&folder), path);
            assert_eq!(shown_folder(&folder), format!("pc:{path}"));
            assert_eq!(
                inside(&folder, &format!(r"Read {path}\src\a.rs")),
                r"Read src\a.rs"
            );
        }
        let prompt = crate::Prompt {
            text: "Read".into(),
            files: vec![folder],
            from: None,
        };
        assert_eq!(prompt.request(), "Read\n/srv/my app");
        let folder = remote_folder(&Target::new("dev").unwrap(), "/it's; rm");
        for (run, end) in [
            (None, "-l"),
            (Some("echo 'a b' && ls"), r"-ilc 'echo '\''a b'\'' && ls'"),
        ] {
            let (_, args) = terminal_command(&folder, run, None).unwrap();
            let line = format!(r"cd '/it'\''s; rm' && exec $SHELL {end}");
            assert_eq!(args.last().unwrap(), &line)
        }
        assert_eq!(powershell_text("a'b’; c"), "'a''b’’; c'")
    }

    #[test]
    fn a_folder_that_windows_shows_of_a_distribution_opens_on_it() {
        for path in [
            r"\\wsl.localhost\Ubuntu-24.04\home\me\my app",
            r"\\WSL$\Ubuntu-24.04\home\me\my app\",
            r"\\?\UNC\wsl.localhost\Ubuntu-24.04\home\me\my app",
        ] {
            let folder = wsl_folder(path).unwrap();
            assert_eq!(shown_folder(&folder), "WSL: Ubuntu-24.04:/home/me/my app");
            let (program, args) = terminal_command(&folder, None, None).unwrap();
            assert_eq!((&*program, &*args[2]), ("wsl.exe", "Ubuntu-24.04"));
            assert_eq!(args[6], "cd '/home/me/my app' && exec $SHELL -l");
            let share = r"\\wsl.localhost\Ubuntu-24.04\home\me\my app";
            assert_eq!(wsl_share(&folder).as_deref(), Some(share))
        }
        let root = wsl_folder(r"\\wsl$\Debian").unwrap();
        assert_eq!(own_path(&root), "/");
        for path in [r"\\nas\share\app", r"C:\app", "/home/me", r"\\wsl$"] {
            assert_eq!(wsl_folder(path), None)
        }
    }
}
