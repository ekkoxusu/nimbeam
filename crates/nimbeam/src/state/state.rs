use super::*;
#[derive(Default)]
pub struct HeldTimeline {
    pub ids: Vec<u64>,
    pub pins: usize,
    /// The threads that had news.
    pub news: HashSet<u64>,
}
#[derive(PartialEq, Debug, Clone)]
pub enum Focus {
    Clear,
    Mode(Mode),
    Member(Member),
    Part(u64, usize),
    Thread(u64, bool),
    Composer,
    Account(Member),
    Question(String),
    Menu(&'static str),
    Row(&'static str, usize),
}
impl State {
    pub fn send(&self, msg: Msg) {
        self.messages.borrow_mut().push_back(msg)
    }
    pub fn next(&self) -> Option<Msg> {
        self.messages.borrow_mut().pop_front()
    }
    pub fn waiting(&self) -> bool {
        !self.messages.borrow().is_empty()
    }
    pub fn settle(&mut self) {
        while let Some(msg) = self.next() {
            self.update(msg)
        }
    }
    pub fn focus(&mut self, target: Focus) {
        self.focus = Some(target)
    }
    pub fn look_at(&mut self) {
        if self.inbox.reminder != self.current {
            self.inbox.reminder = None
        }
        if self.front
            && !self.in_settings
            && self.inbox.reminder.is_none()
            && let Some(id) = self.current
            && self.unread.contains_key(&id)
            && let Some(i) = self.at()
        {
            self.note(i, None)
        }
    }
    pub fn usable(&self, a: Agent) -> bool {
        self.installed.contains(&a)
            || self.finding && self.settings.uses(a)
            || nimbeam_core::on_a_host(a)
    }
    /// Hands the instructions and MCP servers to the next runs.
    pub fn brief(&mut self) {
        let settings = &self.settings;
        let folders = settings.projects.iter().map(|p| p.folder.as_str());
        let told = folders.chain([""]);
        let told = told.map(|folder| (folder.to_owned(), settings.instructions_for(folder)));
        self.stage.instructions = told.collect();
        let pins = settings.projects.iter();
        let pins = pins.filter_map(|p| Some((p.folder.clone(), p.member()?)));
        self.stage.pins = pins.collect();
        self.stage.servers.clone_from(&settings.servers);
        self.stage.workflows.clone_from(&settings.workflows)
    }
    pub fn offer(&mut self) {
        self.stage.allow_bypass = self.settings.prefs.allow_bypass;
        self.stage.choices.clone_from(&self.settings.choices);
        self.stage.policy = self.settings.prefs.orchestra;
        self.stage.auto_play = self.settings.prefs.orchestra_auto;
        nimbeam_core::end_with_connection(self.settings.prefs.end_with_connection);
        self.brief();
        nimbeam_core::know_custom_agents(&self.settings.custom_agents);
        let before = take(&mut self.stage.available);
        for a in self.settings.ensemble() {
            if self.usable(a) && self.settings.uses(a) {
                self.stage.available.extend(self.settings.members(a))
            }
        }
        // Asks again only for other agents, and for old rankings once an hour.
        let old = !self.ranks.data.fresh(self.now_ms)
            && self.now_ms.saturating_sub(self.ranks.asked_ms) >= HOUR_MS;
        if before != self.stage.available || old {
            self.ranks.led = false
        }
        rank_models(self);
        if self.current.is_none() && self.composer.has_prompt() {
            self.take_only_agent();
            return;
        }
        if !self.pinned() {
            let Member { agent, account } = self.setup.lead();
            if let Some(account) = self.stage.account_of(agent, account) {
                self.setup.account = account
            } else if self.current.is_none() {
                self.lead_with_most_used()
            }
        }
        if self.current.is_none() {
            self.project_defaults()
        }
    }
    /// Whether the chosen account is the only one for this project.
    pub fn pinned(&self) -> bool {
        let folder = self
            .at()
            .map_or(&*self.setup.folder, |i| self.stage.threads[i].home());
        self.settings.pinned(folder, self.setup.lead())
    }
    /// Chooses the only agent that is on when the chosen one is not.
    pub fn take_only_agent(&mut self) {
        let all = &self.stage.available;
        if let Some(&first) = all.first()
            && first.agent != self.setup.conductor
            && !self.pinned()
            && all.iter().all(|m| m.agent == first.agent)
        {
            self.setup.choose(first);
            default_model(self);
            self.composer.drafts.dirty = true
        }
    }
    /// Chooses the agent with the most prompts, or the last one on a host without a connection.
    pub fn lead_with_most_used(&mut self) {
        if is_cut_off(&self.setup.folder) {
            let host = host_of(&self.setup.folder);
            let there = self.stage.threads.iter();
            let there = there.filter(|t| host_of(t.home()) == host);
            if let Some(lead) = there.max_by_key(|t| t.id).map(|t| t.setup().lead()) {
                self.setup.choose(lead);
                default_model(self)
            }
            return;
        }
        let mut most = 0;
        for &m in &self.stage.available {
            let n = prompts_to(&self.stage.threads, m);
            if n > most || !self.stage.available.contains(&self.setup.lead()) {
                most = n;
                self.setup.choose(m)
            }
        }
        default_model(self)
    }
    pub fn at(&self) -> Option<usize> {
        self.stage.find(self.current?)
    }
    /// The prompt an agent suggests for the empty prompt box.
    pub fn suggestion(&self) -> Option<&str> {
        let shown = self.settings.prefs.suggest
            && self.composer.text().is_empty()
            && self.sending.revision.is_none()
            && !self.halting();
        self.stage.suggestion(self.current.filter(|_| shown)?)
    }
    pub fn ready(&self) -> bool {
        (!self.composer.text().trim().is_empty() || !self.composer.files.is_empty())
            && !self.setup.folder.is_empty()
            && self.lead_offered()
    }
    /// Whether the chosen agent can be asked. The agents of a host are known once it is connected.
    pub fn lead_offered(&self) -> bool {
        self.stage.available.contains(&self.setup.lead()) || is_cut_off(&self.setup.folder)
    }
}

pub struct State {
    /// Threads whose terminal is shown.
    pub terminals: HashSet<u64>,
    pub services: Vec<crate::terminal::service::ServiceRow>,
    /// The thread of each open shell, and whether a program runs in it.
    pub shells: Vec<(u64, bool)>,
    pub service_stops: Vec<u32>,
    /// Languages in translation, each with the call that waits for it.
    pub translations: Vec<(
        nimbeam_core::Translation,
        nimbeam_core::Translating,
        nimbeam_core::ServiceCall,
    )>,
    pub service_shown: Option<u32>,
    pub stage: Stage,
    pub unsaved: HashSet<u64>,
    /// When the output of each running thread was last saved.
    pub kept_ns: HashMap<u64, u64>,
    pub skipped: UnreadThreads,
    pub settings: Settings,
    pub computer: ComputerSetup,
    pub in_settings: bool,
    /// The visible share of the sidebar while it moves.
    pub side_moves: Option<f32>,
    /// Whether the window draws its own minimize, maximize and close buttons.
    pub own_buttons: bool,
    /// Whether the window draws its own rounded corners.
    pub own_corners: bool,
    pub keys: Keys,
    pub page: SettingsPage,
    pub installed: Vec<Agent>,
    pub find: bool,
    pub save_settings: bool,
    pub sign_in: Option<Member>,
    pub removed: Vec<Member>,
    pub naming: Option<u64>,
    pub name: String,
    pub asking: bool,
    pub finding: bool,
    pub current: Option<u64>,
    pub open_part: Option<usize>,
    pub history: History,
    pub review: Review,
    pub file: FilePanel,
    pub reading: Reading,
    pub activity: Activity,
    pub git: GitState,
    pub guard: Guard,
    pub cue: CueState,
    pub project: ProjectState,
    pub pull: PullState,
    pub library: LibraryState,
    pub flow: FlowState,
    pub import: ImportState,
    pub host: HostState,
    pub redialing: Redialing,
    pub servers: ServerState,
    pub phones: Phones,
    pub remotes: Remotes,
    pub custom: CustomState,
    pub meters: Meters,
    pub pick: Pick,
    pub permissions: ModeMenu,
    pub models: ModelMenu,
    pub ranks: Ranks,
    pub updates: Updates,
    pub composer: Composer,
    pub sending: Sending,
    pub sides: SideNotes,
    pub setup: Setup,
    pub choose_folder: bool,
    pub copy: Option<String>,
    pub export: Option<Export>,
    /// The folder and the link of media to save.
    pub save_media: Option<(String, String)>,
    pub to_end: bool,
    pub notice: String,
    pub front: bool,
    pub unread: HashMap<u64, News>,
    pub told: Vec<u64>,
    pub inbox: InboxState,
    pub cleanup: Cleanup,
    pub timeline: Timeline,
    pub held: Option<HeldTimeline>,
    pub choosing: bool,
    pub popup: Option<Agent>,
    pub anchor: Option<Rect>,
    pub pictures: PictureState,
    pub design: Design,
    pub dark: bool,
    pub still: bool,
    pub now_ms: u64,
    pub messages: std::cell::RefCell<VecDeque<Msg>>,
    pub focus: Option<Focus>,
    /// The menus drawn in this pass.
    pub menus: std::cell::RefCell<Vec<&'static str>>,
    pub quit: bool,
    /// Whether the user gives up the threads that could not be saved.
    pub leave_unsaved: bool,
    /// Whether Nimbeam opens again once it has quit.
    pub restart: bool,
}
impl Default for State {
    fn default() -> Self {
        Self {
            terminals: HashSet::new(),
            shells: vec![],
            services: vec![],
            service_stops: vec![],
            translations: vec![],
            service_shown: None,
            stage: Default::default(),
            unsaved: Default::default(),
            kept_ns: Default::default(),
            skipped: Default::default(),
            computer: ComputerSetup::default(),
            settings: Default::default(),
            in_settings: Default::default(),
            side_moves: None,
            own_buttons: !cfg!(target_os = "macos"),
            own_corners: false,
            keys: Default::default(),
            page: Default::default(),
            installed: Default::default(),
            find: Default::default(),
            save_settings: Default::default(),
            sign_in: Default::default(),
            removed: Default::default(),
            naming: Default::default(),
            name: Default::default(),
            asking: Default::default(),
            finding: Default::default(),
            current: Default::default(),
            open_part: Default::default(),
            history: Default::default(),
            review: Default::default(),
            file: Default::default(),
            reading: Default::default(),
            activity: Default::default(),
            git: Default::default(),
            guard: Default::default(),
            cue: Default::default(),
            project: Default::default(),
            pull: Default::default(),
            library: Default::default(),
            flow: Default::default(),
            import: Default::default(),
            host: Default::default(),
            redialing: Default::default(),
            servers: Default::default(),
            phones: Default::default(),
            remotes: Default::default(),
            custom: Default::default(),
            meters: Default::default(),
            pick: Default::default(),
            permissions: Default::default(),
            models: Default::default(),
            ranks: Default::default(),
            updates: Default::default(),
            composer: Default::default(),
            sending: Default::default(),
            sides: Default::default(),
            setup: Default::default(),
            choose_folder: Default::default(),
            copy: Default::default(),
            export: Default::default(),
            save_media: Default::default(),
            to_end: Default::default(),
            notice: Default::default(),
            front: true,
            unread: Default::default(),
            told: Default::default(),
            inbox: Default::default(),
            cleanup: Default::default(),
            timeline: Default::default(),
            held: Default::default(),
            choosing: Default::default(),
            popup: Default::default(),
            anchor: Default::default(),
            pictures: Default::default(),
            design: Default::default(),
            dark: Default::default(),
            still: Default::default(),
            now_ms: Default::default(),
            messages: Default::default(),
            menus: Default::default(),
            focus: Default::default(),
            quit: false,
            leave_unsaved: false,
            restart: false,
        }
    }
}
