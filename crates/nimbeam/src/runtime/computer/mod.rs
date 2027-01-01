//! Cua Driver, with which agents operate the applications of this computer. It only runs while an
//! agent uses it, and only reaches the applications the user has allowed.

use super::{Notify, Worker, download};
use crate::{ComputerSetup, ComputerWork, Section, State};
use cpui::{Shortcut, Waker};
use cpui_desktop::{Event, GlobalShortcuts};
use nimbeam_core::{Act, Ask, Deed, Mode, Reach, SCREEN, Seat, ServiceCall, Spot, data_dir, reach};
use nimbeam_locale::{mark, t, tr};
use serde_json::{Value, json};
use std::{
    cmp::Reverse,
    collections::{HashMap, HashSet},
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::Stdio,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
        mpsc::{self, Receiver, Sender, TryRecvError},
    },
    thread,
    time::{Duration, Instant},
};

const VERSION: &str = "0.91.0";
const SOURCE: &str =
    "https://github.com/trycua/cua/releases/download/cua-driver-rs-v0.91.0/cua-driver-rs-0.91.0-";
/// The end of the name, the size and the checksum of the download.
type Package = (&'static str, u64, &'static str);
/// Applications that show the files of the user, and those with the settings of the system.
const FILES: [&str; 8] = [
    "com.apple.finder",
    "explorer",
    "nautilus",
    "dolphin",
    "nemo",
    "thunar",
    "caja",
    "pcmanfm",
];
const PROTECTION: [&str; 4] = [
    "com.apple.systempreferences",
    "windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel",
    "systemsettings",
    "gnome-control-center",
];
const FOLDER: &str = "nimbeam-computer-";
/// How much of a window an answer shows.
const SHOWN: usize = 24 << 10;
/// How long an application or the driver may take to start.
const START: Duration = Duration::from_secs(10);
/// How long a browser may take to tell the text of a page.
const PAGE: Duration = Duration::from_secs(3);
/// How long the user has for the permissions of the system.
const GRANT: Duration = Duration::from_secs(600);

#[cfg_attr(target_os = "macos", path = "mac.rs")]
#[cfg_attr(windows, path = "windows.rs")]
#[cfg_attr(not(any(windows, target_os = "macos")), path = "linux.rs")]
mod system;
pub(super) use system::{hide, tar};

pub struct App {
    /// What names it for good: a bundle identifier, the name of a desktop file or a path.
    pub id: String,
    name: String,
    /// The name of its program in lower case, where the identifier alone does not tell it.
    program: String,
    browser: bool,
    /// What opens it.
    open: String,
}

impl App {
    fn is_browser(&self) -> bool {
        reach(&self.id, &self.program, self.browser, Reach::See) == Reach::See
    }
}

/// Where windows of an application are: a process, or a single window of a process that also
/// holds those of others.
struct Place {
    pid: u32,
    window: Option<u64>,
    program: String,
}

impl Place {
    fn holds(&self, window: &Value) -> bool {
        window["pid"] == self.pid && self.window.is_none_or(|id| window["window_id"] == id)
    }
}

fn folder() -> PathBuf {
    Path::new(&data_dir()).join("computer").join(VERSION)
}

/// The size of the download in megabytes.
pub fn computer_download() -> u64 {
    system::PACKAGE.1.div_ceil(1_000_000)
}

/// A run of the driver, with its rules in a folder only the user can open.
#[derive(Clone)]
struct Driver {
    dir: PathBuf,
    /// The other side of its input. It ends when this closes, also when Nimbeam crashes.
    life: Arc<Mutex<Option<system::Life>>>,
}

impl Driver {
    fn new() -> Self {
        static RUNS: AtomicU32 = AtomicU32::new(0);
        let run = RUNS.fetch_add(1, Ordering::Relaxed);
        let name = format!("{FOLDER}{}-{run}", std::process::id());
        Self {
            dir: std::env::temp_dir().join(name),
            life: Arc::default(),
        }
    }

    /// Starts it for what `resources` names. `guide` lets it first ask for the permissions it
    /// lacks.
    fn start(&self, resources: Value, guide: bool) -> Result<(), String> {
        let failed = |_| mark!("The driver could not be started.").to_owned();
        self.stop();
        system::create_private(&self.dir).map_err(failed)?;
        let tools = json!([
            "check_permissions",
            "list_windows",
            "get_window_state",
            "click",
            "type_text",
            "press_key",
            "set_value",
            "scroll",
            "invoke_menu"
        ]);
        let background = |tool| {
            json!({"tool":tool,"constraints":{
                "delivery_mode":{"optional":true,"allowed":["background"]}
            }})
        };
        let rules = [
            "click",
            "type_text",
            "press_key",
            "set_value",
            "scroll",
            "invoke_menu",
        ]
        .map(background);
        let bounds = json!({
            "version": 3,
            "expires_after": "8h",
            "idle_timeout": "10m",
            "allow": {"tools": tools},
            "resources": resources
        });
        let policy = json!({"allow": {
            "tools": ["check_permissions", "list_windows", "get_window_state"],
            "rules": rules
        }});
        fs::write(self.dir.join("bounds.json"), bounds.to_string()).map_err(failed)?;
        fs::write(self.dir.join("policy.json"), policy.to_string()).map_err(failed)?;
        let mut cmd = system::server(&self.dir, &self.variables());
        cmd.args(["serve", "--socket"]).arg(self.socket());
        cmd.arg("--pid-file").arg(self.dir.join("pid"));
        cmd.args(["--permission-mode", "bounded", "--capability-manifest"]);
        cmd.arg(self.dir.join("bounds.json"));
        cmd.args([
            "--approve-capability-manifest",
            "--no-automation-prompts",
            "--no-overlay",
        ]);
        if !guide {
            cmd.arg("--no-permissions-gate");
        }
        cmd.stdout(Stdio::null()).stderr(Stdio::null());
        let life = system::serve(cmd, &self.dir, guide).map_err(failed)?;
        if let Ok(mut kept) = self.life.lock() {
            *kept = Some(life)
        }
        let started = Instant::now();
        while !guide && !self.up() {
            if started.elapsed() > START {
                return Err(mark!("The driver did not start.").into());
            }
            thread::sleep(Duration::from_millis(20))
        }
        Ok(())
    }

    fn variables(&self) -> [(&'static str, PathBuf); 5] {
        [
            ("HOME", self.dir.clone()),
            ("CUA_DRIVER_RS_HOME", self.dir.join("home")),
            ("CUA_DRIVER_RS_TELEMETRY_ENABLED", "0".into()),
            ("CUA_TELEMETRY_ENABLED", "0".into()),
            ("CUA_DRIVER_POLICY_FILE", self.dir.join("policy.json")),
        ]
    }

    fn socket(&self) -> PathBuf {
        system::socket(&self.dir)
    }

    fn up(&self) -> bool {
        system::answers(&self.socket())
    }

    /// Calls one of its tools. The arguments go through standard input, where other programs do not
    /// see them.
    fn call(&self, tool: &str, arguments: &Value, picture: Option<&Path>) -> Result<Value, String> {
        let failed = |_| mark!("The driver does not answer.").to_owned();
        let mut cmd = system::client(&folder());
        cmd.args(["call", tool, "--socket"]).arg(self.socket());
        if let Some(path) = picture {
            cmd.arg("--screenshot-out-file").arg(path);
        }
        let mut child = cmd
            .envs(self.variables())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(failed)?;
        if let Some(mut input) = child.stdin.take() {
            let _ = input.write_all(arguments.to_string().as_bytes());
        }
        let out = child.wait_with_output().map_err(failed)?;
        let answer = serde_json::from_slice::<Value>(&out.stdout).unwrap_or_default();
        if out.status.success() {
            return Ok(answer);
        }
        let why = answer["refusal"]["message"].as_str().map(str::to_owned);
        let why = why.unwrap_or_else(|| String::from_utf8_lossy(&out.stderr).trim().into());
        Err(if why.is_empty() {
            mark!("This did not work.").into()
        } else {
            plain(&why)
        })
    }

    /// Whether the system lets it work.
    fn granted(&self) -> Result<bool, String> {
        let Some(granted) = system::GRANTED else {
            return Ok(true);
        };
        let state = self.call("check_permissions", &json!({}), None)?;
        Ok(granted(&state))
    }

    /// Ends it in the middle of whatever it does.
    fn stop(&self) {
        let life = self.life.lock().ok().and_then(|mut life| life.take());
        system::end_server(life, &self.dir.join("pid"));
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// Ends the drivers of a Nimbeam that no longer runs, and removes their folders.
fn clear() {
    for entry in fs::read_dir(std::env::temp_dir())
        .into_iter()
        .flatten()
        .flatten()
    {
        let name = entry.file_name();
        let owner = name
            .to_str()
            .and_then(|n| n.strip_prefix(FOLDER)?.split_once('-'));
        if owner.is_some_and(|(pid, _)| pid.parse().is_ok_and(|pid| !system::lives(pid))) {
            let dir = entry.path();
            Driver {
                dir,
                life: Arc::default(),
            }
            .stop()
        }
    }
}

struct Job {
    act: Act,
    app: App,
    browsers: Reach,
    allowed: Vec<String>,
    call: ServiceCall,
}

/// The agent that operates the computer now. Only one does at a time.
struct Session {
    seat: Seat,
    stopped: Arc<AtomicBool>,
    driver: Driver,
    jobs: Sender<Job>,
    /// The keys that stop the agent, where the system lets Nimbeam have them.
    keys: Option<GlobalShortcuts>,
    /// Whether the user has been told that there are no such keys.
    told: bool,
}

impl Drop for Session {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Release);
        self.driver.stop()
    }
}

/// The application of a call, and how far agents may go in it.
type Found = Result<(App, Reach), String>;

/// A call whose application is looked up, so that the interface does not wait for the system.
struct Sought {
    worker: Worker<Found>,
    from: (Seat, Mode),
    act: Act,
    call: ServiceCall,
}

/// The hands of the agents, with the applications the user has allowed in each thread.
#[derive(Default)]
pub struct Computer {
    sought: Vec<Sought>,
    session: Option<Session>,
    allowed: Vec<(u64, String)>,
    /// Whether agents may click and type in browsers.
    browsers: bool,
}

fn find(act: &Act, browsers: Reach) -> Found {
    let app = system::find(&act.app)
        .ok_or_else(|| format!("There is no app {}. do apps lists the open ones.", act.app))?;
    let reach = check(&app, &app.program, &act.deed, browsers)?;
    Ok((app, reach))
}

/// How far agents may go in an application that runs this program, if that is enough for `deed`.
fn check(app: &App, program: &str, deed: &Deed, browsers: Reach) -> Result<Reach, String> {
    let reach = reach(&app.id, program, app.browser, browsers);
    let why = match reach {
        Reach::Nothing => "is closed to agents",
        _ if reach >= deed.needs() => return Ok(reach),
        Reach::See => {
            "can only be looked at and scrolled, unless the user allows more in Settings → Threads"
        }
        _ => "takes clicks, but no keys, text or menus",
    };
    Err(format!("{} {why}. The user has to do this.", app.name))
}

/// Takes the keys that stop an agent from every application.
fn stop_keys(notify: Notify) -> Option<GlobalShortcuts> {
    if !system::has_stop_keys() {
        return None;
    }
    let shortcuts = GlobalShortcuts::new("dev.nimbeam.app").ok()?;
    shortcuts.wake_with(Waker::new(move || notify()));
    shortcuts
        .register(Shortcut::parse(system::STOP_KEYS)?, "Stop the agent")
        .ok()?;
    Some(shortcuts)
}

impl Computer {
    /// Ends the driver with the turn of its agent, and at once when the user presses the stop keys.
    pub fn tick(&mut self, s: &mut State) {
        let Some(session) = &mut self.session else {
            return;
        };
        if session.keys.is_none() && system::has_stop_keys() && !session.told {
            session.told = true;
            s.notice = t!("The stop button in Nimbeam ends it at once.").into()
        }
        let pressed = session.keys.as_ref().is_some_and(|keys| {
            keys.events()
                .any(|event| matches!(event, Event::Pressed(_)))
        });
        if pressed {
            s.stage.stops.push(session.seat.thread)
        }
        if pressed || !s.settings.prefs.computer || !s.stage.live.contains(&session.seat) {
            self.session = None
        }
    }

    /// Looks up the application of a call. A question about all of them is answered at once.
    pub fn seek(&mut self, from: (Seat, Mode), act: Act, call: ServiceCall, notify: &Notify) {
        if act.deed == Deed::Apps {
            let answer = move || {
                let apps = system::open_apps().into_iter();
                let apps: Vec<_> = apps.map(|(name, id)| format!("{name} ({id})")).collect();
                call.reply(&apps.join("\n"), false)
            };
            let _ = thread::Builder::new().spawn(answer);
            return;
        }
        let (wanted, browsers) = (act.clone(), self.in_browsers());
        match Worker::start(notify, move || find(&wanted, browsers)) {
            Ok(worker) => self.sought.push(Sought {
                worker,
                from,
                act,
                call,
            }),
            Err(_) => call.reply("The app could not be looked up.", true),
        }
    }

    /// The calls whose application has been looked up.
    pub fn sought(&mut self) -> Vec<((Seat, Mode), Act, ServiceCall, Found)> {
        let mut done = Vec::new();
        let mut at = 0;
        while let Some(sought) = self.sought.get(at) {
            let found = match sought.worker.result() {
                Err(TryRecvError::Empty) => {
                    at += 1;
                    continue;
                }
                found => found.unwrap_or_else(|_| Err("The app could not be looked up.".into())),
            };
            let Sought {
                from, act, call, ..
            } = self.sought.remove(at);
            done.push((from, act, call, found))
        }
        done
    }

    fn in_browsers(&self) -> Reach {
        if self.browsers {
            Reach::Full
        } else {
            Reach::See
        }
    }

    /// Takes over whether agents may click and type in browsers. What the user allowed while they
    /// could not is asked again.
    pub fn let_browsers(&mut self, on: bool) {
        if on && !self.browsers {
            self.allowed.clear()
        }
        self.browsers = on
    }

    /// Lets the agents of a thread use an application.
    pub fn allow(&mut self, seat: Seat, app: &str) {
        self.allowed.push((seat.thread, app.into()))
    }

    /// What the user has to allow before an agent uses an application, if anything. The question
    /// ends with the identifier of the application.
    pub fn approval(&self, seat: Seat, app: &App, reach: Reach) -> Result<Option<Ask>, String> {
        if self.session.as_ref().is_some_and(|s| s.seat != seat) {
            return Err("Another thread operates the computer. Try again later.".into());
        }
        if self
            .allowed
            .iter()
            .any(|(t, id)| *t == seat.thread && *id == app.id)
        {
            return Ok(None);
        }
        let agent = seat.agent.label();
        let mut detail = match reach {
            Reach::Full => t!(
                "{agent} can see and operate it in this thread until Nimbeam quits.",
                agent
            ),
            Reach::Click => t!(
                "{agent} can see it and click, but not type in this thread until Nimbeam quits.",
                agent
            ),
            _ => t!(
                "{agent} can see it, but not click or type in this thread until Nimbeam quits.",
                agent
            ),
        };
        let known = |names: &[&str]| {
            let named = |name: &&str| app.id.eq_ignore_ascii_case(name) || app.program == *name;
            names.iter().any(named)
        };
        let risk = if known(&FILES) {
            t!("{name} can move and delete files.", name = app.name)
        } else if known(&PROTECTION) {
            t!("Its switches decide how this computer is protected.").into()
        } else if reach == Reach::Full && app.is_browser() {
            t!("It can act as you on every site you are signed in to.").into()
        } else {
            String::new()
        };
        let stop = if system::has_stop_keys() {
            system::stop_text()
        } else {
            t!("The stop button in Nimbeam ends it at once.")
        };
        for line in [&risk, stop, &app.id] {
            if !line.is_empty() {
                detail.push('\n');
                detail.push_str(line)
            }
        }
        Ok(Some(Ask {
            tool: t!("Use {name}", name = app.name),
            detail,
            lasting: true,
            ..Ask::default()
        }))
    }

    /// Does what `approval` has let through.
    pub fn run(&mut self, seat: Seat, app: App, act: Act, call: ServiceCall, notify: &Notify) {
        let browsers = self.in_browsers();
        let own = self.allowed.iter().filter(|(t, _)| *t == seat.thread);
        let allowed = own.map(|(_, id)| id.clone()).collect();
        if self.session.is_none() {
            let (jobs, rx) = mpsc::channel();
            let (stopped, driver) = (Arc::new(AtomicBool::new(false)), Driver::new());
            let hand = Hand {
                driver: driver.clone(),
                stopped: stopped.clone(),
                apps: vec![],
                places: vec![],
                vain: HashSet::new(),
                snapshots: HashMap::new(),
                pictured: HashSet::new(),
            };
            if thread::Builder::new().spawn(move || hand.work(rx)).is_err() {
                return call.reply("The driver could not be started.", true);
            }
            self.session = Some(Session {
                seat,
                stopped,
                driver,
                jobs,
                keys: stop_keys(notify.clone()),
                told: false,
            })
        }
        if let Some(session) = &self.session {
            let _ = session.jobs.send(Job {
                act,
                app,
                browsers,
                allowed,
                call,
            });
        }
    }
}

/// Works off the calls of one agent on a thread of its own.
struct Hand {
    driver: Driver,
    stopped: Arc<AtomicBool>,
    /// The applications the driver was started for, and where they were then.
    apps: Vec<String>,
    places: Vec<Place>,
    /// The applications that were opened and showed no window.
    vain: HashSet<String>,
    /// The last reading of each window. The numbers of its rows only count together with it.
    snapshots: HashMap<u64, String>,
    /// The windows with a picture, whose points can be used.
    pictured: HashSet<u64>,
}

type Answer = Result<(String, Option<Vec<u8>>), String>;

impl Hand {
    fn work(mut self, jobs: Receiver<Job>) {
        clear();
        for job in jobs {
            if job.call.gone() {
                continue;
            }
            let answer = self.act(&job);
            if self.stopped.load(Ordering::Acquire) {
                job.call.reply("This was stopped.", true);
                break;
            }
            match answer {
                Ok((text, Some(picture))) => job.call.reply_picture(&text, &picture),
                Ok((text, None)) => job.call.reply(&text, false),
                Err(why) => job.call.reply(&why, true),
            }
        }
        self.driver.stop()
    }

    fn going(&self) -> Result<(), String> {
        let stopped = self.stopped.load(Ordering::Acquire);
        if stopped { Err(String::new()) } else { Ok(()) }
    }

    /// Starts the driver for the applications that are allowed.
    fn begin(&mut self, allowed: &[String]) -> Result<(), String> {
        self.snapshots.clear();
        self.pictured.clear();
        self.apps = allowed.to_vec();
        self.places = allowed.iter().flat_map(|id| system::places(id)).collect();
        let resources = system::resources(&self.apps, &self.places);
        self.driver.start(resources, false)?;
        self.going()?;
        if !self.driver.granted()? {
            self.driver.stop();
            return Err(system::NOT_GRANTED.into());
        }
        Ok(())
    }

    fn act(&mut self, job: &Job) -> Answer {
        self.going()?;
        if !self.driver.up() {
            self.begin(&job.allowed)?
        }
        let (windows, opened) = self.windows(job)?;
        let covers = |w: &Value| system::covers(&self.apps, &self.places, &job.app.id, w);
        if !windows.iter().all(covers) {
            self.begin(&job.allowed)?
        }
        let id = |w: &Value| w["window_id"].as_u64();
        let window = match job.act.window {
            Some(wanted) => windows.iter().find(|w| id(w) == Some(wanted)),
            None => windows.first(),
        };
        let found = window.and_then(|w| Some((w, id(w)?, w["pid"].as_u64()?)));
        let Some((window, at, pid)) = found else {
            let known: Vec<_> = windows.iter().map(title).collect();
            return Err(format!("There is no such window. {}", known.join(", ")));
        };
        let browser = job.app.is_browser();
        if opened || browser && !self.snapshots.contains_key(&at) {
            self.settle(pid, at, browser)?
        }
        if let Deed::Look { picture } = job.act.deed {
            let (text, picture) = self.read(pid, at, picture, false)?;
            let mut head = title(window);
            if windows.len() > 1 {
                let others = windows.iter().filter(|w| id(w) != Some(at)).map(title);
                let others: Vec<_> = others.collect();
                head.push_str(&format!("\nOther windows: {}", others.join(", ")))
            }
            return Ok((format!("{SCREEN}\n{head}\n{text}"), picture));
        }
        self.going()?;
        self.touch(&job.act.deed, browser, pid, at)?;
        let text = match self.read(pid, at, false, true) {
            Ok((text, _)) => text,
            Err(why) => format!("The window can no longer be read. {why}"),
        };
        Ok((format!("{SCREEN}\n{}\n{text}", title(window)), None))
    }

    /// Waits until a new window shows something and no longer changes, and a browser its page.
    fn settle(&mut self, pid: u64, window: u64, browser: bool) -> Result<(), String> {
        let (started, mut last) = (Instant::now(), String::new());
        while started.elapsed() < START {
            self.going()?;
            let (text, _) = self.read(pid, window, false, false)?;
            let paged = !browser || started.elapsed() > PAGE || text.lines().any(is_page);
            if text == last && text.contains("[1]") && paged {
                break;
            }
            last = text;
            thread::sleep(Duration::from_millis(200))
        }
        Ok(())
    }

    /// The windows of an application, the front one first, and whether it was opened for this.
    fn windows(&mut self, job: &Job) -> Result<(Vec<Value>, bool), String> {
        let app = &job.app;
        let started = Instant::now();
        let opened = system::places(&app.id).is_empty();
        if opened && self.vain.contains(&app.id) {
            return Err(format!(
                "{} was opened and showed no window of its own. do apps lists the open ones.",
                app.name
            ));
        }
        if opened && !system::open(app) {
            return Err(format!("{} could not be opened.", app.name));
        }
        loop {
            self.going()?;
            let places = system::places(&app.id);
            if !places.is_empty() {
                let of = match &places[..] {
                    [place] => json!({"pid": place.pid}),
                    _ => json!({}),
                };
                let mut found = self.driver.call("list_windows", &of, None)?;
                let mut windows = vec![];
                for window in found["windows"].as_array_mut().into_iter().flatten() {
                    // Overlays and splash screens of Windows have no title.
                    if cfg!(windows) && untitled(window) {
                        continue;
                    }
                    if let Some(place) = places.iter().find(|place| place.holds(window)) {
                        check(app, &place.program, &job.act.deed, job.browsers)?;
                        windows.push(window.take())
                    }
                }
                if !windows.is_empty() {
                    // The suggestions of a browser are a window without a title.
                    let browser = app.is_browser();
                    windows.sort_by_key(|w| {
                        let hidden = w["is_on_screen"] != true;
                        let popup = browser && untitled(w);
                        (hidden, popup, Reverse(w["z_index"].as_i64()))
                    });
                    return Ok((windows, opened));
                }
            }
            if !opened || started.elapsed() > START {
                if opened {
                    self.vain.insert(app.id.clone());
                }
                return Err(format!("{} has no open window.", app.name));
            }
            thread::sleep(Duration::from_millis(200))
        }
    }

    fn touch(&self, deed: &Deed, browser: bool, pid: u64, window: u64) -> Result<(), String> {
        let mut arguments = json!({"pid":pid,"window_id":window,"session":"agent"});
        let spot = |arguments: &mut Value, spot: Spot| match spot {
            Spot::Element(row) => {
                let last = self.snapshots.get(&window);
                let last = last.ok_or("Look at the window first.")?;
                arguments["element_token"] = format!("{last}:{row}").into();
                Ok::<_, String>(())
            }
            Spot::Point(x, y) => {
                if !self.pictured.contains(&window) {
                    return Err("Look at the window with a picture first.".into());
                }
                arguments["x"] = x.into();
                arguments["y"] = y.into();
                Ok(())
            }
        };
        let tool = match deed {
            Deed::Apps | Deed::Look { .. } => return Ok(()),
            Deed::Click(at, count) => {
                spot(&mut arguments, *at)?;
                arguments["count"] = (*count).into();
                "click"
            }
            Deed::Scroll(at, direction, amount) => {
                spot(&mut arguments, *at)?;
                arguments["direction"] = direction.as_str().into();
                arguments["amount"] = (*amount).into();
                "scroll"
            }
            Deed::Menu(path) => {
                if let Some(done) = system::menu(window, path) {
                    return done;
                }
                arguments["path"] = path.clone().into();
                "invoke_menu"
            }
            Deed::Set(row, text) => {
                spot(&mut arguments, Spot::Element(*row))?;
                self.no_secrets(browser, pid, window)?;
                arguments["value"] = text.as_str().into();
                "set_value"
            }
            Deed::Type(at, text) | Deed::Key(at, text) => {
                if let Some(row) = at {
                    spot(&mut arguments, Spot::Element(*row))?
                } else if !self.snapshots.contains_key(&window) {
                    return Err("Look at the window first.".into());
                }
                self.no_secrets(browser, pid, window)?;
                let key = matches!(deed, Deed::Key(..));
                arguments[if key { "key" } else { "text" }] = text.as_str().into();
                if key { "press_key" } else { "type_text" }
            }
        };
        self.going()?;
        self.driver.call(tool, &arguments, None).map(drop)
    }

    /// Refuses a window with a password field. The reading has a session of its own and leaves the
    /// numbers of the agent as they are. A browser has to tell the text of its page first.
    fn no_secrets(&self, browser: bool, pid: u64, window: u64) -> Result<(), String> {
        let arguments = json!({
            "pid": pid, "window_id": window, "session": "guard", "include_screenshot": false,
            "tree_format": "elements", "max_elements": 20000, "timeout_ms": 8000
        });
        let seen = self.driver.call("get_window_state", &arguments, None)?;
        let rows = seen["elements"]
            .as_array()
            .filter(|_| seen["elements_complete"] == true && seen["web_content_pending"].is_null());
        let rows = rows.ok_or(
            "The window could not be checked for password fields. The user has to type here.",
        )?;
        let page = |row: &Value| row["role"].as_str().is_some_and(is_page);
        if browser && !rows.iter().any(page) {
            return Err("The page is not there yet. Look at the window again.".into());
        }
        if rows.iter().any(is_secret) {
            return Err("This window has a password field. The user has to type here.".into());
        }
        Ok(())
    }

    fn read(&mut self, pid: u64, window: u64, picture: bool, changes: bool) -> Answer {
        let mut arguments = json!({
            "pid": pid, "window_id": window, "session": "agent",
            "include_screenshot": picture, "screenshot_format": "jpeg"
        });
        if changes {
            arguments["since"] = "latest".into()
        }
        let path = self.driver.dir.join("picture");
        let out = picture.then_some(path.as_path());
        let seen = self.driver.call("get_window_state", &arguments, out)?;
        if let Some(id) = seen["snapshot_id"].as_str() {
            self.snapshots.insert(window, id.into());
        }
        let mut text = match (seen["tree_diff"].as_str(), seen["tree_markdown"].as_str()) {
            (Some(diff), _) => match diff.split_once('\n') {
                Some((_, rows)) => format!("Changes, + new, ~ changed, - gone:\n{rows}"),
                None => "Nothing changed so far.".into(),
            },
            (_, Some(tree)) => tree.replace("invoke_menu path", "do menu"),
            _ => "The window shows no text.".into(),
        };
        if text.len() > SHOWN {
            text.truncate(text.floor_char_boundary(SHOWN));
            text.push_str("\nThe rest is left out.")
        }
        let taken = || fs::read(&path).ok();
        let bytes = picture.then(taken).flatten();
        let apart = picture && bytes.is_none();
        let bytes = if apart {
            system::picture(&self.driver, pid, window, &path);
            taken()
        } else {
            bytes
        };
        let _ = fs::remove_file(&path);
        if picture && bytes.is_none() {
            text.push_str("\nThere is no picture of this window now.")
        } else if apart {
            text.push_str("\nPoints of the picture do not work here, only the numbers of rows.")
        } else if picture {
            self.pictured.insert(window);
            let (w, h) = (&seen["screenshot_width"], &seen["screenshot_height"]);
            text.push_str(&format!("\nThe picture is {w} by {h}."))
        }
        Ok((text, bytes))
    }
}

/// The reason of the driver without its code and without what only its own users can do.
fn plain(why: &str) -> String {
    let code = |c: char| c.is_ascii_lowercase() || c == '_';
    let why = why
        .split_once(": ")
        .filter(|(start, _)| start.chars().all(code))
        .map_or(why, |(_, rest)| rest);
    let why = why.split("Retry with delivery_mode").next().unwrap_or(why);
    let why = why.split("To dismiss it, press").next().unwrap_or(why);
    why.trim().replace("get_window_state", "look")
}

/// Whether a role, or a row that starts with one, is that of a web page.
fn is_page(row: &str) -> bool {
    let row = row.trim_start_matches(|c: char| !c.is_alphabetic());
    let role = row.split('"').next().unwrap_or_default();
    let role = role.to_ascii_lowercase();
    role.contains("document") || role.contains("webarea")
}

/// Whether a row of a window is a password field.
fn is_secret(row: &Value) -> bool {
    let role = row["role"].as_str().unwrap_or_default();
    row["subrole"] == "AXSecureTextField"
        || row["is_password"] == true
        || role.to_ascii_lowercase().contains("password")
}

fn untitled(window: &Value) -> bool {
    window["title"].as_str().is_none_or(str::is_empty)
}

fn title(window: &Value) -> String {
    let name = window["title"].as_str().unwrap_or("");
    let hidden = window["minimized"] == true;
    let hidden = if hidden { " minimized" } else { "" };
    format!("window {} \"{name}\"{hidden}", window["window_id"])
}

/// A running installation with the bytes that have arrived.
struct Install(Worker<Result<(), String>>, Arc<AtomicU64>);

/// The work behind the settings of computer use.
#[derive(Default)]
pub struct SetupJob {
    install: Option<Install>,
    grant: Option<Worker<Result<bool, String>>>,
    /// Whether computer use was on at the last look.
    on: bool,
}

pub fn set_up_computer(s: &mut State, job: &mut SetupJob, notify: &Notify) {
    let on = s.settings.prefs.computer;
    if job.on && !on {
        system::unsee()
    }
    job.on = on;
    let general = s.in_settings && s.page.section == Section::Threads;
    let ComputerSetup {
        installed,
        loading,
        granted,
        asking,
        problem,
        work,
    } = &mut s.computer;
    if let Some(Install(worker, count)) = &job.install {
        match worker.result() {
            Err(TryRecvError::Empty) => {
                *loading = Some(count.load(Ordering::Relaxed) as f32 / system::PACKAGE.1 as f32)
            }
            result => {
                let result =
                    result.unwrap_or_else(|_| Err(t!("The installation ended early.").into()));
                *installed = Some(result.is_ok());
                *problem = result.err().unwrap_or_default();
                *loading = None;
                *granted = None;
                job.install = None
            }
        }
    }
    if let Some(worker) = &job.grant {
        match worker.result() {
            Err(TryRecvError::Empty) => {}
            result => {
                let result = result.unwrap_or(Ok(false));
                *granted = Some(result == Ok(true));
                *asking = false;
                job.grant = None;
                if let Err(why) = result {
                    s.notice = tr(&why).into()
                }
            }
        }
    }
    if on {
        let ready = *installed.get_or_insert_with(|| folder().join(system::PROGRAM).exists());
        match work.take() {
            Some(ComputerWork::Install) if !ready && job.install.is_none() => {
                problem.clear();
                let count = Arc::new(AtomicU64::new(0));
                let (seen, wake) = (count.clone(), notify.clone());
                let worker = Worker::start(notify, move || install(&seen, &wake));
                *loading = worker.is_ok().then_some(0.);
                job.install = worker.ok().map(|worker| Install(worker, count))
            }
            Some(ComputerWork::Grant) if ready && job.grant.is_none() => {
                job.grant = Worker::start(notify, || may_work(true)).ok();
                *asking = job.grant.is_some()
            }
            _ if ready && general && system::ASKS && granted.is_none() && job.grant.is_none() => {
                job.grant = Worker::start(notify, || may_work(false)).ok()
            }
            _ => {}
        }
    }
    let ready = on && s.computer.installed == Some(true);
    if let Some(services) = &mut s.stage.services {
        services.computer = ready
    }
}

/// Whether the system lets the driver work. `guide` waits until the user has allowed it.
fn may_work(guide: bool) -> Result<bool, String> {
    clear();
    let driver = Driver::new();
    let begun = Instant::now();
    let result = driver
        .start(system::resources(&[], &[]), guide)
        .and_then(|()| {
            loop {
                let granted = driver.granted();
                if !guide || granted == Ok(true) || begun.elapsed() > GRANT {
                    return granted;
                }
                thread::sleep(Duration::from_secs(1))
            }
        });
    driver.stop();
    result
}

fn install(count: &AtomicU64, notify: &Notify) -> Result<(), String> {
    let target = folder();
    let new = target.with_extension("new");
    let _ = fs::remove_dir_all(&new);
    let result = unpack(&new, count, notify).and_then(|()| {
        let _ = fs::remove_dir_all(&target);
        fs::rename(&new, &target).map_err(|_| t!("The driver could not be saved.").into())
    });
    let _ = fs::remove_dir_all(&new);
    result
}

fn unpack(folder: &Path, count: &AtomicU64, notify: &Notify) -> Result<(), String> {
    let failed = |_: io::Error| t!("The driver could not be saved.").to_owned();
    let (name, bytes, checksum) = system::PACKAGE;
    fs::create_dir_all(folder).map_err(failed)?;
    let archive = folder.join("archive");
    let mut file = fs::File::create(&archive).map_err(failed)?;
    let hash = download(&format!("{SOURCE}{name}"), &mut file, bytes, |sum| {
        count.store(sum, Ordering::Relaxed);
        notify()
    })?;
    drop(file);
    if hash != checksum {
        return Err(t!("The download is damaged and was removed.").into());
    }
    let mut tar = system::tar();
    tar.arg("-xf").arg(&archive).arg("-C").arg(folder);
    tar.args(["--strip-components", system::OUTER]);
    system::hide(&mut tar);
    let done = tar.stdin(Stdio::null()).stderr(Stdio::null()).status();
    let done = done.map_err(failed)?.success();
    fs::remove_file(&archive).map_err(failed)?;
    if done && folder.join(system::PROGRAM).exists() {
        Ok(())
    } else {
        Err(t!("The driver could not be unpacked.").into())
    }
}
