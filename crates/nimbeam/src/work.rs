use crate::*;
use nimbeam_core::{
    Aspect, Errand, Login, Member, ModelSearch, Models, News, Player, Probe, Purpose, SetupRun,
    Wake, ask_signed, conduct, configure_proxy, finish_saves, hang_up_all, installed, list_models,
    no_models, on_saved, open_sign_in, poll_login, quit, remove_unused, sign_out, timeline_dir,
    use_key_agent, with_path,
};
use nimbeam_locale::t;
use std::{
    mem::take,
    ops::ControlFlow,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicUsize, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    time::{Duration, Instant, SystemTime},
};

/// Nanoseconds since the start, never zero.
pub fn now_ns() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_nanos() as u64 + 1
}

/// A deadline by both clocks, as the first one can stand still while the computer sleeps.
type Due = (Instant, SystemTime);
/// The longest wait before the clocks are read again.
const ALARM_WAIT: Duration = Duration::from_secs(30);

fn time_left((at, clock): Due) -> Duration {
    let clock = clock.duration_since(SystemTime::now()).unwrap_or_default();
    at.saturating_duration_since(Instant::now()).min(clock)
}

/// Wakes the application at the nearest deadline, also while its window is hidden.
struct Alarm(Option<Sender<Option<Due>>>);
impl Alarm {
    fn new(notify: Notify) -> Self {
        let (tx, rx) = mpsc::channel();
        let started = std::thread::Builder::new().spawn(move || {
            let mut due: Option<Due> = None;
            loop {
                let next = match due {
                    None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
                    Some(at) => rx.recv_timeout(time_left(at).min(ALARM_WAIT)),
                };
                match next {
                    Ok(at) => due = at,
                    Err(RecvTimeoutError::Timeout) => {
                        if due.take_if(|at| time_left(*at).is_zero()).is_some() {
                            notify()
                        }
                    }
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }
        });
        Self(started.is_ok().then_some(tx))
    }
    fn set(&self, left: Option<Duration>) {
        if let Some(tx) = &self.0 {
            let _ = tx.send(left.map(|d| (Instant::now() + d, SystemTime::now() + d)));
        }
    }
}

/// The processes, threads and channels behind the window.
pub struct Work {
    pub dir: String,
    pub notify: Notify,
    wake: Wake,
    alarm: Alarm,
    pub path: Option<String>,
    /// The proxy setting in use, once one is.
    proxy: Option<String>,
    git: Option<GitThread>,
    config: Option<ConfigJob>,
    language: LanguageWork,
    design: Option<Worker<Catalogue>>,
    #[cfg(unix)]
    look: Option<AppearanceWatch>,
    players: Vec<Player>,
    titles: Vec<nimbeam_core::Titling>,
    suggesting: Option<nimbeam_core::Suggesting>,
    sides: Vec<nimbeam_core::Siding>,
    images: (Sender<Encoded>, Receiver<Encoded>),
    probes: Vec<Probe>,
    errands: Vec<Errand>,
    setups: Vec<(u64, SetupRun)>,
    /// The setups of the copies in which steps of a workflow run.
    step_setups: Vec<((u64, usize), SetupRun)>,
    login: Option<Login>,
    models: Option<ModelSearch>,
    /// The new rankings and how many of their boards have ended.
    ranks: Option<(Worker<nimbeam_core::Rankings>, Arc<AtomicUsize>)>,
    listing: (Sender<Listing>, Receiver<Listing>),
    tasks: Vec<Task>,
    scans: Option<Worker<ReviewResult>>,
    pulls: Option<Worker<PullReply>>,
    watched: Option<Worker<WatchReply>>,
    cue_reads: CueReads,
    keys: Option<Worker<KeyWork>>,
    go_worker: Option<Worker<KeyWork>>,
    settings: Option<Worker<SettingsResult>>,
    cleanup: Option<Worker<Cleaned>>,
    import: Option<Worker<ImportResult>>,
    computer: SetupJob,
    host: HostWork,
    phones: PhoneWork,
    remotes: RemoteWork,
    pub file: FileWork,
    pictures: PictureJob,
    media: Option<Worker<Decoded>>,
    save_media: Option<Worker<Option<Export>>>,
    export: Option<(String, u64)>,
    /// The file whose place the user chooses.
    saving: Option<Export>,
    /// Writes the saved file. Its result is the notice of a failure.
    writing: Option<Worker<Option<String>>>,
    pub links: Vec<String>,
    pub badge: Option<usize>,
    background: bool,
    awake: Awake,
    listening: bool,
    release: ReleaseJob,
}

/// A message for the notification centre.
#[derive(Clone)]
pub struct Note {
    pub thread: u64,
    pub title: String,
    pub body: String,
}

impl Work {
    pub fn new(dir: String, file: nimbeam_core::Config, notify: Notify) -> std::io::Result<Self> {
        watch_notices(notify.clone());
        on_saved(notify.clone());
        let clean = || {
            let _ = remove_unused(&nimbeam_core::store_dir(), &nimbeam_core::data_dir());
            clear_update()
        };
        std::thread::Builder::new().spawn(clean)?;
        Ok(Self {
            wake: Wake::new(notify.clone(), 2_000_000_000),
            alarm: Alarm::new(notify.clone()),
            git: Some(GitThread::start(notify.clone())?),
            config: Some(ConfigJob::new(file, notify.clone())),
            language: LanguageWork::default(),
            #[cfg(unix)]
            look: watch_appearance(notify.clone()),
            dir,
            notify,
            path: None,
            proxy: None,
            design: None,
            players: vec![],
            titles: vec![],
            suggesting: None,
            sides: vec![],
            images: mpsc::channel(),
            probes: vec![],
            errands: vec![],
            setups: vec![],
            step_setups: vec![],
            login: None,
            models: None,
            ranks: None,
            listing: mpsc::channel(),
            tasks: vec![],
            scans: None,
            pulls: None,
            watched: None,
            cue_reads: vec![],
            keys: None,
            go_worker: Default::default(),
            settings: None,
            cleanup: None,
            import: None,
            computer: Default::default(),
            host: Default::default(),
            phones: PhoneWork::default(),
            remotes: RemoteWork::default(),
            file: FileWork::default(),
            pictures: PictureJob::default(),
            media: None,
            save_media: None,
            export: None,
            saving: None,
            writing: None,
            links: vec![],
            badge: None,
            background: false,
            awake: Awake::default(),
            listening: false,
            release: ReleaseJob::default(),
        })
    }

    /// Applies the queued messages in order.
    pub fn messages(&mut self, s: &mut State) {
        while let Some(msg) = s.next() {
            if prepare_message(s, &self.dir, &msg) {
                s.update(msg)
            }
        }
        if s.save_settings {
            s.brief()
        }
    }

    /// Takes in what threads and processes have sent, and starts what the state asks for.
    pub fn tick(&mut self, s: &mut State) {
        self.wake.begin_pass();
        let now = now_ns();
        clock(s);
        #[cfg(unix)]
        if let Some(watch) = &self.look {
            watch.refresh(s);
        }
        // The window draws again after the system theme changes.
        #[cfg(windows)]
        system_appearance(s);
        apply_design(s, &mut self.design, &self.notify);
        self.messages(s);
        if s.timeline.search.open {
            search_status(s);
            let notify = self.notify.clone();
            if scan_files(s, &self.dir, move || notify()).is_err() {
                s.notice = t!("Could not search the conversations.").into()
            }
        }
        shortcut_notice(s);
        set_up_computer(s, &mut self.computer, &self.notify);
        self.agents(s, now);
        self.files(s);
        if self.phones.login != self.path {
            self.phones.login.clone_from(&self.path)
        }
        let told = self.phones.tick(s, &self.dir, now, &self.notify);
        let told = earlier(told, self.remotes.tick(s, now, &self.notify));
        poll_keys(s, &mut self.keys, &self.notify);
        poll_go_key(s, &mut self.go_worker, &self.notify);
        self.search_models(s, now);
        self.rankings(s);
        let mut due = earlier(self.play(s, now), told);
        s.meters.shown = window_visible();
        let path = self.path.clone();
        let path = path.as_deref();
        if !s.finding {
            let (titles, wake) = (&mut self.titles, &self.wake);
            let mut open = Vec::new();
            if s.settings.prefs.suggest {
                open.extend(s.current.filter(|_| s.composer.text().is_empty()));
                open.extend(&s.phones.watched)
            }
            let (suggesting, sides) = (&mut self.suggesting, &mut self.sides);
            due = earlier(
                due,
                with_path(path, || {
                    let suggested = nimbeam_core::suggest(
                        &mut s.stage,
                        suggesting,
                        &open,
                        &s.models.cached,
                        now,
                        wake,
                    );
                    let titled = nimbeam_core::write_titles(
                        &mut s.stage,
                        titles,
                        &s.models.cached,
                        now,
                        wake,
                    );
                    let answered =
                        nimbeam_core::answer_sides(&mut s.stage, &mut s.sides, sides, now, wake);
                    let asked = earlier(earlier(suggested, titled), answered);
                    earlier(asked, translate_languages(s, now, wake))
                }),
            )
        }
        note_limits(s);
        let open = &mut self.links;
        let probed = with_path(path, || {
            poll_meters(
                s,
                &mut self.probes,
                &self.dir,
                now,
                s.meters.shown && s.front,
                &self.wake,
                |url| {
                    open.push(url.into());
                    true
                },
            )
        });
        due = earlier(due, probed);
        s.stage.usage.deepseek.finish();
        s.stage.usage.go_key.finish();
        with_path(path, || look(s, &mut self.scans, &self.notify));
        due = earlier(due, pull_work(s, &mut self.pulls, &self.notify, path, now));
        note_pulls(s);
        due = earlier(
            due,
            watch_pulls(s, &mut self.watched, &self.notify, path, now),
        );
        if !s.finding {
            s.stage.stops.clear()
        }
        for id in take(&mut s.stage.scored) {
            if s.current == Some(id) {
                s.to_end = true
            }
        }
        if s.reading.refresh || !s.stage.live.is_empty() {
            index_files(s, &mut self.tasks, &self.notify)
        }
        folder_tasks(s, &mut self.tasks, &self.notify);
        if run_cues(s, &self.dir, now) {
            due = Some(now)
        }
        check_cues(s, &mut self.cue_reads, &self.notify);
        resume_limited(s, &self.dir, now);
        inbox_work(s, &self.dir, now);
        for id in clicked_notices() {
            if id == REFUSED {
                s.notice = t!("Allow notifications for Nimbeam in System Settings.").into();
                continue;
            }
            bring_forward();
            let msg = Msg::Open(id);
            if prepare_message(s, &self.dir, &msg) {
                if s.file.open() {
                    if !saved_document(s) {
                        continue;
                    }
                    s.update(Msg::File(FileMsg::Close))
                }
                s.update(msg)
            }
        }
        for news in heard() {
            hear(s, news)
        }
        self.announce(s, now);
        if self.background != working_in_background(s) {
            self.background = !self.background;
            keep_in_background(self.background)
        }
        let awake = s.settings.prefs.keep_awake && agents_work(s);
        due = earlier(due, self.awake.keep(awake, now));
        s.guard.expiry_ns = menu_expiry(s, now);
        import_work(s, &self.dir, &mut self.import, &self.notify);
        if let Some(msg) = host_work(s, &mut self.host, &self.notify, now)
            && prepare_message(s, &self.dir, &msg)
        {
            s.update(msg)
        }
        keep_instructions(s, now, false);
        if let Some(config) = &mut self.config {
            poll_config(s, config, false)
        }
        self.language.poll(s, &self.notify);
        self.messages(s);
        keep(s, &self.dir);
        keep_running(s, &self.dir, now);
        clean_up(s, &self.dir, &mut self.cleanup, &self.notify, now);
        if s.inbox.undo.is_some() && s.inbox.undo_ns == 0 {
            s.inbox.undo_ns = now + 5_000_000_000
        }
        keep_drafts(s, &self.dir, now, false);
        clock(s);
        let left = s.due_ms(now).map(|at| at.saturating_sub(s.now_ms));
        let look = update_work(s, &mut self.release, &self.notify);
        let after = due.map(|at| at.saturating_sub(now).div_ceil(1_000_000));
        let retry = self.config.as_ref().and_then(|c| c.retry_in(s.now_ms));
        self.alarm.set(
            left.into_iter()
                .chain(after)
                .chain(retry)
                .chain(look)
                .min()
                .map(|ms| Duration::from_millis(ms.max(1))),
        )
    }

    /// Work that needs the window: dialogs, the clipboard and pictures at the scale of the display.
    pub fn window(&mut self, s: &mut State, ui: &mut cpui::Ui<'_>) {
        use cpui::{FileDialog, FileDialogOutcome};
        paste_key(s, ui);
        paste_go_key(s, ui);
        settings_work(s, &self.dir, &mut self.settings, ui, &self.notify);
        picture_work(s, &mut self.pictures, ui, &self.notify);
        file_work(s, &mut self.file, ui, &self.notify);
        if take(&mut s.choose_folder) {
            let mut dialog = FileDialog::open_folder().title(t!("Choose"));
            if !s.setup.folder.is_empty() && !nimbeam_core::is_remote(&s.setup.folder) {
                dialog = dialog.directory(&s.setup.folder)
            }
            ui.show_file_dialog("folder", dialog)
        }
        if let Some(outcome) = ui.file_dialog_outcome("folder") {
            match outcome {
                FileDialogOutcome::Chosen(paths) => {
                    if let Some(path) = paths.first().and_then(|p| p.to_str()) {
                        let distro = nimbeam_core::wsl_folder(path);
                        let folder = distro.unwrap_or_else(|| path.into());
                        s.choose_draft(&folder);
                        s.page.last_folder = folder;
                        reach_host(s)
                    }
                }
                FileDialogOutcome::Unavailable => {
                    s.notice = t!("Could not open the folder picker.").into()
                }
                _ => {}
            }
        }
        self.attach(s, ui);
        self.listen(s);
        if let Some((name, id)) = self.export.take_if(|e| !e.0.is_empty()) {
            ui.show_file_dialog("export", FileDialog::save_file().file_name(name));
            self.export = Some((String::new(), id))
        }
        if let Some(outcome) = ui.file_dialog_outcome("export")
            && let Some((_, id)) = self.export.take()
        {
            match outcome {
                FileDialogOutcome::Chosen(paths) => {
                    let path = paths.first().and_then(|p| p.to_str()).map(String::from);
                    s.timeline.exporting = Some(id);
                    timeline_files(s, &self.dir, |_, _| Ok(path));
                }
                FileDialogOutcome::Unavailable => {
                    s.notice = t!("The save dialogue could not be opened.").into()
                }
                _ => {}
            }
        }
        if let Some(outcome) = ui.file_dialog_outcome("save")
            && let Some(file) = self.saving.take()
        {
            match outcome {
                FileDialogOutcome::Chosen(paths) => {
                    if let Some(path) = paths.first().and_then(|p| p.to_str()) {
                        let path = path.to_owned();
                        let fault = t!("The file could not be saved to {path}.", path);
                        let failed = fault.clone();
                        let write = move || {
                            let result = atomic_file(&path, &file.bytes, true);
                            result.is_err().then_some(failed)
                        };
                        match Worker::start(&self.notify, write) {
                            Ok(worker) => self.writing = Some(worker),
                            Err(_) => s.notice = fault,
                        }
                    }
                }
                FileDialogOutcome::Unavailable => {
                    s.notice = t!("The save dialogue could not be opened.").into()
                }
                _ => {}
            }
        }
        if let Some(result) = self.writing.as_ref().map(Worker::result)
            && !matches!(result, Err(mpsc::TryRecvError::Empty))
        {
            if let Ok(Some(fault)) = result {
                s.notice = fault
            }
            self.writing = None
        }
        save_media(s, &mut self.save_media, &self.notify);
        if self.saving.is_none() && self.writing.is_none() {
            self.saving = s.export.take()
        }
        // The dialog is asked for until its answer, as it does not open while another one is open.
        if let Some(file) = &self.saving {
            ui.show_file_dialog("save", FileDialog::save_file().file_name(&file.name))
        }
        if let Some(text) = s.copy.take() {
            ui.copy_text(&text);
            file_cut(&mut s.file, &text, true)
        }
        for url in take(&mut self.links) {
            s.reading.open = Some(Destination::Link(url));
            folder_tasks(s, &mut self.tasks, &self.notify)
        }
    }

    pub fn media(&mut self, shelf: &mut Shelf, ui: &mut cpui::Ui<'_>) {
        media_work(shelf, &mut self.media, ui, &self.notify)
    }

    /// Turns the microphone on and off, once the prompt has the focus.
    fn listen(&mut self, s: &mut State) {
        let wanted = s.composer.voice.is_some();
        if wanted == self.listening || wanted && s.focus.is_some() {
            return;
        }
        if wanted {
            listen(self.notify.clone())
        } else {
            hush()
        }
        self.listening = wanted;
        if cfg!(windows) {
            // The panel of Windows has its own stop button.
            s.composer.voice = None;
            self.listening = false
        }
    }

    fn attach(&mut self, s: &mut State, ui: &mut cpui::Ui<'_>) {
        use cpui::{FileDialog, FileDialogOutcome};
        if s.composer.paste {
            let input = match ui.clipboard_image() {
                Some(image) => Attachment::Png(image.png().to_vec()),
                None => ui
                    .clipboard_text()
                    .map_or(Attachment::Cancel, Attachment::Text),
            };
            attach_files(s, &self.dir, input)
        }
        if take(&mut s.composer.attach) {
            let mut dialog = FileDialog::open_files().title(t!("Attach"));
            if !s.setup.folder.is_empty() && !nimbeam_core::is_remote(&s.setup.folder) {
                dialog = dialog.directory(&s.setup.folder)
            }
            ui.show_file_dialog("attach", dialog)
        }
        if !ui.dropped_files().is_empty()
            && !s.in_settings
            && !s.file.open()
            && s.remotes.open.is_none()
        {
            let paths = ui.dropped_files().iter();
            let paths = paths.filter_map(|p| p.to_str().map(String::from));
            attach_files(s, &self.dir, Attachment::Files(paths.collect()))
        }
        if let Some(outcome) = ui.file_dialog_outcome("attach") {
            let input = match outcome {
                FileDialogOutcome::Chosen(paths) => Attachment::Files(
                    paths
                        .iter()
                        .filter_map(|p| p.to_str().map(String::from))
                        .collect(),
                ),
                FileDialogOutcome::Unavailable => Attachment::FilesFailed,
                _ => Attachment::Cancel,
            };
            attach_files(s, &self.dir, input)
        }
    }

    fn agents(&mut self, s: &mut State, now: u64) {
        if s.finding {
            self.login = poll_login(
                self.login.take(),
                now,
                &mut self.path,
                &mut s.stage.usage,
                &mut s.stage.environment,
                &self.wake,
            );
            s.finding = self.login.is_some();
            if !s.finding {
                s.find = true;
                self.proxy = None;
                use_key_agent(&s.stage.environment)
            }
        }
        if self.proxy.as_ref() != Some(&s.settings.prefs.proxy) {
            self.proxy = Some(s.settings.prefs.proxy.clone());
            configure_proxy(&s.settings.prefs.proxy, &s.stage.environment)
        }
        prepare_account(s);
        let path = self.path.clone();
        with_path(path.as_deref(), || {
            if s.find {
                let ask = s.in_settings && s.page.section == Section::Agents && !s.finding;
                find_agents(s);
                if s.guard.play.is_some() && !s.finding {
                    check_members(s, &mut self.errands, now, &self.wake)
                } else if ask {
                    self.errands.retain(|e| e.purpose != Purpose::Ask);
                    for m in s.installed.iter().flat_map(|&a| s.settings.members(a)) {
                        self.errands.extend(ask_signed(m, now, &self.wake))
                    }
                }
                s.asking = !self.errands.is_empty()
            }
            if s.sign_in.is_some() || !s.removed.is_empty() || s.asking {
                self.run_errands(s, now)
            }
        });
        if s.guard.play.is_some() && !s.finding && !s.asking {
            finish_check(s)
        }
    }

    fn run_errands(&mut self, s: &mut State, now: u64) {
        for mut e in take(&mut self.errands) {
            if !e.over(now) {
                self.errands.push(e);
                continue;
            }
            let (member, purpose) = (e.member, e.purpose);
            let answer = e.finish();
            match purpose {
                Purpose::SignIn if answer != Some(true) => sign_in_by_hand(s, member),
                Purpose::SignOut if answer != Some(true) => sign_out_failed(s, member),
                Purpose::Ask => {
                    if let Some(signed) = answer {
                        if s.stage.signed.insert(member.key(), signed) != Some(signed) {
                            s.ranks.led = false
                        }
                    } else if s.guard.play.is_some() {
                        check_failed(s, member)
                    }
                }
                _ => {}
            }
        }
        if let Some(m) = s.sign_in.take() {
            match open_sign_in(m, &self.dir, now, &self.wake) {
                Some(e) => self.errands.push(e),
                None => sign_in_by_hand(s, m),
            }
        }
        for m in take(&mut s.removed) {
            match sign_out(m, now, &self.wake) {
                Some(e) => self.errands.push(e),
                None => sign_out_failed(s, m),
            }
        }
        s.asking = !self.errands.is_empty()
    }

    fn search_models(&mut self, s: &mut State, now: u64) {
        let shown = s.in_settings && s.page.section == Section::Threads;
        let ask = (s.setup.orchestra || shown) && !s.ranks.led;
        if s.finding || !ask && s.models.wanted.is_none() && !s.models.searching {
            return;
        }
        let mut done = None;
        if let Some(search) = self.models.take() {
            match search.poll(now, &self.wake) {
                ControlFlow::Continue(search) => {
                    self.models = Some(search);
                    return;
                }
                ControlFlow::Break(found) => done = Some(found),
            }
        }
        if ask {
            s.ranks.led = true;
            open_ranks(s)
        }
        let mut next = find_models(s, done);
        while let Some(agent) = next {
            if !s.stage.usage.key_ready(agent, &self.wake) {
                s.models.searching = false;
                s.models.wanted = Some(agent);
                break;
            }
            let path = self.path.as_deref();
            match with_path(path, || list_models(agent, &mut s.stage, now, &self.wake)) {
                Ok(search) => {
                    self.models = Some(search);
                    break;
                }
                Err(_) => {
                    let none = Models {
                        agent,
                        ..Models::default()
                    };
                    next = find_models(s, Some((none, no_models(agent))))
                }
            }
        }
    }

    fn rankings(&mut self, s: &mut State) {
        if let Some((worker, ended)) = &self.ranks {
            match worker.result() {
                Ok(data) => {
                    s.ranks.data = data;
                    rank_models(s)
                }
                Err(mpsc::TryRecvError::Empty) => {
                    let ended = ended.load(Ordering::Relaxed) as f32;
                    s.ranks.loading = Some(ended / Aspect::ALL.len() as f32);
                    return;
                }
                Err(_) => {}
            }
            self.ranks = None;
            s.ranks.loading = None
        }
        if take(&mut s.ranks.wanted) && !s.ranks.data.fresh(s.now_ms) {
            let (dir, kept, now) = (s.page.data.clone(), s.ranks.data.clone(), s.now_ms);
            let ended = Arc::new(AtomicUsize::new(0));
            let (count, notify) = (ended.clone(), self.notify.clone());
            let step = move || {
                count.fetch_add(1, Ordering::Relaxed);
                notify()
            };
            let run = move || nimbeam_core::fetch_rankings(&dir, kept, now, &step);
            let worker = Worker::start(&self.notify, run).ok();
            s.ranks.loading = worker.is_some().then_some(0.);
            self.ranks = worker.map(|worker| (worker, ended))
        }
    }

    fn files(&mut self, s: &mut State) {
        let export = &mut self.export;
        let id = s.timeline.exporting;
        timeline_files(s, &self.dir, |name, _| {
            *export = id.map(|id| (name.into(), id));
            Ok(None)
        });
        let notify = self.notify.clone();
        let found = self.listing.1.try_iter().last();
        listings(s, found, self.listing.0.clone(), move || notify());
        while let Some(git) = &self.git {
            if !git_tick(s, &git.requests, &git.replies, self.path.as_deref()) {
                break;
            }
        }
        rewind_work(s, &self.dir);
        cue_work(s, &self.dir);
        setup_work(s, &mut self.setups, &self.wake);
        step_setups(s, &mut self.step_setups, &self.wake)
    }

    /// Runs the agents once the login shell's PATH is known.
    fn play(&mut self, s: &mut State, now: u64) -> Option<u64> {
        let idle = s.stage.live.is_empty() && s.stage.jobs.is_empty();
        if s.finding || idle && s.stage.preparations.is_empty() {
            return None;
        }
        let running = s.stage.live.len();
        let saves = s.stage.saves.len();
        let notify = self.notify.clone();
        image_work(
            &mut self.players,
            &mut s.stage,
            self.images.1.try_iter().collect::<Vec<_>>(),
            &self.images.0,
            move || notify(),
        );
        let path = self.path.as_deref();
        let due = with_path(path, || {
            conduct(&mut s.stage, &mut self.players, now, &self.wake)
        });
        if s.stage.saves[saves.min(s.stage.saves.len())..]
            .iter()
            .any(|&id| s.current == Some(id))
        {
            s.reading.refresh = true
        }
        if let Some(git) = &self.git {
            checkpoint_ends(s, &git.requests, path)
        }
        if s.review.open && s.stage.live.len() < running {
            s.review.wanted = true
        }
        due
    }

    /// Tells the user about threads they are not looking at.
    fn announce(&mut self, s: &mut State, now: u64) {
        for (id, news) in take(&mut s.stage.news) {
            let Some(i) = s.stage.find(id) else { continue };
            if !receive_news(s, i, news) {
                continue;
            }
            let prefs = &s.settings.prefs;
            let wanted = match news {
                News::Asks => prefs.notify_asks,
                _ => prefs.notify_ends,
            };
            if !wanted {
                continue;
            }
            let body = match news {
                News::Asks => match s.stage.question(id).map(|k| &s.stage.questions[k]) {
                    Some(q) => {
                        t!(
                            "{agent} waits for you: {tool}",
                            agent = q.seat.agent.label(),
                            tool = asked_tool(&q.ask)
                        )
                    }
                    None => t!("An agent waits for you").into(),
                },
                News::Ready => t!("The score is ready to play").into(),
                News::Finished => t!("Finished").into(),
                News::Failed => t!("Stopped with an error").into(),
                News::Unread => continue,
            };
            send_notice(&Note {
                thread: id,
                title: s.stage.threads[i].title.clone(),
                body,
            })
        }
        wake_threads(s, now);
        let badge = s.settings.prefs.badge;
        if s.page.badged == badge
            && s.unread.len() == s.told.len()
            && s.told.iter().all(|id| s.unread.contains_key(id))
        {
            return;
        }
        for id in s.told.iter().filter(|id| !s.unread.contains_key(id)) {
            forget_notice(*id)
        }
        s.told = s.unread.keys().copied().collect();
        s.page.badged = badge;
        self.badge = Some(if badge { s.told.len() } else { 0 })
    }

    /// Runs cut off by closing the window are stored as stopped.
    pub fn close(&mut self, s: &mut State) {
        clock(s);
        self.messages(s);
        keep_instructions(s, 0, true);
        if let Some(config) = &mut self.config {
            poll_config(s, config, true)
        }
        self.config = None;
        s.keys.input.fill(0);
        s.meters.go_key.input.fill(0);
        s.stage.usage.deepseek.environment.fill(0);
        s.stage.usage.go_key.environment.fill(0);
        self.models = None;
        self.remotes.save(s);
        self.login = None;
        self.probes.clear();
        for p in self.players.drain(..) {
            quit(p)
        }
        self.phones.finish(s, &self.dir);
        self.titles.clear();
        self.suggesting = None;
        self.sides.clear();
        s.stage.resting.clear();
        self.errands.clear();
        self.setups.clear();
        self.step_setups.clear();
        self.tasks.clear();
        s.stage.cut();
        s.stage.usage.retry_activity();
        save_activity(s, &self.dir);
        if let Some(git) = self.git.take() {
            finish_history(s, &git.requests, &git.replies, self.path.as_deref());
            git.finish()
        }
        if s.cue.created.is_some() {
            cue_work(s, &self.dir);
        }
        keep_drafts(s, &self.dir, now_ns(), true);
        hang_up_all();
        s.stage.saves.extend(&s.unsaved);
        keep(s, &self.dir);
        finish_saves(&self.dir, None);
        if let Some(fault) = self.writing.take().and_then(Worker::finish).flatten() {
            let _ = nimbeam_core::keep_notice(fault);
        }
        if let Some(mut work) = self.keys.take().and_then(Worker::finish) {
            work.bytes.fill(0)
        }
        if let Some(mut work) = self.go_worker.take().and_then(Worker::finish) {
            work.bytes.fill(0)
        }
    }

    /// Whether something is polled by the clock while the window is on screen.
    pub fn polling(&self) -> bool {
        self.models.is_some()
    }
}

fn earlier(a: Option<u64>, b: Option<u64>) -> Option<u64> {
    a.into_iter().chain(b).min()
}
fn clock(s: &mut State) {
    s.now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    s.stage.usage.now_ms = s.now_ms;
    s.stage.usage.day = local_date(s.now_ms)
}
pub fn find_agents(s: &mut State) {
    s.find = false;
    nimbeam_core::know_custom_agents(&s.settings.custom_agents);
    s.installed = installed(s.settings.ensemble());
    s.offer()
}
fn sign_out_failed(s: &mut State, m: Member) {
    if s.stage.signed.get(&m.key()) != Some(&false) {
        s.notice = t!(
            "The removed {agent} account could not be signed out.",
            agent = m.agent.label()
        )
    }
}
fn sign_in_by_hand(s: &mut State, m: Member) {
    s.notice = t!(
        "To sign in, run \"{command}\" in a terminal.",
        command = m.sign_in_line()
    )
}
/// The state at the start, and the settings file it was read with.
pub fn start(
    folder: Option<String>,
    environment: Vec<u8>,
    moved: String,
) -> (State, String, nimbeam_core::Config) {
    let dir = timeline_dir();
    let private = nimbeam_core::protect_threads(&dir).is_ok();
    let (threads, skipped) = nimbeam_core::load_with_report(&dir);
    let data = nimbeam_core::data_dir();
    let file = nimbeam_core::load_config(&data, &threads);
    nimbeam_core::load_trusted(&data);
    let mut s = State {
        skipped,
        settings: file.settings.clone(),
        finding: cfg!(unix),
        ..State::default()
    };
    s.stage.threads = threads;
    s.stage.usage.deepseek.environment = environment;
    s.stage.commands = nimbeam_core::load_commands(&dir);
    s.models.cached = nimbeam_core::load_models(&dir);
    s.ranks.data = nimbeam_core::load_rankings(&data);
    for list in &s.models.cached {
        s.stage.note_modes(list)
    }
    find_agents(&mut s);
    s.page.data = data;
    s.page.store = nimbeam_core::store_dir();
    if file.blocked {
        s.page.config.problem.clone_from(&file.notice)
    }
    if let Some(t) = s.stage.threads.first() {
        s.page.last_folder = t.home().into()
    }
    read_drafts(&mut s, &dir);
    for t in &s.stage.threads {
        restore_mark(&mut s.unread, t)
    }
    s.page.launch = folder;
    system_appearance(&mut s);
    s.stage.usage.restore(&dir, &s.stage.threads);
    clock(&mut s);
    s.update(Msg::New);
    let notice = startup_notice(&s.skipped, !private, &file.notice);
    let notice = format!("{moved}\n{notice}").trim().to_owned();
    if !notice.is_empty() {
        s.notice = notice
    }
    (s, dir, file)
}
