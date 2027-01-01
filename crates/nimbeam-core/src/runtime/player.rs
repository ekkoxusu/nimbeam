use crate::*;
use nimbeam_locale::t;
use std::sync::atomic::{AtomicU64, Ordering};

/// A running agent process and its pending input.
pub struct Player {
    pub seat: Seat,
    pub(crate) job: Job,
    pub encoding: Option<std::thread::ThreadId>,
    pub(super) child: super::process::Process,
    pub(crate) outgoing: Vec<u8>,
    pub(crate) errors: Vec<u8>,
    pub(crate) finished: bool,
    pub(crate) failed: bool,
    pub(crate) context_until: u64,
    closing: Option<u64>,
    opening: bool,
    /// The folder of the thread. The job of an agent on a host has the path there.
    folder: String,
    /// Describes the command of a process on this computer.
    key: String,
    _files: Vec<RunFile>,
}

/// How long a process without a turn stays.
const REST_NS: u64 = 120_000_000_000;

/// An agent process that has finished a turn and waits for the next one.
pub struct Resting {
    child: Process,
    key: String,
    hello: serde_json::Value,
    pub(super) until: u64,
    leaving: bool,
}

impl Resting {
    fn awake(&mut self) -> bool {
        while self.child.receive().is_some() {}
        !self.leaving && !self.child.eof && !self.child.exited
    }

    fn leave(&mut self, now_ns: u64, wake: &Wake) {
        if !self.leaving {
            self.leaving = true;
            self.child.close_stdin();
            self.until = now_ns.saturating_add(wake.close_ns)
        }
    }

    /// Lets the process end when its time is over. Returns whether it is still there.
    pub(super) fn stay(&mut self, now_ns: u64, wake: &Wake) -> bool {
        let awake = self.awake();
        if self.child.exited || self.leaving && now_ns >= self.until {
            return false;
        }
        if !awake || now_ns >= self.until {
            self.leave(now_ns, wake)
        }
        true
    }
}

/// Keeps the process of a finished run for the next one. The others leave.
pub(super) fn rest(p: Player, resting: &mut Vec<Resting>, now_ns: u64, wake: &Wake) {
    if !p.can_rest() {
        return;
    }
    resting.iter_mut().for_each(|r| r.leave(now_ns, wake));
    resting.push(Resting {
        child: p.child,
        key: p.key,
        hello: p.job.hello,
        until: now_ns.saturating_add(REST_NS),
        leaving: false,
    });
    // The next pass sets the alarm for the end of the rest.
    wake.request()
}

fn command_key(cmd: &std::process::Command) -> String {
    let args: Vec<_> = cmd.get_args().collect();
    let variables: Vec<_> = cmd.get_envs().collect();
    let (program, folder) = (cmd.get_program(), cmd.get_current_dir());
    format!("{program:?} {args:?} {folder:?} {variables:?}")
}

fn in_copy(folder: &str) -> bool {
    let copies = std::fs::canonicalize(format!("{}/worktrees", data_dir()));
    let folder = std::fs::canonicalize(folder);
    copies.is_ok_and(|copies| folder.is_ok_and(|folder| folder.starts_with(copies)))
}

/// A private file that an agent reads. It goes when the run ends.
pub(crate) struct RunFile(String);

impl RunFile {
    pub fn new(text: &str) -> io::Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::path::absolute(data_dir())?.join("runs");
        std::fs::create_dir_all(&dir)?;
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = dir.join(format!("{}-{n}", std::process::id()));
        let file = Self(path.to_string_lossy().into_owned());
        write_whole(&file.0, text)?;
        Ok(file)
    }

    pub fn path(&self) -> &str {
        &self.0
    }
}

impl Drop for RunFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// The most output one agent may deliver between two frames.
pub(crate) const TURN_BYTES: u64 = 1048576;

use super::{
    keys::start_with_key,
    process::{CAPTURE_BYTES, Message, Output, Process},
    usage::{read_after_turn, session_cost},
};
use std::io;

pub(super) fn start(
    mut job: Job,
    usage: &Usage,
    resting: &mut Vec<Resting>,
    wake: &Wake,
) -> io::Result<Player> {
    let seat = job.seat;
    let profile = seat.agent.profile();
    let mut variables = run_variables(&job);
    if seat.agent == Agent::Claude {
        // The process ends with the turn, and background work would end with it.
        variables.push(("CLAUDE_CODE_DISABLE_BACKGROUND_TASKS".into(), "1".into()));
        let previews = "CLAUDE_CODE_QUESTION_PREVIEW_FORMAT";
        variables.push((previews.into(), "markdown".into()));
        if let Some(most) = job.subagents.filter(|&n| n > 0) {
            let limit = "CLAUDE_CODE_MAX_CONCURRENT_SUBAGENTS";
            variables.push((limit.into(), most.to_string()))
        }
        if remote::variable(&job.folder, "BASH_MAX_TIMEOUT_MS").is_none() {
            variables.push(("BASH_MAX_TIMEOUT_MS".into(), "7200000".into()));
        }
    }
    if let Some(link) = &job.services
        && matches!(seat.agent, Agent::Claude | Agent::Pi)
    {
        variables.push((crate::services::SERVICE_VAR.into(), link.address.clone()));
    }
    let folder = job.folder.clone();
    job.folder = remote::own_path(&folder).into_owned();
    let far = remote::is_remote(&folder);
    let mut args = (profile.arguments)(job.clone());
    if far {
        if seat.account != 0 {
            return Err(io::Error::other(t!(
                "only the first account works on a host"
            )));
        }
        let run = remote::AgentRun {
            agent: seat.agent,
            custom: custom_agent(seat.agent),
            folder: job.folder.clone(),
            args,
            files: run_files(&job)
                .into_iter()
                .map(|(option, text)| (option.into(), text))
                .collect(),
            variables,
        };
        let child = Process::held(&folder, run, wake)?;
        return play(job, folder, child, Vec::new(), String::new(), None);
    }
    if seat.agent == Agent::Pi {
        args.extend(["--extension".into(), crate::agents::pi::pi_extension()?])
    }
    let mut files = Vec::new();
    for (option, text) in run_files(&job) {
        let file = RunFile::new(&text)?;
        args.extend([option.into(), file.0.clone()]);
        files.push(file)
    }
    let mut key = String::new();
    let mut again = None;
    let child = if seat.agent == Agent::DeepSeek && !usage.deepseek.value().is_empty() {
        let cmd = command(profile.program, args, &job.folder, true)?;
        start_with_key(cmd, DEEPSEEK_VARIABLE, usage.deepseek.value(), wake)?
    } else if seat.agent == Agent::OpenCode && !usage.go_key.value().is_empty() {
        // Keyed children must not enter the reusable ACP pool or its command fingerprint.
        #[cfg(windows)]
        check_folder(seat.agent, &job.folder)?;
        let mut cmd = member_command(seat.member(), args, &job.folder)?;
        cmd.envs(variables);
        start_with_key(cmd, GO_VARIABLE, usage.go_key.value(), wake)?
    } else {
        #[cfg(windows)]
        check_folder(seat.agent, &job.folder)?;
        let mut cmd = member_command(seat.member(), args, &job.folder)?;
        cmd.envs(variables);
        // A process that rests in a copy would keep its folder from being removed.
        if !in_copy(&job.folder) {
            key = command_key(&cmd)
        }
        let found = resting.iter_mut().position(|r| r.key == key && r.awake());
        if let Some(at) = found {
            again = acp_again(&resting[at].hello, &mut job);
        }
        match found {
            Some(at) if again.is_some() => resting.remove(at).child,
            _ => Process::spawn(cmd, true, Output::Lines(CAPTURE_BYTES), true, &[], wake)?,
        }
    };
    play(job, folder, child, files, key, again)
}

/// Sends the first input to a started agent. `again` is the input for one that has rested.
fn play(
    job: Job,
    folder: String,
    mut child: Process,
    files: Vec<RunFile>,
    key: String,
    again: Option<String>,
) -> io::Result<Player> {
    let seat = job.seat;
    let line = again.unwrap_or_else(|| (seat.agent.profile().opening)(job.clone()));
    let opening = !line.is_empty();
    if !child.write(line.into_bytes()) {
        return Err(io::ErrorKind::BrokenPipe.into());
    }
    Ok(Player {
        seat,
        job,
        encoding: None,
        child,
        outgoing: Vec::new(),
        errors: Vec::new(),
        finished: false,
        failed: false,
        context_until: 0,
        closing: None,
        opening,
        folder,
        key,
        _files: files,
    })
}

impl Player {
    pub fn next_due(&self) -> Option<u64> {
        if self.context_until > 0 {
            Some(self.context_until)
        } else {
            self.closing
        }
    }

    /// Whether the agent goes on without a connection to its host.
    pub fn is_parted(&self) -> bool {
        self.child.is_parted()
    }

    /// Whether the process can take another turn.
    fn can_rest(&self) -> bool {
        self.seat.agent == Agent::Antigravity
            && self.finished
            && !self.failed
            && self.closing.is_none()
            && !self.key.is_empty()
            && !self.job.hello.is_null()
            && !self.child.eof
            && self.outgoing.is_empty()
    }

    pub(super) fn close(&mut self, now_ns: u64, wake: &Wake) {
        self.child.close_stdin();
        self.closing
            .get_or_insert(now_ns.saturating_add(wake.close_ns));
    }
}

pub(super) fn listen(p: &mut Player, g: &mut Stage, now_ns: u64, wake: &Wake) -> bool {
    let preparing = p.job.preparing.is_some();
    let mut bytes = 0;
    let mut events = Vec::new();
    while let Some(msg) = p.child.receive() {
        match msg {
            Message::Out(data) => {
                bytes += data.0.len();
                for line in data.0.split_inclusive(|&b| b == b'\n') {
                    let line = std::str::from_utf8(line).unwrap_or_default();
                    let line = line.strip_suffix('\n').unwrap_or(line);
                    if decode_line(&mut p.job, line, &mut events) && !p.finished {
                        g.heard_ns.insert(p.seat.thread, now_ns);
                    }
                    if std::mem::take(&mut p.job.handed) {
                        g.handed.insert(p.seat);
                    }
                    for event in events.drain(..) {
                        handle(p, g, event, now_ns, wake);
                    }
                }
            }
            Message::Error(data) => {
                bytes += data.0.len();
                let remaining = (TURN_BYTES as usize).saturating_sub(p.errors.len());
                p.errors
                    .extend_from_slice(&data.0[..remaining.min(data.0.len())]);
            }
            Message::Written(Err(_)) if p.context_until > 0 => p.close(now_ns, wake),
            Message::Written(Err(err)) if p.opening => {
                if !p.job.fork {
                    start_fault(g, p.seat, &err);
                }
                p.failed = true;
                return true;
            }
            Message::Written(Err(_)) => {
                unreachable_agent(p, g);
                p.close(now_ns, wake);
            }
            Message::Written(Ok(())) => p.opening = false,
            Message::Eof => p.close(now_ns, wake),
            Message::Exit(_) => {
                p.closing
                    .get_or_insert(now_ns.saturating_add(wake.close_ns));
            }
            Message::Failed => return true,
            _ => {}
        }
        if bytes >= TURN_BYTES as usize {
            p.child.more();
            break;
        }
    }
    if p.can_rest() || p.child.eof && p.child.error_eof && p.child.exited && !p.opening {
        return true;
    }
    if !p.child.eof && !p.finished && !p.failed {
        if !p.child.partial() && bytes < TURN_BYTES as usize {
            let line = steering_line(g, &mut p.job);
            if !line.is_empty() {
                say(p, &line, g);
            }
        }
        flush_input(p, g);
    }
    if p.job.preparing.is_some() && !preparing && !p.finished && !p.failed {
        wake.request();
    }
    false
}

fn handle(p: &mut Player, g: &mut Stage, event: Event, now_ns: u64, wake: &Wake) {
    if p.job.fork || p.job.lost {
        // Without a session, a failure only means that the turn starts again in a new one.
        match event {
            Event::Session(_) => p.job.fork = false,
            Event::Fault(_) => {
                p.failed = true;
                return;
            }
            Event::Finished => {
                p.finished = true;
                p.close(now_ns, wake);
                return;
            }
            _ => {}
        }
    }
    match event {
        Event::Waiting(_) | Event::Plan(_) if p.finished => return,
        // The agent took the prompt after its last answer, so the prompt stays in the queue.
        Event::Steering(_) if p.finished && p.seat.agent == Agent::Claude => return,
        Event::Finished if !p.finished && !p.failed && g.prompts.answers_later(p.seat) => return,
        Event::Finished => {
            if p.seat.part.is_none() {
                turn_finished(g, p.seat.thread)
            }
            close_turn(p, g);
            if !p.child.eof && p.outgoing.is_empty() && read_after_turn(p, &mut g.usage, now_ns) {
                return;
            }
            p.finished = true;
            if !p.can_rest() {
                p.close(now_ns, wake)
            }
        }
        Event::Fault(_) => p.failed = true,
        Event::Send(line) => {
            if p.context_until > 0 {
                session_cost(p, &mut g.usage, line)
            } else {
                say(p, &line, g)
            }
            return;
        }
        _ => {}
    }
    g.hear(p.seat, event);
}

fn close_turn(p: &Player, g: &mut Stage) {
    if let Some(k) = g.prompts.active(p.seat.thread) {
        g.prompts.turns[k].closed = true
    }
}

pub(super) fn deliver(p: &mut Player, deliveries: &[Delivery], g: &mut Stage, now_ns: u64) {
    for d in deliveries {
        if d.seat == p.seat {
            g.heard_ns.insert(p.seat.thread, now_ns);
            say(p, &d.line, g);
        }
    }
}

fn say(p: &mut Player, line: &str, g: &mut Stage) {
    if p.outgoing.len().saturating_add(line.len()) > CAPTURE_BYTES {
        unreachable_agent(p, g);
        return;
    }
    if p.failed && p.closing.is_some() {
        return;
    }
    p.outgoing.extend_from_slice(line.as_bytes());
    flush_input(p, g);
}

fn flush_input(p: &mut Player, g: &mut Stage) {
    if p.outgoing.is_empty() || p.child.writing() {
        return;
    }
    if !p.child.write(std::mem::take(&mut p.outgoing)) {
        unreachable_agent(p, g)
    }
}

fn unreachable_agent(p: &mut Player, g: &mut Stage) {
    p.failed = true;
    close_turn(p, g);
    if p.job.fork {
        return;
    }
    g.hear(
        p.seat,
        Event::Fault(t!(
            "{agent} could not be reached.",
            agent = p.seat.agent.label()
        )),
    );
}

pub(super) fn start_fault(g: &mut Stage, seat: Seat, err: &io::Error) {
    let agent = seat.agent;
    let far = g
        .find(seat.thread)
        .is_some_and(|i| remote::is_remote(&g.threads[i].folder));
    let path = locate(agent.program())
        .filter(|_| !far)
        .unwrap_or_else(|| agent.program().into());
    let detail = err.to_string();
    let detail = detail
        .split_once(" (os error ")
        .map_or(detail.as_str(), |(s, _)| s);
    g.hear(
        seat,
        Event::Fault(t!(
            "{agent} could not start: {path}: {detail}",
            agent = agent.label(),
            path,
            detail
        )),
    );
}

pub(super) fn finish(p: Player, g: &mut Stage, wake: &Wake) {
    let seat = p.seat;
    if p.job.fork || p.job.lost || lost_session(&p) {
        return start_again(p, g);
    }
    let ok = p.finished && !p.failed;
    if !ok && !p.failed {
        let detail = String::from_utf8_lossy(&p.errors);
        let detail = detail.trim();
        g.hear(
            seat,
            Event::Fault(if detail.is_empty() {
                t!(
                    "{agent} ended without an answer.",
                    agent = seat.agent.label()
                )
            } else {
                detail.into()
            }),
        );
    }
    rest(p, &mut g.resting, g.now_ns, wake);
    g.ended(seat, if ok { Outcome::Done } else { Outcome::Failed });
}

/// Whether the agent ended because it no longer has the session.
fn lost_session(p: &Player) -> bool {
    let text = match p.seat.agent {
        Agent::Claude => "No conversation found with session ID: ",
        Agent::Pi => "No session found matching '",
        _ => return false,
    };
    !p.finished
        && !p.failed
        && !p.job.fresh_prompt.is_empty()
        && String::from_utf8_lossy(&p.errors).contains(&format!("{text}{}", p.job.session))
}

/// Sends the turn of a refused fork or a lost session to a new session, with the history as text.
fn start_again(p: Player, g: &mut Stage) {
    let Player {
        seat,
        mut job,
        folder,
        ..
    } = p;
    job.folder = folder;
    g.live.retain(|&s| s != seat);
    if let Some(i) = g.find(seat.thread)
        && seat.part.is_none()
    {
        g.threads[i].fork = None
    }
    job.fork = false;
    job.lost = false;
    job.session.clear();
    job.prompt = std::mem::take(&mut job.fresh_prompt);
    g.jobs.push(job)
}

pub fn quit(p: Player) {
    drop(p)
}
