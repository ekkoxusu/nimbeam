use crate::*;
use list::history_count;
pub(crate) use list::read_listed;
pub(crate) use listed::forget_listed;
use std::{
    collections::{BTreeSet, HashSet},
    env, fs,
    io::{self, Read, Write},
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
};

mod index;
mod list;
mod listed;
mod lock;
mod place;
mod sizes;
mod unused;
mod writer;
pub use lock::{claim_store, door_file, own_doors, release_stores};
pub use place::{
    choose_store, chosen_store, has_chosen_store, keep_notice, open_store, store_dir, store_in,
};
pub use sizes::{Sizes, ThreadSize, measure_store};
pub(crate) use unused::remove_old_uploads;
pub use unused::remove_unused;
pub use writer::{Saved, finish_saves, on_saved, save, save_later, saving};
pub(crate) use writer::{alone, save_rewound, take_saved};
/// What the user has set up.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize, Default)]
#[serde(default)]
pub struct Settings {
    /// The agents in use with all their accounts.
    pub agents: Vec<Agent>,
    pub accounts: Vec<Account>,
    /// The programs the user has added.
    pub custom_agents: Vec<CustomAgent>,
    pub prefs: Prefs,
    /// The model and effort new threads start with, for agents whose own choice is not wanted.
    pub choices: Vec<Choice>,
    pub favourites: Vec<Choice>,
    /// What every agent is told in every folder.
    pub instructions: String,
    pub projects: Vec<Project>,
    pub templates: Vec<Template>,
    pub servers: Vec<Server>,
    pub workflows: Vec<Workflow>,
    pub appearance: Appearance,
    pub pictures: Pictures,
    pub shortcuts: Shortcuts,
}

#[derive(
    Clone, Debug, PartialEq, Eq, Copy, Hash, serde::Serialize, serde::Deserialize, Default,
)]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

/// How the user wants Nimbeam to look and behave.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Prefs {
    pub theme: Theme,
    /// Size of the text of a conversation in points.
    pub text_size: u64,
    pub split_diff: bool,
    /// The folder of new threads. Without one it is the folder used last.
    pub folder: String,
    #[serde(alias = "edits")]
    pub mode: Mode,
    pub allow_bypass: bool,
    /// Whether agents may operate the applications of this computer that the user allows.
    pub computer: bool,
    /// Whether they may also click and type in browsers.
    pub computer_browsers: bool,
    /// Whether Return only adds a line and Command with Return sends.
    pub send_with_cmd: bool,
    /// Whether the agent suggests the next prompt after a turn.
    pub suggest: bool,
    /// Whether a run that met a usage limit goes on by itself once the limit resets.
    pub resume_after_limit: bool,
    /// Whether the computer stays awake while agents run and it has mains power.
    pub keep_awake: bool,
    /// Whether Nimbeam looks for a new version of itself once an hour.
    pub updates: bool,
    /// The application that opens files and folders. Without one the system chooses.
    pub editor: String,
    /// The name of the file of a language, or nothing for English.
    pub language: String,
    /// The address of a proxy, or `off`. Without one the shell and the system choose.
    pub proxy: String,
    /// Whether an agent on a host ends when the connection is lost.
    pub end_with_connection: bool,
    pub folded: Vec<String>,
    pub folded_threads: BTreeSet<u64>,
    /// The order of the pinned threads. Others come before these.
    pub pins: Vec<u64>,
    pub confirm_delete: bool,
    pub confirm_quit: bool,
    pub notify_asks: bool,
    pub notify_ends: bool,
    /// Whether to notify about failed checks and new comments of open pull requests.
    pub notify_pulls: bool,
    pub badge: bool,
    /// Whether paired phones may connect.
    pub phones: bool,
    /// Whether they may also connect through the relay.
    pub relay: bool,
    /// The relay of the user, or nothing for the one of Nimbeam.
    pub relay_address: String,
    /// Whether they may look for a folder and turn on an agent for a new task.
    pub phones_choose: bool,
    /// Days without a change until a thread is archived and compressed. Zero turns it off.
    pub archive_after: u64,
    /// Days until a thread that was archived this way is deleted. Zero keeps it.
    pub delete_after: u64,
    pub orchestra: Policy,
    /// Whether a score starts as soon as the conductor has written it.
    pub orchestra_auto: bool,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            theme: Default::default(),
            text_size: 14,
            split_diff: Default::default(),
            folder: Default::default(),
            mode: Default::default(),
            allow_bypass: Default::default(),
            computer: false,
            computer_browsers: false,
            send_with_cmd: Default::default(),
            suggest: true,
            resume_after_limit: false,
            keep_awake: false,
            updates: true,
            editor: Default::default(),
            language: Default::default(),
            proxy: Default::default(),
            end_with_connection: false,
            folded: Default::default(),
            folded_threads: Default::default(),
            pins: Default::default(),
            confirm_delete: true,
            confirm_quit: true,
            notify_asks: true,
            notify_ends: true,
            notify_pulls: true,
            badge: true,
            phones: false,
            relay: false,
            relay_address: Default::default(),
            phones_choose: false,
            archive_after: 0,
            delete_after: 0,
            orchestra: Default::default(),
            orchestra_auto: false,
        }
    }
}

/// The model and effort of an agent. An empty one leaves the choice to the agent.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, Default)]
pub struct Choice {
    pub agent: Agent,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub effort: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct UnreadThreads {
    pub folder: bool,
    pub files: Vec<String>,
}

pub fn timeline_dir() -> String {
    format!("{}/timeline", store_dir())
}

pub fn data_dir() -> String {
    if let Ok(dir) = env::var("NIMBEAM_HOME") {
        return dir;
    }
    let non_empty = |name: &str| env::var(name).ok().filter(|s| !s.is_empty());
    #[cfg(target_os = "macos")]
    let data = format!(
        "{}/Library/Application Support",
        non_empty("HOME").as_deref().unwrap_or(".")
    );
    #[cfg(windows)]
    let data = non_empty("LOCALAPPDATA").unwrap_or_else(|| ".".into());
    #[cfg(not(any(windows, target_os = "macos")))]
    let data = non_empty("XDG_STATE_HOME")
        .filter(|s| Path::new(s).is_absolute())
        .or_else(|| non_empty("HOME").map(|h| format!("{h}/.local/state")))
        .unwrap_or_else(|| ".".into());
    format!("{data}/Nimbeam")
}

pub fn protect_threads(dir: &str) -> io::Result<()> {
    for folder in [dir, &format!("{dir}/../archive")] {
        fs::create_dir_all(folder)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::File::open(folder)?.set_permissions(fs::Permissions::from_mode(0o700))?;
        }
    }
    Ok(())
}

fn invalid(path: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, path.to_owned())
}

fn read_thread(path: &str) -> io::Result<Thread> {
    let bytes = fs::read(path)?;
    let mut t: Thread = serde_json::from_slice(&bytes).map_err(|_| invalid(path))?;
    history_count(&bytes, t.id).map_err(|_| invalid(path))?;
    t.away = None;
    t.source.clear();
    t.close_reply();
    Ok(t)
}

impl Thread {
    fn history_path(&self, dir: &str) -> io::Result<String> {
        let path = format!("{dir}/{}.json", self.id);
        if !self.source.is_empty() && !Path::new(&path).try_exists()? {
            if Path::new(&self.source).file_name().and_then(|s| s.to_str()) != Some(&self.source)
                || !self.source.ends_with(".json")
            {
                return Err(invalid(&path));
            }
            return Ok(format!("{dir}/{}", self.source));
        }
        Ok(path)
    }

    /// Restore just the history, preserving local settings and pending work.
    pub fn read_entries(&mut self, dir: &str) -> io::Result<()> {
        if self.away.is_none() {
            return Ok(());
        }
        let path = self.history_path(dir)?;
        let saved = read_thread(&path)?;
        if saved.id != self.id || (saved.entries.len() as u64) < self.entry_count() {
            return Err(invalid(&path));
        }
        self.entries = saved.entries;
        self.away = None;
        Ok(())
    }
}

fn save_rewound_entries(dir: &str, full: &Thread, short: &Thread) -> io::Result<()> {
    let to = format!("{dir}/../archive");
    fs::create_dir_all(&to)?;
    if in_archive(dir, full.id) {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    let path = format!("{to}/{}.json", full.id);
    atomic_write(&path, &serde_json::to_vec(full)?, || Ok(true), true)?;
    verify_thread(&path, full.id)?;
    save_entries(dir, short, true).inspect_err(|_| {
        let _ = fs::remove_file(&path);
    })
}

fn save_entries(dir: &str, t: &Thread, fewer: bool) -> io::Result<()> {
    let path = format!("{dir}/{}.json", t.id);
    fs::create_dir_all(dir)?;
    let source = t.history_path(dir)?;
    let previous = match fs::symlink_metadata(&source) {
        Ok(meta) if meta.is_file() => Some(fs::read(&source)?),
        Err(e)
            if e.kind() == io::ErrorKind::NotFound && t.away.is_none() && t.source.is_empty() =>
        {
            None
        }
        Err(e) => return Err(e),
        _ => return Err(invalid(&source)),
    };
    let blank = t.entry_count() == 0 && t.queue.is_empty() && t.cues.is_empty();
    if blank && previous.is_none() {
        return Err(invalid(&path));
    }
    let count = previous
        .as_deref()
        .map(|bytes| history_count(bytes, t.id))
        .transpose()
        .map_err(|_| invalid(&source))?;
    if count.is_none() {
        let archived = format!("{dir}/../archive/{}.json", t.id);
        match verify_thread(&archived, t.id) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    let mut full;
    let thread = if t.away.is_some() {
        let mut saved: Thread =
            serde_json::from_slice(previous.as_deref().ok_or_else(|| invalid(&source))?)
                .map_err(|_| invalid(&source))?;
        if saved.id != t.id
            || (saved.entries.len() as u64) < t.entry_count()
            || !t.entries.is_empty()
        {
            return Err(invalid(&source));
        }
        saved.close_reply();
        full = t.clone();
        full.entries = saved.entries;
        full.away = None;
        full.source.clear();
        &full
    } else {
        if !fewer && count.is_some_and(|n| n > t.entry_count()) {
            return Err(invalid(&source));
        }
        if t.source.is_empty() {
            t
        } else {
            full = t.clone();
            full.source.clear();
            &full
        }
    };
    let bytes = serde_json::to_vec(thread)?;
    if source == path && previous.as_deref() == Some(&bytes) {
        return Ok(());
    }
    let create = source != path || previous.is_none();
    let replaced = atomic_write(
        &path,
        &bytes,
        || {
            let Some(old) = previous else { return Ok(true) };
            has_bytes(&source, &old)
        },
        create,
    )?;
    if !replaced {
        return Err(invalid(&path));
    }
    Ok(())
}

/// Compares a file piece by piece instead of holding it in memory.
fn has_bytes(path: &str, mut bytes: &[u8]) -> io::Result<bool> {
    let mut file = fs::File::open(path)?;
    let mut piece = vec![0; 65536];
    loop {
        let n = file.read(&mut piece)?;
        if n == 0 {
            return Ok(bytes.is_empty());
        }
        let Some(rest) = bytes.strip_prefix(&piece[..n]) else {
            return Ok(false);
        };
        bytes = rest
    }
}

pub fn write_whole(path: &str, text: &str) -> io::Result<()> {
    atomic_write(path, text.as_bytes(), || Ok(true), false).map(|_| ())
}

/// Stage beside the destination and check it again before publishing. The bytes are on the drive
/// before they replace the old ones, so a power failure leaves one of the two whole.
pub(crate) fn atomic_write(
    path: &str,
    bytes: &[u8],
    check: impl FnOnce() -> io::Result<bool>,
    create: bool,
) -> io::Result<bool> {
    write_staged(path, bytes, flush_file, check, create)
}

/// Flushes a file to the drive as far as its volume can.
pub fn flush_file(file: &fs::File) -> io::Result<()> {
    let result = file.sync_all();
    // Some network volumes refuse the full flush that `sync_all` asks for on macOS.
    #[cfg(target_os = "macos")]
    if let Err(e) = &result
        && let Some(libc::ENOTSUP | libc::ENOTTY | libc::EINVAL | libc::ENODEV) = e.raw_os_error()
    {
        return place::hand_over(file);
    }
    result
}

pub(crate) fn write_staged(
    path: &str,
    bytes: &[u8],
    flush: impl FnOnce(&fs::File) -> io::Result<()>,
    check: impl FnOnce() -> io::Result<bool>,
    create: bool,
) -> io::Result<bool> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let mut opts = fs::OpenOptions::new();
    opts.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let draft = format!(
        "{path}.{}.{}.new",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    let mut file = opts.open(&draft)?;
    let result = (|| {
        file.write_all(bytes)?;
        flush(&file)?;
        drop(file);
        if !check()? {
            return Ok(false);
        }
        if create {
            publish(&draft, path)?;
        } else {
            fs::rename(&draft, path)?;
        }
        Ok(true)
    })();
    if create || !matches!(result, Ok(true)) {
        let _ = fs::remove_file(draft);
    }
    result
}

/// Whether macOS keeps the attributes of another file in this one, as it does on some disks.
pub(crate) fn is_companion(name: &str) -> bool {
    name.starts_with("._")
}

/// Gives a file a second name that must be free. Disks without such names rename the file.
pub fn publish(from: &str, to: &str) -> io::Result<()> {
    match fs::hard_link(from, to) {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists && !Path::new(to).try_exists()? => {
            fs::rename(from, to)
        }
        result => result,
    }
}

pub fn load(dir: &str) -> Vec<Thread> {
    load_with_report(dir).0
}

impl UnreadThreads {
    pub fn any(&self) -> bool {
        self.folder || !self.files.is_empty()
    }
}

pub fn load_with_report(dir: &str) -> (Vec<Thread>, UnreadThreads) {
    read_threads(dir, false)
}

pub(crate) fn read_threads(dir: &str, archive: bool) -> (Vec<Thread>, UnreadThreads) {
    let mut skipped = UnreadThreads::default();
    let files = match fs::read_dir(dir) {
        Ok(files) => files,
        Err(e) => {
            skipped.folder = e.kind() != io::ErrorKind::NotFound;
            return (vec![], skipped);
        }
    };
    let mut names = HashSet::new();
    let mut paths = Vec::new();
    for file in files {
        let Ok(file) = file else {
            skipped.folder = true;
            continue;
        };
        let name = file.file_name();
        let name = name.to_string_lossy();
        if is_companion(&name)
            || !name.ends_with(".json") && !(archive && name.ends_with(".json.zst"))
        {
            continue;
        }
        names.insert(name.to_string());
        let kind = file.file_type();
        if !kind.is_ok_and(|f| f.is_file() || (!archive && f.is_symlink()))
            || file.path().to_str().is_none()
        {
            skipped.files.push(name.into_owned());
            continue;
        }
        paths.push((name.into_owned(), file.path()));
    }
    let mut out = Vec::with_capacity(paths.len());
    let mut bytes = Vec::new();
    let mut list = (!archive).then(|| listed::Reader::new(dir));
    for (name, path) in paths {
        let plain = name.strip_suffix(".zst");
        // An interrupted compression leaves the thread in both forms.
        if plain.is_some_and(|plain| names.contains(plain)) {
            continue;
        }
        let read = match &mut list {
            Some(list) => list.thread(&name, &path),
            None => read_listed(&path, archive, &mut bytes),
        };
        let Ok(mut t) = read else {
            skipped.files.push(name);
            continue;
        };
        let target = format!("{}.json", t.id);
        if plain.unwrap_or(&name) != target {
            if archive || names.contains(&target) {
                skipped.files.push(name);
                continue;
            }
            t.source = name;
        }
        t.phase = Phase::Idle;
        for part in &mut t.score {
            if part.status == PartStatus::Playing {
                part.status = PartStatus::Stopped;
            }
        }
        out.push(t);
    }
    if let Some(list) = list {
        list.finish()
    }
    newest_first(&mut out);
    (out, skipped)
}

pub(crate) fn newest_first(threads: &mut [Thread]) {
    threads.sort_by_key(|t| std::cmp::Reverse(t.id));
}

pub(crate) fn verify_thread(path: &str, id: u64) -> io::Result<()> {
    if !fs::symlink_metadata(path)?.is_file() {
        return Err(invalid(path));
    }
    history_count(&stored(path)?, id).map_err(|_| invalid(path))?;
    Ok(())
}

/// The bytes of a file, which are decompressed when its name says so.
pub(crate) fn stored(path: impl AsRef<Path>) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    read_stored(path.as_ref(), &mut bytes)?;
    Ok(bytes)
}

/// Like `stored`, in place of what `bytes` had.
pub(crate) fn read_stored(path: &Path, bytes: &mut Vec<u8>) -> io::Result<()> {
    bytes.clear();
    let mut file = fs::File::open(path)?;
    if path.extension().is_some_and(|end| end == "zst") {
        zstd::stream::copy_decode(file, bytes)
    } else {
        file.read_to_end(bytes).map(drop)
    }
}
