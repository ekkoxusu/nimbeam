use crate::*;
use nimbeam_core::{
    Appearance, Mode, PROXY_OFF, Policy, Shortcuts, Sizes, Theme, Thread, archived, choose_store,
    delete_archived, measure_store, restore_archived, store_in,
};
use nimbeam_locale::{mark, t, tr};

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum Section {
    #[default]
    General,
    Appearance,
    Agents,
    Threads,
    Usage,
    Prompts,
    Workflows,
    Routines,
    Servers,
    Phones,
    Shortcuts,
    Storage,
    Archive,
    About,
}
pub const SECTIONS: [Section; 14] = [
    Section::General,
    Section::Appearance,
    Section::Shortcuts,
    Section::Workflows,
    Section::Routines,
    Section::Usage,
    Section::Agents,
    Section::Threads,
    Section::Prompts,
    Section::Servers,
    Section::Phones,
    Section::Storage,
    Section::Archive,
    Section::About,
];
impl Section {
    /// Whether the section is a page beside the threads, opened from the top of the sidebar.
    pub fn is_page(self) -> bool {
        matches!(self, Self::Workflows | Self::Routines | Self::Usage)
    }
    /// Whether a gap in the sidebar comes before the section.
    pub fn starts_group(self) -> bool {
        matches!(self, Self::Agents | Self::Phones)
    }
    pub fn icon(self) -> &'static str {
        match self {
            Self::Workflows => "arrow.triangle.branch",
            Self::Routines => "clock",
            Self::Usage => "gauge",
            _ => "gearshape",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::General => mark!("General"),
            Self::Appearance => mark!("Appearance"),
            Self::Agents => mark!("Agents"),
            Self::Threads => mark!("Threads"),
            Self::Usage => mark!("Usage"),
            Self::Prompts => mark!("Prompts"),
            Self::Workflows => mark!("Workflows"),
            Self::Routines => mark!("Routines"),
            Self::Servers => mark!("MCP servers"),
            Self::Phones => mark!("Devices"),
            Self::Shortcuts => mark!("Shortcuts"),
            Self::Storage => mark!("Storage"),
            Self::Archive => "Archive",
            Self::About => mark!("About"),
        }
    }
    /// The label as the user reads it.
    pub fn title(self) -> &'static str {
        match self {
            Self::Archive => t!("Archive" @ "section"),
            _ => tr(self.label()),
        }
    }
    pub(super) fn controls(self) -> &'static [&'static str] {
        match self {
            Self::General => &[
                "Language",
                "Editor",
                "Notifications",
                "Agent needs an answer",
                "Agent finishes",
                "Pull request needs attention",
                "Dock badge",
                "Taskbar badge",
                "Network",
                "Proxy",
                "End agents on hosts when the connection is lost",
                "Confirm @section",
                "Before deleting",
                "Before quitting while something runs or waits",
            ],
            Self::Appearance => &[
                "Theme",
                "Light theme",
                "Dark theme",
                "Accent",
                "Background",
                "Fit",
                "Opacity",
                "Blur",
                "Area",
                "Interface font",
                "Interface size",
                "Conversation font",
                "Conversation text size",
                "Code font",
                "Code size",
                "Reset appearance",
            ],
            Self::Threads => &[
                "Default folder",
                "Send with",
                "Suggest the next prompt",
                "Continue when the limit resets",
                "Stay awake while agents work",
                "Permissions",
                "Default mode",
                "Allow Bypass mode",
                "Computer use",
                "Permissions of macOS",
                "Click and type in browsers",
                "Orchestra",
                "Choice of models",
                "Start without asking",
            ],
            Self::Agents => &[
                "Add agent",
                "Add account",
                "Sign in",
                "API key",
                "Command that starts ACP",
            ],
            Self::Prompts => &["Instructions for all agents", "Saved prompts", "New prompt"],
            Self::Servers => &[
                "Add server",
                "Command or address",
                "Environment variables",
                "Variable with the token",
            ],
            Self::Phones => &[
                "Let paired devices connect",
                "Reach this computer from other networks",
                "Relay",
                "Let devices choose folders and add agents",
                "Add device",
                "Computers to control",
                "Add computer",
            ],
            Self::Shortcuts => &["Filter shortcuts", "Reset shortcuts"],
            Self::Storage => &["Location", "Total", "Other data"],
            Self::Archive => &[
                "Archive inactive threads",
                "Delete archived threads",
                "Restore thread",
            ],
            Self::About => &[
                "Check now",
                "Check for updates every hour",
                "Data folder",
                "config.json",
                "Restore last good",
                "Open in editor",
            ],
            Self::Workflows | Self::Usage | Self::Routines => &[],
        }
    }
    pub fn scroll_name(self) -> &'static str {
        if self == Self::Agents {
            "settings"
        } else {
            self.label()
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Setting {
    Folder,
    Mode,
    Send,
    Editor,
    Language,
    Proxy,
    Relay,
    Store,
    ArchiveAfter,
    DeleteAfter,
    Theme,
    LightTheme,
    DarkTheme,
    Accent,
    InterfaceFont,
    TextFont,
    CodeFont,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Confirmation {
    Delete(u64),
    /// Archives a conversation whose services still run.
    Archive(u64),
    Quit,
    /// Quits and opens the new version.
    Update,
    /// Quits although conversations could not be saved.
    Unsaved,
    /// Moves the conversations to `SettingsPage::target`.
    Store,
    /// Deletes archived threads after so many days.
    DeleteAfter(u64),
    Bypass,
    Computer,
    Shortcuts,
    ResetAppearance,
    /// Removes the saved prompt named in the library.
    Template,
    /// Removes the open workflow.
    Workflow,
    /// Sends the message in `SettingsPage::removing`.
    Remove,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SettingsWork {
    Load,
    Editors,
    Folder,
    Reveal,
    RevealConfig,
    Store,
    RevealStore,
    Sizes,
    Restore(u64),
    Delete(u64),
}
pub struct SettingsPage {
    pub config: ConfigPage,
    pub filter: String,
    pub recorder: Option<Recorder>,
    pub shortcut_notice: String,
    pub section: Section,
    pub menu: Option<Setting>,
    pub confirm: Option<Confirmation>,
    /// The question before something is removed and the message that removes it.
    pub removing: Option<(String, Msg)>,
    pub work: Option<SettingsWork>,
    /// None while the archive is read.
    pub archive: Option<Vec<Thread>>,
    pub editors: Vec<String>,
    /// The ids and names of the languages in the data folder.
    pub languages: Vec<(String, String)>,
    pub data: String,
    /// The folder with the conversations.
    pub store: String,
    /// The folder chosen for them. An empty one is the data folder.
    pub target: String,
    /// None while the store is measured.
    pub sizes: Option<Sizes>,
    pub launch: Option<String>,
    pub last_folder: String,
    pub badged: bool,
}
impl Default for SettingsPage {
    fn default() -> Self {
        Self {
            config: ConfigPage::default(),
            filter: String::new(),
            recorder: None,
            shortcut_notice: String::new(),
            section: Section::General,
            menu: None,
            confirm: None,
            removing: None,
            work: None,
            archive: None,
            editors: Vec::new(),
            languages: Vec::new(),
            data: String::new(),
            store: String::new(),
            target: String::new(),
            sizes: None,
            launch: None,
            last_folder: String::new(),
            badged: true,
        }
    }
}
pub enum Preference {
    Shortcut(BindingEdit),
    Show(Section),
    Menu(Setting),
    ChooseFolder,
    LastFolder,
    Mode(Mode),
    DisableBypass,
    DisableComputer,
    Computer(ComputerWork),
    ComputerBrowsers,
    Send(bool),
    Editor(String),
    Language(String),
    /// Opens a new thread with a prompt that asks for a language.
    AddLanguage,
    Proxy(String),
    Relay(String),
    Theme(Theme),
    Size(u64),
    Appearance(Setting, String),
    FontSize(Setting, u64),
    Filter(String),
    ConfirmDelete,
    ConfirmQuit,
    Asks,
    Ends,
    Pulls,
    Badge,
    Orchestra(Policy),
    OrchestraAuto,
    Suggest,
    ResumeAfterLimit,
    KeepAwake,
    Updates,
    EndWithConnection,
    Reveal,
    OpenConfig,
    RevealConfig,
    RestoreConfig,
    ChooseStore,
    Store(String),
    RevealStore,
    ArchiveAfter(u64),
    DeleteAfter(u64),
    Restore(u64),
    Ask(Confirmation),
    /// Asks with this title before the message is sent.
    Remove(String, Box<Msg>),
    Confirm(Confirmation),
}
impl State {
    /// The message that removes something, or the question before it.
    pub fn removal(&self, title: String, msg: Msg) -> Msg {
        if self.settings.prefs.confirm_delete {
            Msg::Preference(Preference::Remove(title, Box::new(msg)))
        } else {
            msg
        }
    }
    pub fn dismiss_settings(&mut self) {
        self.page.recorder = None;
        self.servers.edit = None;
        self.phones.adding = false;
        self.remotes.adding = None;
        self.custom.edit = None;
        self.pictures.edit = None;
        self.pictures.choose = false;
        self.page.menu = None;
        if self.page.confirm.take().is_some() && !self.in_settings {
            self.focus(Focus::Composer)
        }
        self.library.edit = None;
        self.flow.dismiss();
        self.import = ImportState::default();
        self.host = HostState::default()
    }
    pub fn show_section(&mut self, section: Section) {
        let same = self.in_settings && self.page.section == section;
        self.dismiss_settings();
        self.choosing = false;
        self.popup = None;
        self.naming = None;
        if section == Section::Appearance {
            self.design.refresh = true
        }
        if same {
            return;
        }
        self.held = None;
        self.composer.voice = None;
        self.in_settings = true;
        self.page.section = section;
        self.find = section == Section::Agents;
        self.meters.check_age = section == Section::Usage;
        self.page.archive = None;
        if section == Section::Threads && !self.computer.asking {
            self.computer.granted = None
        }
        self.page.sizes = None;
        self.page.work = match section {
            Section::Storage => Some(SettingsWork::Sizes),
            Section::Archive => Some(SettingsWork::Load),
            Section::General => Some(SettingsWork::Editors),
            _ => None,
        }
    }
    pub fn defaults(&mut self) {
        self.project.chosen = false;
        self.project.mode_chosen = false;
        self.setup.mode = self.settings.prefs.mode.allowed(false);
        self.setup.folder = self.page.launch.take().unwrap_or_else(|| self.new_folder())
    }
    pub fn new_folder(&self) -> String {
        if self.settings.prefs.folder.is_empty() {
            self.page.last_folder.clone()
        } else {
            self.settings.prefs.folder.clone()
        }
    }
    fn default_folder(&mut self, path: String) {
        self.settings.prefs.folder = path;
        if self.current.is_none() {
            let folder = self.new_folder();
            self.choose_draft(&folder)
        }
        self.save_settings = true
    }
}
pub fn preference(s: &mut State, action: Preference) {
    let confirm = s.page.confirm;
    let doomed = s.flow.doomed.take();
    match action {
        Preference::Filter(change) => {
            s.design.field = change;
            return;
        }
        Preference::Shortcut(edit) => return edit_binding(s, edit),
        _ => s.dismiss_settings(),
    }
    let prefs = &mut s.settings.prefs;
    match action {
        Preference::Filter(_) | Preference::Shortcut(_) => return,
        Preference::Show(section) => return s.show_section(section),
        Preference::Menu(setting) => {
            s.page.menu = Some(setting);
            s.design.first = 0;
            if matches!(
                setting,
                Setting::Proxy
                    | Setting::Relay
                    | Setting::Accent
                    | Setting::InterfaceFont
                    | Setting::TextFont
                    | Setting::CodeFont
            ) {
                s.design.field = match setting {
                    Setting::Accent => accent_hex(s),
                    Setting::Proxy if prefs.proxy != PROXY_OFF => prefs.proxy.clone(),
                    Setting::Relay => prefs.relay_address.clone(),
                    _ => String::new(),
                };
                s.focus = Some(Focus::Menu("input"))
            }
            return;
        }
        Preference::ChooseFolder => {
            s.page.work = Some(SettingsWork::Folder);
            return;
        }
        Preference::LastFolder => s.default_folder(String::new()),
        Preference::Mode(mode) => {
            if !offered_modes(s, true).contains(&mode) {
                return;
            }
            s.settings.prefs.mode = mode;
            if s.current.is_none() {
                s.setup.mode = mode;
                s.project.mode_chosen = false;
                s.composer.drafts.dirty = true;
                s.switch_defaults(None)
            }
        }
        Preference::DisableBypass => allow_bypass(s, false),
        Preference::DisableComputer => prefs.computer = false,
        Preference::ComputerBrowsers => prefs.computer_browsers = !prefs.computer_browsers,
        Preference::Computer(work) => {
            s.computer.work = Some(work);
            return;
        }
        Preference::Send(cmd) => s.settings.send_preset(cmd),
        Preference::Editor(name) => prefs.editor = name,
        Preference::Language(id) => prefs.language = id,
        Preference::AddLanguage => {
            s.update(Msg::New);
            let draft = s.composer.field.trim_end();
            let gap = if draft.is_empty() { "" } else { "\n\n" };
            let text = t!("Translate the interface of Nimbeam into ");
            let text = format!("{draft}{gap}{text}");
            s.composer.show(text);
            s.composer.drafts.dirty = true;
            return s.focus(Focus::Composer);
        }
        Preference::Proxy(address) => prefs.proxy = address,
        Preference::Relay(address) => prefs.relay_address = address,
        Preference::Theme(theme) => prefs.theme = theme,
        Preference::Appearance(setting, value) => set_appearance(s, setting, value),
        Preference::FontSize(setting, size) => match setting {
            Setting::InterfaceFont => s.settings.appearance.interface_size = size.clamp(11, 15),
            Setting::CodeFont => s.settings.appearance.code_size = size.clamp(11, 17),
            _ => {}
        },
        Preference::Size(size) => prefs.text_size = size.clamp(12, 18),
        Preference::ConfirmDelete => prefs.confirm_delete = !prefs.confirm_delete,
        Preference::ConfirmQuit => prefs.confirm_quit = !prefs.confirm_quit,
        Preference::Asks | Preference::Ends | Preference::Pulls | Preference::Badge => {
            let on = match action {
                Preference::Asks => &mut prefs.notify_asks,
                Preference::Ends => &mut prefs.notify_ends,
                Preference::Pulls => &mut prefs.notify_pulls,
                _ => &mut prefs.badge,
            };
            *on = !*on;
            #[cfg(target_os = "macos")]
            if *on {
                crate::allow_notices()
            }
        }
        Preference::Orchestra(policy) => {
            prefs.orchestra = policy;
            s.stage.policy = policy;
            if let Some(i) = s.at() {
                s.stage.set_policy(i, policy)
            }
        }
        Preference::OrchestraAuto => {
            prefs.orchestra_auto = !prefs.orchestra_auto;
            s.stage.auto_play = prefs.orchestra_auto
        }
        Preference::Suggest => prefs.suggest = !prefs.suggest,
        Preference::ResumeAfterLimit => prefs.resume_after_limit = !prefs.resume_after_limit,
        Preference::KeepAwake => prefs.keep_awake = !prefs.keep_awake,
        Preference::Updates => prefs.updates = !prefs.updates,
        Preference::EndWithConnection => {
            prefs.end_with_connection = !prefs.end_with_connection;
            nimbeam_core::end_with_connection(prefs.end_with_connection)
        }
        Preference::OpenConfig => {
            s.page.config.open = true;
            s.reading.pending = true;
            return;
        }
        Preference::ChooseStore => {
            s.page.work = Some(SettingsWork::Store);
            return;
        }
        Preference::Store(folder) => return ask_to_move(s, folder),
        Preference::RevealStore => {
            s.page.work = Some(SettingsWork::RevealStore);
            return;
        }
        Preference::ArchiveAfter(days) => {
            prefs.archive_after = days;
            if days == 0 {
                prefs.delete_after = 0
            }
        }
        Preference::DeleteAfter(days) => prefs.delete_after = days,
        Preference::RevealConfig => {
            s.page.work = Some(SettingsWork::RevealConfig);
            return;
        }
        Preference::RestoreConfig => {
            s.page.config.restore = !s.page.config.problem.is_empty();
            return;
        }
        Preference::Reveal => {
            s.page.work = Some(SettingsWork::Reveal);
            return;
        }
        Preference::Restore(id) => {
            s.page.work = Some(SettingsWork::Restore(id));
            return;
        }
        Preference::Ask(what) => {
            if let Confirmation::Delete(id) = what
                && !prefs.confirm_delete
            {
                s.page.work = Some(SettingsWork::Delete(id))
            } else {
                s.popup = None;
                s.naming = None;
                s.choosing = false;
                s.page.confirm = Some(what);
                s.flow.doomed = s.workflow().cloned();
                s.focus = Some(Focus::Menu("cancel"))
            }
            return;
        }
        Preference::Remove(title, msg) => {
            s.page.removing = Some((title, *msg));
            return preference(s, Preference::Ask(Confirmation::Remove));
        }
        Preference::Confirm(what) => {
            if confirm != Some(what) {
                return;
            }
            match what {
                Confirmation::Bypass => allow_bypass(s, true),
                Confirmation::Computer => {
                    prefs.computer = true;
                    s.computer.work = Some(ComputerWork::Install);
                    s.save_settings = true
                }
                Confirmation::ResetAppearance => {
                    s.settings.appearance = Appearance::default();
                    prefs.theme = Theme::System;
                    prefs.text_size = 14;
                    let old = std::mem::take(&mut s.settings.pictures);
                    s.settings.pictures = nimbeam_core::Pictures {
                        welcome: old.welcome,
                        welcome_text: old.welcome_text,
                        agents: old.agents,
                        ..Default::default()
                    };
                    s.save_settings = true
                }
                Confirmation::Quit => s.quit = true,
                Confirmation::Update => restart(s),
                Confirmation::Unsaved => {
                    s.leave_unsaved = true;
                    s.quit = true
                }
                Confirmation::Store => {
                    if !saved_document(s) {
                        return;
                    }
                    if !save_all(s, &nimbeam_core::timeline_dir()) {
                        s.notice = t!("Some conversations could not be saved.").into();
                        return;
                    }
                    if choose_store(&s.page.target).is_ok() {
                        s.restart = true;
                        s.quit = true
                    } else {
                        s.notice = t!("Could not save the new folder.").into()
                    }
                }
                Confirmation::DeleteAfter(days) => {
                    prefs.delete_after = days;
                    s.save_settings = true
                }
                Confirmation::Archive(id) => archive_thread(s, id),
                Confirmation::Shortcuts => {
                    s.settings.shortcuts = Shortcuts::default();
                    s.save_settings = true
                }
                Confirmation::Template => remove_template(s),
                Confirmation::Workflow => {
                    if let Some(w) = doomed {
                        remove_workflow(s, &w)
                    }
                }
                Confirmation::Remove => {
                    if let Some((_, msg)) = s.page.removing.take() {
                        s.update(msg)
                    }
                }
                Confirmation::Delete(id) => s.page.work = Some(SettingsWork::Delete(id)),
            }
            return;
        }
    }
    s.save_settings = true
}
fn ask_to_move(s: &mut State, folder: String) {
    let own = folder.is_empty() || folder == s.page.data;
    if folder == s.page.store && !own
        || own && s.page.store == s.page.data && !nimbeam_core::has_chosen_store()
    {
        return;
    }
    s.page.target = if folder == s.page.data {
        String::new()
    } else {
        folder
    };
    preference(s, Preference::Ask(Confirmation::Store))
}
#[cfg(not(windows))]
fn installed_editors() -> Vec<String> {
    if !cfg!(target_os = "macos") {
        return Vec::new();
    }
    let mut dirs = vec![std::path::PathBuf::from("/Applications")];
    if let Some(home) = std::env::home_dir() {
        dirs.push(home.join("Applications"))
    }
    [
        "Visual Studio Code",
        "Cursor",
        "Zed",
        "Xcode",
        "Sublime Text",
    ]
    .into_iter()
    .filter(|name| dirs.iter().any(|d| d.join(format!("{name}.app")).is_dir()))
    .map(str::to_owned)
    .collect()
}
pub enum SettingsResult {
    Editors(Vec<String>, Vec<(String, String)>),
    Load(Vec<Thread>, bool),
    Sizes(Sizes),
    Restore(Box<Thread>),
    Delete(u64, Option<String>),
    Notice(&'static str),
}
pub fn settings_work(
    s: &mut State,
    dir: &str,
    job: &mut Option<Worker<SettingsResult>>,
    ui: &mut cpui::Ui<'_>,
    notify: &Notify,
) {
    use cpui::{FileDialog, FileDialogOutcome};
    if let Some(outcome) = ui.file_dialog_outcome("default_folder") {
        match outcome {
            FileDialogOutcome::Chosen(paths) => {
                if let Some(path) = paths.first().and_then(|p| p.to_str()) {
                    let distro = nimbeam_core::wsl_folder(path);
                    s.default_folder(distro.unwrap_or_else(|| path.into()))
                }
            }
            FileDialogOutcome::Unavailable => {
                s.notice = t!("Could not open the folder picker.").into()
            }
            _ => {}
        }
    }
    if let Some(FileDialogOutcome::Chosen(paths)) = ui.file_dialog_outcome("store_folder")
        && let Some(path) = paths.first().and_then(|p| p.to_str())
    {
        match store_in(path) {
            Ok(folder) => ask_to_move(s, folder),
            Err(problem) => s.notice = tr(problem).into(),
        }
    }
    if let Some(worker) = job {
        match worker.result() {
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(_) => s.notice = t!("Could not finish the folder action.").into(),
            Ok(result) => match result {
                SettingsResult::Editors(list, languages) => {
                    s.page.editors = list;
                    s.page.languages = languages
                }
                SettingsResult::Sizes(mut sizes) => {
                    if s.in_settings && s.page.section == Section::Storage {
                        sizes.threads.retain_mut(|size| {
                            if size.archived {
                                return true;
                            }
                            let Some(i) = s.stage.find(size.id) else {
                                return false;
                            };
                            size.title.clone_from(&s.stage.threads[i].title);
                            size.folder = s.stage.threads[i].home().into();
                            true
                        });
                        s.page.sizes = Some(sizes)
                    }
                }
                SettingsResult::Load(list, skipped) => {
                    if s.in_settings && s.page.section == Section::Archive {
                        s.page.archive = Some(list);
                        if skipped {
                            s.notice = t!("Some archived threads could not be read.").into()
                        }
                    }
                }
                SettingsResult::Restore(t) => {
                    s.page
                        .archive
                        .iter_mut()
                        .for_each(|l| l.retain(|a| a.id != t.id));
                    s.inbox.forget(t.id);
                    restore_mark(&mut s.unread, &t);
                    if s.stage.find(t.id).is_none() {
                        s.stage.restore(*t)
                    }
                }
                SettingsResult::Delete(id, home) => {
                    if !s.skipped.folder && !s.skipped.files.contains(&format!("{id}.json")) {
                        if let Some(folder) = home {
                            s.history.forget(id, &folder)
                        }
                        forget_draft(s, dir, id)
                    }
                    s.page
                        .archive
                        .iter_mut()
                        .for_each(|l| l.retain(|t| t.id != id))
                }
                SettingsResult::Notice(message) => {
                    if !message.is_empty() {
                        s.notice = message.into()
                    }
                }
            },
        }
        *job = None
    }
    let Some(work) = s.page.work.take() else {
        return;
    };
    if work == SettingsWork::Folder {
        let mut dialog = FileDialog::open_folder().title(t!("Choose"));
        if !s.settings.prefs.folder.is_empty() {
            dialog = dialog.directory(&s.settings.prefs.folder)
        }
        ui.show_file_dialog("default_folder", dialog);
        return;
    }
    if work == SettingsWork::Store {
        let dialog = FileDialog::open_folder().title(t!("Choose"));
        ui.show_file_dialog("store_folder", dialog);
        return;
    }
    let mut thread = None;
    if let SettingsWork::Restore(id) | SettingsWork::Delete(id) = work {
        let Some(t) = s.page.archive.iter().flatten().find(|t| t.id == id) else {
            return;
        };
        if s.stage.find(id).is_some() {
            s.notice = t!("Could not restore this thread.").into();
            return;
        }
        thread = Some(t.clone())
    }
    let dir = dir.to_owned();
    let data = if work == SettingsWork::RevealStore {
        s.page.store.clone()
    } else {
        s.page.data.clone()
    };
    let result = Worker::start(notify, move || {
        use SettingsResult::*;
        match work {
            SettingsWork::Editors => {
                let all = nimbeam_core::languages(&data).into_iter();
                let names = all.map(|(id, language)| (id, language.name)).collect();
                Editors(installed_editors(), names)
            }
            SettingsWork::Load => {
                let (list, skipped) = archived(&dir);
                Load(list, skipped)
            }
            SettingsWork::RevealConfig => Notice(if reveal(&format!("{data}/config.json")) {
                ""
            } else {
                t!("Could not reveal config.json.")
            }),
            SettingsWork::Sizes => Sizes(measure_store(&dir)),
            SettingsWork::Reveal | SettingsWork::RevealStore => {
                Notice(if std::fs::create_dir_all(&data).is_ok() && reveal(&data) {
                    ""
                } else {
                    t!("Could not reveal the data folder.")
                })
            }
            SettingsWork::Restore(id) => {
                if let Some(t) = thread
                    && restore_archived(&dir, id).is_ok()
                {
                    Restore(Box::new(t))
                } else {
                    Notice(t!("Could not restore this thread."))
                }
            }
            SettingsWork::Delete(id) => {
                if delete_archived(&dir, id).is_ok() {
                    Delete(id, thread.map(|t| t.home().into()))
                } else {
                    Notice(t!("Could not delete this thread."))
                }
            }
            SettingsWork::Folder | SettingsWork::Store => Notice(""),
        }
    });
    match result {
        Ok(w) => *job = Some(w),
        Err(_) => s.notice = t!("Could not finish the folder action.").into(),
    }
}
