use super::player::{deliver, finish, listen, start, start_fault};
use crate::*;
use nimbeam_locale::{mark, t};
use std::path::Path;

/// Drain ready output and return the next absolute deadline in nanoseconds.
pub fn conduct(g: &mut Stage, players: &mut Vec<Player>, now_ns: u64, wake: &Wake) -> Option<u64> {
    g.now_ns = now_ns;
    let stops = std::mem::take(&mut g.stops);
    g.halt_preparations(&stops);
    let deliveries = std::mem::take(&mut g.deliveries);
    let queued = g.jobs.len();

    let mut i = 0;
    while i < players.len() {
        let p = &mut players[i];
        let seat = p.seat;
        deliver(p, &deliveries, g, now_ns);
        if stops.contains(&seat.thread) {
            quit(players.remove(i));
            g.ended(seat, Outcome::Stopped);
        } else if seat.part.is_some() && !g.can_run(seat.member()) {
            quit(players.remove(i));
            g.hear(seat, Event::Fault(score_fault(seat.member())));
            g.ended(seat, Outcome::Failed);
        } else if p.next_due().is_some_and(|until| now_ns >= until) || listen(p, g, now_ns, wake) {
            finish(players.remove(i), g, wake);
        } else {
            i += 1;
        }
    }

    let parted = players.iter().filter(|p| p.is_parted());
    g.parted = parted.map(|p| p.seat.thread).collect();

    let dir = timeline_dir();
    g.hear_saves(&dir);
    let mut due = players.iter().filter_map(Player::next_due).min();
    for (index, mut job) in std::mem::take(&mut g.jobs).into_iter().enumerate() {
        job.mode = job.mode.allowed(g.allow_bypass);
        let seat = job.seat;
        if stops.contains(&seat.thread) {
            g.ended(seat, Outcome::Stopped);
            continue;
        }
        if job.mode != Mode::ReadOnly && !job.checked {
            if job.checkpoint_due > 0 {
                due = Some(due.map_or(job.checkpoint_due, |d| d.min(job.checkpoint_due)));
            } else if index >= queued {
                wake.request();
            }
            g.jobs.push(job);
            continue;
        }
        if !remote::is_remote(&job.folder) && !g.usage.key_ready(seat.agent, wake) {
            g.jobs.push(job);
            continue;
        }
        if let Some(i) = g.find(seat.thread)
            && g.threads[i].entry_count() > 0
        {
            g.threads[i].run = Some(run_mark(&job, g.threads[i].phase));
            if job.mark == Mark::None || job.mark == Mark::Waiting && !saving(&dir, seat.thread) {
                save_later(&dir, &g.threads[i], false);
                job.mark = Mark::Waiting
            }
            if job.mark == Mark::Waiting {
                g.jobs.push(job);
                continue;
            }
        }
        g.live.push(seat);
        g.heard_ns.insert(seat.thread, now_ns);
        g.began_ns.entry(seat.thread).or_insert(now_ns);
        let Some(i) = g.find(seat.thread) else {
            g.ended(seat, Outcome::Stopped);
            continue;
        };
        let phase = g.threads[i].phase;
        if (seat.part.is_some() || phase == Phase::Finale)
            && (!g.can_run(seat.member()) || !remote::finds(&job.folder, seat.agent))
        {
            g.hear(seat, Event::Fault(score_fault(seat.member())));
            g.ended(seat, Outcome::Failed);
            continue;
        }
        g.threads[i].run = Some(run_mark(&job, phase));
        if job.mark == Mark::Failed {
            let error = if job.from_cue {
                mark!("The queued cue could not be saved. Nothing was sent.")
            } else {
                mark!("The run could not be saved. Nothing was sent.")
            };
            g.hear(seat, Event::Fault(error.into()));
            g.ended(seat, Outcome::Failed);
            continue;
        }
        if !job.folder.is_empty()
            && !remote::is_remote(&job.folder)
            && matches!(Path::new(&job.folder).try_exists(), Ok(false))
        {
            let error = t!("The folder {folder} no longer exists.", folder = job.folder);
            g.hear(seat, Event::Fault(error));
            g.ended(seat, Outcome::Failed);
            continue;
        }
        g.equip(i, &mut job);
        if !job.compact {
            let services = g.services.as_mut();
            job.services = services.and_then(|s| s.admit(seat, job.mode, &job.folder));
        }
        match start(job, &g.usage, &mut g.resting, wake) {
            Ok(player) => players.push(player),
            Err(err) => {
                start_fault(g, seat, &err);
                g.ended(seat, Outcome::Failed);
            }
        }
    }
    let ready = |w: &Preparation| matches!(w.step, PreparationStep::Merge | PreparationStep::Setup);
    if g.preparations.iter().any(ready) {
        wake.request();
    }
    due
}
