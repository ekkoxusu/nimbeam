use super::*;
use nimbeam_link::{Limit, Meter};

pub(super) fn refresh(s: &mut State) {
    let members = s.usage_members().collect::<Vec<_>>();
    let usage = &mut s.stage.usage;
    for m in members {
        if m.can_read()
            && !usage.reading.contains(&m)
            && !usage.attempts.contains_key(&m.key())
            && usage
                .accounts
                .get(&m.key())
                .is_none_or(|a| s.now_ms.saturating_sub(a.at) > 60_000)
        {
            usage.request(m)
        }
    }
}

pub(super) fn meters(s: &State) -> Vec<Meter> {
    let u = &s.stage.usage;
    s.usage_members()
        .filter(|m| u.show_usage(m.agent))
        .map(|m| {
            let a = u.allowance(m);
            let reading = u.waiting.contains(&m) || u.reading.contains(&m);
            let limits: Vec<_> = a
                .data
                .limits
                .iter()
                .map(|l| Limit {
                    name: if l.group.is_empty() {
                        l.label().into()
                    } else {
                        format!("{} · {}", tr(&l.group), l.label())
                    },
                    used: l.used.min(100) as u8,
                    reset: crate::reset_label(l.reset, &u.day, s.now_ms),
                })
                .collect();
            let note = if a.failed {
                if s.stage.signed.get(&m.key()) == Some(&false) {
                    t!("Not signed in")
                } else {
                    t!("Refresh failed")
                }
                .into()
            } else if !a.data.balance.amounts.is_empty() {
                t!(
                    "Balance {amounts}",
                    amounts = a.data.balance.amounts.join(", ")
                )
            } else if a.data.balance.missing {
                t!("Add an API key on the computer.").into()
            } else if let Some((_, today, month)) = u.totals(m, None) {
                use crate::view::usage::usd;
                t!(
                    "Today {today} · This month {month}",
                    today = usd(today),
                    month = usd(month)
                )
            } else if let Some(cost) = a.data.money() {
                crate::view::usage::usd(cost)
            } else if limits.is_empty() && !reading {
                t!("No usage data yet").into()
            } else {
                String::new()
            };
            Meter {
                agent: s.settings.label(m).into(),
                logo: logo(m.agent),
                limits,
                note,
                reading,
            }
        })
        .collect()
}
