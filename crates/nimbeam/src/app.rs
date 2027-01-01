use crate::*;
use cpui::{App, AppControl, Options, Ui, Window};
use door::Door;
use nimbeam_locale::{mark, t, tr};
use std::{
    sync::Arc,
    thread::JoinHandle,
    time::{Duration, Instant},
};

pub const NAME: &str = "Nimbeam";
pub const TAGLINE: &str = mark!("Less weight. More flow.");

/// What the views remember between two passes.
pub struct Scene {
    /// Counts the changes of the fonts.
    bound: u8,
    pub look: Look,
    pub feed: Feed,
    pub prompt: PromptField,
    pub changes: view::diff_pick::DiffPick,
    pub terminals: Option<terminal::Terminals>,
    revision: u64,
    scale: f32,
}

pub struct Nimbeam {
    pub s: State,
    pub scene: Scene,
    services: ServiceWork,
    work: Option<Work>,
    door: Option<Door>,
    place: Placing,
    start: Option<(String, nimbeam_core::Config)>,
}

impl Nimbeam {
    pub fn new(s: State, start: Option<(String, nimbeam_core::Config)>) -> Self {
        Self {
            scene: Scene::new(&s),
            s,
            services: ServiceWork::default(),
            work: None,
            door: None,
            place: Placing::default(),
            start,
        }
    }
    fn begin(&mut self, waker: cpui::Waker) {
        if let Some((dir, file)) = self.start.take() {
            let notify: Notify = Arc::new(move || waker.wake());
            self.door = Door::open(&nimbeam_core::own_doors(), notify.clone()).ok();
            let mut terminals = terminal::Terminals::new(notify.clone());
            if let Some(height) = self.place.terminal() {
                terminals.set_height(height)
            }
            self.scene.terminals = Some(terminals);
            self.s.stage.services = std::env::current_exe()
                .ok()
                .and_then(|path| Some(path.to_str()?.to_owned()))
                .and_then(|path| nimbeam_core::Services::start(path, notify.clone()).ok());
            match Work::new(dir, file, notify) {
                Ok(work) => self.work = Some(work),
                Err(_) => self.s.notice = t!("Could not start the background work.").into(),
            }
        }
    }
    /// Shows the window to someone who has started Nimbeam again.
    fn answer_door(&mut self, app: &mut AppControl<'_>) {
        for knock in self.door.iter().flat_map(|door| door.knocks.try_iter()) {
            #[cfg(target_os = "macos")]
            bring_forward();
            app.focus_window_with_token(Window::MAIN, knock.token.as_deref());
            if knock.folder.is_some() && !self.s.file.open() {
                self.s.page.launch = knock.folder;
                self.s.send(Msg::New)
            }
        }
    }
    /// Saves what is pending. Asks first when leaving would lose a conversation.
    fn may_leave(&mut self) -> bool {
        let s = &mut self.s;
        let Some(work) = &self.work else { return true };
        if save_all(s, &work.dir) || s.leave_unsaved {
            return true;
        }
        s.quit = false;
        s.send(Msg::Preference(Preference::Ask(Confirmation::Unsaved)));
        false
    }
}

impl App for Nimbeam {
    fn update(&mut self, app: &mut AppControl<'_>) {
        self.begin(app.waker());
        self.answer_door(app);
        #[cfg(not(target_os = "macos"))]
        {
            runtime::follow_window(app);
            if self.s.front && !runtime::window_visible() {
                self.s.send(Msg::Front(false))
            }
        }
        if let Some(work) = &mut self.work {
            work.tick(&mut self.s);
            if let Some(terminals) = &mut self.scene.terminals {
                self.services
                    .tick(&mut self.s, terminals, &work.dir, &work.notify)
            }
        }
        if app.windows().is_empty() || self.s.quit && self.may_leave() {
            app.quit()
        }
    }

    fn close_requested(&mut self, _: Window) -> bool {
        let s = &mut self.s;
        if s.quit {
            return true;
        }
        s.restart = false;
        let ask = if s.file.open() {
            Msg::File(FileMsg::Quit)
        } else if s.asks_to_quit() {
            Msg::Preference(Preference::Ask(Confirmation::Quit))
        } else {
            return self.may_leave();
        };
        s.send(ask);
        false
    }

    fn paint(&mut self, tag: u32, frame: &mut cpui::Frame<'_>, rect: cpui::Rect) {
        if tag == view::file::FILE_TAG {
            paint_file(&self.s, frame, rect)
        } else if tag == view::terminal::GRID_TAG
            && let (Some(id), Some(terminals)) = (self.s.current, &mut self.scene.terminals)
        {
            view::terminal::paint(terminals, &self.scene.look, id, frame, rect)
        }
    }

    fn ui(&mut self, ui: &mut Ui<'_>) {
        self.begin(ui.waker());
        let s = &mut self.s;
        let front = ui.window_focused();
        if front != s.front {
            s.send(Msg::Front(front))
        }
        if let Some(work) = &mut self.work {
            runtime::tall_title_bar();
            let height = self.scene.terminals.as_ref().map(|t| t.height());
            self.place.follow(ui, height);
            work.messages(s);
            work.window(s, ui);
            ui.set_locale(
                cpui::Locale::for_language(nimbeam_locale::stamp().split(' ').next().unwrap_or(""))
                    .unwrap_or_default(),
            );
            work.media(&mut self.scene.feed.pick.media, ui);
            work.tick(s);
            if let Some(terminals) = &mut self.scene.terminals {
                self.services.tick(s, terminals, &work.dir, &work.notify)
            }
            if let Some(count) = work.badge.take() {
                if count == 0 {
                    ui.clear_badge()
                } else {
                    ui.set_badge(count)
                }
            }
            if work.polling() {
                ui.request_repaint_after(Duration::from_millis(33))
            }
        } else {
            s.settle()
        }
        let focus = s.focus.clone();
        #[cfg(windows)]
        dress(ui, s.settings.prefs.theme);
        self.scene.refresh(s, ui);
        let rounded = s.own_corners && !ui.window_maximized();
        self.scene.look.corner = if rounded { 10. } else { 0. };
        self.scene.look.side = s.sidebar_width() + 1.;
        let (w, h) = ui.window_size();
        let (side, rest) = (s.has_side(), f32::from(s.has_side()));
        let shown = view::widgets::slide(ui, "sidebar", side);
        s.side_moves = (shown != rest).then_some(shown);
        self.scene.look.page = s.shown_sheet(w, h).w - 2.;
        window(s, ui, &mut self.scene);
        if let Some(file) = self.scene.feed.pick.export.take() {
            s.send(Msg::Export(file))
        }
        view::window::escape(s, ui);
        if s.focus == focus {
            s.focus = None
        }
        if self.s.quit && self.may_leave() {
            ui.quit()
        }
        if self.s.waiting() {
            ui.request_repaint()
        }
    }
}

impl Drop for Nimbeam {
    fn drop(&mut self) {
        self.door = None;
        if let Some(work) = &mut self.work {
            work.close(&mut self.s);
            self.place.save();
            if let UpdateStep::Ready(staged) = &self.s.updates.step
                && staged.install().is_err()
            {
                let notice = t!("The update could not be installed.").into();
                let _ = nimbeam_core::keep_notice(notice);
            }
            if self.s.restart {
                open_again()
            }
        }
    }
}

impl Scene {
    pub fn new(s: &State) -> Self {
        Self {
            look: look_of(s, 1.),
            feed: Feed::default(),
            prompt: PromptField::default(),
            changes: Default::default(),
            terminals: None,
            revision: s.design.revision,
            scale: 1.,
            bound: 0,
        }
    }
    /// Binds the fonts and colours again after they have changed.
    fn refresh(&mut self, s: &State, ui: &mut Ui<'_>) {
        let scale = ui.scale_factor();
        if self.revision == s.design.revision && self.scale == scale && ui.elapsed().as_nanos() > 0
        {
            return;
        }
        (self.revision, self.scale) = (s.design.revision, scale);
        let old = std::mem::replace(&mut self.look, look_of(s, scale));
        if old.fonts != self.look.fonts && view::theme::bind_fonts(ui, &self.look.fonts) {
            self.bound = (self.bound + 1) % 64
        }
        // Another theme draws the whole window again.
        let mut theme = self.look.theme();
        theme.disabled_opacity += f32::from(self.bound) * 0.0001;
        ui.set_theme(theme);
    }
}

fn look_of(s: &State, scale: f32) -> Look {
    let dark = s.is_dark();
    let mut look = Look::of(&chosen_fonts(s), dark, s.points(), &s.design.themes);
    look.reduced = s.reduced();
    look.revision = s.design.revision;
    look.logos = Logos::paint_logos(
        view::logos::PROFILE_LOGOS.iter().map(|(_, svg)| *svg),
        dark,
        scale,
    );
    look
}

fn open_again() {
    nimbeam_core::release_stores();
    let Some(opener) = opener() else { return };
    let _ = if opener.extension() == Some("app".as_ref()) {
        std::process::Command::new("/usr/bin/open")
            .arg("-n")
            .arg(opener)
            .spawn()
    } else {
        std::process::Command::new(opener).spawn()
    };
}

/// Gives the window the icon and the theme of the program.
#[cfg(windows)]
fn dress(ui: &mut Ui<'_>, theme: nimbeam_core::Theme) {
    if ui.elapsed().is_zero() {
        dress_window(ui);
    }
    ui.set_appearance(match theme {
        nimbeam_core::Theme::System => cpui::Appearance::System,
        nimbeam_core::Theme::Light => cpui::Appearance::Light,
        nimbeam_core::Theme::Dark => cpui::Appearance::Dark,
    });
}

/// A small window with one line of text, which stays while conversations move to another folder.
struct Message {
    text: &'static str,
    work: Option<JoinHandle<String>>,
    #[cfg(windows)]
    theme: nimbeam_core::Theme,
    look: Look,
}

impl App for Message {
    fn close_requested(&mut self, _: Window) -> bool {
        self.work.is_none()
    }

    fn ui(&mut self, ui: &mut Ui<'_>) {
        #[cfg(windows)]
        dress(ui, self.theme);
        ui.column()
            .fill()
            .center()
            .bg(self.look.color(PAPER))
            .children(|ui| {
                view::theme::caption(ui, &self.look, self.text, 13., Face::Regular, INK);
            });
        if let Some(work) = self.work.take_if(|work| work.is_finished()) {
            let _ = nimbeam_core::keep_notice(work.join().unwrap_or_default());
            open_again();
            ui.quit()
        }
        if self.work.is_some() {
            ui.request_repaint_after(Duration::from_millis(100))
        }
    }
}

fn show_message(text: &'static str, work: Option<JoinHandle<String>>) -> Result<(), cpui::Error> {
    let mut s = State {
        settings: nimbeam_core::load_config(&nimbeam_core::data_dir(), &[]).settings,
        ..State::default()
    };
    system_appearance(&mut s);
    let look = look_of(&s, 1.);
    let options = Options::new(NAME)
        .size(320., 120.)
        .app_id("dev.nimbeam.app")
        .fonts(look.fonts.clone())
        .theme(look.theme());
    let app = Message {
        text: tr(text),
        work,
        #[cfg(windows)]
        theme: s.settings.prefs.theme,
        look,
    };
    cpui::run(options, app)
}

/// Takes a store, or shows the window of the Nimbeam that has it. One that closes gets a moment.
fn has_store(store: &str, folder: Option<&str>) -> Result<bool, cpui::Error> {
    let started = Instant::now();
    while !nimbeam_core::claim_store(store) {
        if door::knock(&nimbeam_core::door_file(store), folder) {
            return Ok(false);
        }
        if started.elapsed() > Duration::from_secs(3) {
            return show_message(mark!("Nimbeam is already open."), None).map(|()| false);
        }
        std::thread::sleep(Duration::from_millis(50))
    }
    Ok(true)
}

/// Opens the window. A folder given as the first argument is chosen for the first thread.
pub fn launch() -> Result<(), cpui::Error> {
    // The allocator has read the variable from Info.plist. Agents run without it.
    // SAFETY: No other thread has been started yet.
    #[cfg(target_os = "macos")]
    unsafe {
        std::env::remove_var("MallocSpaceEfficient")
    };
    // SAFETY: No other thread has been started yet.
    let environment = unsafe { take_environment() }.unwrap_or_default();
    // SAFETY: No other thread has been started yet.
    unsafe { take_app_image() };
    // SAFETY: The login shell and worker threads have not started yet.
    let go_environment = unsafe { take_key_environment(GO_ACCOUNT) }.unwrap_or_default();
    nimbeam_core::start_language(&nimbeam_core::data_dir(), runtime::system_language());
    let folder = std::env::args().nth(1).filter(|a| !a.starts_with('-'));
    let folder = folder.map(|path| {
        std::fs::canonicalize(path)
            .ok()
            .and_then(|p| p.to_str().map(|p| plain(p).into_owned()))
            .unwrap_or_default()
    });
    if !has_store(&nimbeam_core::data_dir(), folder.as_deref())? {
        return Ok(());
    }
    if let Some(store) = nimbeam_core::chosen_store()
        && !has_store(&store, folder.as_deref())?
    {
        return Ok(());
    }
    let moving = std::thread::spawn(nimbeam_core::open_store);
    let started = Instant::now();
    while !moving.is_finished() && started.elapsed() < Duration::from_secs(1) {
        std::thread::sleep(Duration::from_millis(1))
    }
    if !moving.is_finished() {
        return show_message(mark!("Moving conversations…"), Some(moving));
    }
    let moved = moving.join().unwrap_or_default();
    let (mut s, dir, file) = start(folder, environment, moved);
    s.stage.usage.go_key.environment = go_environment;
    s.stage
        .usage
        .go_key
        .probe(runtime::has_saved_key(runtime::GO_ACCOUNT));
    s.stage
        .usage
        .deepseek
        .probe(runtime::has_saved_key(nimbeam_core::DEEPSEEK_VARIABLE));
    let mut app = Nimbeam::new(s, Some((dir, file)));
    app.s.own_corners = app.s.own_buttons;
    #[cfg(windows)]
    {
        app.s.own_corners = !rounds_windows()
    }
    app.place = Placing::load();
    let size = (1080., 720.);
    #[cfg(windows)]
    let size = fitting(size);
    let options = Options::new(NAME)
        .size(size.0, size.1)
        .min_size(760, 460)
        .integrated_title_bar(cfg!(target_os = "macos"))
        .app_id("dev.nimbeam.app")
        .fonts(app.scene.look.fonts.clone())
        .theme(app.scene.look.theme());
    #[cfg(windows)]
    let options = options.centered();
    let options = options
        .decorations(!app.s.own_buttons)
        .transparent(app.s.own_corners);
    cpui::run(app.place.options(options), app)
}
