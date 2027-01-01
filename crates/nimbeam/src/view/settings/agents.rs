use crate::view::{
    theme::{Face, caption, ink},
    widgets::*,
};
use crate::*;
use cpui::{Key, Rect, Sizing, Ui, accesskit::Role};
use nimbeam_core::{Agent, ENSEMBLE, Member};
use nimbeam_locale::t;

/// Installed and missing agents with switches and account management popups.
pub(super) fn agents_rows(ui: &mut Ui<'_>, s: &State, look: &Look) {
    for a in ENSEMBLE {
        if s.usable(a) {
            agent_row(ui, s, look, a, true);
        }
    }
    if !s.settings.custom_agents.is_empty() {
        menu_rule(ui, look);
    }
    for custom in &s.settings.custom_agents {
        super::custom::custom_row(ui, s, look, custom)
    }
    on(s, add_item(ui, look, t!("Add agent")), || {
        Msg::Custom(CustomMsg::Add)
    });
    if let Some(edit) = &s.custom.edit {
        super::custom::custom_popup(ui, s, look, edit)
    }
    let missing: Vec<Agent> = ENSEMBLE.into_iter().filter(|&a| !s.usable(a)).collect();
    if missing.is_empty() {
        return;
    }
    menu_rule(ui, look);
    ui.row()
        .w_fill()
        .h(MENU_H)
        .px(8)
        .gap(8)
        .items_center()
        .children(|ui| {
            caption(ui, look, t!("Not installed"), 12., Face::Medium, FAINT)
                .aria_role(Role::Heading);
        });
    let mut names = Vec::new();
    for a in missing {
        if matches!(a, Agent::DeepSeek | Agent::OpenCode)
            || s.settings.uses(a)
            || s.settings.several(a)
        {
            agent_row(ui, s, look, a, false);
        } else {
            names.push(a.label());
        }
    }
    if !names.is_empty() {
        ui.column().w_fill().px(8).pb(8).children(|ui| {
            ink(
                ui,
                look,
                &names.join(", "),
                12.,
                Face::Regular,
                FAINT,
                false,
            )
            .w_fill();
        });
    }
}

fn agent_row(ui: &mut Ui<'_>, s: &State, look: &Look, a: Agent, here: bool) {
    let members = s.settings.members(a);
    let enabled = s.settings.uses(a);
    let signed = members
        .first()
        .and_then(|m| s.stage.signed.get(&m.key()).copied());
    let more = matches!(a, Agent::DeepSeek | Agent::OpenCode)
        || members.len() > 1
        || (here && (!a.profile().account_var.is_empty() || signed != Some(true)));
    let open = s.popup == Some(a);
    let row = ui.key(a.program(), |ui| {
        let container = if more {
            menu_item(ui, look, open, 8.)
        } else {
            ui.row().items_center().px(8)
        };
        let (_, row_r) = container
            .w_fill()
            .h(look.spacing(36.))
            .gap(10)
            .children_with_response(|ui| {
                ui.row()
                    .w(LOGO)
                    .opacity(if here { 1. } else { 0.5 })
                    .children(|ui| {
                        face(ui, s, look, a, LOGO);
                    });
                if more {
                    let trigger = action(
                        ui,
                        &t!("{agent} accounts", agent = a.label()),
                        open,
                        look.spacing(36.),
                    );
                    claim(ui, s, &trigger, Focus::Menu(a.program()));
                    on(s, trigger, || Msg::Accounts(a));
                }
                caption(
                    ui,
                    look,
                    a.label(),
                    13.,
                    Face::Regular,
                    if here { INK } else { SOFT },
                )
                .w_fill();
                if members.len() > 1 {
                    caption(
                        ui,
                        look,
                        &t!("{n} accounts", n = members.len()),
                        12.,
                        Face::Regular,
                        FAINT,
                    );
                    if here
                        && members
                            .iter()
                            .all(|m| s.stage.signed.get(&m.key()) == Some(&false))
                    {
                        sign_state(ui, look, Some(false));
                    }
                } else if !here && a == Agent::OpenCode {
                    caption(ui, look, t!("Go API key"), 12., Face::Regular, SOFT);
                } else if here {
                    sign_state(ui, look, signed);
                }
                if more {
                    symbol(ui, look, "chevron.down", 10., FAINT);
                } else {
                    ui.row()
                        .size(symbol_box("chevron.down", 10.), 1)
                        .children(|_| {});
                }
                if here || enabled {
                    let switch = on_off(ui, look, &t!("Use {name}", name = a.label()), enabled);
                    if switch.changed() {
                        s.send(Msg::Use(a, !enabled));
                    }
                }
            });
        row_r
    });
    if open {
        manage_accounts(ui, s, look, a, row.rect());
    }
}

fn sign_state(ui: &mut Ui<'_>, look: &Look, signed: Option<bool>) {
    if let Some(yes) = signed {
        caption(
            ui,
            look,
            if yes {
                t!("Signed in")
            } else {
                t!("Not signed in")
            },
            12.,
            Face::Regular,
            if yes { FAINT } else { WAIT },
        );
    }
}

fn manage_accounts(ui: &mut Ui<'_>, s: &State, look: &Look, a: Agent, at: Rect) {
    let multiple = !a.profile().account_var.is_empty();
    let width = if multiple || matches!(a, Agent::DeepSeek | Agent::OpenCode) {
        368.
    } else {
        260.
    };
    let anchor = Rect::new(at.x + at.w - width, at.y, width, at.h);
    menu_at(ui, s, look, anchor, width, |ui| {
        let several = s.settings.several(a);
        for m in s.settings.members(a) {
            account_row(ui, s, look, m, several);
        }
        if matches!(a, Agent::DeepSeek | Agent::OpenCode) {
            key_row(ui, s, look, a == Agent::OpenCode);
        }
        if multiple && s.usable(a) {
            menu_rule(ui, look);
            let add = add_item(ui, look, t!("Add account"));
            on(s, add, || Msg::AddAccount(a));
        }
    });
}

fn account_row(ui: &mut Ui<'_>, s: &State, look: &Look, m: Member, several: bool) {
    let editing = m.account != 0 && s.naming == Some(m.account);
    ui.key(member_key(m), |ui| {
        ui.row()
            .w_fill()
            .h(MENU_H)
            .gap(4)
            .items_center()
            .px(8)
            .children(|ui| {
                if editing {
                    name_field(ui, s, look, m);
                } else {
                    caption(ui, look, s.settings.label(m), 13., Face::Regular, INK).w_fill();
                }
                if s.usable(m.agent) {
                    let signed = s.stage.signed.get(&m.key()).copied();
                    sign_state(ui, look, signed);
                    if signed != Some(true) {
                        let word = m.agent.profile().sign_in_word;
                        let label = if word.is_empty() {
                            String::from(t!("Sign in"))
                        } else {
                            t!("Sign in with {word}", word)
                        };
                        let sign = icon_button(ui, look, "person.crop.circle", &label);
                        claim(ui, s, &sign, Focus::Menu("sign"));
                        on(s, sign, || Msg::SignIn(m));
                        let (keys, environment) = if m.agent == Agent::OpenCode {
                            (&s.meters.go_key, &s.stage.usage.go_key.environment)
                        } else {
                            (&s.keys, &s.stage.usage.deepseek.environment)
                        };
                        if matches!(m.agent, Agent::DeepSeek | Agent::OpenCode)
                            && keys.status != KeyStatus::Unknown
                            && !keys.busy
                            && sign.focused()
                            && pressed(ui, s, "menu_next")
                        {
                            s.send(Msg::MoveFocus(Focus::Menu(keys.target(environment))));
                        }
                    } else if several {
                        ui.row().size(28, 1).children(|_| {});
                    }
                }
                if m.account != 0 {
                    let rename = icon_button(ui, look, "pencil", t!("Rename"));
                    on(s, rename, || {
                        Msg::Rename(if editing { None } else { Some(m.account) })
                    });
                    let remove = icon_button(ui, look, "trash", t!("Remove account"));
                    on(s, remove, || {
                        let title = t!("Remove {name}?", name = s.settings.label(m));
                        s.removal(title, Msg::RemoveAccount(m))
                    });
                } else if several {
                    ui.row().size(60, 1).children(|_| {});
                }
            });
    });
}

fn name_field(ui: &mut Ui<'_>, s: &State, look: &Look, m: Member) {
    let r = ui
        .row()
        .w_fill()
        .h(26)
        .rounded(look.radius(6.))
        .bg(look.color(MIST))
        .border(1, look.color(LINE))
        .px(6)
        .items_center()
        .children(|ui| {
            field(ui, look, t!("Account name"), &s.name, |text| {
                s.send(Msg::EditName(text))
            })
        });
    claim(ui, s, &r, Focus::Account(m));
    if r.submitted() || (r.focused() && pressed(ui, s, "field_confirm")) {
        s.send(Msg::Rename(None));
    }
}

fn key_place() -> &'static str {
    if cfg!(target_os = "macos") {
        t!("In Keychain")
    } else if cfg!(target_os = "windows") {
        t!("In Credential Manager")
    } else {
        t!("In Secret Service")
    }
}

fn key_row(ui: &mut Ui<'_>, s: &State, look: &Look, go: bool) {
    let (keys, environment) = if go {
        (&s.meters.go_key, &s.stage.usage.go_key.environment)
    } else {
        (&s.keys, &s.stage.usage.deepseek.environment)
    };
    let message = |action| {
        if go {
            Msg::Meter(MeterMsg::OpenCodeKey(action))
        } else {
            Msg::Keys(action)
        }
    };
    let ready = keys.status != KeyStatus::Unknown && !keys.busy;
    ui.row()
        .w_fill()
        .h(MENU_H)
        .gap(8)
        .items_center()
        .px(8)
        .children(|ui| {
            menu_mark(ui, look, "key", SOFT);
            caption(
                ui,
                look,
                if go { t!("Go API key") } else { t!("API key") },
                13.,
                Face::Regular,
                INK,
            );
            if !ready {
                ui.row().w_fill().h(1).children(|_| {});
                caption(ui, look, t!("Checking…"), 12., Face::Regular, SOFT);
            } else if keys.status == KeyStatus::Unavailable {
                ui.row().w_fill().h(1).children(|_| {});
                let source = if environment.is_empty() {
                    t!("Unavailable")
                } else {
                    t!("From the environment")
                };
                caption(ui, look, source, 12., Face::Regular, SOFT);
            } else if keys.confirming {
                ui.row().w_fill().h(1).children(|_| {});
                caption(ui, look, t!("Delete?"), 12., Face::Regular, INK);
                let cancel = chip(ui, look, t!("Cancel"), |_| {});
                claim(ui, s, &cancel, Focus::Menu("cancel"));
                on(s, cancel, || message(KeyMsg::Cancel));
                if cancel.focused() && pressed(ui, s, "menu_next") {
                    s.send(Msg::MoveFocus(Focus::Menu("delete")));
                }
                let del = main_button(ui, look, t!("Delete"), FAULT);
                claim(ui, s, &del, Focus::Menu("delete"));
                on_single(s, del, || message(KeyMsg::Delete));
            } else if keys.status == KeyStatus::Stored {
                ui.row().w_fill().h(1).children(|_| {});
                caption(ui, look, key_place(), 12., Face::Regular, SOFT);
                let rem = icon_button(ui, look, "trash", t!("Delete API key"));
                claim(ui, s, &rem, Focus::Menu("remove"));
                on(s, rem, || message(KeyMsg::Ask));
            } else if !keys.editing && !environment.is_empty() {
                ui.row().w_fill().h(1).children(|_| {});
                caption(
                    ui,
                    look,
                    t!("From the environment"),
                    12.,
                    Face::Regular,
                    SOFT,
                );
                let edit = icon_button(ui, look, "pencil", t!("Add API key"));
                claim(ui, s, &edit, Focus::Menu("edit"));
                on(s, edit, || message(KeyMsg::Edit));
            } else {
                key_field(ui, s, look, keys.input_len(), message);
                let save = chip(ui, look, t!("Save"), |_| {});
                claim(ui, s, &save, Focus::Menu("save"));
                on(s, save, || message(KeyMsg::Save));
            }
        });
}

fn key_field(
    ui: &mut Ui<'_>,
    s: &State,
    look: &Look,
    length: usize,
    message: impl Fn(KeyMsg) -> Msg,
) {
    let font = look.font(12., Face::Regular, false);
    let metrics = ui.font_system().metrics(font);
    let ink_color = look.color(INK);
    let r = ui
        .row()
        .w_fill()
        .h(26)
        .rounded(look.radius(6.))
        .bg(look.color(MIST))
        .border(1, look.color(LINE))
        .focus_within(|st| st.border(1, look.color(ACCENT)))
        .px(6)
        .items_center()
        .children(|ui| {
            ui.canvas(Sizing::FILL, 24)
                .ime()
                .rounded(look.radius(6.))
                .aria_role(Role::PasswordInput)
                .aria_label(t!("API key, secure entry"))
                .paint(|p| {
                    let dots = "•".repeat(length.min(16));
                    let (_, h) = p.size();
                    let y = ((h - (metrics.ascent + metrics.descent)) * 0.5).max(0.);
                    p.text(font, (0., y), &dots, ink_color);
                })
        });
    claim(ui, s, &r, Focus::Menu("field"));
    if let Some(ime) = ui.ime_on(&r) {
        if ime.pasted() {
            s.send(message(KeyMsg::Paste));
        } else if !ime.text().is_empty() {
            s.send(message(KeyMsg::Type(ime.text().as_bytes().to_vec())));
        }
    }
    if ui.key_pressed_on(&r, Key::Enter) {
        s.send(message(KeyMsg::Save));
    }
    if ui.key_pressed_on(&r, Key::Backspace) {
        s.send(message(KeyMsg::Backspace));
    }
    if r.focused() && (pressed(ui, s, "menu_next") || pressed(ui, s, "menu_previous")) {
        s.send(Msg::MoveFocus(Focus::Menu("save")));
    }
}
