//! 辅助进程的事件循环：等 stdin（主程序的消息）、每个终端的伪终端和子进程退出，处理消息后发帧。
//!
//! Unix 上一个 `poll` 等全部描述符，不开线程；Windows 上由后台线程读 stdin 和输出、等进程退出，
//! 再有事情时唤醒循环（`conpty.rs`）。没有待处理的事情时一直阻塞，不占用 CPU。
//!
//! 发帧按额度：伪终端的输出随到随解析，只有主程序给了额度、屏幕又变了的终端才发一帧，中间状态
//! 直接跳过。

#[cfg(unix)]
mod pty;
#[cfg(windows)]
#[path = "helper/conpty.rs"]
mod pty;

use std::collections::BTreeMap;
use std::io::{self, Write};
#[cfg(unix)]
use std::os::fd::{AsRawFd, OwnedFd};
use std::time::{Duration, Instant};

use pty::{Command, Pty};
use winc_pty::Terminal;
use winc_pty::protocol::{
    Decoder, Event, FromHelper, Line, MAGIC, Message, Size, StartFailure, Theme, ToHelper, VERSION,
};

/// 单次读取伪终端输出的缓冲大小（字节）。
const READ_CHUNK: usize = 64 << 10;
/// 每轮循环里一个终端最多读的字节数（字节）。
const READ_BUDGET: usize = 1 << 20;
/// 每轮循环里没有帧额度的终端最多读的字节数（字节）。
#[cfg(unix)]
const BACKGROUND_BUDGET: usize = 8 << 10;
/// 待写进伪终端的字节上限（字节），16 MiB。
const MAX_PENDING_INPUT: usize = 16 << 20;
/// 一条历史回答里行的总字节上限（字节），超过就分几条发。
const HISTORY_CHUNK: usize = 8 << 20;
/// 同步输出（模式 2026）最多等待的时长。
const SYNC_TIMEOUT: Duration = Duration::from_millis(150);
/// 关掉终端后等进程组自己退出的时间，过了就发 SIGKILL。
const HANGUP_GRACE: Duration = Duration::from_millis(500);
/// 关掉的终端里 shell 已经回收、前台作业还在时，检查前台作业是否退出的间隔。
const JOB_POLL: Duration = Duration::from_millis(50);
/// 主程序退出后等待终端全部退出的最长时间（毫秒）。
const FINISH_WAIT: Duration = Duration::from_millis(2 * HANGUP_GRACE.as_millis() as u64);
/// 前台进程名的最短查询间隔：发帧后最多按该间隔查询一次。
const PROCESS_INTERVAL: Duration = Duration::from_millis(300);
/// 收到输入后继续按 [`PROCESS_INTERVAL`] 查询前台进程的时长。
const PROCESS_GRACE: Duration = Duration::from_secs(2);

struct Tab {
    term: Terminal,
    pty: Option<Pty>,
    input: PendingInput,
    credit: bool,
    pasting: Option<bool>,
    eof: bool,
    unfed: Vec<u8>,
    exit: Option<(i32, Option<u8>)>,
    sync_since: Option<Instant>,
    process: Option<(pty::Pid, String)>,
    process_checked: Option<Instant>,
    process_due: bool,
    process_recheck: bool,
    process_until: Option<Instant>,
    entered: Option<Instant>,
    busy: bool,
    stopping: Option<(Option<pty::Pid>, Instant)>,
}

impl Tab {
    fn new(term: Terminal, pty: Pty) -> Tab {
        Tab {
            term,
            pty: Some(pty),
            input: PendingInput::default(),
            credit: true,
            pasting: None,
            eof: false,
            unfed: Vec::new(),
            exit: None,
            sync_since: None,
            process: None,
            process_checked: None,
            process_due: false,
            process_recheck: false,
            process_until: None,
            entered: None,
            busy: false,
            stopping: None,
        }
    }

    fn running(&self) -> bool {
        self.pty.is_some()
    }

    fn exited(&mut self) {
        self.term.process_exited();
        self.input.clear();
    }
}

struct Closing {
    pty: Pty,
    job: Option<pty::Pid>,
    reaped: bool,
    kill_at: Option<Instant>,
}

struct Helper {
    tabs: BTreeMap<u16, Tab>,
    closing: Vec<Closing>,
    decoder: Decoder,
    out: Vec<u8>,
    theme: Option<Theme>,
    spawned: bool,
    #[cfg(unix)]
    children: OwnedFd,
    buf: Vec<u8>,
}

/// 运行到主程序关闭 stdin（或者最后一个终端关掉）为止。
pub fn run() -> io::Result<()> {
    #[cfg(unix)]
    pty::close_inherited_on_exec();
    let mut helper = Helper {
        tabs: BTreeMap::new(),
        closing: Vec::new(),
        decoder: Decoder::default(),
        out: Vec::new(),
        theme: None,
        spawned: false,
        #[cfg(unix)]
        children: pty::child_signals()?,
        buf: vec![0; READ_CHUNK],
    };
    #[cfg(windows)]
    {
        pty::restore_ctrl_c();
        pty::read_stdin_in_background();
    }
    helper.send(&FromHelper::Hello {
        magic: MAGIC,
        version: VERSION,
        build: env!("CARGO_PKG_VERSION").into(),
    });
    helper.flush()?;

    let result = loop {
        match helper.turn() {
            Ok(true) => {}
            Ok(false) => break Ok(()),
            Err(error) => break Err(error),
        }
    };
    helper.finish();
    result
}

impl Helper {
    fn close(&mut self, pty: pty::Pty) {
        let job = pty.foreground_group();
        #[cfg(windows)]
        pty.abandon_output();
        pty.hang_up();
        if let Some(job) = job {
            pty::hang_up_job(job);
        }
        self.closing.push(Closing {
            pty,
            job,
            reaped: false,
            kill_at: Some(Instant::now() + HANGUP_GRACE),
        });
    }

    fn finish(&mut self) {
        let tabs = std::mem::take(&mut self.tabs);
        for pty in tabs.into_values().filter_map(|tab| tab.pty) {
            self.close(pty);
        }
        let deadline = Instant::now() + FINISH_WAIT;
        loop {
            self.settle_closing();
            self.kill_overdue();
            if self.closing.is_empty() || Instant::now() >= deadline {
                return;
            }
            std::thread::sleep(JOB_POLL);
        }
    }

    fn send(&mut self, message: &FromHelper) {
        message.encode(&mut self.out);
    }

    fn flush(&mut self) -> io::Result<()> {
        if !self.out.is_empty() {
            let mut stdout = io::stdout().lock();
            stdout.write_all(&self.out)?;
            stdout.flush()?;
            self.out.clear();
            self.out.shrink_to(winc_pty::protocol::IDLE_BUFFER);
        }
        Ok(())
    }

    #[cfg(windows)]
    fn turn(&mut self) -> io::Result<bool> {
        let timeout = self.timeout();
        pty::wait((timeout >= 0).then(|| Duration::from_millis(timeout as u64)));
        if pty::stdin_pending() && !self.read_messages()? {
            return Ok(false);
        }
        let mut ended = Vec::new();
        for (&id, tab) in &mut self.tabs {
            if !tab.eof {
                read_output(tab, &mut self.buf, READ_BUDGET);
                if tab.eof {
                    ended.push(id);
                }
            }
            if !tab.input.is_empty() {
                write_input(tab);
            }
        }
        self.reap();
        self.report_disconnected(ended);
        self.settle_closing();
        self.kill_overdue();
        self.send_frames();
        self.flush()?;
        let unread = |tab: &Tab| {
            let waiting = !tab.eof && tab.pty.as_ref().is_some_and(pty::Pty::has_output);
            waiting || !tab.unfed.is_empty()
        };
        if pty::stdin_pending() || self.tabs.values().any(unread) {
            pty::wake();
        }
        Ok(!(self.spawned && self.tabs.is_empty() && self.closing.is_empty()))
    }

    #[cfg(unix)]
    fn turn(&mut self) -> io::Result<bool> {
        let mut fds = vec![
            pollfd(0, libc::POLLIN),
            pollfd(self.children.as_raw_fd(), libc::POLLIN),
        ];
        let mut ids = Vec::new();
        for (&id, tab) in &self.tabs {
            let Some(pty) = &tab.pty else { continue };
            let mut events = 0;
            if !tab.eof {
                events |= libc::POLLIN;
            }
            if !tab.input.is_empty() {
                events |= libc::POLLOUT;
            }
            if events != 0 {
                fds.push(pollfd(pty.fd(), events));
                ids.push(id);
            }
        }
        pty::poll(&mut fds, self.timeout())?;

        if fds[0].revents != 0 && !self.read_messages()? {
            return Ok(false);
        }
        let children_exited = fds[1].revents != 0;
        if children_exited {
            pty::drain(fds[1].fd);
        }
        for (fd, id) in fds[2..].iter().zip(ids) {
            if let Some(tab) = self.tabs.get_mut(&id) {
                if fd.revents & libc::POLLOUT != 0 {
                    write_input(tab);
                }
                let readable = fd.revents & (libc::POLLIN | libc::POLLHUP | libc::POLLERR) != 0;
                if readable || !tab.unfed.is_empty() {
                    let budget = if tab.credit {
                        READ_BUDGET
                    } else {
                        BACKGROUND_BUDGET
                    };
                    read_output(tab, &mut self.buf, budget);
                }
            }
        }
        if children_exited {
            self.reap();
        }
        self.settle_closing();
        self.kill_overdue();
        self.send_frames();
        self.flush()?;

        Ok(!(self.spawned && self.tabs.is_empty() && self.closing.is_empty()))
    }

    fn timeout(&self) -> i32 {
        let now = Instant::now();
        let sync = self
            .tabs
            .values()
            .filter(|t| t.credit)
            .filter_map(|t| t.sync_since.map(|s| s + SYNC_TIMEOUT));
        let kills = self.closing.iter().filter_map(|c| c.kill_at);
        let stops = (self.tabs.values()).filter_map(|t| t.stopping.map(|(_, at)| at));
        let jobs = (self.closing.iter())
            .filter(|c| cfg!(unix) || c.reaped)
            .map(|_| now + JOB_POLL);
        let processes = (self.tabs.values())
            .filter(|t| t.process_due)
            .map(|t| t.process_checked.map_or(now, |at| at + PROCESS_INTERVAL));
        let unfed = (self.tabs.values().any(|t| !t.unfed.is_empty())).then_some(now);
        match sync
            .chain(unfed)
            .chain(kills)
            .chain(stops)
            .chain(jobs)
            .chain(processes)
            .min()
        {
            Some(at) => at.saturating_duration_since(now).as_millis().min(1000) as i32 + 1,
            None => -1,
        }
    }

    fn read_messages(&mut self) -> io::Result<bool> {
        let n = pty::read_stdin(&mut self.buf)?;
        if n == 0 {
            return Ok(false);
        }
        self.decoder.push(&self.buf[..n]);
        loop {
            match self.decoder.next_message::<ToHelper>() {
                Ok(Some(message)) => self.handle(message),
                Ok(None) => return Ok(true),
                Err(error) => {
                    eprintln!("terminal helper: {error}");
                    return Ok(false);
                }
            }
        }
    }

    fn handle(&mut self, message: ToHelper) {
        match message {
            ToHelper::Spawn {
                tab,
                program,
                args,
                login,
                cwd,
                env,
                scrollback,
                size,
                ..
            } => self.spawn(tab, program, args, login, &cwd, env, scrollback, size),
            ToHelper::Input { tab, bytes, rest } => {
                let Some(tab) = self.tabs.get_mut(&tab) else {
                    return;
                };
                let keep = admit(&mut tab.pasting, tab.input.len(), bytes.len(), rest);
                if keep && tab.running() && !tab.eof {
                    tab.input.extend(&bytes);
                    if bytes.contains(&b'\r') || bytes.contains(&b'\n') {
                        tab.entered.get_or_insert_with(Instant::now);
                    }
                    tab.process_until = Some(Instant::now() + PROCESS_GRACE);
                    tab.process_due = true;
                    write_input(tab);
                }
            }
            ToHelper::Resize { tab, size } => {
                if let Some(tab) = self.tabs.get_mut(&tab) {
                    resize(tab, size, &mut self.buf);
                }
            }
            ToHelper::Credit { tab } => {
                if let Some(tab) = self.tabs.get_mut(&tab) {
                    tab.credit = true;
                }
            }
            ToHelper::History {
                tab: id,
                id: request,
                start,
                end,
            } => self.send_lines(id, request, |term| term.history(start, end)),
            ToHelper::Output {
                tab: id,
                id: request,
                start,
                end,
            } => self.send_lines(id, request, |term| term.lines_between(start, end)),
            ToHelper::Clear { tab } => {
                if let Some(tab) = self.tabs.get_mut(&tab) {
                    tab.term.clear();
                }
            }
            ToHelper::Close { tab } => {
                if let Some(Tab { pty, .. }) = self.tabs.remove(&tab)
                    && let Some(pty) = pty
                {
                    self.close(pty);
                }
            }
            ToHelper::Stop { tab } => {
                if let Some(tab) = self.tabs.get_mut(&tab)
                    && let Some(pty) = &tab.pty
                    && tab.stopping.is_none()
                {
                    let job = pty.foreground_group();
                    #[cfg(windows)]
                    pty.stop_all();
                    pty.hang_up();
                    if let Some(job) = job {
                        pty::hang_up_job(job);
                    }
                    tab.stopping = Some((job, Instant::now() + HANGUP_GRACE));
                }
            }
            ToHelper::Theme(theme) => {
                self.theme = Some(theme);
                for tab in self.tabs.values_mut() {
                    tab.term.set_theme(Some(theme));
                }
            }
            ToHelper::Record { .. }
            | ToHelper::SpawnRemote { .. }
            | ToHelper::Remote { .. }
            | ToHelper::Keep { .. } => {}
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn(
        &mut self,
        id: u16,
        program: Option<Vec<u8>>,
        args: Vec<Vec<u8>>,
        login: bool,
        cwd: &[u8],
        env: Vec<(Vec<u8>, Vec<u8>)>,
        scrollback: u32,
        size: Size,
    ) {
        if self.refuse_duplicate(id) {
            return;
        }
        let env = environment(env);
        let program = program
            .filter(|p| !p.is_empty())
            .or_else(|| {
                lookup(&env, b"SHELL")
                    .filter(|s| !s.is_empty() && cfg!(unix))
                    .map(<[u8]>::to_vec)
            })
            .or_else(|| pty::user_shell(&env))
            .unwrap_or_else(|| pty::FALLBACK_SHELL.to_vec());
        let Some(path) = resolve(&program, &env) else {
            self.send(&FromHelper::Failed {
                tab: id,
                reason: StartFailure::NotFound,
                program: String::from_utf8_lossy(&program).into_owned(),
                error: String::new(),
            });
            return;
        };
        let name = program.rsplit(|&b| b == b'/').next().unwrap_or(&program);
        let argv0 = if login {
            [b"-", name].concat()
        } else {
            program.clone()
        };
        let cwd = if cwd.is_empty() {
            lookup(&env, pty::HOME).unwrap_or(b"/")
        } else {
            cwd
        };
        let command = Command {
            program: &path,
            argv0: &argv0,
            args: &args,
            cwd,
            env: &env,
            size,
        };
        match Pty::spawn(&command) {
            Ok(pty) => {
                let term = self.terminal(size, scrollback);
                self.tabs.insert(id, Tab::new(term, pty));
                self.spawned = true;
            }
            Err(error) => self.send(&FromHelper::Failed {
                tab: id,
                reason: StartFailure::Refused,
                program: String::from_utf8_lossy(&program).into_owned(),
                error: error.to_string(),
            }),
        }
    }

    fn refuse_duplicate(&mut self, id: u16) -> bool {
        let taken = self.tabs.contains_key(&id);
        if taken {
            self.send(&FromHelper::Failed {
                tab: id,
                reason: StartFailure::Refused,
                program: String::new(),
                error: format!("terminal {id} already exists"),
            });
        }
        taken
    }

    fn terminal(&self, size: Size, scrollback: u32) -> Terminal {
        let mut term = Terminal::new(
            usize::from(size.cols),
            usize::from(size.rows),
            scrollback as usize,
        );
        term.resize(size);
        term.set_theme(self.theme);
        term
    }

    fn reap(&mut self) {
        for tab in self.tabs.values_mut() {
            let Some(pty) = &tab.pty else { continue };
            let Some(exit) = pty.try_wait() else { continue };
            #[cfg(windows)]
            if !tab.eof {
                continue;
            }
            #[cfg(unix)]
            while !tab.eof && tab.unfed.len() < READ_BUDGET {
                let want = self.buf.len().min(READ_BUDGET - tab.unfed.len());
                match pty.read(&mut self.buf[..want]) {
                    Ok(0) => break,
                    Ok(n) => tab.unfed.extend_from_slice(&self.buf[..n]),
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                    Err(_) => break,
                }
            }
            tab.exit = Some(exit);
            tab.input.clear();
            pty.hang_up_group();
            if let Some(pty) = tab.pty.take()
                && let Some((job, at)) = tab.stopping.take()
            {
                self.closing.push(Closing {
                    pty,
                    job,
                    reaped: true,
                    kill_at: Some(at),
                });
            }
        }
    }

    #[cfg(windows)]
    fn report_disconnected(&mut self, ended: Vec<u16>) {
        for tab in ended {
            if self.tabs.get(&tab).is_some_and(|t| t.pty.is_some()) {
                self.send(&FromHelper::Disconnected { tab });
            }
        }
    }

    fn settle_closing(&mut self) {
        // A program cannot finish exiting while the terminal still holds its output.
        #[cfg(unix)]
        for closing in &self.closing {
            let mut left = READ_BUDGET;
            while let Ok(n @ 1..) = closing.pty.read(&mut self.buf) {
                left = left.saturating_sub(n);
                if left == 0 {
                    break;
                }
            }
        }
        self.closing.retain_mut(|closing| {
            closing.reaped = closing.reaped || closing.pty.try_wait().is_some();
            !closing.reaped
                || closing.job.is_some_and(pty::job_alive)
                || (closing.kill_at.is_some() && pty::job_alive(closing.pty.session()))
        });
    }

    fn kill_overdue(&mut self) {
        let now = Instant::now();
        for closing in &mut self.closing {
            if closing.kill_at.is_some_and(|at| now >= at) {
                closing.pty.kill(closing.reaped);
                if let Some(job) = closing.job {
                    pty::kill_job(job, Some(closing.pty.session()));
                }
                closing.kill_at = None;
            }
        }
        for tab in self.tabs.values_mut() {
            if let Some((job, at)) = tab.stopping
                && now >= at
            {
                if let Some(pty) = &tab.pty {
                    pty.kill(false);
                }
                if let Some(job) = job {
                    pty::kill_job(job, tab.pty.as_ref().map(pty::Pty::session));
                }
                tab.stopping = None;
            }
        }
    }

    fn send_lines(
        &mut self,
        id: u16,
        request: u32,
        read: impl FnOnce(&Terminal) -> (u64, Vec<Line>),
    ) {
        let Some(tab) = self.tabs.get(&id) else {
            return;
        };
        let (start, lines) = read(&tab.term);
        for (start, lines, more) in history_chunks(start, lines) {
            self.send(&FromHelper::History {
                tab: id,
                id: request,
                start,
                lines,
                more,
            });
        }
    }

    fn send_frames(&mut self) {
        let now = Instant::now();
        let mut messages = Vec::new();

        for (&id, tab) in &mut self.tabs {
            if let Some((code, signal)) = tab.exit {
                read_output(tab, &mut self.buf, READ_BUDGET);
                if tab.unfed.is_empty() {
                    tab.exit = None;
                    tab.exited();
                    messages.push(FromHelper::Exited {
                        tab: id,
                        code,
                        signal,
                    });
                }
            }
            for event in coalesce(tab.term.take_events()) {
                messages.push(FromHelper::Event { tab: id, event });
            }
            let responses = tab.term.take_responses();
            if !responses.is_empty()
                && tab.running()
                && tab.input.len() + responses.len() <= MAX_PENDING_INPUT
            {
                tab.input.extend(&responses);
                write_input(tab);
            }
            check_process(id, tab, now, &mut messages);

            if tab.term.syncing() {
                let since = *tab.sync_since.get_or_insert(now);
                if now < since + SYNC_TIMEOUT {
                    continue;
                }
                tab.sync_since = Some(now);
            } else {
                tab.sync_since = None;
            }
            if !tab.credit {
                continue;
            }
            if let Some(frame) = tab.term.take_frame() {
                tab.credit = false;
                messages.push(FromHelper::Frame { tab: id, frame });
                tab.process_due = true;
                tab.process_recheck = true;
                check_process(id, tab, now, &mut messages);
            }
        }
        for message in &messages {
            self.send(message);
        }
    }
}

fn check_process(id: u16, tab: &mut Tab, now: Instant, messages: &mut Vec<FromHelper>) {
    if !tab.process_due
        || tab
            .process_checked
            .is_some_and(|at| now < at + PROCESS_INTERVAL)
    {
        return;
    }
    tab.process_checked = Some(now);
    let Some(pty) = &tab.pty else {
        tab.process_due = false;
        return;
    };
    let found = pty.foreground();
    let front = (found.as_ref()).is_some_and(|&(pid, _)| pid != pty.session());
    let begun = |at: Instant| nimbeam_core::runs_programs(pty.session(), at.elapsed());
    let busy = cfg!(unix) && front || tab.entered.is_some_and(begun);
    let waiting = tab.process_until.is_some_and(|until| now < until);
    tab.process_due = std::mem::take(&mut tab.process_recheck) || front || busy || waiting;
    if let Some(found) = found
        && (tab.process.as_ref() != Some(&found) || tab.busy != busy)
    {
        tab.busy = busy;
        let name = found.1.clone();
        tab.process = Some(found);
        messages.push(FromHelper::Process { tab: id, name });
        // No name tells that the shell runs nothing.
        if !busy {
            let name = String::new();
            messages.push(FromHelper::Process { tab: id, name })
        }
    }
}

fn admit(pasting: &mut Option<bool>, pending: usize, len: usize, rest: u64) -> bool {
    let keep =
        pasting.unwrap_or_else(|| pending as u64 + len as u64 + rest <= MAX_PENDING_INPUT as u64);
    *pasting = (rest > 0).then_some(keep);
    keep
}

fn history_chunks(start: u64, lines: Vec<Line>) -> Vec<(u64, Vec<Line>, bool)> {
    split_lines(start, lines, HISTORY_CHUNK)
}

fn split_lines(mut start: u64, lines: Vec<Line>, limit: usize) -> Vec<(u64, Vec<Line>, bool)> {
    let mut chunks = Vec::new();
    let mut chunk = Vec::new();
    let mut size = 0;
    for line in lines {
        let len = line.encoded_len();
        if !chunk.is_empty() && size + len > limit {
            let n = chunk.len() as u64;
            chunks.push((start, std::mem::take(&mut chunk), true));
            start += n;
            size = 0;
        }
        size += len;
        chunk.push(line);
    }
    chunks.push((start, chunk, false));
    chunks
}

fn coalesce(mut events: Vec<Event>) -> Vec<Event> {
    events.retain(|e| matches!(e, Event::Title(_) | Event::Cwd(_) | Event::Link(..)));
    if events.len() <= 1 {
        return events;
    }
    let keep_last = |e: &Event| matches!(e, Event::Title(_) | Event::Cwd(_));
    let mut seen = Vec::new();
    let mut out: Vec<Event> = Vec::with_capacity(events.len().min(64));
    for event in events.into_iter().rev() {
        if keep_last(&event) {
            let kind = std::mem::discriminant(&event);
            if seen.contains(&kind) {
                continue;
            }
            seen.push(kind);
        }
        out.push(event);
    }
    out.reverse();
    out
}

#[cfg(unix)]
fn pollfd(fd: i32, events: libc::c_short) -> libc::pollfd {
    libc::pollfd {
        fd,
        events,
        revents: 0,
    }
}

const FEED_PIECE: usize = 4 << 10;

fn feed(term: &mut Terminal, bytes: &[u8], total: &mut usize, budget: usize) -> usize {
    let mut fed = 0;
    for piece in bytes.chunks(FEED_PIECE) {
        if *total >= budget {
            break;
        }
        term.feed(piece);
        fed += piece.len();
        *total += piece.len() + term.take_work();
    }
    fed
}

fn read_output(tab: &mut Tab, buf: &mut [u8], budget: usize) {
    if feed_output(tab, buf, budget) {
        tab.eof = true;
        tab.input.clear();
    }
}

fn feed_output(tab: &mut Tab, buf: &mut [u8], budget: usize) -> bool {
    let mut total = 0;
    if !tab.unfed.is_empty() {
        let pending = std::mem::take(&mut tab.unfed);
        let fed = feed(&mut tab.term, &pending, &mut total, budget);
        if fed < pending.len() {
            tab.unfed = pending[fed..].to_vec();
            return false;
        }
    }
    let Some(pty) = &tab.pty else { return false };
    while total < budget {
        let want = (budget - total).clamp(FEED_PIECE, buf.len());
        match pty.read(&mut buf[..want]) {
            Ok(0) => return true,
            Ok(n) => {
                let fed = feed(&mut tab.term, &buf[..n], &mut total, budget);
                tab.unfed.extend_from_slice(&buf[fed..n]);
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
    false
}

fn resize(tab: &mut Tab, size: Size, buf: &mut [u8]) {
    if cfg!(windows) && tab.pty.is_some() {
        feed_output(tab, buf, READ_BUDGET);
        tab.term.resize_keeping_history(size);
    } else {
        tab.term.resize(size);
    }
    if let Some(pty) = &tab.pty {
        pty.resize(size);
    }
}

fn write_input(tab: &mut Tab) {
    let Some(pty) = &tab.pty else { return };
    while !tab.input.is_empty() {
        match pty.write(tab.input.bytes()) {
            Ok(0) => break,
            Ok(n) => tab.input.advance(n),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
}

#[derive(Default)]
struct PendingInput {
    buf: Vec<u8>,
    start: usize,
}

impl PendingInput {
    fn len(&self) -> usize {
        self.buf.len() - self.start
    }

    fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn bytes(&self) -> &[u8] {
        &self.buf[self.start..]
    }

    fn extend(&mut self, bytes: &[u8]) {
        self.buf.extend_from_slice(bytes);
    }

    fn advance(&mut self, n: usize) {
        self.start += n;
        if self.is_empty() {
            self.clear();
        } else if self.start * 2 >= self.buf.len() {
            self.buf.drain(..self.start);
            self.start = 0;
        }
    }

    fn clear(&mut self) {
        self.buf.clear();
        self.buf.shrink_to(winc_pty::protocol::IDLE_BUFFER);
        self.start = 0;
    }
}

// Filters outer terminal session variables and Nimbeam key or account variables.
pub(super) fn environment(env: Vec<(Vec<u8>, Vec<u8>)>) -> Vec<(Vec<u8>, Vec<u8>)> {
    const SESSION: &[&[u8]] = &[
        b"TMUX",
        b"TMUX_PANE",
        b"STY",
        b"WINDOW",
        b"TERM_SESSION_ID",
        b"TERMINAL_EMULATOR",
        b"LC_TERMINAL",
        b"LC_TERMINAL_VERSION",
        b"VTE_VERSION",
        b"WINDOWID",
        b"COLORFGBG",
        b"LINES",
        b"COLUMNS",
        b"SSH_TTY",
        b"OLDPWD",
    ];
    const SESSION_PREFIXES: &[&[u8]] = &[
        b"ITERM_",
        b"KITTY_",
        b"WEZTERM_",
        b"ALACRITTY_",
        b"GHOSTTY_",
        b"KONSOLE_",
        b"VSCODE_",
        b"WT_",
        b"WINC_",
        b"NIMBEAM_",
    ];
    const NIMBEAM_SECRETS: &[&[u8]] = &[
        b"CLAUDE_CONFIG_DIR",
        b"ANTHROPIC_API_KEY",
        b"ANTHROPIC_AUTH_TOKEN",
        b"CLAUDE_CODE_OAUTH_TOKEN",
        b"CLAUDE_SECURESTORAGE_CONFIG_DIR",
        b"CODEX_HOME",
        b"OPENAI_API_KEY",
        b"CODEX_API_KEY",
        b"CODEX_ACCESS_TOKEN",
        b"DEEPSEEK_API_KEY",
        b"OPENCODE_API_KEY",
    ];
    const REPLACED: &[&[u8]] = &[
        b"TERM",
        b"COLORTERM",
        b"TERM_PROGRAM",
        b"TERM_PROGRAM_VERSION",
    ];
    let same = |key: &[u8], name: &[u8]| {
        if cfg!(windows) {
            key.eq_ignore_ascii_case(name)
        } else {
            key == name
        }
    };
    let has_prefix = |key: &[u8], prefix: &[u8]| {
        if cfg!(windows) {
            key.len() >= prefix.len() && key[..prefix.len()].eq_ignore_ascii_case(prefix)
        } else {
            key.starts_with(prefix)
        }
    };
    let mut env: Vec<_> = env
        .into_iter()
        .filter(|(key, _)| {
            !REPLACED.iter().any(|name| same(key, name))
                && !SESSION.iter().any(|name| same(key, name))
                && !NIMBEAM_SECRETS.iter().any(|name| same(key, name))
                && !SESSION_PREFIXES.iter().any(|p| has_prefix(key, p))
        })
        .collect();
    if !env
        .iter()
        .any(|(k, _)| matches!(&k[..], b"LANG" | b"LC_ALL" | b"LC_CTYPE"))
    {
        let utf8: &[u8] = if cfg!(target_os = "macos") {
            b"UTF-8"
        } else {
            b"C.UTF-8"
        };
        env.push((b"LC_CTYPE".to_vec(), utf8.to_vec()));
    }
    env.extend([
        (b"TERM".to_vec(), b"xterm-256color".to_vec()),
        (b"COLORTERM".to_vec(), b"truecolor".to_vec()),
        (b"TERM_PROGRAM".to_vec(), b"nimbeam".to_vec()),
        (
            b"TERM_PROGRAM_VERSION".to_vec(),
            env!("CARGO_PKG_VERSION").as_bytes().to_vec(),
        ),
    ]);
    env
}

fn lookup<'a>(env: &'a [(Vec<u8>, Vec<u8>)], key: &[u8]) -> Option<&'a [u8]> {
    env.iter().find(|(k, _)| k == key).map(|(_, v)| &v[..])
}

#[cfg(unix)]
fn resolve(program: &[u8], env: &[(Vec<u8>, Vec<u8>)]) -> Option<Vec<u8>> {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::PermissionsExt;

    if program.contains(&b'/') {
        return Some(program.to_vec());
    }
    let path = lookup(env, b"PATH").unwrap_or(b"/usr/bin:/bin:/usr/sbin:/sbin");
    path.split(|&b| b == b':')
        .filter(|dir| dir.starts_with(b"/"))
        .map(|dir| [dir, b"/", program].concat())
        .find(|candidate| {
            std::fs::metadata(std::ffi::OsStr::from_bytes(candidate))
                .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        })
}

#[cfg(windows)]
fn resolve(program: &[u8], env: &[(Vec<u8>, Vec<u8>)]) -> Option<Vec<u8>> {
    let program = String::from_utf8_lossy(program).into_owned();
    if program.contains(['\\', '/']) {
        return Some(program.into_bytes());
    }
    let var = |name: &str| {
        env.iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name.as_bytes()))
            .map(|(_, v)| String::from_utf8_lossy(v).into_owned())
    };
    let names: Vec<String> = if std::path::Path::new(&program).extension().is_some() {
        vec![program.clone()]
    } else {
        let pathext = var("PATHEXT").unwrap_or_else(|| ".COM;.EXE;.BAT;.CMD".into());
        (pathext.split(';'))
            .filter(|ext| ext.starts_with('.'))
            .map(|ext| format!("{program}{}", ext.to_ascii_lowercase()))
            .collect()
    };
    let path = var("PATH").unwrap_or_default();
    (path.split(';'))
        .filter(|dir| std::path::Path::new(dir).is_absolute())
        .flat_map(|dir| {
            names
                .iter()
                .map(move |name| std::path::Path::new(dir).join(name))
        })
        .find(|candidate| candidate.is_file())
        .map(|found| found.to_string_lossy().into_owned().into_bytes())
}

#[cfg(test)]
mod tests;
