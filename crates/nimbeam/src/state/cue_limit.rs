use super::*;
pub fn stale_continuation(g: &Stage, i: usize, k: usize) -> bool {
    let t = &g.threads[i];
    let c = &t.cues[k];
    c.fault.is_some()
        && (!can_retry(g, i)
            || t.failed_at.map(|e| e as u64) != c.fault
            || t.lead() != c.setup.lead()
            || t.run.is_some()
            || t.last_fault() != Some(c.setup.conductor))
}
pub fn continuation_ready(s: &mut State, i: usize, k: usize, due: u64) -> bool {
    let t = &s.stage.threads[i];
    let c = &t.cues[k];
    let m = c.setup.lead();
    if !s.stage.can_run(m) {
        s.guard.checks.remove(&t.id);
        s.stage.threads[i].cues[k].trigger = Trigger::Waiting;
        s.notice = t!("The cued agent is unavailable.").into();
        return false;
    }
    if !m.can_read() || !s.stage.usage.show_usage(m.agent) {
        return true;
    }
    let usage = &mut s.stage.usage;
    if s.guard.checks.get(&t.id) != Some(&c.id) {
        s.guard.checks.insert(t.id, c.id);
        usage.request(m);
        return false;
    }
    if usage.waiting.contains(&m) || usage.reading.contains(&m) {
        return false;
    }
    s.guard.checks.remove(&t.id);
    let a = usage.allowance(m);
    let model = if c.setup.model.is_empty() {
        t.context(m).model
    } else {
        c.setup.model.clone()
    };
    if !a.failed && a.at >= due {
        if let Some(next) = usage.cue_reset(&c.setup, &model, true) {
            s.stage.threads[i].cues[k].trigger = Trigger::Instant(next);
            return false;
        }
        if a.data.tightest(&model).is_some_and(|used| used < 100) {
            return true;
        }
    }
    s.stage.threads[i].cues[k].trigger = Trigger::Waiting;
    s.notice = t!("Could not confirm the limit reset. The cue is still waiting.").into();
    false
}
