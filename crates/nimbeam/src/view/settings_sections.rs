use super::common::digits;
use super::palettes::*;
use super::theme::{Face, Look, caption};
use super::widgets::*;
use crate::{SECTIONS, Section, local_date};
use cpui::{Response, Sizing, Ui};
use nimbeam_core::ThreadSize;
use nimbeam_locale::t;

pub fn sections(
    ui: &mut Ui<'_>,
    look: &Look,
    sidebar_width: f32,
    current: Section,
) -> (bool, Option<Section>) {
    ui.column()
        .w(sidebar_width)
        .h_fill()
        .p(10)
        .pt(0)
        .gap(8)
        .children(|ui| {
            let back = ui
                .row()
                .w_fill()
                .h(45)
                .items_end()
                .justify_end()
                .pr(2)
                .pb(6)
                .drag_window()
                .children(|ui| {
                    icon_button(ui, look, "chevron.left", t!("Back to Timeline")).clicked()
                });
            let mut chosen = None;
            let alpha = arriving(ui);
            ui.scroll().fill().opacity(alpha).children(|ui| {
                ui.column().w_fill().gap(2).children(|ui| {
                    for section in SECTIONS.into_iter().filter(|s| !s.is_page()) {
                        if section.starts_group() {
                            ui.row().h(6).children(|_| {});
                        }
                        let on = current == section;
                        let h = look.spacing(32.);
                        let r = menu_item(ui, look, on, 8.).h(h).w_fill().children(|ui| {
                            caption(
                                ui,
                                look,
                                section.title(),
                                13.,
                                if on { Face::Semibold } else { Face::Regular },
                                INK,
                            );
                            action(ui, section.title(), on, h)
                        });
                        if r.clicked() {
                            chosen = Some(section)
                        }
                    }
                });
            });
            (back, chosen)
        })
}
pub fn heading(ui: &mut Ui<'_>, look: &Look, text: &str) {
    caption(ui, look, text, 12., Face::Medium, SOFT)
        .aria_role(cpui::accesskit::Role::Heading)
        .aria_label(text);
}
/// A line and the name of the rows below it.
pub fn group(ui: &mut Ui<'_>, look: &Look, text: &str) {
    menu_rule(ui, look);
    ui.column().w_fill().px(8).pt(6).pb(4).children(|ui| {
        heading(ui, look, text);
    });
}
pub fn setting_row<R>(
    ui: &mut Ui<'_>,
    look: &Look,
    label: &str,
    control: impl FnOnce(&mut Ui<'_>) -> R,
) -> R {
    ui.row()
        .w_fill()
        .h(look.spacing(40.))
        .items_center()
        .gap(6)
        .px(8)
        .children(|ui| {
            menu_text(ui, look, label, INK, Face::Regular);
            control(ui)
        })
}
pub fn switch_row(ui: &mut Ui<'_>, look: &Look, label: &str, on: bool) -> Response {
    setting_row(ui, look, label, |ui| on_off(ui, look, label, on))
}
pub fn value_row(ui: &mut Ui<'_>, look: &Look, label: &str, value: &str, open: bool) -> Response {
    let r = setting_row(ui, look, label, |ui| {
        menu_item(ui, look, open, 8.)
            .size(176, MENU_H)
            .when(!open, |st| st.bg(look.color(MIST)))
            .focus_within(|st| st.ring(1, look.color(ACCENT)))
            .gap(6)
            .children(|ui| {
                if label == t!("Accent") {
                    disc(ui, look.color(ACCENT), 12.)
                }
                caption(ui, look, value, 13., Face::Regular, INK)
                    .tabular_nums(true)
                    .w_fill();
                symbol(ui, look, "chevron.down", 10., FAINT);
                action(ui, &format!("{label}, {value}"), open, MENU_H)
            })
    });
    long_hint(ui, look, &r, value, open);
    r
}
/// Shows a value that is cut off in its control.
pub fn long_hint(ui: &mut Ui<'_>, look: &Look, r: &Response, value: &str, open: bool) {
    let font = look.font(13., Face::Regular, false);
    if !open && ui.font_system().measure(font, value) > 128. {
        hint_label(ui, look, r, value, "");
    }
}
pub fn option_row(ui: &mut Ui<'_>, look: &Look, label: &str, on: bool) -> Response {
    menu_row(ui, look, false).children(|ui| {
        menu_text(ui, look, label, INK, Face::Regular);
        menu_check(ui, look, on);
        action(ui, label, on, MENU_H)
    })
}
pub fn archived_row(
    ui: &mut Ui<'_>,
    look: &Look,
    id: u64,
    title: &str,
    folder: &str,
) -> (Response, Response) {
    ui.key(id, |ui| {
        ui.row()
            .w_fill()
            .h(52)
            .items_center()
            .gap(6)
            .px(8)
            .children(|ui| {
                ui.column().w_fill().gap(4).children(|ui| {
                    let name = caption(ui, look, title, 13., Face::Regular, INK)
                        .w_fill()
                        .line_height(17)
                        .response();
                    hint_label(ui, look, &name, title, "");
                    caption(ui, look, folder, 12., Face::Regular, FAINT)
                        .w_fill()
                        .line_height(15);
                });
                digits(ui, look, &local_date(id), 12., Face::Regular, SOFT);
                (
                    icon_button(ui, look, "arrow.uturn.backward", t!("Restore thread")),
                    icon_button(ui, look, "trash", t!("Delete thread")),
                )
            })
    })
}

pub fn size_label(bytes: u64) -> String {
    match bytes {
        0 => "0 KB".into(),
        1..1_000_000 => format!("{} KB", bytes.div_ceil(1000)),
        1_000_000..1_000_000_000 => format!("{:.1} MB", bytes as f64 / 1e6),
        _ => format!("{:.1} GB", bytes as f64 / 1e9),
    }
}

/// A thread in the list of sizes. A click opens it.
pub fn size_row(ui: &mut Ui<'_>, look: &Look, t: &ThreadSize, folder: &str) -> Response {
    let size = size_label(t.bytes);
    let r = menu_item(ui, look, false, 8.)
        .w_fill()
        .h(46)
        .gap(8)
        .children(|ui| {
            ui.column().w_fill().gap(2).children(|ui| {
                caption(ui, look, &t.title, 13., Face::Regular, INK)
                    .w_fill()
                    .line_height(17);
                caption(ui, look, folder, 12., Face::Regular, FAINT)
                    .w_fill()
                    .line_height(15);
            });
            if t.archived {
                symbol(ui, look, "archivebox", 13., FAINT)
            }
            digits(ui, look, &size, 12., Face::Regular, SOFT).w(72);
            let label = if t.archived {
                t!("{thread}, {size}, archived", thread = t.title, size)
            } else {
                format!("{}, {size}", t.title)
            };
            action(ui, &label, false, 46.)
        });
    hint_label(ui, look, &r, &t.title, "");
    r
}

/// A minus or plus button, off at the end of its range.
pub fn step_button(ui: &mut Ui<'_>, look: &Look, mark: &str, label: &str, on: bool) -> Response {
    let area = ui.row().w(Sizing::Fit).disabled(!on);
    let area = area.opacity(if on { 1. } else { 0.4 });
    area.children(|ui| icon_button(ui, look, mark, label))
}

pub fn font_rows(
    ui: &mut Ui<'_>,
    look: &Look,
    setting: &str,
    family: &str,
    [label, decrease, increase]: [&str; 3],
    (size, range): (u64, std::ops::RangeInclusive<u64>),
    open: bool,
) -> (Response, Option<u64>) {
    let family = if family.is_empty() {
        t!("System")
    } else {
        family
    };
    let menu = value_row(ui, look, setting, family, open);
    let change = setting_row(ui, look, label, |ui| {
        let smaller = step_button(ui, look, "minus", decrease, size > *range.start());
        digits(ui, look, &format!("{size} pt"), 13., Face::Medium, SOFT)
            .text_align(cpui::Align::Center)
            .w(42)
            .line_height(18);
        let larger = step_button(ui, look, "plus", increase, size < *range.end());
        if smaller.clicked() {
            size.checked_sub(1)
        } else if larger.clicked() {
            size.checked_add(1)
        } else {
            None
        }
    });
    (menu, change)
}

pub fn theme_option(ui: &mut Ui<'_>, look: &Look, dark: bool, t: &Swatch, on: bool) -> Response {
    let p = t.mode(dark);
    menu_row(ui, look, false).children(|ui| {
        ui.row()
            .size(46, 20)
            .center()
            .gap(3)
            .bg(colour(p.rgba[PAPER.slot as usize]))
            .border(1, look.color(LINE))
            .rounded(look.radius(4.))
            .children(|ui| {
                for tone in [INK, ACCENT, DONE] {
                    ui.row()
                        .size(8, 8)
                        .rounded(4)
                        .bg(colour(p.rgba[tone.slot as usize]))
                        .children(|_| {});
                }
            });
        menu_text(ui, look, &t.name, INK, Face::Regular);
        menu_check(ui, look, on);
        action(ui, &t.name, on, MENU_H)
    })
}

fn accent_options(ui: &mut Ui<'_>, look: &Look, chosen: &str) -> Option<&'static str> {
    let choices = if look.dark {
        [
            "#6d9bff", "#b799ff", "#f290c2", "#ff867c", "#f9a35d", "#dbc55e", "#5ac68b", "#54c7cc",
        ]
    } else {
        [
            "#205bd5", "#7140b6", "#ae3471", "#b73432", "#ad4c10", "#826600", "#19744c", "#08727b",
        ]
    };
    ui.row().w_fill().h(34).gap(4).center().children(|ui| {
        let mut selected = None;
        for text in choices {
            let on = text.eq_ignore_ascii_case(chosen);
            let r = menu_item(ui, look, false, 0.)
                .size(24, 26)
                .when(on, |st| st.ring(1, look.color(INK)))
                .center()
                .children(|ui| {
                    ui.row()
                        .size(20, 20)
                        .rounded(10)
                        .bg(colour(hex_color(text).unwrap_or_default()))
                        .children(|_| {});
                    action(ui, &t!("Accent {color}", color = text), on, 26.)
                });
            hint_label(ui, look, &r, text, "");
            if r.clicked() {
                selected = Some(text)
            }
        }
        selected
    })
}

pub fn theme_menu(
    ui: &mut Ui<'_>,
    look: &Look,
    dark: bool,
    name: &str,
    own: &[Swatch],
    first: usize,
) -> Option<String> {
    let count = THEMES.len() + own.len();
    let start = first.min(count);
    let end = (start + (ui.window_size().1 / MENU_H) as usize + 8).min(count);
    let mut selected = None;
    space(ui, start);
    for t in THEMES.iter().chain(own).take(end).skip(start) {
        if ui
            .key(t.name.as_ref(), |ui| {
                theme_option(ui, look, dark, t, t.name == name)
            })
            .clicked()
        {
            selected = Some(t.name.to_string())
        }
    }
    space(ui, count - end);
    selected
}

fn space(ui: &mut Ui<'_>, count: usize) {
    if count > 0 {
        ui.row().w_fill().h(count as f32 * MENU_H).children(|_| {});
    }
}

/// The field at the top of a menu. True once its valid text is entered.
pub fn field_row(
    ui: &mut Ui<'_>,
    look: &Look,
    field: &mut String,
    hint: &str,
    label: &str,
    valid: bool,
    apply: Option<&str>,
) -> bool {
    let theme = cpui::Theme {
        foreground: look.color(if valid { INK } else { FAULT }),
        ..ui.theme()
    };
    ui.row()
        .w_fill()
        .h(36)
        .px(4)
        .gap(4)
        .items_center()
        .children(|ui| {
            let submitted = ui
                .row()
                .w_fill()
                .h(28)
                .rounded(look.radius(6.))
                .px(8)
                .bg(look.color(MIST))
                .focus_within(|st| st.ring(1, look.color(ACCENT)))
                .children(|ui| {
                    let r = ui.with_theme(theme, |ui| {
                        ui.text_input(field)
                            .w_fill()
                            .h(28)
                            .unframed()
                            .placeholder(hint)
                            .aria_label(label)
                            .response()
                    });
                    if ui.local("opened", || true) {
                        ui.focus(&r);
                        ui.select_text(&r, 0..field.len())
                    }
                    ui.local_mut("opened", || true, |new| *new = false);
                    r.submitted()
                });
            valid
                && apply
                    .is_some_and(|a| icon_button(ui, look, "checkmark", a).clicked() || submitted)
        })
}

pub fn appearance_menu(
    ui: &mut Ui<'_>,
    look: &Look,
    field: &mut String,
    hex: bool,
    chosen: &str,
    families: &[String],
    first: usize,
) -> Option<String> {
    let apply = if hex {
        let valid = hex_color(field).is_some();
        let label = t!("Accent colour");
        field_row(
            ui,
            look,
            field,
            "#rrggbb",
            label,
            valid,
            Some(t!("Apply accent")),
        )
    } else {
        field_row(
            ui,
            look,
            field,
            t!("Filter fonts"),
            t!("Filter fonts"),
            true,
            None,
        )
    };
    if hex {
        if !field.is_empty() && hex_color(field).is_none() {
            ui.row().w_fill().px(8).py(4).children(|ui| {
                caption(
                    ui,
                    look,
                    t!("Use a hex colour such as #205bd5"),
                    12.,
                    Face::Regular,
                    FAULT,
                );
            });
        }
        let preset = accent_options(ui, look, chosen);
        let default = option_row(ui, look, t!("Theme default"), chosen.is_empty());
        if default.clicked() {
            return Some(String::new());
        }
        if apply && hex_color(field).is_some() {
            return Some(field.clone());
        }
        return preset.map(str::to_owned);
    }
    let mut selected = option_row(ui, look, t!("System"), chosen.is_empty())
        .clicked()
        .then(String::new);
    let filter = field.to_lowercase();
    let end = first.saturating_add((ui.window_size().1 / MENU_H) as usize + 8);
    let mut count = 0;
    for family in families {
        let (name, aliases) = family.split_once('\t').unwrap_or((family, ""));
        if !filter.is_empty() && !family.to_lowercase().contains(&filter) {
            continue;
        }
        if count == first {
            space(ui, first)
        }
        if (first..end).contains(&count) {
            let alias = aliases
                .split('\t')
                .find(|a| a.to_lowercase().contains(&filter))
                .filter(|_| !name.to_lowercase().contains(&filter));
            let label = &alias.map_or_else(|| name.to_owned(), |a| format!("{a}  {name}"));
            if ui
                .key(name, |ui| option_row(ui, look, label, name == chosen))
                .clicked()
            {
                selected = Some(name.to_owned());
            }
        }
        count += 1;
    }
    if count == 0 && !filter.is_empty() {
        ui.row()
            .w_fill()
            .px(8)
            .h(MENU_H)
            .items_center()
            .children(|ui| {
                caption(ui, look, t!("No matching fonts"), 12., Face::Regular, SOFT);
            });
    }
    space(ui, count.saturating_sub(end));
    selected
}

pub fn confirm_popup(
    ui: &mut Ui<'_>,
    look: &Look,
    title: &str,
    accept: (&str, Tone),
    warning: &str,
) -> Option<bool> {
    choice_popup(ui, look, title, accept, warning, None).map(|answer| answer == Answer::Accept)
}

#[derive(Clone, Copy, PartialEq)]
pub enum Answer {
    Cancel,
    Accept,
    Other,
}

/// Asks with a way between the two answers.
pub fn choice_popup(
    ui: &mut Ui<'_>,
    look: &Look,
    title: &str,
    (accept, tone): (&str, Tone),
    warning: &str,
    other: Option<&str>,
) -> Option<Answer> {
    let (w, h) = ui.window_size();
    let dismiss = outside_dialog(ui, look);
    let width = 344.;
    let top = (h - if warning.is_empty() { 104. } else { 158. }) / 2.;
    popup(ui, look, (w - width) / 2., top, width, false, |ui| {
        ui.row()
            .w_fill()
            .min_h(48)
            .px(12)
            .py(6)
            .items_center()
            .children(|ui| {
                super::theme::ink(ui, look, title, 14., Face::Semibold, INK, false)
                    .w(width - 24.)
                    .aria_role(cpui::accesskit::Role::Heading);
            });
        if !warning.is_empty() {
            ui.column().w_fill().px(12).children(|ui| {
                super::theme::ink(ui, look, warning, 13., Face::Regular, SOFT, false)
                    .w(width - 24.);
            });
        }
        ui.row()
            .w_fill()
            .justify_end()
            .gap(8)
            .px(12)
            .pt(12)
            .pb(8)
            .children(|ui| {
                let cancel = chip(ui, look, t!("Cancel"), |_| {});
                if ui.local_mut("begin", || true, std::mem::take) {
                    ui.focus(&cancel)
                }
                let other = other.is_some_and(|label| chip(ui, look, label, |_| {}).clicked());
                let ok = main_button(ui, look, accept, tone);
                if dismiss || cancel.clicked() {
                    Some(Answer::Cancel)
                } else if other {
                    Some(Answer::Other)
                } else if ok.clicks() == 1 {
                    Some(Answer::Accept)
                } else {
                    None
                }
            })
    })
    .0
}
