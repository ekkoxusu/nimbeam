use super::{
    Computer, Notify, app_tool, appearance::unknown_names, change_language, config::adopt,
};
use crate::{
    Focus, State,
    terminal::{
        Terminals,
        service::{Service, ServiceRow},
        tab::TabEnd,
    },
};
use nimbeam_core::{
    Ask, Event, LANGUAGES, Mode, ProjectCommand, Seat, ServiceAction, ServiceCall, Settings,
    explain_settings, is_remote, known_id, propose_settings, read_language, shown_folder,
    still_fits,
};
use nimbeam_locale::{mark, t};
use std::{
    mem::take,
    path::Path,
    time::{Duration, Instant},
};

/// How long a new service may write before its agent hears back.
const START_WAIT: Duration = Duration::from_secs(2);

/// A call that waits for the user, with what the agent wants and the settings at that time.
struct Asked {
    id: String,
    seat: Seat,
    mode: Mode,
    action: ServiceAction,
    settings: Settings,
    /// What the user was asked, in English where it is worked out again.
    detail: Option<String>,
    call: ServiceCall,
}

/// Calls of agents that still wait for an answer.
#[derive(Default)]
pub struct ServiceWork {
    /// How many services have been started, and how many times the user was asked.
    started: u32,
    asked: u32,
    asks: Vec<Asked>,
    /// Reads by service, each with the moment from which it may be answered.
    reads: Vec<(u32, Instant, ServiceCall)>,
    /// The services in the copies of a workflow, each with its conversation.
    copied: Vec<(u32, u64)>,
    computer: Computer,
}

impl ServiceWork {
    /// Answers the calls of agents and does what the interface asks for.
    pub fn tick(&mut self, s: &mut State, terminals: &mut Terminals, dir: &str, notify: &Notify) {
        let shown = terminals.visible();
        terminals.poll();
        // The panel closes with its last tab.
        if terminals.visible().is_none()
            && let Some(id) = shown
            && s.terminals.remove(&id)
        {
            s.focus(Focus::Composer)
        }
        self.computer.tick(s);
        self.computer
            .let_browsers(s.settings.prefs.computer_browsers);
        self.reads.retain(|(_, _, call)| !call.gone());
        self.asks.retain(|ask| {
            let gone = ask.call.gone();
            if gone {
                s.stage.hear(ask.seat, Event::Withdrawn(ask.id.clone()))
            }
            !gone
        });
        while let Some((seat, mode, action, call)) =
            s.stage.services.as_mut().and_then(|t| t.next_call())
        {
            self.accept(s, terminals, (dir, notify), (seat, mode), action, call)
        }
        for (from, act, call, found) in self.computer.sought() {
            if !s.stage.live.contains(&from.0) {
                call.reply("This turn is over.", true);
                continue;
            }
            let found = found.and_then(|(app, reach)| {
                let ask = self.computer.approval(from.0, &app, reach)?;
                Ok((app, ask))
            });
            match found {
                Ok((_, Some(ask))) => self.ask(s, from, ask, ServiceAction::Computer(act), call),
                Ok((app, None)) => self.computer.run(from.0, app, act, call, notify),
                Err(why) => call.reply(&why, true),
            }
        }
        for (id, answer) in take(&mut s.stage.service_answers) {
            let Some(at) = self.asks.iter().position(|ask| ask.id == id) else {
                continue;
            };
            let Asked {
                seat,
                mode,
                action,
                settings: shown,
                detail,
                call,
                ..
            } = self.asks.remove(at);
            let same = self.question(s, (seat, mode), &action) == detail;
            match (answer, action) {
                (None, _) => call.reply("The user declined this.", true),
                (Some(_), ServiceAction::Start(command)) => {
                    self.launch(s, terminals, notify, seat.thread, command, call)
                }
                (Some(_), ServiceAction::ChangeSettings(change)) => match propose(s, &change) {
                    Ok((settings, _))
                        if same && still_fits(&shown, &s.settings, &change) =>
                    {
                        adopt(s, &settings);
                        s.save_settings = true;
                        call.reply("The settings were changed.", false)
                    }
                    Ok(_) => call.reply(
                        "Nothing was changed. The settings changed while the user was asked, so read them and ask again.",
                        true,
                    ),
                    Err(why) => call.reply(&why, true),
                },
                (Some(_), ServiceAction::App(action)) => {
                    match app_tool::approval(s, seat, mode, &action) {
                        Ok(Some(_)) if same => {
                            app_tool::run(s, dir, notify, (seat, mode), action, call)
                        }
                        Ok(_) => call.reply(
                            "Nothing was done. The thread changed while the user was asked, so ask again.",
                            true,
                        ),
                        Err(why) => call.reply(&why, true),
                    }
                }
                (Some(_), ServiceAction::Computer(act)) => {
                    let id = detail.as_deref().and_then(|detail| detail.lines().last());
                    self.computer.allow(seat, id.unwrap_or_default());
                    self.computer.seek((seat, mode), act, call, notify)
                }
                (Some(text), _) => call.reply(&text, false),
            }
        }
        // The end of a turn takes its requests away.
        let open = &s.stage.questions;
        let over = |ask: &mut Asked| !open.iter().any(|q| q.ask.id == ask.id);
        for ask in self.asks.extract_if(.., over) {
            ask.call.reply("This turn is over.", true)
        }
        // The copies are removed when the workflow ends.
        let threads = &s.stage.threads;
        let gone = |&mut (_, thread): &mut (u32, u64)| {
            let thread = threads.iter().find(|t| t.id == thread);
            thread.is_none_or(|t| t.lanes.copies.is_empty() || t.unmerged())
        };
        for (id, _) in self.copied.extract_if(.., gone) {
            terminals.stop_service(id)
        }
        for id in take(&mut s.service_stops) {
            terminals.stop_service(id)
        }
        for (thread, command) in take(&mut s.project.runs) {
            self.run(s, terminals, thread, command)
        }
        if let Some(id) = s.service_shown.take() {
            terminals.select_service(id)
        }
        self.answer(terminals);
        if let Some(why) = terminals.failure.take() {
            s.notice = why
        }
        s.shells = terminals.shells();
        let rows = terminals.services();
        if s.services != rows {
            s.services = rows;
            notify()
        }
    }

    fn accept(
        &mut self,
        s: &mut State,
        terminals: &mut Terminals,
        (dir, notify): (&str, &Notify),
        (seat, mode): (Seat, Mode),
        action: ServiceAction,
        call: ServiceCall,
    ) {
        let rows = agent_services(terminals.services(), seat.thread);
        let known = |id| rows.iter().any(|row| row.id == id);
        match action {
            ServiceAction::Start(command) if mode == Mode::Bypass => {
                self.launch(s, terminals, notify, seat.thread, command, call)
            }
            ServiceAction::Start(command) => {
                let at = s.stage.find(seat.thread);
                let mut detail = command.clone();
                if at.is_none_or(|at| s.stage.threads[at].folder != call.folder) {
                    detail.push_str(&format!(
                        "\n\n{}",
                        t!("In {folder}", folder = shown_folder(&call.folder))
                    ))
                }
                let ask = Ask {
                    tool: mark!("Background service").into(),
                    detail,
                    ..Ask::default()
                };
                self.ask(s, (seat, mode), ask, ServiceAction::Start(command), call)
            }
            ServiceAction::Ask(question) => {
                let ask = Ask {
                    tool: t!("Question").into(),
                    questions: vec![*question.clone()],
                    ..Ask::default()
                };
                self.ask(s, (seat, mode), ask, ServiceAction::Ask(question), call)
            }
            ServiceAction::ReadSettings(topic) => {
                let at = s.stage.find(seat.thread);
                let folder = at.map_or("", |at| &s.stage.threads[at].folder);
                let data = &s.page.data;
                let text = explain_settings(&topic, &s.settings, &s.stage.offers, folder, data);
                call.reply(&text, false)
            }
            ServiceAction::ChangeSettings(change) if change.get(LANGUAGES).is_some() => {
                change_language(s, notify, seat.thread, &change, call)
            }
            ServiceAction::ChangeSettings(change) => match propose(s, &change) {
                Ok((_, text)) if text.is_empty() => {
                    call.reply("These settings already have these values.", false)
                }
                Ok((settings, _)) if only_language(&change) => {
                    adopt(s, &settings);
                    s.save_settings = true;
                    call.reply("The settings were changed.", false)
                }
                Ok((_, detail)) => {
                    let ask = change_ask(detail);
                    let action = ServiceAction::ChangeSettings(change);
                    self.ask(s, (seat, mode), ask, action, call)
                }
                Err(why) => call.reply(&why, true),
            },
            ServiceAction::App(action) => match app_tool::approval(s, seat, mode, &action) {
                Ok(Some(ask)) => self.ask(s, (seat, mode), ask, ServiceAction::App(action), call),
                Ok(None) => app_tool::run(s, dir, notify, (seat, mode), action, call),
                Err(why) => call.reply(&why, true),
            },
            ServiceAction::Computer(act) => self.computer.seek((seat, mode), act, call, notify),
            ServiceAction::Output(None) => {
                let list: Vec<_> = rows
                    .iter()
                    .map(|row| format!("{} {}", status(row), row.command))
                    .collect();
                if list.is_empty() {
                    call.reply("No services.", false)
                } else {
                    call.reply(&list.join("\n"), false)
                }
            }
            ServiceAction::Output(Some(id)) if known(id) => {
                self.reads.push((id, Instant::now(), call))
            }
            ServiceAction::Stop(id) if known(id) => {
                terminals.stop_service(id);
                call.reply(&format!("Service {id} was stopped."), false)
            }
            ServiceAction::Output(Some(id)) | ServiceAction::Stop(id) => {
                call.reply(&format!("There is no service {id}."), true)
            }
        }
    }

    /// What the user has to know about an action now, in English.
    fn question(
        &self,
        s: &State,
        (seat, mode): (Seat, Mode),
        action: &ServiceAction,
    ) -> Option<String> {
        nimbeam_locale::in_english(|| match action {
            ServiceAction::ChangeSettings(change) => Some(propose(s, change).ok()?.1),
            ServiceAction::App(action) => {
                Some(app_tool::approval(s, seat, mode, action).ok()??.detail)
            }
            _ => None,
        })
    }

    fn ask(
        &mut self,
        s: &mut State,
        (seat, mode): (Seat, Mode),
        ask: Ask,
        action: ServiceAction,
        call: ServiceCall,
    ) {
        let detail = match action {
            ServiceAction::Computer(_) => Some(ask.detail.clone()),
            _ => self.question(s, (seat, mode), &action),
        };
        self.asked += 1;
        let id = format!("service {}", self.asked);
        let ask = Ask {
            id: id.clone(),
            service: true,
            ..ask
        };
        self.asks.push(Asked {
            id,
            seat,
            mode,
            action,
            settings: s.settings.clone(),
            detail,
            call,
        });
        s.stage.hear(seat, Event::Ask(ask))
    }

    /// Runs a command of the user, or shows the tab in which it still runs.
    fn run(
        &mut self,
        s: &State,
        terminals: &mut Terminals,
        thread: u64,
        ProjectCommand { name, command }: ProjectCommand,
    ) {
        let Some(at) = s.stage.find(thread) else {
            return;
        };
        let mut rows = terminals.services().into_iter();
        if let Some(row) = rows.find(|row| row.runs(thread, &command) && row.end.is_none()) {
            return terminals.select_service(row.id);
        }
        self.started += 1;
        let service = Service {
            id: self.started,
            title: Some(if name.is_empty() {
                command.clone()
            } else {
                name
            }),
            command,
        };
        let folder = s.stage.threads[at].folder.clone().into();
        terminals.start_service(thread, folder, service)
    }

    fn launch(
        &mut self,
        s: &State,
        terminals: &mut Terminals,
        notify: &Notify,
        thread: u64,
        command: String,
        call: ServiceCall,
    ) {
        let Some(at) = s.stage.find(thread) else {
            return call.reply("The conversation is closed.", true);
        };
        let folder = call.folder.clone();
        if !is_remote(&folder) && !Path::new(&folder).is_dir() {
            let text = format!("Nothing was started. The folder {folder} no longer exists.");
            return call.reply(&text, true);
        }
        self.started += 1;
        let id = self.started;
        if folder != s.stage.threads[at].folder {
            self.copied.push((id, thread))
        }
        terminals.start_service(
            thread,
            folder.into(),
            Service {
                id,
                command,
                title: None,
            },
        );
        self.reads.push((id, Instant::now() + START_WAIT, call));
        let notify = notify.clone();
        let _ = std::thread::Builder::new().spawn(move || {
            std::thread::sleep(START_WAIT);
            notify()
        });
    }

    fn answer(&mut self, terminals: &mut Terminals) {
        let rows = terminals.services();
        let now = Instant::now();
        let mut ready: Vec<(u32, String, bool)> = vec![];
        for &(id, due, _) in &self.reads {
            if ready.iter().any(|r| r.0 == id) {
                continue;
            }
            let Some(row) = rows.iter().find(|row| row.id == id) else {
                let why = terminals.failure.as_deref().or(terminals.error.as_deref());
                let why = why.unwrap_or("It was stopped.");
                ready.push((id, format!("Service {id} is not running. {why}"), true));
                continue;
            };
            if row.end == Some(TabEnd::Disconnected) {
                ready.push((id, status(row), true))
            } else if (now >= due || row.end.is_some())
                && let Some(text) = terminals.service_output(id)
            {
                ready.push((id, format!("{}\n\n{text}", status(row)), false))
            }
        }
        for (id, text, error) in ready {
            for (_, _, call) in self.reads.extract_if(.., |read| read.0 == id) {
                call.reply(&text, error)
            }
        }
    }
}

fn change_ask(detail: String) -> Ask {
    Ask {
        tool: mark!("Change settings").into(),
        detail,
        lasting: true,
        ..Ask::default()
    }
}

/// Whether a change only chooses the language of the interface.
fn only_language(change: &serde_json::Value) -> bool {
    let fields = |value: &serde_json::Value| value.as_object().map_or(0, |rows| rows.len());
    let prefs = &change["prefs"];
    fields(change) == 1 && fields(prefs) == 1 && prefs.get("language").is_some()
}

/// The settings after a change of an agent, with the text the user approves.
fn propose(s: &State, change: &serde_json::Value) -> Result<(Settings, String), String> {
    if !s.page.config.problem.is_empty() {
        return Err(format!(
            "Nothing was changed. The user first has to repair the file. {}",
            s.page.config.problem
        ));
    }
    let (mut settings, text) = propose_settings(&s.settings, change)?;
    let id = &mut settings.prefs.language;
    if *id != s.settings.prefs.language && !id.is_empty() {
        *id = known_id(&s.page.data, id);
        read_language(&s.page.data, id).map_err(|_| {
            format!(
                "Nothing was changed: there is no language {id}. Make it under languages first."
            )
        })?;
    }
    let known = unknown_names(s, &s.settings.appearance);
    let mut unknown = unknown_names(s, &settings.appearance);
    unknown.retain(|name| !known.contains(name));
    if unknown.is_empty() {
        Ok((settings, text))
    } else {
        Err(format!(
            "Nothing was changed: unknown theme or color, or no valid color value: {}.",
            unknown.join(", ")
        ))
    }
}

/// The services an agent may list, read and stop. Commands of the user are not among them.
fn agent_services(mut rows: Vec<ServiceRow>, thread: u64) -> Vec<ServiceRow> {
    rows.retain(|row| row.thread == thread && row.title.is_none());
    rows
}

fn status(row: &ServiceRow) -> String {
    let id = row.id;
    match row.end {
        None => format!("Service {id} is running."),
        Some(TabEnd::Exited(code)) => format!("Service {id} ended with code {code}."),
        Some(TabEnd::Disconnected) => format!("Service {id} was disconnected."),
    }
}

#[cfg(test)]
#[test]
fn an_agent_cannot_reach_a_command_the_user_started() {
    let row = |id, title: Option<&str>| ServiceRow {
        thread: 5,
        id,
        command: "npm run dev".into(),
        title: title.map(str::to_owned),
        end: None,
    };
    let rows = agent_services(vec![row(1, Some("Dev server")), row(2, None)], 5);
    assert_eq!(rows, [row(2, None)]);
}
