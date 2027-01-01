use super::*;
use nimbeam_core::{ACTIVITY_DAYS, DAY_MS};
use nimbeam_locale::{mark, t, tr};
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Meter {
    Context,
    Usage,
    Plan,
    Retry,
    Services,
}
pub enum MeterMsg {
    Open(Meter),
    Refresh(Member),
    OpenCodeKey(KeyMsg),
    UseReset(Member),
    Page(&'static str),
    Compact,
    Continue,
    StopService(u32),
    ShowService(u32),
}
#[derive(Default)]
pub struct Meters {
    pub resets: HashMap<i64, String>,
    pub open: Option<Meter>,
    /// The web page to open.
    pub page: Option<&'static str>,
    pub check_age: bool,
    pub checked_keys: bool,
    pub checked_lead: Option<Member>,
    pub go_key: Keys,
    pub quiet: u64,
    pub elapsed: u64,
    /// Whether any part of the window can be seen.
    pub shown: bool,
    pub thread: Option<u64>,
    pub retry_ms: u64,
    pub retry_time: String,
}
impl State {
    /// API-backed balances are independent of installed and enabled chat agents.
    pub fn usage_members(&self) -> impl Iterator<Item = Member> + '_ {
        let available = &self.stage.available;
        let extra = [
            nimbeam_core::OPENCODE_USAGE,
            Member {
                agent: Agent::DeepSeek,
                account: 0,
            },
        ];
        available
            .iter()
            .copied()
            .chain(extra.into_iter().filter(|m| !available.contains(m)))
    }

    pub fn window_usage(&self) -> Context {
        self.at()
            .map(|i| self.stage.threads[i].context(self.setup.lead()))
            .unwrap_or_default()
    }
    /// The services, commands, programs in terminals and setups of a conversation that still run, or of all.
    pub fn running_programs(&self, thread: Option<u64>) -> usize {
        let services = self.services.iter().filter(|row| row.end.is_none());
        let copies = self.project.copies.iter().map(|c| c.thread);
        services
            .map(|row| row.thread)
            .chain(copies.filter(|&id| self.project.preparing(id)))
            .chain(
                self.shells
                    .iter()
                    .filter(|shell| shell.1)
                    .map(|shell| shell.0),
            )
            .filter(|&id| thread.is_none_or(|wanted| id == wanted))
            .count()
    }
    /// Whether a prompt is planned that only runs while Nimbeam is open.
    pub fn cue_waits(&self) -> bool {
        let threads = self.stage.threads.iter().flat_map(|t| &t.cues);
        let first = self.git.first.iter().filter_map(|f| f.cue.as_ref());
        !self.cue.limited.is_empty()
            || threads
                .chain(first)
                .any(|c| !matches!(c.trigger, Trigger::Waiting | Trigger::Missed(_)))
    }
    /// Whether something runs that ends when Nimbeam quits.
    pub fn is_working(&self) -> bool {
        !self.stage.live.is_empty()
            || self.sides.keys().any(|&id| self.side_open(id))
            || !self.stage.jobs.is_empty()
            || !self.stage.preparations.is_empty()
            || self.running_programs(None) > 0
    }
    pub fn asks_to_quit(&self) -> bool {
        self.settings.prefs.confirm_quit && (self.is_working() || self.cue_waits())
    }
    pub fn can_compact(&self) -> bool {
        let Some(i) = self.at() else { return false };
        let m = self.setup.lead();
        let t = &self.stage.threads[i];
        self.stage
            .commands
            .offers_compact(m.agent, &self.setup.folder)
            && !self.stage.busy(t.id)
            && !t.session(m.agent, m.account).is_empty()
    }
}
pub fn meter_update(s: &mut State, msg: MeterMsg) {
    let m = s.setup.lead();
    match msg {
        MeterMsg::Open(which) => {
            s.meters.open = Some(which);
            s.focus(Focus::Clear);
            if which == Meter::Usage {
                s.meters.check_age = true;
                return;
            }
            if which == Meter::Context
                && m.agent == Agent::Claude
                && s.can_compact()
                && s.window_usage().size == 0
                && let Some(thread) = s.current
            {
                s.stage.usage.missed = None;
                s.stage.usage.resumed = Some(Seat {
                    thread,
                    part: None,
                    agent: m.agent,
                    account: m.account,
                })
            }
            return;
        }
        MeterMsg::UseReset(m) => {
            s.stage.usage.use_reset(m);
            return;
        }
        MeterMsg::OpenCodeKey(msg) => {
            update_oc_key(s, msg);
            return;
        }
        MeterMsg::Refresh(m) => {
            if !s.stage.usage.reading.contains(&m) {
                s.stage.usage.request(m)
            }
            return;
        }
        MeterMsg::StopService(id) => {
            s.service_stops.push(id);
            if s.services
                .iter()
                .any(|row| Some(row.thread) == s.current && row.id != id)
            {
                return;
            }
        }
        MeterMsg::ShowService(id) => {
            s.terminals.extend(s.current);
            s.focus(Focus::Menu("terminal"));
            s.service_shown = Some(id);
            s.meters.open = None;
            return;
        }
        MeterMsg::Page(url) => {
            s.meters.page = Some(url);
            if s.in_settings {
                return;
            }
        }
        MeterMsg::Compact => {
            if let Some(i) = s.at()
                && s.can_compact()
            {
                s.stage.compact(i, &s.setup);
                s.to_end = true
            }
        }
        MeterMsg::Continue => {
            if let Some(i) = s.at()
                && !s.stage.busy(s.stage.threads[i].id)
            {
                let Some(id) = s.next_thread_id() else { return };
                let t = s.stage.threads[i].continuation(id, s.setup.clone());
                s.stage.restore(t);
                s.stage.saves.push(id);
                s.switch_draft(Some(id));
                s.current = Some(id);
                keep_comment(s);
                s.review.close();
                s.open_part = None;
                s.to_end = true
            }
        }
    }
    s.meters.open = None;
    s.focus(Focus::Composer)
}
pub fn local_time(ms: u64) -> String {
    civil(ms, true)
        .or_else(|| civil(ms, false))
        .map_or_else(String::new, |t| {
            format!("{:02}:{:02}:{:02}", t.tm_hour, t.tm_min, t.tm_sec)
        })
}
pub fn local_date(ms: u64) -> String {
    let Some(t) = civil(ms, true).or_else(|| civil(ms, false)) else {
        return String::new();
    };
    format!(
        "{:04}-{:02}-{:02}",
        i64::from(t.tm_year) + 1900,
        t.tm_mon + 1,
        t.tm_mday
    )
}
/// The dates of the days whose activity is kept, today first.
pub fn past_days(now_ms: u64) -> impl DoubleEndedIterator<Item = String> {
    // Noon stays on its date where the clocks change.
    let hour = civil(now_ms, true).map_or(12, |t| t.tm_hour as u64);
    let noon = (now_ms + DAY_MS / 2).saturating_sub(hour * DAY_MS / 24);
    (0..ACTIVITY_DAYS as u64).map(move |n| local_date(noon.saturating_sub(n * DAY_MS)))
}
pub fn save_activity(s: &mut State, dir: &str) {
    let oldest = past_days(s.now_ms).next_back().unwrap_or_default();
    if !s.stage.usage.save_activity(dir, &oldest) {
        s.notice = t!("Usage costs could not be saved.").into()
    }
}
/// The time of a moment today, the weekday within six days, else the date.
pub fn reset_label(seconds: i64, day: &str, now_ms: u64) -> String {
    if !(1..=9223372036).contains(&seconds) {
        return String::new();
    }
    let ms = seconds as u64 * 1000;
    let Some(t) = civil(ms, true).or_else(|| civil(ms, false)) else {
        return String::new();
    };
    if local_date(ms) == day {
        format!("{:02}:{:02}", t.tm_hour, t.tm_min)
    } else if ms > now_ms.saturating_add(6 * 86_400_000) {
        const MONTHS: [&str; 12] = [
            mark!("Jan"),
            mark!("Feb"),
            mark!("Mar"),
            mark!("Apr"),
            mark!("May"),
            mark!("Jun"),
            mark!("Jul"),
            mark!("Aug"),
            mark!("Sep"),
            mark!("Oct"),
            mark!("Nov"),
            mark!("Dec"),
        ];
        let month = MONTHS.get(t.tm_mon as usize).copied().unwrap_or_default();
        t!("{month} {day}", month = tr(month), day = t.tm_mday)
    } else {
        const DAYS: [&str; 7] = [
            mark!("Sun"),
            mark!("Mon"),
            mark!("Tue"),
            mark!("Wed"),
            mark!("Thu"),
            mark!("Fri"),
            mark!("Sat"),
        ];
        let day = DAYS.get(t.tm_wday as usize).copied();
        tr(day.unwrap_or_default()).into()
    }
}
pub fn usage_share(s: &State, data: &nimbeam_core::Reading, c: &Context) -> Option<u64> {
    let mut model = &s.setup.model;
    if s.setup.conductor == Agent::Antigravity
        && let Some(i) = s.at()
        && s.stage.threads[i].lead() == s.setup.lead()
    {
        model = &s.stage.threads[i].model
    }
    let chosen = if model.is_empty() { &c.model } else { model };
    if chosen.is_empty() {
        data.tightest(&unchosen_model(s, s.setup.lead()).0)
    } else {
        data.tightest(chosen)
    }
}
pub const CREDITS_URL: &str = "https://www.codebuddy.ai/profile/plans-usage";
pub const RESETS_URL: &str = "https://claude.ai/settings/usage";
pub fn poll_meters(
    s: &mut State,
    probes: &mut Vec<Probe>,
    dir: &str,
    now_ns: u64,
    visible: bool,
    wake: &Wake,
    open_url: impl FnOnce(&str) -> bool,
) -> Option<u64> {
    poll_status(s, now_ns, visible);
    if let Some(url) = s.meters.page.take()
        && !open_url(url)
    {
        s.notice = t!("The page could not be opened.").into()
    }
    if s.finding {
        return None;
    }
    let m = s.setup.lead();
    let page = s.in_settings && s.page.section == Section::Usage;
    let shown: Vec<_> = if page {
        s.usage_members().collect()
    } else {
        s.stage
            .available
            .iter()
            .copied()
            .filter(|&other| !s.in_settings && other == m)
            .collect()
    };
    let entering = page && !s.meters.checked_keys;
    s.meters.checked_keys = page;
    let changed = !page && s.meters.checked_lead != Some(m);
    s.meters.checked_lead = (!page && !s.in_settings && shown.contains(&m)).then_some(m);
    // The account on a host is known from the runs there.
    let here = page || !nimbeam_core::is_remote(&s.setup.folder);
    let u = &mut s.stage.usage;
    for &m in &shown {
        let keyed = matches!(m.agent, Agent::OpenCode | Agent::DeepSeek);
        let initial = if keyed {
            entering || changed
        } else {
            !u.accounts.contains_key(&m.key())
        };
        if here
            && m.can_read()
            && !u.reading.contains(&m)
            && (initial || s.meters.check_age && s.now_ms.saturating_sub(u.allowance(m).at) > 60000)
        {
            u.request(m)
        }
        if s.meters.check_age || u.waiting.contains(&m) {
            match nimbeam_core::desktop_resets(m, s.now_ms) {
                Some(saved) => u.desktop.insert(m.key(), saved),
                None => u.desktop.remove(&m.key()),
            };
        }
    }
    let next = if !probes.is_empty() || !u.waiting.is_empty() || u.resumed.is_some() {
        read_usage(&mut s.stage, probes, now_ns, wake)
    } else {
        None
    };
    let u = &mut s.stage.usage;
    if page || s.meters.open == Some(Meter::Usage) {
        s.meters.resets.clear();
        for &m in &shown {
            let data = u.allowance(m).data;
            let limits = data.limits.iter().map(|l| l.reset);
            let saved = data.resets.iter().chain(u.desktop.get(&m.key()));
            let saved = saved.flat_map(|r| r.list.iter().map(|r| r.expires));
            for at in limits.chain(saved) {
                let label = reset_label(at, &u.day, s.now_ms);
                s.meters.resets.insert(at, label);
            }
        }
    }
    s.meters.check_age = false;
    save_activity(s, dir);
    let u = &mut s.stage.usage;
    if u.unreadable {
        if s.notice.is_empty() {
            s.notice = t!("Usage costs could not be read.").into()
        }
    } else if !u.save_costs(dir) {
        s.notice = t!("Usage costs could not be saved.").into()
    }
    next
}
