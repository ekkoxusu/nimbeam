//! Built-in terminal session manager backed by an out-of-process PTY helper.

pub mod client;
pub mod find;
pub mod helper;
pub mod link;
pub mod locate;
mod ops;
pub mod service;
pub mod tab;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::{Duration, Instant};

use client::{Client, Poll};
use find::TermFind;
use link::TermLink;
use nimbeam_locale::{t, tr};
use service::{Service, service_shell};
use tab::{SETTLE, TabEnd, TermTab};
use winc_pty::protocol::{
    Event, FromHelper, Line, MAGIC, Size, StartFailure, Theme, ToHelper, VERSION,
};

// Hidden CLI flag that switches the main binary into the single-threaded PTY helper loop.
pub const HELPER_ARG: &str = "--terminal-helper";
pub const DEFAULT_HEIGHT: f32 = 242.0;
pub const MIN_HEIGHT: f32 = 96.0;
pub const SCROLLBACK: u32 = 10_000;

const RESIZE_WAIT: Duration = Duration::from_millis(100);
const RESIZE_SETTLE: Duration = Duration::from_millis(150);
const REQUEST_LINES: u64 = 10_000;
const INPUT_CHUNK: usize = 1 << 20;

// Runs the PTY helper event loop when invoked with HELPER_ARG as the first argument.
pub fn run_if_helper() -> Option<ExitCode> {
    let first = std::env::args_os().nth(1)?;
    if first != HELPER_ARG {
        return None;
    }
    Some(match helper::run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("nimbeam terminal helper: {error}");
            ExitCode::FAILURE
        }
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Request {
    View,
    Copy,
    Find,
    Service,
}

pub(crate) struct ConversationGroup {
    pub folder: PathBuf,
    pub tabs: Vec<TermTab>,
    pub active: usize,
}

impl ConversationGroup {
    pub fn active_tab(&self) -> Option<&TermTab> {
        self.tabs.get(self.active)
    }

    pub fn active_tab_mut(&mut self) -> Option<&mut TermTab> {
        self.tabs.get_mut(self.active)
    }
}

struct PendingSpawn {
    conversation: u64,
    folder: PathBuf,
    /// The ended tab whose place the new one takes.
    replaces: Option<u16>,
    service: Option<Service>,
}

pub(crate) struct PendingPaste {
    pub conversation: u64,
    pub tab_id: u16,
    pub text: String,
    pub lines: usize,
}

// Holds open terminals indexed by conversation id with lazy helper startup.
pub struct Terminals {
    pub(crate) groups: BTreeMap<u64, ConversationGroup>,
    visible: Option<u64>,
    client: Option<Client>,
    ready: bool,
    height: f32,
    pub(crate) error: Option<String>,
    /// Why a terminal could not start.
    pub(crate) failure: Option<String>,
    pub(crate) crashed: bool,
    theme: Option<Theme>,
    next_id: u16,
    next_request: u32,
    requests: Vec<(u32, u16, Request)>,
    want: Vec<PendingSpawn>,
    /// Output of services by tab, and whether it is complete.
    outputs: Vec<(u16, Vec<Line>, bool)>,
    pub(crate) find: Option<TermFind>,
    pub(crate) link: Option<TermLink>,
    pub(crate) pointed: Option<TermLink>,
    pub(crate) pending_paste: Option<PendingPaste>,
    copied_text: Option<String>,
    resize_due: Option<Instant>,
    pub(crate) last_size: Size,
    revision: u64,
    pub(crate) last_mouse_cell: Option<(u16, u16)>,
    focus_sent: bool,
    pub(crate) preedit: String,
    pub(crate) preedit_cursor: Option<std::ops::Range<usize>>,
    pub(crate) grid_focused: bool,
    pub(crate) take_focus: bool,
    notify: Arc<dyn Fn() + Send + Sync>,
    helper_override: Option<PathBuf>,
    env_override: Option<Vec<(Vec<u8>, Vec<u8>)>>,
}

impl Terminals {
    // Creates an empty manager without allocating buffers or starting a helper process.
    pub fn new(notify: Arc<dyn Fn() + Send + Sync>) -> Self {
        Self {
            groups: BTreeMap::new(),
            visible: None,
            client: None,
            ready: false,
            height: DEFAULT_HEIGHT,
            error: None,
            failure: None,
            crashed: false,
            theme: None,
            next_id: 0,
            next_request: 0,
            requests: Vec::new(),
            want: Vec::new(),
            outputs: Vec::new(),
            find: None,
            link: None,
            pointed: None,
            pending_paste: None,
            copied_text: None,
            resize_due: None,
            last_size: Size {
                cols: 80,
                rows: 24,
                width: 0,
                height: 0,
            },
            revision: 0,
            last_mouse_cell: None,
            focus_sent: false,
            preedit: String::new(),
            preedit_cursor: None,
            grid_focused: false,
            take_focus: false,
            notify,
            helper_override: None,
            env_override: None,
        }
    }

    // Configures an explicit helper binary instead of invoking the current executable.
    pub fn with_helper(program: PathBuf, notify: Arc<dyn Fn() + Send + Sync>) -> Self {
        let mut t = Self::new(notify);
        t.helper_override = Some(program);
        t
    }

    pub fn set_env_override(&mut self, env: Option<Vec<(Vec<u8>, Vec<u8>)>>) {
        self.env_override = env;
    }

    pub fn height(&self) -> f32 {
        self.height
    }

    pub fn set_height(&mut self, height: f32) {
        let clamped = height.max(MIN_HEIGHT).round();
        if (self.height - clamped).abs() > 0.5 {
            self.height = clamped;
            self.bump();
        }
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    // Returns the helper process id while a helper process is running.
    pub fn helper_pid(&self) -> Option<u32> {
        self.client.as_ref().map(Client::pid)
    }

    pub fn visible(&self) -> Option<u64> {
        self.visible
    }

    pub fn is_open(&self, conversation: u64) -> bool {
        self.visible == Some(conversation)
    }

    // Opens or shows the terminal panel for a conversation in the given folder.
    pub fn open(&mut self, conversation: u64, folder: PathBuf) {
        let prev = self.visible;
        if prev != Some(conversation) {
            self.send_blur_visible();
        }
        self.visible = Some(conversation);
        let has_tabs = self
            .groups
            .get(&conversation)
            .is_some_and(|g| !g.tabs.is_empty())
            || self.want.iter().any(|w| w.conversation == conversation);
        if has_tabs {
            if let Some(group) = self.groups.get_mut(&conversation)
                && !folder.as_os_str().is_empty()
            {
                group.folder = folder;
            }
            let credit_tab = self
                .active_tab_mut(conversation)
                .and_then(|tab| std::mem::take(&mut tab.credit_due).then_some(tab.id));
            if let (Some(tab_id), Some(client)) = (credit_tab, &self.client) {
                client.send(&ToHelper::Credit { tab: tab_id });
            }
            self.bump();
            return;
        }
        self.new_tab(conversation, folder);
    }

    // Opens a new shell tab in the conversation's terminal panel.
    pub fn new_tab(&mut self, conversation: u64, folder: PathBuf) {
        self.send_blur_visible();
        self.visible = Some(conversation);
        self.take_focus = true;
        let folder = if folder.as_os_str().is_empty() {
            self.groups
                .get(&conversation)
                .map(|g| g.folder.clone())
                .unwrap_or_default()
        } else {
            folder
        };
        let group = self
            .groups
            .entry(conversation)
            .or_insert_with(|| ConversationGroup {
                folder: folder.clone(),
                tabs: Vec::new(),
                active: 0,
            });
        if group.folder.as_os_str().is_empty() && !folder.as_os_str().is_empty() {
            group.folder = folder.clone();
        }
        self.want.push(PendingSpawn {
            conversation,
            folder,
            replaces: None,
            service: None,
        });
        self.ensure_helper();
        self.flush_spawns();
        self.bump();
    }

    // Closes one tab of a conversation and stops the helper when no terminals remain.
    pub fn close_tab(&mut self, conversation: u64, index: usize) {
        let (tab, empty) = {
            let Some(group) = self.groups.get_mut(&conversation) else {
                return;
            };
            if index >= group.tabs.len() {
                return;
            }
            let tab = group.tabs.remove(index);
            let empty = group.tabs.is_empty();
            if index < group.active {
                group.active -= 1;
            }
            if !empty && group.active >= group.tabs.len() {
                group.active = group.tabs.len() - 1;
            }
            (tab, empty)
        };
        self.want.retain(|w| w.replaces != Some(tab.id));
        self.end_tab(&tab);
        if empty {
            self.groups.remove(&conversation);
            if self.visible == Some(conversation) {
                self.visible = None;
            }
        }
        self.release_idle_client();
        self.bump();
    }

    // Closes all tabs owned by a conversation and stops the helper if idle.
    pub fn close_conversation(&mut self, conversation: u64) {
        self.want.retain(|w| w.conversation != conversation);
        if let Some(group) = self.groups.remove(&conversation) {
            for tab in group.tabs {
                self.end_tab(&tab)
            }
        }
        if self.visible == Some(conversation) {
            self.visible = None;
        }
        self.release_idle_client();
        self.bump();
    }

    // Hides the terminal panel while keeping open shells alive.
    pub fn hide(&mut self) {
        self.send_blur_visible();
        self.visible = None;
        self.pending_paste = None;
        self.link = None;
        self.pointed = None;
        self.bump();
    }

    // Stops all terminals and waits for the helper process to terminate every shell.
    pub fn stop_all(&mut self) {
        for tab in self.groups.values().flat_map(|group| &group.tabs) {
            self.stop_children(tab)
        }
        self.groups.clear();
        self.want.clear();
        self.requests.clear();
        self.outputs.clear();
        self.visible = None;
        self.ready = false;
        self.crashed = false;
        self.error = None;
        self.find = None;
        self.link = None;
        self.pointed = None;
        self.pending_paste = None;
        self.copied_text = None;
        self.resize_due = None;
        if let Some(client) = self.client.take() {
            client.stop();
        }
        self.bump();
    }

    // Returns the earliest pending timer across resize settle, cursor settle, and search.
    pub fn next_due(&self) -> Option<Instant> {
        let mut due = self.resize_due;
        if let Some(conv) = self.visible
            && let Some(tab) = self.active_tab(conv)
            && let Some(at) = tab.settle
        {
            due = earliest(due, Some(at + SETTLE));
        }
        if let Some(find) = &self.find {
            due = earliest(due, find.next_due());
        }
        due
    }

    // Advances timers due at now and returns true when the UI needs a redraw.
    pub fn tick(&mut self, now: Instant) -> bool {
        let mut redraw = false;
        if let Some(due) = self.resize_due
            && now >= due
        {
            self.resize_due = None;
            if let Some(conv) = self.visible {
                let size = self.last_size;
                self.apply_resize_step(conv, size, false, now);
                redraw = true;
            }
        }
        if let Some(conv) = self.visible
            && let Some(tab) = self.active_tab_mut(conv)
            && let Some(at) = tab.settle
            && now >= at + SETTLE
        {
            tab.settle = None;
            redraw = true;
        }
        if self.tick_find(now) {
            redraw = true;
        }
        if redraw {
            self.bump();
        }
        redraw
    }

    // Updates the terminal palette sent to the helper for OSC color queries.
    pub fn set_theme(&mut self, theme: Theme) {
        if self.theme == Some(theme) {
            return;
        }
        self.theme = Some(theme);
        if let Some(client) = &self.client {
            client.send(&ToHelper::Theme(theme));
        }
    }

    // Grants one frame credit after the visible tab is painted so output draws at most once per frame.
    pub fn grant_credit(&mut self, conversation: u64) {
        let Some(client) = &self.client else { return };
        let Some(tab) = self
            .groups
            .get_mut(&conversation)
            .and_then(|g| g.active_tab_mut())
        else {
            return;
        };
        if std::mem::take(&mut tab.credit_due) {
            client.send(&ToHelper::Credit { tab: tab.id });
        }
    }

    // Drains pending messages from the helper and returns true when visible state changed.
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        while let Some(client) = &self.client {
            match client.poll() {
                Poll::Message(message) => {
                    changed |= self.handle_message(message);
                }
                Poll::Empty => break,
                Poll::Closed => {
                    self.handle_helper_closed();
                    changed = true;
                    break;
                }
            }
        }
        if changed {
            self.bump();
        }
        changed
    }

    pub(crate) fn bump(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }

    fn ensure_helper(&mut self) {
        if self.client.is_some() {
            return;
        }
        let program = self.helper_override.clone();
        let Some(program) = program.or_else(|| nimbeam_core::own_program().ok()) else {
            self.error = Some(t!("Unable to locate terminal helper executable").into());
            return;
        };
        let notify = Arc::clone(&self.notify);
        match Client::start_with_args(&program, &[HELPER_ARG], move || notify()) {
            Ok(client) => {
                if let Some(theme) = self.theme {
                    client.send(&ToHelper::Theme(theme));
                }
                self.client = Some(client);
                self.ready = false;
                self.crashed = false;
                self.error = None;
            }
            Err(error) => {
                self.error = Some(t!("Failed to start terminal: {error}", error));
            }
        }
    }

    fn flush_spawns(&mut self) {
        if !self.ready || self.client.is_none() || self.want.is_empty() {
            return;
        }
        let size = self.last_size;
        let base_env = self.env_override.clone().unwrap_or_else(current_env);
        let spawns = std::mem::take(&mut self.want);
        for pending in spawns {
            self.next_id = self.next_id.wrapping_add(1);
            if self.next_id == 0 {
                self.next_id = 1;
            }
            let id = self.next_id;
            let run = pending.service.as_ref().map(|s| s.command.as_str());
            let folder = pending.folder.to_string_lossy();
            let name = match run {
                None => nimbeam_core::shell_name(&folder),
                Some(_) => None,
            };
            let far = nimbeam_core::terminal_command(&folder, run, name.as_deref());
            let place = if far.is_some() {
                std::env::home_dir().unwrap_or_default()
            } else {
                pending.folder.clone()
            };
            let cwd = os_bytes(pending.folder.as_os_str());
            // ssh starts its jump hosts under the name it was started with.
            let login = far.is_none();
            let (program, args) = match (far, run) {
                (Some((ssh, args)), _) => (
                    Some(ssh.into_bytes()),
                    args.into_iter().map(String::into_bytes).collect(),
                ),
                #[cfg(windows)]
                (None, Some(_)) if nimbeam_core::network_folder(&pending.folder) => {
                    service_shell("echo Commands cannot run in a network folder.& exit 1")
                }
                (None, Some(run)) => service_shell(run),
                _ => Default::default(),
            };
            if let Some(client) = &self.client {
                client.send(&ToHelper::Spawn {
                    tab: id,
                    program,
                    args,
                    login,
                    cwd: os_bytes(place.as_os_str()),
                    env: base_env.clone(),
                    scrollback: SCROLLBACK,
                    size,
                    integration: None,
                    banner: Vec::new(),
                    replay: Vec::new(),
                    record: None,
                    keep: None,
                });
            }
            let mut tab = TermTab::new(id, size);
            tab.cwd = cwd;
            let quiet = pending.service.as_ref().is_some_and(|s| s.title.is_none());
            tab.service = pending.service;
            tab.shell = name;
            let group =
                self.groups
                    .entry(pending.conversation)
                    .or_insert_with(|| ConversationGroup {
                        folder: pending.folder.clone(),
                        tabs: Vec::new(),
                        active: 0,
                    });
            let same = |t: &TermTab| Some(t.id) == pending.replaces;
            if let Some(at) = group.tabs.iter().position(same) {
                let old = std::mem::replace(&mut group.tabs[at], tab);
                group.active = at;
                self.end_tab(&old);
            } else {
                group.tabs.push(tab);
                if quiet {
                    continue;
                }
                group.active = group.tabs.len() - 1;
            }
            self.focus_sent = false;
        }
    }

    fn handle_message(&mut self, message: FromHelper) -> bool {
        match message {
            FromHelper::Hello { magic, version, .. } => {
                if magic == MAGIC && version == VERSION {
                    self.ready = true;
                    self.flush_spawns();
                } else {
                    self.client = None;
                    self.error = Some(t!("Terminal helper protocol mismatch").into());
                }
                true
            }
            FromHelper::Frame { tab: id, frame } => {
                let full = frame.full;
                let mut resized = false;
                let visible_active = self.is_visible_active(id);
                if let Some(tab) = self.tab_by_id_mut(id) {
                    if tab.resizing.is_some()
                        && (frame.cols, frame.rows) == (tab.size.cols, tab.size.rows)
                    {
                        tab.resizing = None;
                        resized = true;
                    }
                    tab.apply(frame);
                    tab.credit_due = true;
                }
                if let Some(find) = self.find.as_mut().filter(|f| f.tab == id) {
                    find.note_output();
                }
                if resized {
                    self.resize_due = Some(Instant::now());
                }
                if full {
                    self.on_tab_renumbered(id);
                }
                if visible_active && let Some(conv) = self.visible {
                    self.fetch_history(conv);
                }
                visible_active
            }
            FromHelper::History {
                tab: id,
                id: request,
                start,
                lines,
                more,
            } => self.handle_history(id, request, start, lines, more),
            FromHelper::Event { tab: id, event } => {
                // Only safe presentation metadata is applied from program output.
                match event {
                    Event::Title(title) => {
                        if let Some(tab) = self.tab_by_id_mut(id) {
                            tab.title = title;
                            return self.tab_in_visible_group(id);
                        }
                    }
                    Event::Link(link_id, uri) => {
                        if let Some(tab) = self.tab_by_id_mut(id) {
                            tab.set_link(link_id, uri);
                        }
                    }
                    Event::Cwd(path) => {
                        if !path.is_empty()
                            && !bytes_path(&path)
                                .to_str()
                                .is_some_and(|s| s.starts_with("\\\\") || s.starts_with("//"))
                            && let Some(tab) = self.tab_by_id_mut(id)
                            && !nimbeam_core::is_remote(&String::from_utf8_lossy(&tab.cwd))
                        {
                            tab.cwd = path;
                        }
                    }
                    Event::Clipboard(_)
                    | Event::Open { .. }
                    | Event::OpenUrl(_)
                    | Event::OpenStdin(_)
                    | Event::OpenWait { .. }
                    | Event::Bell
                    | Event::Notify { .. }
                    | Event::Status(_)
                    | Event::Command(_)
                    | Event::Graphics(_) => {}
                }
                false
            }
            FromHelper::Process { tab: id, name } => {
                if let Some(tab) = self.tab_by_id_mut(id) {
                    // The host tells what runs in a shell there.
                    if tab.shell.is_none() {
                        tab.busy = !name.is_empty()
                    }
                    if !name.is_empty() {
                        tab.process = name
                    }
                    return self.tab_in_visible_group(id);
                }
                false
            }
            FromHelper::Exited { tab: id, code, .. } => {
                let mut should_close = None;
                for (&conv, group) in &mut self.groups {
                    if let Some(idx) = group.tabs.iter().position(|t| t.id == id) {
                        let tab = &mut group.tabs[idx];
                        tab.ended = Some(TabEnd::Exited(code));
                        if (code == 0 || tab.typed) && tab.service.is_none() {
                            should_close = Some((conv, idx));
                        }
                        break;
                    }
                }
                if let Some((conv, idx)) = should_close {
                    self.close_tab(conv, idx);
                }
                true
            }
            FromHelper::Disconnected { tab: id } => {
                if let Some(tab) = self.tab_by_id_mut(id) {
                    tab.ended = Some(TabEnd::Disconnected);
                }
                true
            }
            FromHelper::Failed {
                tab: id,
                reason,
                program,
                error,
            } => {
                let message = match reason {
                    StartFailure::NotFound => t!("Shell not found: {program}", program),
                    StartFailure::Refused => t!(
                        "Could not start {program}: {error}",
                        program,
                        error = tr(&error)
                    ),
                };
                self.failure = Some(message);
                let mut target = None;
                for (&conv, group) in &self.groups {
                    if let Some(idx) = group.tabs.iter().position(|t| t.id == id) {
                        target = Some((conv, idx));
                        break;
                    }
                }
                if let Some((conv, idx)) = target {
                    self.close_tab(conv, idx);
                }
                true
            }
            FromHelper::Blocks { .. } | FromHelper::Remote { .. } | FromHelper::Kept { .. } => {
                false
            }
        }
    }

    fn handle_helper_closed(&mut self) {
        self.client = None;
        self.ready = false;
        self.find = None;
        self.link = None;
        self.pointed = None;
        self.requests.clear();
        self.outputs.clear();
        self.resize_due = None;
        self.want.retain(|w| w.service.is_none());
        for tab in self.groups.values_mut().flat_map(|g| &mut g.tabs) {
            tab.ended.get_or_insert(TabEnd::Disconnected);
        }
        let has_tabs = self.groups.values().any(|g| !g.tabs.is_empty());
        self.crashed = has_tabs;
        if !has_tabs {
            self.error = Some(t!("Terminal helper exited").into());
        }
    }

    fn release_idle_client(&mut self) {
        let idle = self.groups.values().all(|g| g.tabs.is_empty()) && self.want.is_empty();
        if idle {
            self.client = None;
            self.ready = false;
            self.crashed = false;
            self.requests.clear();
            self.find = None;
            self.link = None;
            self.pointed = None;
            self.pending_paste = None;
        }
    }

    /// Ends the program of a tab that has left its group.
    fn end_tab(&mut self, tab: &TermTab) {
        self.stop_children(tab);
        if let Some(client) = &self.client {
            client.send(&ToHelper::Close { tab: tab.id });
        }
        self.forget_tab_state(tab.id);
    }

    /// Ends a service with every process it has started on Windows.
    fn stop_children(&self, tab: &TermTab) {
        if cfg!(windows)
            && tab.service.is_some()
            && let Some(client) = &self.client
        {
            client.send(&ToHelper::Stop { tab: tab.id });
        }
    }

    fn forget_tab_state(&mut self, id: u16) {
        self.requests.retain(|&(_, tab, _)| tab != id);
        self.outputs.retain(|&(tab, ..)| tab != id);
        if self.find.as_ref().is_some_and(|f| f.tab == id) {
            self.find = None;
        }
        if self.link.as_ref().is_some_and(|l| l.tab == id) {
            self.link = None;
        }
        if self.pointed.as_ref().is_some_and(|l| l.tab == id) {
            self.pointed = None;
        }
        if self.pending_paste.as_ref().is_some_and(|p| p.tab_id == id) {
            self.pending_paste = None;
        }
    }

    fn is_visible_active(&self, id: u16) -> bool {
        self.visible
            .and_then(|conv| self.active_tab(conv))
            .is_some_and(|tab| tab.id == id)
    }

    fn tab_in_visible_group(&self, id: u16) -> bool {
        self.visible
            .and_then(|conv| self.groups.get(&conv))
            .is_some_and(|g| g.tabs.iter().any(|t| t.id == id))
    }

    pub(crate) fn tab_by_id(&self, id: u16) -> Option<&TermTab> {
        self.groups
            .values()
            .flat_map(|g| g.tabs.iter())
            .find(|t| t.id == id)
    }

    pub(crate) fn tab_by_id_mut(&mut self, id: u16) -> Option<&mut TermTab> {
        self.groups
            .values_mut()
            .flat_map(|g| g.tabs.iter_mut())
            .find(|t| t.id == id)
    }
}

impl Drop for Terminals {
    fn drop(&mut self) {
        self.stop_all();
    }
}

fn earliest(a: Option<Instant>, b: Option<Instant>) -> Option<Instant> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

fn current_env() -> Vec<(Vec<u8>, Vec<u8>)> {
    std::env::vars_os()
        .map(|(k, v)| (os_bytes(&k), os_bytes(&v)))
        .collect()
}

#[cfg(unix)]
pub(crate) fn os_bytes(s: &std::ffi::OsStr) -> Vec<u8> {
    use std::os::unix::ffi::OsStrExt;
    s.as_bytes().to_vec()
}

#[cfg(not(unix))]
pub(crate) fn os_bytes(s: &std::ffi::OsStr) -> Vec<u8> {
    s.to_string_lossy().into_owned().into_bytes()
}

#[cfg(unix)]
pub(crate) fn bytes_path(bytes: &[u8]) -> PathBuf {
    use std::os::unix::ffi::OsStrExt;
    PathBuf::from(std::ffi::OsStr::from_bytes(bytes))
}

#[cfg(not(unix))]
pub(crate) fn bytes_path(bytes: &[u8]) -> PathBuf {
    PathBuf::from(String::from_utf8_lossy(bytes).into_owned())
}
