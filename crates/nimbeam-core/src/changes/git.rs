use super::worktree::unused;
use super::{CopyMerge, Merged, Preview, Selection, Untrusted, Worktree};
use crate::runtime::locate::{locate_in, search_dirs};
use nimbeam_git::git::{Git, Trust, find_root};
use nimbeam_git::shell::Shell;
use nimbeam_locale::t;
use serde::{Deserialize, Serialize};
use std::{
    env,
    ffi::OsString,
    fmt, fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, LazyLock, Mutex, PoisonError,
        mpsc::{Receiver, Sender},
    },
    thread,
};

pub(super) static SHARED_TRUST: LazyLock<Arc<Mutex<Trust>>> = LazyLock::new(Arc::default);

#[derive(Clone, Serialize, Deserialize)]
pub enum GitWork {
    Probe,
    Apply {
        text: String,
        reverse: bool,
    },
    End {
        thread: u64,
        number: u64,
        until: u64,
    },
    Capture {
        thread: u64,
        number: u64,
        until: u64,
    },
    Preview {
        thread: u64,
        number: u64,
    },
    Restore {
        preview: Preview,
        undo: u64,
    },
    Prune(u64),
    Create(String),
    /// Creates a copy that also has the uncommitted changes.
    Fork(String),
    Commit {
        head: String,
        branch: String,
        files: Vec<Selection>,
        message: String,
    },
    Push {
        head: String,
        branch: String,
        /// The remote and the full name of the reference there.
        to: (String, String),
    },
    Merge(Worktree),
    Remove(Worktree),
    /// Merges the copies of the steps of a workflow.
    Join(CopyMerge),
}

pub struct GitRequest {
    pub folder: String,
    pub work: GitWork,
    /// PATH supplied by the login shell, or None to use the inherited value.
    pub path: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub enum GitReply {
    Captured {
        thread: u64,
        until: u64,
        number: u64,
        #[serde(deserialize_with = "retold")]
        error: String,
    },
    Applied,
    Ended(u64, #[serde(deserialize_with = "retold")] String),
    Compared(Preview),
    Restored {
        undo: u64,
        #[serde(deserialize_with = "retold")]
        error: String,
    },
    /// The refs of a thread are gone unless there is an error.
    Pruned(#[serde(deserialize_with = "retold")] String),
    Folder(bool),
    Created(Worktree),
    Committed(String),
    Pushed,
    Merged,
    Unchanged,
    MergedParts(Vec<(String, bool)>),
    Joined(Merged),
    Removed(#[serde(deserialize_with = "retold")] String),
    Failed(#[serde(deserialize_with = "retold")] String),
    /// The repository starts programs of its own and the user has not trusted it.
    Untrusted(Untrusted),
}

#[derive(Debug, Serialize, Deserialize)]
pub struct GitError {
    #[serde(deserialize_with = "retold")]
    message: String,
    io: bool,
    pub(crate) untrusted: Option<Box<Untrusted>>,
}
/// Reads a text that Nimbeam on a host has written in English.
pub(super) fn retold<'de, D: serde::Deserializer<'de>>(from: D) -> Result<String, D::Error> {
    String::deserialize(from).map(|text| nimbeam_locale::retell(&text))
}
impl GitError {
    pub(super) fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            io: false,
            untrusted: None,
        }
    }
    /// Names the repository that an error is about.
    pub(super) fn within(mut self, name: &str) -> Self {
        self.message = format!("{name}: {}", self.message);
        self
    }
    pub(super) fn access(path: &str) -> Self {
        Self {
            message: t!("Git could not access {path}.", path),
            io: true,
            untrusted: None,
        }
    }
    pub fn is_io(&self) -> bool {
        self.io
    }
}
impl From<std::io::Error> for GitError {
    fn from(e: std::io::Error) -> Self {
        Self::new(e.to_string())
    }
}
impl fmt::Display for GitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for GitError {}

#[derive(Clone)]
pub struct Repository {
    pub(super) git: Git,
    pub(super) cwd: String,
    /// Whether the user asked for the work, which then runs the hooks of the repository.
    pub(super) asked: bool,
    /// The folder for new objects and the one with the others, while they are kept apart.
    pub(super) staging: Option<(String, String)>,
    /// What tells its checkpoints from those of the other repositories of a folder.
    pub(super) space: String,
}

fn build_shell(path: Option<&str>) -> Result<Shell, GitError> {
    let inherited = env::var("PATH").ok();
    let dirs = search_dirs(path.or(inherited.as_deref()));
    let mut vars: Vec<(OsString, OsString)> = env::vars_os()
        .filter(|(name, _)| {
            let name = name.to_string_lossy();
            #[cfg(windows)]
            let name = std::borrow::Cow::<str>::Owned(name.to_ascii_uppercase());
            !matches!(
                name.as_ref(),
                "DEEPSEEK_API_KEY" | "OPENCODE_API_KEY" | "PATH"
            )
        })
        .collect();
    let proxy = crate::runtime::proxy_variables();
    vars.retain(|(k, _)| !proxy.iter().any(|(name, _)| k.eq_ignore_ascii_case(name)));
    let set = proxy
        .into_iter()
        .filter_map(|(k, v)| Some((k.into(), v?.into())));
    vars.extend(set);
    let joined = env::join_paths(dirs).map_err(|_| GitError::access("git"))?;
    vars.push(("PATH".into(), joined));
    Ok(Shell::with_vars(vars))
}

/// The absolute path of the GitHub CLI.
pub(super) fn gh_program(path: Option<&str>) -> Option<String> {
    let inherited = env::var("PATH").ok();
    let mut dirs = search_dirs(path.or(inherited.as_deref()));
    dirs.retain(|d| d.is_absolute());
    locate_in("gh", &dirs)
}

pub(super) fn git_command(folder: &str, path: Option<&str>) -> Result<Repository, GitError> {
    let shell = build_shell(path)?;
    let git = Git::find(&shell)
        .map_err(|err| GitError {
            message: err.to_string(),
            io: true,
            untrusted: None,
        })?
        .with_shared_trust(Arc::clone(&SHARED_TRUST));
    Ok(Repository {
        git,
        cwd: folder.to_owned(),
        asked: false,
        staging: None,
        space: String::new(),
    })
}

/// Does the work of folders that do not contain each other at the same time.
pub fn git_worker(requests: Receiver<GitRequest>, replies: Sender<GitReply>) {
    let (waiting, done) = (Mutex::new(Vec::new()), Condvar::new());
    let lock = || waiting.lock().unwrap_or_else(PoisonError::into_inner);
    thread::scope(|scope| {
        for (turn, request) in requests.into_iter().enumerate() {
            let mut folders = vec![request.folder.clone()];
            if let GitWork::Merge(copy) | GitWork::Remove(copy) = &request.work {
                folders.push(copy.origin.clone())
            }
            lock().push((turn, folders.clone()));
            let (replies, lock, done) = (replies.clone(), &lock, &done);
            scope.spawn(move || {
                let blocked = |all: &mut Vec<(usize, Vec<String>)>| {
                    all.iter().any(|(n, used)| {
                        *n < turn && used.iter().any(|a| folders.iter().any(|b| nested(a, b)))
                    })
                };
                drop(done.wait_while(lock(), blocked));
                for reply in answer(request) {
                    let _ = replies.send(reply);
                }
                lock().retain(|(n, _)| *n != turn);
                done.notify_all()
            });
        }
    })
}

/// Whether one of the folders is the other or contains it.
fn nested(a: &str, b: &str) -> bool {
    let (a, b) = (Path::new(a), Path::new(b));
    a.starts_with(b) || b.starts_with(a)
}

fn answer(GitRequest { folder, work, path }: GitRequest) -> Vec<GitReply> {
    if !crate::is_remote(&folder) {
        return do_git_work(&folder, work, path.as_deref());
    }
    let result = match &work {
        GitWork::Remove(copy) => unused(&copy.path),
        _ => Ok(()),
    };
    result
        .and_then(|()| Ok(crate::remote::git(&folder, &work)?))
        .unwrap_or_else(|e| vec![refusal(work, e)])
}

/// The answer to work that failed.
fn refusal(work: GitWork, e: GitError) -> GitReply {
    match work {
        GitWork::End { thread, .. } => GitReply::Ended(thread, e.message),
        GitWork::Capture { thread, until, .. } => GitReply::Captured {
            thread,
            until,
            number: 0,
            error: e.message,
        },
        GitWork::Prune(_) => GitReply::Pruned(e.message),
        GitWork::Join(work) => work.refused(e.message),
        _ => GitReply::Failed(e.message),
    }
}

/// Does the work in a folder of this computer.
pub(crate) fn do_git_work(folder: &str, work: GitWork, path: Option<&str>) -> Vec<GitReply> {
    let result = match (git_command(folder, path), &work) {
        (Err(_), GitWork::Probe) => Ok(GitReply::Folder(false)),
        // Only a repository needs Git for its checkpoints.
        (Err(_), &GitWork::Capture { thread, until, .. })
            if find_root(Path::new(folder)).is_none() =>
        {
            Ok(GitReply::Captured {
                thread,
                until,
                number: 0,
                error: String::new(),
            })
        }
        (repo, _) => repo.and_then(|r| perform(r, folder, &work)),
    };
    let e = match result {
        Ok(reply) => return vec![reply],
        Err(e) => e,
    };
    let mut all = Vec::new();
    if let Some(repository) = &e.untrusted {
        all.push(GitReply::Untrusted((**repository).clone()))
    }
    all.push(refusal(work, e));
    all
}

fn perform(mut repo: Repository, folder: &str, work: &GitWork) -> Result<GitReply, GitError> {
    use GitWork::*;
    match work {
        Merge(copy) if !copy.repos.is_empty() => return repo.finish_parts(copy, false),
        Remove(copy) if !copy.repos.is_empty() => return repo.finish_parts(copy, true),
        Probe
        | Capture { .. }
        | End { .. }
        | Preview { .. }
        | Restore { .. }
        | Prune(_)
        | Create(_)
        | Fork(_) => {
            let names = repo.parts()?;
            if !names.is_empty() {
                return repo.perform_parts(&names, work);
            }
        }
        _ => {}
    }
    let mut inside = String::new();
    if matches!(work, Fork(_)) && !repo.tracked(0)? {
        return Err(GitError::new(t!("This folder is not in a Git repository.")));
    }
    if matches!(
        work,
        Create(_) | Fork(_) | Commit { .. } | Push { .. } | Merge(_) | Remove(_)
    ) {
        if matches!(work, Create(_) | Fork(_)) {
            inside = repo.run(&["rev-parse", "--show-prefix"], "")?;
        }
        repo.cwd = repo.run(&["rev-parse", "--show-toplevel"], "")?;
    }
    Ok(match work {
        Apply { text, reverse } => {
            repo.apply(text, *reverse)?;
            GitReply::Applied
        }
        End {
            thread,
            number,
            until,
        }
        | Capture {
            thread,
            number,
            until,
        } => {
            let end = matches!(work, End { .. });
            match repo.capture(*thread, *number, *until, end)? {
                _ if end => GitReply::Ended(*thread, String::new()),
                reply => reply,
            }
        }
        Preview { thread, number } => repo.compare(*thread, *number, None, 0)?,
        Restore { preview, undo } => {
            repo.compare(preview.thread, preview.number, Some(preview), *undo)?
        }
        Prune(thread) => repo.prune(*thread)?,
        Create(name) | Fork(name) => {
            let mut copy = if matches!(work, Fork(_)) {
                repo.fork_copy(folder, name, None)?
            } else {
                repo.create_copy(folder, name, None)?
            };
            copy.inside = inside.trim_end_matches('/').into();
            let folder = copy.folder();
            fs::create_dir_all(&folder).map_err(|_| GitError::access(&folder))?;
            GitReply::Created(copy)
        }
        Commit {
            head,
            branch,
            files,
            message,
        } => {
            repo.commit(head, branch, files, message)?;
            GitReply::Committed(message.clone())
        }
        Push { head, branch, to } => {
            repo.check_head(head, branch)?;
            repo.push(branch, to)?;
            GitReply::Pushed
        }
        Merge(copy) => repo.finish_copy(copy, false, false)?,
        Remove(copy) => repo.finish_copy(copy, true, false)?,
        Join(work) => GitReply::Joined(repo.merge_copies(work)?),
        Probe => GitReply::Folder(repo.tracked(0).unwrap_or(false)),
    })
}

impl Repository {
    pub(super) fn at(&self, cwd: String) -> Self {
        Self {
            cwd,
            ..self.clone()
        }
    }

    pub(super) fn asked(&self) -> Self {
        Self {
            asked: true,
            ..self.clone()
        }
    }

    pub(super) fn trust_root(&self) -> PathBuf {
        let cwd = Path::new(&self.cwd);
        find_root(cwd).unwrap_or_else(|| cwd.to_path_buf())
    }

    /// Return the underlying git client.
    pub fn git(&self) -> &Git {
        &self.git
    }

    pub fn check_head(&self, head: &str, branch: &str) -> Result<(), GitError> {
        if self.run(&["branch", "--show-current"], "")? != branch
            || self
                .run(&["rev-parse", "-q", "--verify", "HEAD"], "")
                .unwrap_or_default()
                != head
        {
            return Err(GitError::new(t!(
                "The branch changed. Review the changes again."
            )));
        }
        Ok(())
    }

    pub fn push(&self, branch: &str, (remote, target): &(String, String)) -> Result<(), GitError> {
        self.require_trust()?;
        let root = self.trust_root();
        let publish = self.publishes(&root, branch);
        self.git
            .push_to(&root, branch, (remote, target), publish)
            .map_err(GitError::new)
    }

    /// The remote and the reference there that a push of the branch goes to.
    pub(super) fn push_target(&self, branch: &str) -> Option<(String, String)> {
        let root = self.trust_root();
        let publish = self.publishes(&root, branch);
        self.git.branch_destination(&root, branch, publish).ok()
    }

    /// Whether a branch is pushed under its own name because it follows none or only the default one.
    fn publishes(&self, root: &Path, branch: &str) -> bool {
        let Ok((remote, target)) = self.git.branch_destination(root, branch, false) else {
            return true;
        };
        let head = format!("refs/remotes/{remote}/HEAD");
        let default = self.run(&["symbolic-ref", "-q", &head], "");
        let default = default.ok().and_then(|d| {
            Some(
                d.strip_prefix(&format!("refs/remotes/{remote}/"))?
                    .to_owned(),
            )
        });
        target.strip_prefix("refs/heads/").is_some_and(|target| {
            target != branch && default.map_or(matches!(target, "main" | "master"), |d| d == target)
        })
    }

    pub fn apply(&self, text: &str, reverse: bool) -> Result<(), GitError> {
        let root = self.at(self.run(&["rev-parse", "--show-toplevel"], "")?);
        root.require_trust()?;
        let patch = TempFile::create()?;
        fs::write(&patch.path, text).map_err(|_| GitError::access(&patch.path))?;
        let mut args = vec![
            "apply",
            "--check",
            "--apply",
            "--whitespace=nowarn",
            "--no-ignore-whitespace",
        ];
        if reverse {
            args.push("-R");
        }
        args.push(&patch.path);
        root.run(&args, "")?;
        Ok(())
    }
}

pub(super) struct TempFile {
    pub path: String,
}
impl TempFile {
    pub fn create() -> Result<Self, GitError> {
        use std::hash::{BuildHasher, RandomState};
        let base = env::temp_dir();
        let seed = RandomState::new().hash_one(std::process::id());
        for n in 0..64 {
            let name = format!(
                ".nimbeam-tmp-{}-{}",
                std::process::id(),
                seed.wrapping_add(n)
            );
            let path = base.join(name);
            let path = path
                .to_str()
                .ok_or_else(|| GitError::access(&path.to_string_lossy()))?;
            let mut opts = fs::OpenOptions::new();
            opts.create_new(true).write(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.mode(0o600);
            }
            match opts.open(path) {
                Ok(_) => {
                    return Ok(Self {
                        path: path.to_owned(),
                    });
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(_) => return Err(GitError::access(path)),
            }
        }
        Err(GitError::access(&base.to_string_lossy()))
    }

    pub fn publish(mut self, destination: &str) -> Result<(), GitError> {
        fs::rename(&self.path, destination).map_err(|_| GitError::access(&self.path))?;
        self.path.clear();
        Ok(())
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        if !self.path.is_empty() {
            let _ = fs::remove_file(&self.path).or_else(|_| fs::remove_dir_all(&self.path));
        }
    }
}
