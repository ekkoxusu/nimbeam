use super::{Host, hang_up, host_of, hosts, is_remote, known, own_path, remote_folder};
use crate::{
    Change, Comparison, Disk, FileJob, Folders, GitError, GitReply, GitWork, MergeResult,
    PullBranch, PullReport, PullText, Sources, Untrusted,
    changes::trusted_on,
    checkpoint_now,
    runtime::{HostProxy, PROXY_OFF, host_proxy},
};
use nimbeam_locale::t;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
    io::{self, Read, Write},
    path::Path,
    time::{Duration, Instant},
};
use winc_backend::{
    Target,
    remote::{self, Exec},
};

/// Work that the program on the host does with the code of this library.
#[derive(Serialize, Deserialize)]
pub enum Call {
    /// Describes the host, with the variables of these names. Ends the agents of the owner there
    /// that are not among the kept ones.
    Host {
        names: Vec<String>,
        owner: String,
        kept: Vec<String>,
    },
    Git(GitWork),
    /// The state of the files, for the run of a thread with this checkpoint.
    State(u64, u64),
    /// The repositories below the folder.
    Repositories,
    Changes(Sources),
    Change(Comparison, Change),
    Marks(Comparison, Vec<Change>),
    Find(Comparison, String, u64, Vec<Change>),
    Pull,
    CreatePull(PullBranch, PullText),
    /// Reads the pull request with this number of a repository.
    ReadPull(String, u64),
    Files,
    Names,
    Links(Vec<String>),
    Open(String),
    File(FileJob),
    Branch,
    Folders,
    /// Waits until the shell with this name runs nothing that began within these milliseconds.
    Shell(String, u64),
}

#[derive(Deserialize)]
pub(super) struct Request {
    pub folder: String,
    /// The repositories of this host that the user trusts.
    pub trusted: Vec<(String, u64)>,
    pub call: Call,
}

/// An agent to run on the host. Files are written there first and named after their options.
#[derive(Serialize, Deserialize)]
pub(crate) struct Run {
    pub agent: crate::Agent,
    /// The program the user has added, if the agent is one.
    pub custom: Option<crate::CustomAgent>,
    pub folder: String,
    pub args: Vec<String>,
    pub files: Vec<(String, String)>,
    pub variables: Vec<(String, String)>,
}

/// The setup command of a new copy.
#[derive(Serialize, Deserialize)]
pub(crate) struct Prepare {
    pub command: String,
    pub copy: String,
    pub origin: String,
}

/// Replaces the names of folders on hosts by the paths these hosts know.
fn localize(value: &mut Value) {
    match value {
        Value::String(text) if is_remote(text) => *text = super::own_path(text).into_owned(),
        Value::Array(items) => items.iter_mut().for_each(localize),
        Value::Object(items) => items.values_mut().for_each(localize),
        _ => {}
    }
}

/// Runs the program on the host once more. After a `login`, it reads the other variables of the login
/// shell there by itself.
pub(super) fn program(host: &Host, login: bool, mode: &str) -> Exec {
    let mut exec = Exec::this_server();
    if login {
        exec = exec.arg(LOGIN)
    }
    exec = exec.arg(mode);
    for (name, value) in &host.variables {
        exec = exec.env(name, value)
    }
    exec
}

/// The argument before the mode that adds the variables of the login shell.
pub(super) const LOGIN: &str = "login";

/// The variable with the proxy setting for the program on a host.
pub(super) const PROXY_VARIABLE: &str = "NIMBEAM_PROXY";

/// Lets a program on the host of the folder reach the network through the chosen proxy.
pub(crate) fn with_proxy(folder: &str, exec: Exec) -> Exec {
    match host_of(folder).and_then(|target| known(&target)) {
        Some(host) => proxied(&host, exec),
        None => exec,
    }
}

fn proxied(host: &Host, mut exec: Exec) -> Exec {
    match host_proxy(host.proxy, || Some(host.gate.as_ref()?.proxy())) {
        HostProxy::Own => exec,
        HostProxy::Off => exec.env(PROXY_VARIABLE, PROXY_OFF),
        HostProxy::Carried(variables) => {
            let mut own = host.variables.iter();
            let direct = own.find(|(name, _)| name.eq_ignore_ascii_case("no_proxy"));
            for (name, mut value) in variables {
                if name == "no_proxy"
                    && let Some((_, direct)) = direct
                {
                    value = format!("{value},{direct}")
                }
                exec = exec.env(name, value)
            }
            exec
        }
    }
}

pub fn is_connected(target: &Target) -> bool {
    remote::is_connected(target) && known(target).is_some_and(|host| host.ready)
}

/// Ends the connections to hosts that have stopped answering.
pub fn hang_up_stalled() {
    let targets: Vec<_> = hosts().iter().flat_map(|all| all.keys()).cloned().collect();
    for target in targets.iter().filter(|target| remote::is_stalled(target)) {
        hang_up(target)
    }
}

fn host(target: &Target) -> io::Result<std::sync::Arc<Host>> {
    known(target)
        .filter(|host| host.ready && remote::is_connected(target))
        .ok_or_else(|| {
            io::Error::other(t!("{host} is not connected.", host = target.display_name()))
        })
}

pub(super) fn ask<R: DeserializeOwned>(
    target: &Target,
    host: &Host,
    folder: &str,
    call: &Call,
) -> io::Result<R> {
    let mut request = json!({"folder": folder, "trusted": trusted_on(target), "call": call});
    localize(&mut request);
    let root = winc_backend::virtual_path(target, b"/");
    use GitWork::{Commit, Create, Fork, Merge, Push};
    // Hooks, signing programs and the GitHub CLI find their settings and keys in the variables.
    let login = matches!(
        call,
        Call::Git(Commit { .. } | Create(_) | Fork(_) | Merge(_) | Push { .. })
            | Call::Pull
            | Call::CreatePull(..)
            | Call::ReadPull(..)
    );
    let mut exec = program(host, login, "call").keep_stdin();
    if login || matches!(call, Call::Git(_)) {
        exec = proxied(host, exec)
    }
    let mut running = remote::spawn(&root, &exec)?;
    // Dropping the input closes it.
    running.input().write_all(request.to_string().as_bytes())?;
    if let Call::Git(GitWork::End { until, .. } | GitWork::Capture { until, .. }) = call
        && *until > 0
    {
        // The host keeps to the limit itself and gets a moment to say so.
        let limit = Duration::from_nanos(*until) + Duration::from_secs(2);
        running.read_until(Some(Instant::now() + limit))
    }
    let mut answer = Vec::new();
    running.read_to_end(&mut answer).map_err(|e| {
        if e.kind() == io::ErrorKind::TimedOut {
            io::Error::other(t!("{host} did not answer.", host = target.display_name()))
        } else {
            e
        }
    })?;
    if running.code().flatten() != Some(0) {
        let detail = String::from_utf8_lossy(running.stderr());
        return Err(io::Error::other(nimbeam_locale::retell(detail.trim())));
    }
    Ok(serde_json::from_slice(&answer)?)
}

/// The program on the host of the folder.
pub(crate) fn server_program(folder: &str, mode: &str) -> io::Result<Exec> {
    let target = host_of(folder).ok_or(io::ErrorKind::InvalidInput)?;
    Ok(program(&*host(&target)?, mode == "run", mode))
}

/// Sends the call to the host of the folder.
pub(crate) fn call<R: DeserializeOwned>(folder: &str, call: &Call) -> io::Result<R> {
    let target = host_of(folder).ok_or(io::ErrorKind::InvalidInput)?;
    ask(&target, &*host(&target)?, folder, call)
}

/// Does `work` here, or has the host of the folder do it.
pub(crate) fn there<R: DeserializeOwned>(
    folder: &str,
    work: impl FnOnce() -> Call,
    here: impl FnOnce() -> R,
) -> io::Result<R> {
    if is_remote(folder) {
        call(folder, &work())
    } else {
        Ok(here())
    }
}

impl Untrusted {
    fn on(mut self, target: &Target) -> Self {
        self.root = remote_folder(target, &self.root);
        self
    }
}

/// Git work in a folder of a host.
pub(crate) fn git(folder: &str, work: &GitWork) -> io::Result<Vec<GitReply>> {
    let target = host_of(folder).ok_or(io::ErrorKind::InvalidInput)?;
    let (mut sent, mut deadline) = (work.clone(), 0);
    if let GitWork::End { until, .. } | GitWork::Capture { until, .. } = &mut sent
        && *until > 0
    {
        deadline = *until;
        // The clock of the host starts with the work.
        *until = until.saturating_sub(checkpoint_now()).max(1);
    }
    let replies: Vec<GitReply> = call(folder, &Call::Git(sent))?;
    let place = |reply| match reply {
        GitReply::Captured {
            thread,
            number,
            error,
            ..
        } => GitReply::Captured {
            thread,
            until: deadline,
            number,
            error,
        },
        GitReply::Untrusted(found) => GitReply::Untrusted(found.on(&target)),
        GitReply::Created(mut copy) => {
            for copy in copy.repos.iter_mut() {
                copy.path = remote_folder(&target, &copy.path);
                copy.origin = remote_folder(&target, &copy.origin)
            }
            copy.path = remote_folder(&target, &copy.path);
            copy.origin = remote_folder(&target, &copy.origin);
            GitReply::Created(copy)
        }
        GitReply::Joined(mut merged) => {
            if let MergeResult::Done(Some(copy)) = &mut merged.result {
                copy.folder = remote_folder(&target, &copy.folder)
            }
            GitReply::Joined(merged)
        }
        reply => reply,
    };
    Ok(replies.into_iter().map(place).collect())
}

pub(crate) fn pull(folder: &str) -> Result<PullBranch, GitError> {
    let target = host_of(folder).ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
    let mut branch: PullBranch = call::<Result<_, GitError>>(folder, &Call::Pull)??;
    branch.root = remote_folder(&target, &branch.root);
    Ok(branch)
}

pub(crate) fn read_pull(folder: &str, repo: &str, number: u64) -> Result<PullReport, GitError> {
    call::<Result<_, GitError>>(folder, &Call::ReadPull(repo.into(), number))?
}

pub(crate) fn create_pull(branch: &PullBranch, text: &PullText) -> Result<(), GitError> {
    let made: Result<(), GitError> = call(
        &branch.root,
        &Call::CreatePull(branch.clone(), text.clone()),
    )?;
    made.map_err(|mut e| {
        if let Some(target) = host_of(&branch.root) {
            e.untrusted = e.untrusted.map(|found| Box::new(found.on(&target)))
        }
        e
    })
}

pub(crate) fn open(folder: &str, link: &str) -> Option<(String, Disk)> {
    let target = host_of(folder)?;
    let found: Option<(String, Disk)> = call(folder, &Call::Open(link.into())).ok()?;
    found.map(|(path, disk)| (remote_folder(&target, &path), disk))
}

/// Lists the folders in a folder of a host, or in the home folder when `path` is empty.
pub fn list_remote_folders(target: &Target, path: &str) -> io::Result<Folders> {
    let windows = remote::host(target).is_some_and(|host| host.is_windows());
    if windows && path == "/" {
        let drives = winc_backend::fs::read_dir(remote_folder(target, path))?;
        return Ok(Folders {
            path: path.into(),
            names: drives
                .filter_map(|drive| drive.ok()?.name.into_string().ok())
                .collect(),
        });
    }
    let at = remote_folder(target, path);
    let own = if windows && path.starts_with('/') {
        own_path(&at)
    } else {
        path.into()
    };
    let listed: Result<Folders, String> = ask(target, &*host(target)?, &own, &Call::Folders)?;
    let mut listed = listed.map_err(io::Error::other)?;
    if let Some(at) = winc_backend::locate(Path::new(&remote_folder(target, &listed.path))) {
        listed.path = String::from_utf8_lossy(&at.path).into_owned()
    }
    Ok(listed)
}

/// Copies a file of this computer to the host of the folder. Returns its path there.
pub fn upload(folder: &str, file: &str) -> io::Result<String> {
    const LIMIT: u64 = 64 << 20;
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let target = host_of(folder).ok_or(io::ErrorKind::InvalidInput)?;
    let host = host(&target)?;
    let bytes = crate::bounded(Path::new(file), LIMIT, false).ok_or(io::ErrorKind::InvalidData)?;
    let name = Path::new(file).file_name().and_then(|n| n.to_str());
    let mut name = name.unwrap_or("file").to_owned();
    if remote::host(&target).is_some_and(|host| host.is_windows()) {
        name = name.replace(['\\', ':', '*', '?', '"', '<', '>', '|'], "_")
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = format!("{}/attachments/{stamp}-{n}-{name}", host.data);
    winc_backend::fs::create_new(remote_folder(&target, &path), &bytes)?;
    Ok(path)
}
