pub use super::cue::{cue_button, cue_line, plan_button, quiet_time, retry_button};
use super::{
    theme::{Face, caption},
    usage_context::{context_mark, context_popup},
    widgets::*,
};
use crate::*;
use cpui::{Container, LineCap, Path, Rect, StrokeStyle, Ui};
use nimbeam_core::{Agent, Billing, Context, Member, Reading};
use nimbeam_locale::{t, tr};
use std::f32::consts::{FRAC_PI_2, TAU};

pub(super) use super::menus::DETAIL_W as METER_W;

pub(super) fn warning(level: f32, usual: Tone) -> Tone {
    if level > 0.9 {
        FAULT
    } else if level > 0.75 {
        WAIT
    } else {
        usual
    }
}

pub(super) fn tokens(n: u64) -> String {
    if n < 1000 {
        return n.to_string();
    }
    if n >= 999_500 {
        let t = n.saturating_add(50_000) / 100_000;
        return if t.is_multiple_of(10) {
            format!("{}M", t / 10)
        } else {
            format!("{}.{}M", t / 10, t % 10)
        };
    }
    let tenths = (n % 1000) / 100;
    if tenths == 0 || n >= 10_000 {
        format!("{}k", n.saturating_add(500) / 1000)
    } else {
        format!("{}.{tenths}k", n / 1000)
    }
}

pub(crate) fn usd(micros: u64) -> String {
    if micros > 0 && micros < 10_000 {
        return "<$0.01".into();
    }
    let c = micros.saturating_add(5000) / 10_000;
    format!("${}.{}{}", c / 100, (c / 10) % 10, c % 10)
}

pub(super) fn fullness(c: &Context) -> f32 {
    if c.size > 0 {
        (c.used as f32 / c.size as f32).min(1.)
    } else {
        0.
    }
}

pub(super) fn percent(level: f32) -> String {
    if level > 0. && level < 0.01 {
        "<1%".into()
    } else if level >= 1. {
        "100%".into()
    } else {
        format!("{}%", ((level * 100.).round() as u64).min(99))
    }
}

pub(super) fn meter_row<'u, 'a>(ui: &'u mut Ui<'a>, height: f32) -> Container<'u, 'a> {
    ui.row().w_fill().h(height).px(8).gap(8).items_center()
}

pub(super) fn right_aligned(at: Rect, width: f32) -> Rect {
    Rect::new(at.x + at.w - width, at.y, width, at.h)
}

pub(super) fn meter_note(ui: &mut Ui<'_>, look: &Look, text: &str) {
    meter_row(ui, MENU_H).children(|ui| {
        caption(ui, look, text, 13., Face::Regular, SOFT).w_fill();
    });
}

pub(super) fn meter_action(
    ui: &mut Ui<'_>,
    s: &State,
    look: &Look,
    mark: &str,
    label: &str,
    msg: MeterMsg,
    strong: bool,
) {
    let face = if strong {
        Face::Semibold
    } else {
        Face::Regular
    };
    let r = menu_row(ui, look, false).children(|ui| {
        menu_mark(ui, look, mark, if strong { INK } else { SOFT });
        menu_text(ui, look, label, INK, face);
        action(ui, label, false, MENU_H)
    });
    on(s, r, || Msg::Meter(msg));
}

/// Draws the context gauge and usage ring buttons in the composer bar with their popups.
pub fn meters(ui: &mut Ui<'_>, s: &State, look: &Look) {
    let m = s.setup.lead();
    if !s.stage.available.contains(&m) {
        return;
    }
    let c = s.window_usage();
    let a = s.stage.usage.allowance(m);
    if s.stage.commands.offers_compact(m.agent, &s.setup.folder)
        || m.agent == Agent::DeepSeek
        || c.tokens.is_some()
        || c.size > 0
        || s.stage.usage.windows.contains(&m.key())
    {
        let level = fullness(&c);
        let label = if c.size == 0 {
            t!("Context").into()
        } else {
            t!("Context, {percent} full", percent = percent(level))
        };
        let open = s.meters.open == Some(Meter::Context);
        let r = square(ui, look, &label, open, |ui| context_mark(ui, look, level));
        on(s, r, || Msg::Meter(MeterMsg::Open(Meter::Context)));
        if open {
            let at = right_aligned(r.rect(), METER_W);
            menu_at(ui, s, look, at, METER_W, |ui| context_popup(ui, s, look));
        }
    }
    if !s.stage.usage.show_usage(m.agent) {
        return;
    }
    if !m.can_read()
        && m.agent != Agent::WorkBuddy
        && c.tokens.is_none()
        && !s.stage.usage.windows.contains(&m.key())
    {
        return;
    }
    let share = usage_share(s, &a.data, &c);
    let paid = a.data.billing == Billing::Metered
        || !m.can_read() && s.stage.usage.totals(m, s.current).is_some();
    let label = usage_label(s, m, &a.data, &c, share, paid);
    let open = s.meters.open == Some(Meter::Usage);
    let r = square(ui, look, &label, open, |ui| {
        usage_mark(ui, look, m.agent, &a.data, share, paid)
    });
    on(s, r, || Msg::Meter(MeterMsg::Open(Meter::Usage)));
    if open {
        let at = right_aligned(r.rect(), METER_W);
        menu_at(ui, s, look, at, METER_W, |ui| usage_popup(ui, s, look));
    }
}

fn usage_label(
    s: &State,
    m: Member,
    data: &Reading,
    c: &Context,
    share: Option<u64>,
    paid: bool,
) -> String {
    if !data.balance.amounts.is_empty() {
        t!("Usage, {amount}", amount = data.balance.amounts.join(", "))
    } else if let Some(n) = share {
        t!("Usage, {n}% left", n = 100u64.saturating_sub(n))
    } else if paid && let Some((here, _, _)) = s.stage.usage.totals(m, s.current) {
        t!("Usage, {amount}", amount = usd(here))
    } else if let Some(n) = c.tokens {
        t!("Usage, {n} tokens", n = tokens(n))
    } else {
        t!("Usage").into()
    }
}

fn usage_mark(
    ui: &mut Ui<'_>,
    look: &Look,
    agent: Agent,
    data: &Reading,
    share: Option<u64>,
    paid: bool,
) {
    if agent == Agent::DeepSeek {
        if data.balance.currency.is_empty() {
            caption(ui, look, "¤", 16., Face::Medium, SOFT);
        } else {
            let mark = if data.balance.currency == "CNY" {
                "yensign"
            } else {
                "dollarsign"
            };
            let tone = if data.balance.available { SOFT } else { WAIT };
            symbol(ui, look, mark, 15., tone);
        }
        return;
    }
    if paid && share.is_none() {
        symbol(ui, look, "dollarsign", 15., SOFT);
        return;
    }
    let used = share.unwrap_or(100).min(100);
    let left = (100 - used) as f32 / 100.;
    let track = look.color(OFF);
    let colour = look.foreground(warning(used as f32 / 100., ACCENT));
    ui.canvas(16, 16).pointer_events_none().paint(|p| {
        let (center, radius) = ((8., 8.), 6.5);
        p.circle(center, radius, 2., track);
        if left >= 0.999 {
            p.circle(center, radius, 2., colour);
        } else if left > 0. {
            let path = arc_path(center, radius, -FRAC_PI_2, left * TAU);
            p.stroke_path(&path, StrokeStyle::new(2.).cap(LineCap::Round), colour);
        }
    });
}

fn arc_path(center: (f32, f32), radius: f32, start: f32, sweep: f32) -> Path {
    let mut path = Path::new();
    let segments = ((sweep.abs() / FRAC_PI_2).ceil() as usize).clamp(1, 4);
    let step = sweep / segments as f32;
    let k = (4. / 3.) * (step / 4.).tan();
    let mut angle = start;
    let (mut sy, mut sx) = angle.sin_cos();
    path.move_to(center.0 + radius * sx, center.1 + radius * sy);
    for _ in 0..segments {
        let next = angle + step;
        let (ny, nx) = next.sin_cos();
        let p1 = (
            center.0 + radius * (sx - k * sy),
            center.1 + radius * (sy + k * sx),
        );
        let p2 = (
            center.0 + radius * (nx + k * ny),
            center.1 + radius * (ny - k * nx),
        );
        path.cubic_to(
            p1.0,
            p1.1,
            p2.0,
            p2.1,
            center.0 + radius * nx,
            center.1 + radius * ny,
        );
        (angle, sx, sy) = (next, nx, ny);
    }
    path
}

fn age(now: u64, at: u64) -> String {
    let m = now.saturating_sub(at) / 60_000;
    if at == 0 {
        String::new()
    } else if m == 0 {
        t!("Just now").into()
    } else if m < 60 {
        t!("{m}m ago", m)
    } else if m < 1440 {
        t!("{h}h ago", h = m / 60)
    } else {
        t!("{d}d ago", d = m / 1440)
    }
}

fn usage_value(ui: &mut Ui<'_>, look: &Look, label: &str, value: &str, copy: &mut Option<String>) {
    if let Some(out) = copy {
        out.push_str(&format!("\n{label}: {value}"));
    }
    meter_row(ui, 26.).children(|ui| {
        caption(ui, look, label, 13., Face::Regular, INK).w_fill();
        digits(ui, look, value, 13., Face::Semibold, INK);
    });
}

fn refreshing(s: &State, m: Member) -> bool {
    s.stage.usage.waiting.contains(&m) || s.stage.usage.reading.contains(&m)
}

/// When the usage of an account was read, or why it is missing.
fn usage_age(s: &State, m: Member, a: &nimbeam_core::Allowance) -> String {
    if refreshing(s, m) {
        t!("Refreshing…").into()
    } else if a.failed && s.stage.signed.get(&m.key()) == Some(&false) {
        t!("Not signed in").into()
    } else if a.failed {
        t!("Refresh failed").into()
    } else {
        age(s.now_ms, a.at)
    }
}

fn usage_balance(
    ui: &mut Ui<'_>,
    s: &State,
    look: &Look,
    data: &Reading,
    copy: &mut Option<String>,
) {
    if data.balance.missing {
        let r = menu_row(ui, look, false).children(|ui| {
            menu_mark(ui, look, "key", SOFT);
            menu_text(ui, look, t!("Add API key"), INK, Face::Regular);
            action(ui, t!("Add API key"), false, MENU_H)
        });
        on(s, r, || Msg::Keys(KeyMsg::Open));
    }
    if !data.balance.amounts.is_empty() {
        usage_value(
            ui,
            look,
            t!("Balance"),
            &data.balance.amounts.join(", "),
            copy,
        );
    }
}

fn resets_label(count: u64) -> String {
    match count {
        0 => t!("No resets").into(),
        1 => t!("1 reset").into(),
        n => t!("{n} resets", n),
    }
}

/// The date on which the first saved reset expires, with all dates as the hint.
fn expiry(
    ui: &mut Ui<'_>,
    s: &State,
    look: &Look,
    saved: &nimbeam_core::Resets,
    copy: &mut Option<String>,
) {
    let date = |at: i64| s.meters.resets.get(&at).map_or("", String::as_str);
    let dates: Vec<_> = saved.list.iter().map(|r| date(r.expires)).collect();
    let Some(first) = dates.first().filter(|d| !d.is_empty()) else {
        return;
    };
    let (_, r) = ui.row().h(26).items_center().children_with_response(|ui| {
        let text = t!("Expires {date}", date = first);
        if let Some(out) = copy {
            out.push_str(&format!(" · {text}"));
        }
        digits(ui, look, &text, 12., Face::Regular, SOFT);
    });
    if dates.len() > 1 {
        let all: Vec<_> = dates.iter().filter(|d| !d.is_empty()).copied().collect();
        hint_label(
            ui,
            look,
            &r,
            &t!("Expire {dates}", dates = all.join(", ")),
            "",
        );
    }
}

/// The saved resets Claude Desktop last saw, when it saw them, and a link to the page that uses
/// them.
fn desktop_row(
    ui: &mut Ui<'_>,
    s: &State,
    look: &Look,
    saved: Option<&nimbeam_core::Resets>,
    copy: &mut Option<String>,
) {
    meter_row(ui, MENU_H).pr(0).children(|ui| {
        let label = saved.map_or(t!("Resets").into(), |r| resets_label(r.count));
        if let Some(out) = &mut *copy {
            out.push_str(&format!("\n{label}"));
        }
        caption(ui, look, &label, 13., Face::Regular, INK);
        if let Some(saved) = saved {
            let (_, r) = ui.row().h(26).items_center().children_with_response(|ui| {
                let text = age(s.now_ms, saved.seen);
                if !text.is_empty()
                    && let Some(out) = &mut *copy
                {
                    out.push_str(&format!(" · {text}"));
                }
                digits(ui, look, &text, 12., Face::Regular, SOFT);
            });
            hint_label(ui, look, &r, t!("Last seen in Claude Desktop"), "");
        }
        ui.spacer();
        if let Some(saved) = saved {
            expiry(ui, s, look, saved, copy)
        }
        let r = icon_button(ui, look, "arrow.up.right", t!("Open Usage on claude.ai"));
        on(s, r, || Msg::Meter(MeterMsg::Page(RESETS_URL)));
    });
}

/// The saved resets of an account and a button that uses the one that expires first.
fn reset_row(
    ui: &mut Ui<'_>,
    s: &State,
    look: &Look,
    m: Member,
    data: &Reading,
    copy: &mut Option<String>,
) {
    if m.agent == Agent::Claude {
        if data.billing == Billing::Subscription {
            desktop_row(ui, s, look, s.stage.usage.desktop.get(&m.key()), copy);
        }
        return;
    }
    let Some(saved) = &data.resets else { return };
    let attempt = s.stage.usage.attempts.get(&m.key());
    let running = attempt.is_some_and(|a| a.note.is_none());
    let label = resets_label(saved.count);
    if let Some(out) = &mut *copy {
        out.push_str(&format!("\n{label}"));
        if running {
            out.push_str(&format!(" · {}", t!("Resetting…")))
        } else if let Some(note) = attempt.and_then(|a| a.note).map(tr) {
            out.push_str(&format!(" · {note}"))
        }
    }
    let ready = data.can_reset(s.now_ms);
    let idle = running || saved.count == 0;
    // The padding of the button takes the place of the one of the row.
    let pad = if idle { 8. } else { 0. };
    meter_row(ui, MENU_H).pr(pad).children(|ui| {
        caption(ui, look, &label, 13., Face::Regular, INK).w_fill();
        if saved.count == 0 {
            return;
        }
        if running {
            caption(ui, look, t!("Resetting…"), 12., Face::Regular, SOFT);
            return;
        }
        if let Some(note) = attempt.and_then(|a| a.note).map(tr) {
            caption(ui, look, note, 12., Face::Regular, WAIT);
        } else {
            expiry(ui, s, look, saved, copy)
        }
        let tone = if ready { ACCENT } else { FAINT };
        let (r, whole) = menu_item(ui, look, false, 8.)
            .h(26)
            .children_with_response(|ui| {
                caption(ui, look, t!("Use"), 13., Face::Medium, tone);
                let theme = cpui::Theme {
                    control_height: 26.,
                    ..ui.theme()
                };
                ui.row().absolute().inset(0).children(|ui| {
                    ui.with_theme(theme, |ui| {
                        ui.button("")
                            .link()
                            .w_fill()
                            .disabled(!ready)
                            .aria_label(t!("Use a reset"))
                            .response()
                    })
                })
            });
        if ready {
            on(s, r, || Msg::Meter(MeterMsg::UseReset(m)));
        } else {
            hint_label(ui, look, &whole, t!("Needs less than 80% left"), "");
        }
    });
}

fn usage_popup(ui: &mut Ui<'_>, s: &State, look: &Look) {
    let m = s.setup.lead();
    account_usage(ui, s, look, m, true, s.stage.usage.totals(m, s.current));
}

pub(super) fn account_usage(
    ui: &mut Ui<'_>,
    s: &State,
    look: &Look,
    m: Member,
    popup: bool,
    totals: Option<(u64, u64, u64)>,
) {
    let empty = nimbeam_core::Allowance::default();
    let a = s.stage.usage.accounts.get(&m.key()).unwrap_or(&empty);
    let data = &a.data;
    let label = s.settings.label(m);
    let shown = ui.local("over_usage", || false);
    let (_, area) = ui.column().w_fill().children_with_response(|ui| {
        let mut note = usage_age(s, m, a);
        let special = matches!(m.agent, Agent::DeepSeek | Agent::WorkBuddy);
        let context = popup.then(|| s.window_usage());
        let costs = totals.filter(|_| data.billing == Billing::Metered || !m.can_read());
        let go = m == nimbeam_core::OPENCODE_USAGE;
        let missing = (!go || s.stage.usage.opencode_stats.is_none())
            && data.limits.is_empty()
            && data.balance.amounts.is_empty()
            && !data.balance.missing
            && costs.is_none()
            && data.resets.is_none()
            && context
                .as_ref()
                .is_none_or(|c| c.tokens.is_none() && c.credits.is_empty());
        if missing && note.is_empty() {
            note = t!("No usage data yet").into();
        }
        let mut copy = meter_row(ui, 34.).pr(4).children(|ui| {
            face(ui, s, look, m.agent, 20.);
            caption(ui, look, label, 14., Face::Semibold, INK)
                .aria_label(label)
                .w_fill()
                .aria_role(cpui::accesskit::Role::Heading);
            caption(ui, look, &note, 12., Face::Regular, SOFT);
            let clicked = ui.row().size(32, 34).children(|ui| {
                let name = t!("Copy usage for {name}", name = label);
                block_corner(ui, look, shown, &[("doc.on.doc", &name)]).is_some()
            });
            if m.can_read() {
                let hint = if popup {
                    t!("Refresh usage").into()
                } else {
                    t!("Refresh {name}", name = label)
                };
                let r = icon_button(ui, look, "arrow.clockwise", &hint);
                on(s, r, || Msg::Meter(MeterMsg::Refresh(m)));
            }
            clicked.then(|| {
                if note.is_empty() {
                    label.to_owned()
                } else {
                    format!("{label} · {note}")
                }
            })
        });
        usage_limits(ui, s, look, data, &mut copy);
        if go && let Some((n, cost)) = s.stage.usage.opencode_stats {
            let amount = format!("{} · {}", t!("{n} tokens", n = tokens(n)), usd(cost));
            usage_value(ui, look, t!("All projects · 30 days"), &amount, &mut copy);
        }
        reset_row(ui, s, look, m, data, &mut copy);
        if special || !popup {
            usage_balance(ui, s, look, data, &mut copy);
        }
        if let Some(c) = context {
            if (special || costs.is_none() && data.limits.is_empty())
                && let Some(n) = c.tokens
            {
                let name = if m.agent == Agent::WorkBuddy {
                    t!("Context tokens")
                } else {
                    t!("Tokens")
                };
                usage_value(ui, look, name, &tokens(n), &mut copy)
            }
            if m.agent == Agent::WorkBuddy {
                if !c.credits.is_empty() {
                    usage_value(ui, look, t!("Credits used"), &c.credits, &mut copy);
                }
                if let Some((here, _, _)) = totals {
                    usage_value(ui, look, t!("This conversation"), &usd(here), &mut copy);
                }
                meter_action(
                    ui,
                    s,
                    look,
                    "arrow.up.right",
                    t!("Credits"),
                    MeterMsg::Page(CREDITS_URL),
                    false,
                );
            }
        }
        if (!popup || !special)
            && let Some((here, today, month)) = costs
        {
            if popup && s.current.is_some() {
                usage_value(ui, look, t!("This conversation"), &usd(here), &mut copy);
            }
            usage_value(ui, look, t!("Today"), &usd(today), &mut copy);
            usage_value(ui, look, t!("This month"), &usd(month), &mut copy);
        }
        if let Some(text) = copy {
            ui.copy_text(text)
        }
    });
    if area.hovered() != shown {
        ui.local_mut("over_usage", || false, |value| *value = area.hovered());
        ui.request_repaint()
    }
}

fn usage_limits(
    ui: &mut Ui<'_>,
    s: &State,
    look: &Look,
    data: &Reading,
    copy: &mut Option<String>,
) {
    let mut group = "";
    for (i, l) in data.limits.iter().enumerate() {
        if l.group != group {
            group = &l.group;
            if !group.is_empty() {
                if let Some(out) = &mut *copy {
                    out.push_str(&format!("\n{}", tr(group)));
                }
                meter_row(ui, 26.).children(|ui| {
                    caption(ui, look, tr(group), 12., Face::Medium, SOFT).w_fill();
                });
            }
        }
        ui.key(i, |ui| {
            let name = &*l.label();
            let left = 100u64.saturating_sub(l.used);
            let reset = s
                .meters
                .resets
                .get(&l.reset)
                .map(String::as_str)
                .unwrap_or("");
            let amount = t!("{left}% left", left);
            if let Some(out) = &mut *copy {
                out.push_str(&format!("\n{name}: {amount}"));
                if !reset.is_empty() {
                    out.push_str(&format!(" · {}", t!("Resets {date}", date = reset)));
                }
            }
            let amount_font = look.font(12., Face::Semibold, false).tabular_nums();
            let reset_font = look.font(12., Face::Regular, false).tabular_nums();
            let amount_w = ui
                .font_system()
                .measure(amount_font, &amount)
                .ceil()
                .max(68.);
            let reset_w = (ui.font_system().measure(reset_font, reset).ceil()
                + symbol_box("clock", 11.)
                + 4.)
                .max(64.);
            let name_w = ui
                .font_system()
                .measure(look.font(13., Face::Regular, false), name)
                .ceil();
            let room = ui.available_width();
            let bar = (room * 0.25)
                .round()
                .clamp(60., 140.)
                .min((room - amount_w - reset_w - 40. - name_w).max(16.));
            let tone = warning(l.used as f32 / 100., ACCENT);
            let (_, row) = meter_row(ui, MENU_H).children_with_response(|ui| {
                caption(ui, look, name, 13., Face::Regular, INK).w_fill();
                ui.row()
                    .size(bar, 5)
                    .rounded(look.radius(2.))
                    .bg(look.color(LINE))
                    .children(|ui| {
                        if left > 0 {
                            ui.row()
                                .w((bar * left as f32 / 100.).round().max(1.))
                                .h_fill()
                                .rounded(look.radius(2.))
                                .bg(look.color(tone))
                                .children(|_| {});
                        }
                    });
                digits(ui, look, &amount, 12., Face::Semibold, INK).w(amount_w);
                ui.row()
                    .w(reset_w)
                    .justify_end()
                    .items_center()
                    .gap(4)
                    .children(|ui| {
                        if !reset.is_empty() {
                            symbol(ui, look, "clock", 11., SOFT);
                            digits(ui, look, reset, 12., Face::Regular, SOFT);
                        }
                    });
            });
            let hint = if reset.is_empty() {
                name.into()
            } else {
                format!("{name} · {}", t!("Resets {date}", date = reset))
            };
            hint_label(ui, look, &row, &hint, "");
        });
    }
}
