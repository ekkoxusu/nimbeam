use crate::*;
use nimbeam_locale::mark;

pub(crate) const USAGE_NS: u64 = 20000000000;
const UNCONFIRMED: &str = mark!("Not confirmed, try again");
const READ_LIMITS: &str = "{\"id\":2,\"method\":\"account/rateLimits/read\",\"params\":{}}\n";

/// A control exchange with no user input. Only a context read resumes a session.
pub struct Probe {
    pub(crate) member: Member,
    pub(crate) seat: Option<Seat>,
    pub(crate) session: String,
    child: super::process::Process,
    pub until_ns: u64,
    pub(crate) bytes: Vec<u8>,
    pub(crate) billing: Billing,
    /// The saved reset to use before the limits are read.
    attempt: Option<Attempt>,
    stats: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Poll {
    More,
    Stats(u64, u64),
    Done(Box<Reading>),
    Failed,
}

use super::{
    locate::home_dir,
    process::{Message, Output, Process},
};
use crate::agents::codex::CODEX_HELLO;
use serde_json::json;
use std::{io, process::Command};

pub(super) fn read_after_turn(p: &mut Player, u: &mut Usage, now_ns: u64) -> bool {
    if p.finished || p.failed {
        return false;
    }
    let line = match p.seat.agent {
        Agent::Claude if p.seat.part.is_none() => claude_control("get_context_usage"),
        Agent::Pi => "{\"type\":\"get_session_stats\"}\n".into(),
        _ => return false,
    };
    p.finished = true;
    if p.seat.part.is_none() {
        u.missed = Some(p.seat)
    }
    if !p.child.write(line.into_bytes()) {
        return false;
    }
    p.context_until = now_ns.saturating_add(USAGE_NS);
    true
}

pub(super) fn session_cost(p: &mut Player, u: &mut Usage, line: String) {
    let m = p.seat.member();
    if u.reading.contains(&m)
        || u.checking.iter().any(|s| s.member() == m)
        || !p.child.write(line.into_bytes())
    {
        p.child.close_stdin();
    } else {
        u.checking.push(p.seat)
    }
}

fn probe(
    m: Member,
    seat: Option<Seat>,
    session: &str,
    folder: &str,
    now_ns: u64,
    wake: &Wake,
) -> io::Result<Probe> {
    let args: &[&str] = match m.agent {
        Agent::Claude => &[
            "-p",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
            "--setting-sources",
            "",
        ],
        Agent::Codex => &["app-server"],
        Agent::Antigravity => &["usage"],
        _ => return Err(io::ErrorKind::InvalidInput.into()),
    };
    let mut args: Vec<_> = args.iter().copied().map(String::from).collect();
    if !session.is_empty() {
        args.extend(["--resume".into(), session.into()])
    }
    let cmd = member_command(m, args, folder)?;
    let capture = m.agent == Agent::Antigravity;
    let output = if capture {
        Output::Capture(TURN_BYTES as usize)
    } else {
        Output::Lines(TURN_BYTES as usize)
    };
    let mut child = Process::spawn(cmd, !capture, output, false, &[], wake)?;
    let line = match m.agent {
        Agent::Claude => claude_control(if seat.is_some() {
            "get_context_usage"
        } else {
            "get_usage"
        }),
        Agent::Codex => CODEX_HELLO.into(),
        _ => String::new(),
    };
    if !child.write(line.into_bytes()) {
        return Err(io::ErrorKind::BrokenPipe.into());
    }
    Ok(Probe {
        member: m,
        seat,
        session: session.into(),
        child,
        until_ns: now_ns.saturating_add(USAGE_NS),
        bytes: Vec::new(),
        billing: Billing::Unknown,
        attempt: None,
        stats: false,
    })
}

impl Probe {
    fn send(&mut self, line: &str) -> Poll {
        if self.child.write(line.as_bytes().to_vec()) {
            Poll::More
        } else {
            Poll::Failed
        }
    }

    fn answer(&mut self, line: &str) -> Poll {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
            return Poll::More;
        };
        if self.member.agent == Agent::Claude {
            if text_at(&v, "type") != "control_response" {
                return Poll::More;
            }
            let Some(reply) = v.get("response") else {
                return Poll::More;
            };
            let context = self.seat.is_some();
            let request = if context {
                "get_context_usage"
            } else {
                "get_usage"
            };
            if text_at(reply, "request_id") != request {
                return Poll::More;
            }
            let Some(body) = reply.get("response") else {
                return Poll::Failed;
            };
            let answer = if context {
                claude_context(body)
            } else {
                claude_usage(body)
            };
            return answer.map_or(Poll::Failed, |r| Poll::Done(Box::new(r)));
        }
        let Some(id) = v.get("id").and_then(|v| v.as_u64()) else {
            return Poll::More;
        };
        if id == 4 {
            if let Some(attempt) = &mut self.attempt {
                attempt.note = Some(match text_at(&v["result"], "outcome") {
                    "reset" | "alreadyRedeemed" => "",
                    "nothingToReset" => mark!("Nothing to reset"),
                    "noCredit" => mark!("No reset left"),
                    _ => UNCONFIRMED,
                })
            }
            return self.send(READ_LIMITS);
        }
        if v.get("error").is_some() {
            return if self.billing == Billing::Metered {
                Poll::Done(Box::new(Reading {
                    billing: Billing::Metered,
                    ..Default::default()
                }))
            } else {
                Poll::Failed
            };
        }
        let Some(result) = v.get("result") else {
            return Poll::More;
        };
        match id {
            1 => self.send("{\"method\":\"initialized\"}\n{\"id\":3,\"method\":\"account/read\",\"params\":{}}\n"),
            3 => {
                let Some(account) = result.get("account") else { return Poll::Failed };
                self.billing = match text_at(account,"type") {
                    "apiKey" => Billing::Metered,
                    "chatgpt" => Billing::Subscription,
                    _ => return Poll::Failed
                };
                let Some(attempt) = &self.attempt else { return self.send(READ_LIMITS) };
                let mut params = json!({"idempotencyKey":attempt.key});
                if !attempt.reset.is_empty() { params["creditId"] = json!(attempt.reset) }
                let line = json!({"id":4,"method":"account/rateLimitResetCredit/consume","params":params});
                self.send(&format!("{line}\n"))
            }
            2 => {
                let mut r = codex_usage(result);
                r.billing = self.billing;
                if r.billing == Billing::Metered { r.limits.retain(|l| l.name == "Budget") }
                if r.billing == Billing::Subscription && r.limits.is_empty() { return Poll::Failed }
                Poll::Done(Box::new(r))
            }
            _ => Poll::More
        }
    }

    fn poll(&mut self, now_ns: u64) -> Poll {
        if now_ns >= self.until_ns {
            return Poll::Failed;
        }
        let capture = matches!(
            self.member.agent,
            Agent::Antigravity | Agent::DeepSeek | Agent::OpenCode
        );
        let mut used = 0;
        while let Some(msg) = self.child.receive() {
            match msg {
                Message::Failed | Message::Written(Err(_)) => return Poll::Failed,
                Message::Out(mut data) if capture => self.bytes = std::mem::take(&mut data.0),
                Message::Out(data) => {
                    for line in data.0.split_inclusive(|&b| b == b'\n') {
                        if line.len() > TURN_BYTES as usize {
                            return Poll::Failed;
                        }
                        let result = self.answer(std::str::from_utf8(line).unwrap_or_default());
                        if result != Poll::More {
                            return result;
                        }
                    }
                    used += data.0.len();
                    if used >= TURN_BYTES as usize {
                        self.child.more();
                        return Poll::More;
                    }
                }
                _ => {}
            }
        }
        if !self.child.eof || (capture && !self.child.exited) {
            return Poll::More;
        }
        if !capture || self.child.code != Some(0) {
            return Poll::Failed;
        }
        let text = std::str::from_utf8(&self.bytes).unwrap_or_default();
        let data = if self.member.agent == Agent::DeepSeek {
            deepseek_balance(text)
        } else if self.stats {
            return opencode_stats(text).map_or(Poll::Failed, |(n, cost)| Poll::Stats(n, cost));
        } else if self.member.agent == Agent::OpenCode {
            opencode_limits(text)
        } else {
            let file = home_dir().map(|home| home + "/.gemini/antigravity-cli/settings.json");
            let settings =
                file.and_then(|file| bounded(std::path::Path::new(&file), 1 << 20, false));
            agy_usage(text).map(|r| Reading {
                context: Some(Context {
                    model: agy_default(&settings.unwrap_or_default()),
                    ..Default::default()
                }),
                ..r
            })
        };
        data.map_or(Poll::Failed, |r| Poll::Done(Box::new(r)))
    }
}

impl Usage {
    /// Ends an attempt. Only one without a clear answer keeps its key. A used reset hides the
    /// saved ones until the account is read again.
    fn settle_reset(&mut self, m: Member, note: &'static str) {
        if note.is_empty() {
            self.attempts.remove(&m.key());
            self.accounts.entry(m.key()).or_default().data.resets = None;
        } else if let Some(attempt) = self.attempts.get_mut(&m.key()) {
            attempt.note = Some(note);
            if note != UNCONFIRMED {
                attempt.key.clear()
            }
        }
    }

    fn failure(&mut self, m: Member, seat: Option<Seat>) {
        if seat.is_some() {
            self.missed = seat;
            return;
        }
        self.accounts.entry(m.key()).or_default().failed = true;
    }
}

fn available(g: &Stage, busy: &[Member], m: Member) -> bool {
    !busy.contains(&m) && !g.usage.checking.iter().any(|s| s.member() == m)
}

/// A context probe applies only while the thread is idle and still in the same session.
pub fn read_usage(
    g: &mut Stage,
    running: &mut Vec<Probe>,
    now_ns: u64,
    wake: &Wake,
) -> Option<u64> {
    for seat in std::mem::take(&mut g.usage.logs) {
        read_deepseek(g, seat)
    }
    let mut busy = std::mem::take(&mut g.usage.reading);
    busy.clear();
    running.retain_mut(|p| {
        let result = p.poll(now_ns);
        if result == Poll::More {
            busy.push(p.member);
            return true;
        }
        if p.stats {
            g.usage.opencode_stats = match result {
                Poll::Stats(n, cost) => Some((n, cost)),
                _ => None,
            };
            return false;
        }
        if let Some(done) = &p.attempt {
            g.usage
                .settle_reset(p.member, done.note.unwrap_or(UNCONFIRMED))
        }
        if let Some(s) = p.seat {
            if let Some(i) = g.find(s.thread)
                && !g.busy(s.thread)
                && g.threads[i].session(s.agent, s.account) == p.session
                && g.threads[i].context(p.member).size == 0
            {
                if let Poll::Done(r) = result {
                    measure_usage(g, s, *r.clone());
                    g.saves.push(s.thread);
                } else {
                    g.usage.missed = Some(s)
                }
            }
        } else if let Poll::Done(r) = result {
            report_usage(&mut g.usage, p.member, *r)
        } else {
            g.usage.failure(p.member, None)
        }
        false
    });
    if let Some(s) = g.usage.resumed
        && available(g, &busy, s.member())
    {
        g.usage.resumed = None;
        if let Some(i) = g.find(s.thread)
            && !g.busy(s.thread)
            && !crate::is_remote(&g.threads[i].folder)
            && g.threads[i].context(s.member()).size == 0
        {
            let t = &g.threads[i];
            let session = t.session(s.agent, s.account);
            if !session.is_empty() {
                match probe(s.member(), Some(s), session, &t.folder, now_ns, wake) {
                    Ok(p) => {
                        busy.push(s.member());
                        running.push(p);
                    }
                    Err(_) => g.usage.failure(s.member(), Some(s)),
                }
            }
        }
    }
    for m in std::mem::take(&mut g.usage.waiting) {
        if !available(g, &busy, m) {
            g.usage.request(m);
            continue;
        }
        if !g.usage.key_ready(m.agent, wake) {
            g.usage.request(m);
            continue;
        }
        let started = if matches!(m.agent, Agent::OpenCode | Agent::DeepSeek) {
            let token = if m.agent == Agent::OpenCode {
                g.usage.go_key.value()
            } else {
                g.usage.deepseek.value()
            };
            if token.is_empty() {
                g.usage.accounts.remove(&m.key());
                continue;
            }
            if m == OPENCODE_USAGE {
                g.usage.opencode_stats = None;
                if g.available.contains(&m)
                    && let Ok(p) = stats_probe(now_ns, wake)
                {
                    busy.push(m);
                    running.push(p);
                }
            }
            balance_probe(m, token, now_ns, wake)
        } else {
            probe(
                m,
                None,
                "",
                home_dir().as_deref().unwrap_or("/"),
                now_ns,
                wake,
            )
        };
        let attempt = g.usage.attempts.get(&m.key());
        let attempt = attempt.filter(|a| a.note.is_none()).cloned();
        match started {
            Ok(mut p) => {
                if attempt.is_some() {
                    p.until_ns = p.until_ns.saturating_add(2 * USAGE_NS);
                    p.attempt = attempt
                }
                busy.push(m);
                running.push(p);
            }
            Err(_) => {
                if attempt.is_some() {
                    g.usage.settle_reset(m, UNCONFIRMED)
                }
                g.usage.failure(m, None)
            }
        }
    }
    g.usage.reading = busy;

    running.iter().map(|p| p.until_ns).min()
}

/// The curl of the system, without the variables of this process.
pub fn curl() -> io::Result<Command> {
    #[cfg(windows)]
    let mut curl = {
        let root = std::env::var("SystemRoot")
            .ok()
            .filter(|s| !s.is_empty())
            .ok_or(io::ErrorKind::NotFound)?;
        let path = std::path::Path::new(&root);
        if !path.is_absolute() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        Command::new(path.join(r"System32\curl.exe"))
    };
    #[cfg(not(windows))]
    let mut curl = Command::new("/usr/bin/curl");
    curl.env_clear();
    // Windows finds its network libraries through this variable.
    #[cfg(windows)]
    curl.envs(std::env::var_os("SystemRoot").map(|root| ("SystemRoot", root)));
    Ok(curl)
}

fn stats_probe(now_ns: u64, wake: &Wake) -> io::Result<Probe> {
    let args = ["stats", "--days", "30", "--json"]
        .map(String::from)
        .to_vec();
    let cmd = member_command(OPENCODE_USAGE, args, home_dir().as_deref().unwrap_or("/"))?;
    let child = Process::spawn(cmd, false, Output::Capture(4 << 20), false, &[], wake)?;
    Ok(Probe {
        member: OPENCODE_USAGE,
        seat: None,
        session: String::new(),
        child,
        until_ns: now_ns.saturating_add(USAGE_NS),
        bytes: Vec::new(),
        billing: Billing::Unknown,
        attempt: None,
        stats: true,
    })
}

fn balance_probe(m: Member, token: &[u8], now_ns: u64, wake: &Wake) -> io::Result<Probe> {
    let url = match m.agent {
        Agent::OpenCode => "https://opencode.ai/zen/go/v1/usage",
        Agent::DeepSeek => "https://api.deepseek.com/user/balance",
        _ => return Err(io::ErrorKind::InvalidInput.into()),
    };
    if !valid_token(token) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut cmd = curl()?;
    cmd.args([
        "--disable",
        "--silent",
        "--fail",
        "--max-time",
        "20",
        "--config",
        "-",
        url,
    ]);
    super::use_proxy(&mut cmd);
    let mut child = Process::spawn(
        cmd,
        true,
        Output::Capture(TURN_BYTES as usize),
        false,
        token,
        wake,
    )?;
    let mut header = Vec::with_capacity(token.len() + 48);
    header.extend_from_slice(b"header = \"Authorization: Bearer ");
    header.extend_from_slice(token);
    header.extend_from_slice(b"\"\n");
    if !child.write(header) {
        return Err(io::ErrorKind::BrokenPipe.into());
    }
    child.close_stdin();
    Ok(Probe {
        member: m,
        seat: None,
        session: String::new(),
        child,
        until_ns: now_ns.saturating_add(USAGE_NS),
        bytes: Vec::new(),
        billing: Billing::Unknown,
        attempt: None,
        stats: false,
    })
}
