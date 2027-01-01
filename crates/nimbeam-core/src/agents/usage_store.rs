use crate::*;
use std::{collections::HashMap, fs};

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Allowance {
    pub data: Reading,
    pub at: u64,
    pub failed: bool,
}

/// The use of a saved reset. An attempt without a clear answer is repeated with the same key, so
/// that it cannot use a second reset.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Attempt {
    pub(crate) reset: String,
    pub(crate) key: String,
    /// What the user reads, or nothing while the request runs.
    pub note: Option<&'static str>,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, Default)]
pub(crate) struct Charge {
    pub(crate) day: String,
    pub(crate) agent: Agent,
    pub(crate) account: u64,
    pub(crate) thread: u64,
    pub(crate) session: String,
    pub(crate) micros: u64,
}

/// What an agent did on one day.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, Default)]
#[serde(default)]
pub struct DayUse {
    pub day: String,
    pub agent: Agent,
    pub turns: u64,
    pub tokens: u64,
}

/// How many days of activity are kept.
pub const ACTIVITY_DAYS: usize = 30;

#[derive(Default)]
pub struct Usage {
    pub accounts: HashMap<u64, Allowance>,
    pub attempts: HashMap<u64, Attempt>,
    /// The saved resets of Claude accounts as Claude Desktop last saw them.
    pub desktop: HashMap<u64, Resets>,
    pub now_ms: u64,
    pub day: String,
    pub deepseek: AgentKey,
    pub go_key: AgentKey,
    /// Usage over 30 days, in tokens and millionths of a dollar.
    pub opencode_stats: Option<(u64, u64)>,
    pub(crate) logs: Vec<Seat>,
    pub waiting: Vec<Member>,
    pub reading: Vec<Member>,
    pub(crate) checking: Vec<Seat>,
    pub windows: Vec<u64>,
    pub resumed: Option<Seat>,
    pub missed: Option<Seat>,
    pub(crate) refreshed: Vec<Seat>,
    pub compacting: Vec<Seat>,
    pub(crate) ledger: Vec<Charge>,
    pub(crate) pending: Vec<Charge>,
    pub(crate) dirty: bool,
    /// The activity of the last days, the oldest first.
    pub activity: Vec<DayUse>,
    noted: bool,
    /// Whether stored activity could not be read and must not be replaced.
    blocked: bool,
    /// Whether the last save of the activity failed.
    failed: bool,
    pub unreadable: bool,
}

impl Member {
    pub fn can_read(self) -> bool {
        matches!(
            self.agent,
            Agent::Claude | Agent::Codex | Agent::Antigravity | Agent::DeepSeek | Agent::OpenCode
        )
    }
}

pub(crate) fn report_usage(u: &mut Usage, m: Member, data: Reading) {
    let failed = data.billing == Billing::Subscription && data.limits.is_empty();
    for row in std::mem::take(&mut u.pending) {
        if row.agent != m.agent || row.account != m.account {
            u.pending.push(row)
        } else if data.billing == Billing::Metered {
            u.record(row)
        }
    }
    if let Some(saved) = &data.resets
        && let Some(attempt) = u.attempts.get(&m.key())
        && !attempt.reset.is_empty()
        && !saved.list.iter().any(|r| r.id == attempt.reset)
    {
        u.attempts.remove(&m.key());
    }
    u.accounts.insert(
        m.key(),
        Allowance {
            data,
            at: u.now_ms,
            failed,
        },
    );
}

impl Usage {
    pub fn request(&mut self, m: Member) {
        if self
            .attempts
            .get(&m.key())
            .is_some_and(|a| a.key.is_empty())
        {
            self.attempts.remove(&m.key());
        }
        if m.can_read() && !self.waiting.contains(&m) {
            self.waiting.push(m)
        }
    }

    /// Uses the saved reset that expires first.
    pub fn use_reset(&mut self, m: Member) {
        let data = self.allowance(m).data;
        let old = self.attempts.get(&m.key());
        if !data.can_reset(self.now_ms) || old.is_some_and(|a| a.note.is_none()) {
            return;
        }
        if let Some(old) = self
            .attempts
            .get_mut(&m.key())
            .filter(|a| !a.key.is_empty())
        {
            old.note = None
        } else if let Ok(k) = crate::random_key() {
            let first = data.resets.and_then(|r| r.list.into_iter().next());
            let (a, b, c, d, e) = (&k[..8], &k[8..12], &k[13..16], &k[17..20], &k[20..32]);
            let attempt = Attempt {
                reset: first.unwrap_or_default().id,
                key: format!("{a}-{b}-4{c}-8{d}-{e}"),
                note: None,
            };
            self.attempts.insert(m.key(), attempt);
        } else {
            return;
        }
        self.request(m)
    }

    pub fn allowance(&self, m: Member) -> Allowance {
        self.accounts.get(&m.key()).cloned().unwrap_or_default()
    }

    fn record(&mut self, mut row: Charge) {
        let mut today = None;
        for (i, old) in self.ledger.iter().enumerate() {
            if old.agent != row.agent
                || old.account != row.account
                || old.thread != row.thread
                || old.session != row.session
            {
                continue;
            }
            row.micros = row.micros.saturating_sub(old.micros);
            if old.day == row.day {
                today = Some(i)
            }
        }
        if let Some(i) = today {
            if row.micros == 0 {
                return;
            }
            self.ledger[i].micros += row.micros;
        } else {
            self.ledger.push(row)
        }
        self.dirty = true;
    }

    /// Adds to what an agent did today.
    pub(crate) fn note(&mut self, agent: Agent, turns: u64, tokens: u64) {
        if self.day.is_empty() || turns + tokens == 0 {
            return;
        }
        let today = |a: &&mut DayUse| a.day == self.day && a.agent == agent;
        if let Some(a) = self.activity.iter_mut().rev().find(today) {
            a.turns += turns;
            a.tokens = a.tokens.saturating_add(tokens)
        } else {
            self.activity.push(DayUse {
                day: self.day.clone(),
                agent,
                turns,
                tokens,
            })
        }
        // What a turn has used is stored once it ends.
        self.noted |= turns > 0
    }

    pub fn totals(&self, m: Member, thread: Option<u64>) -> Option<(u64, u64, u64)> {
        if self.unreadable {
            return None;
        }
        let (mut here, mut today, mut month) = (0u64, 0u64, 0u64);
        let mut found = false;
        for row in &self.ledger {
            if row.agent != m.agent || row.account != m.account {
                continue;
            }
            found = true;
            if thread == Some(row.thread) {
                here = here.saturating_add(row.micros)
            }
            if row.day == self.day {
                today = today.saturating_add(row.micros)
            }
            if self.day.get(..7).is_some_and(|s| row.day.starts_with(s)) {
                month = month.saturating_add(row.micros)
            }
        }
        found.then_some((here, today, month))
    }

    pub fn restore(&mut self, dir: &str, threads: &[Thread]) {
        for t in threads {
            for c in &t.contexts {
                if c.size > 0 && !self.windows.contains(&c.member) {
                    self.windows.push(c.member)
                }
            }
        }
        let activity = format!("{dir}/../activity.json");
        match fs::read(&activity).map(|bytes| serde_json::from_slice(&bytes)) {
            Ok(Ok(rows)) => self.activity = rows,
            Ok(Err(_)) => {
                self.blocked = fs::rename(&activity, format!("{activity}.unreadable")).is_err()
            }
            Err(e) => self.blocked = e.kind() != std::io::ErrorKind::NotFound,
        }
        let path = format!("{dir}/../usage.json");
        if matches!(fs::symlink_metadata(&path),Err(e) if e.kind()==std::io::ErrorKind::NotFound) {
            return;
        }
        self.unreadable = true;
        if let Ok(bytes) = fs::read(path)
            && let Ok(rows) = serde_json::from_slice(&bytes)
        {
            self.ledger = rows;
            self.unreadable = false;
        }
    }

    /// Lets a save that failed be tried again.
    pub fn retry_activity(&mut self) {
        self.noted |= self.failed
    }

    /// Saves the activity since `oldest` and forgets the rest.
    pub fn save_activity(&mut self, dir: &str, oldest: &str) -> bool {
        if !self.noted {
            return true;
        }
        self.activity.retain(|a| *a.day >= *oldest);
        let path = format!("{dir}/../activity.json");
        let text = serde_json::to_string(&self.activity).unwrap_or_default();
        self.noted = false;
        self.failed =
            self.blocked || fs::create_dir_all(dir).is_err() || write_whole(&path, &text).is_err();
        !self.failed
    }

    pub fn save_costs(&mut self, dir: &str) -> bool {
        if !self.dirty {
            return true;
        }
        if self.unreadable || fs::create_dir_all(dir).is_err() {
            return false;
        }
        let Ok(text) = serde_json::to_string(&self.ledger) else {
            return false;
        };
        self.dirty = write_whole(&format!("{dir}/../usage.json"), &text).is_err();
        !self.dirty
    }
}

pub(crate) fn measure_usage(g: &mut Stage, seat: Seat, mut r: Reading) {
    let Some(i) = g.find(seat.thread) else { return };
    let m = seat.member();
    let t = &mut g.threads[i];
    let u = &mut g.usage;
    u.note(m.agent, 0, r.fresh);
    if seat.part.is_none()
        && let Some(mut c) = r.context.take()
    {
        if c.size > 0 && !u.windows.contains(&m.key()) {
            u.windows.push(m.key())
        }
        if m.agent == Agent::Claude && r.billing != Billing::Unknown {
            r.context = Some(c.clone())
        }
        c.member = m.key();
        if let Some(k) = t.contexts.iter().position(|old| old.member == c.member) {
            let saved = t.contexts.remove(k);
            if c.model.is_empty() {
                c.model = saved.model
            }
            if c.credits.is_empty() && c.session == saved.session {
                c.credits = saved.credits
            }
            c.tokens = c.tokens.or(saved.tokens);
            if c.size == 0 {
                c.size = saved.size;
                c.used = saved.used;
                c.categories = saved.categories;
            }
            t.contexts.retain(|old| old.member != c.member);
        } else if c.size == 0 {
            c.used = 0;
            c.categories.clear();
        }
        t.contexts.push(c);
        if u.missed == Some(seat) {
            u.missed = None
        }
    }
    if m.agent == Agent::Claude && r.billing != Billing::Unknown {
        let cost = r.money();
        report_usage(u, m, r);
        u.refreshed.push(seat);
        let session = t.session(m.agent, m.account);
        if !session.is_empty()
            && let Some(micros) = cost
        {
            u.record(Charge {
                day: u.day.clone(),
                agent: m.agent,
                account: m.account,
                thread: seat.thread,
                session: session.into(),
                micros,
            })
        }
        return;
    }
    let a = u.accounts.entry(m.key()).or_default();
    if r.billing != Billing::Unknown && m.agent != Agent::Antigravity {
        a.data.billing = r.billing
    }
    if !r.limits.is_empty() || !m.can_read() || a.data.billing == Billing::Metered {
        a.at = u.now_ms;
        a.failed = false;
    }
    for limit in r.limits {
        if a.data.billing == Billing::Metered && limit.name != "Budget" {
            continue;
        }
        let mut found = false;
        for old in &mut a.data.limits {
            if old.group != limit.group || old.name != limit.name {
                continue;
            }
            old.used = limit.used;
            if limit.reset > 0 {
                old.reset = limit.reset
            }
            found = true;
        }
        if !found {
            a.data.limits.push(limit)
        }
    }
    if let Some(micros) = r.cost
        && !r.session.is_empty()
    {
        let row = Charge {
            day: u.day.clone(),
            agent: m.agent,
            account: m.account,
            thread: seat.thread,
            session: r.session,
            micros,
        };
        if m.agent == Agent::Claude {
            u.pending.push(row)
        } else if r.billing == Billing::Metered {
            u.record(row)
        }
    }
}

impl Stage {
    pub fn compact(&mut self, i: usize, setup: &Setup) {
        let m = setup.lead();
        let Some(t) = self.threads.get(i) else { return };
        let session = t.session(m.agent, m.account);
        if t.away.is_some()
            || session.is_empty()
            || self.busy(t.id)
            || !self.available.contains(&m)
            || !self.commands.offers_compact(m.agent, &t.folder)
        {
            return;
        }
        let seat = Seat {
            thread: t.id,
            part: None,
            agent: m.agent,
            account: m.account,
        };
        self.jobs.push(Job {
            seat,
            session: session.into(),
            folder: t.folder.clone(),
            mode: Mode::ReadOnly,
            compact: true,
            model: setup.model.clone(),
            effort: setup.effort.clone(),
            prompt: if m.agent == Agent::Codex {
                String::new()
            } else {
                "/compact".into()
            },
            ..Default::default()
        });
        self.usage.compacting.push(seat);
    }
}

impl Thread {
    pub fn continuation(&self, id: u64, setup: Setup) -> Thread {
        let mut next = Thread::new(id, &self.title, setup);
        next.worktree.clone_from(&self.worktree);
        let mut size = 0;
        for e in self.entries.iter().rev() {
            if !matches!(e.kind, EntryKind::Prompt | EntryKind::Reply) {
                continue;
            }
            size += e.text.len();
            next.entries.push(Entry {
                checkpoint: 0,
                ..e.clone()
            });
            if size >= HISTORY_BYTES && e.kind == EntryKind::Prompt {
                break;
            }
        }
        next.entries.reverse();
        next
    }
}
