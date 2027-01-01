mod activity;
mod agents;
mod custom;
mod menu;
mod phones;
mod prompts;
mod servers;
mod shortcuts;
mod usage;
mod workflows;
pub use workflows::{BAR_W, RANKS_W, level_bar, ranked};
pub(crate) use workflows::{effort_rows, free_place};

use super::common::digits;
use super::window::top_bar;
use super::{
    pictures::background_row,
    settings_sections::*,
    theme::{Face, caption, ink},
    usage::meter_note,
    widgets::*,
};
use crate::*;
use cpui::{Sizing, Ui, accesskit::Role};
use menu::{days_label, mode_label, setting_label, setting_menu, theme_label};
use nimbeam_locale::{t, tr};

/// Sidebar listing settings sections and a button back to the timeline.
pub fn settings_side(ui: &mut Ui<'_>, s: &State, look: &Look) {
    let (back, chosen) = sections(ui, look, s.sidebar_width(), s.page.section);
    if back {
        s.send(Msg::Settings(false));
    }
    if let Some(section) = chosen {
        s.send(Msg::Preference(Preference::Show(section)));
    }
}

/// The bar with the name of the section and the last problem.
pub fn settings_head(ui: &mut Ui<'_>, s: &State, look: &Look) {
    let section = s.page.section;
    let pad = if section == Section::Workflows {
        column_pad(look, 0., 0., 0.)
    } else {
        // The text of a row lies 8 points inside its column.
        let pad = column_pad(look, 0., 0., 520.);
        cpui::Edges {
            left: pad.left + 8.,
            ..pad
        }
    };
    top_bar(ui, s, look, pad).children(|ui| {
        caption(ui, look, section.title(), 13., Face::Semibold, INK).aria_role(Role::Heading);
        let config = &s.page.config;
        let notices = [&s.notice, &config.problem, &config.unsaved];
        let notice = notices.into_iter().find(|n| !n.is_empty());
        let notice = notice.map_or("", |n| n.as_str());
        if !notice.is_empty() {
            ui.row().size(1, 14).bg(look.color(OFF)).children(|_| {});
            ink(ui, look, notice, 12., Face::Regular, FAULT, false)
                .text_color(look.color(FAULT).mix(look.color(INK), 0.2))
                .w_fill();
        }
    });
}

/// Active settings section page with its own scroll position.
pub fn settings(ui: &mut Ui<'_>, s: &State, look: &Look) {
    let section = s.page.section;
    if section == Section::Archive {
        list_page(ui, s, look, |ui| archive_page(ui, s, look));
        return;
    }
    if section == Section::Storage {
        list_page(ui, s, look, |ui| storage_page(ui, s, look));
        return;
    }
    if section == Section::Workflows {
        workflows::workflow_page(ui, s, look);
        return;
    }
    ui.key(section.scroll_name(), |ui| {
        let alpha = arriving(ui);
        let pad = column_pad(look, 12., 24., 520.);
        ui.scroll().fill().opacity(alpha).children(|ui| {
            ui.row()
                .w_fill()
                .justify_center()
                .pl(pad.left)
                .pr(pad.right)
                .pt(pad.top)
                .pb(pad.bottom)
                .children(|ui| {
                    let mut col = ui.column().w_fill().gap(
                        if matches!(
                            section,
                            Section::General | Section::Agents | Section::Threads
                        ) {
                            0
                        } else {
                            2
                        },
                    );
                    if let Some(bg) = picture_paper(s, look) {
                        col = col.bg(bg).rounded(8);
                    }
                    col.children(|ui| match section {
                        Section::General => general_rows(ui, s, look),
                        Section::Appearance => appearance_rows(ui, s, look),
                        Section::Agents => agents::agents_rows(ui, s, look),
                        Section::Threads => {
                            thread_rows(ui, s, look);
                            orchestra_rows(ui, s, look)
                        }
                        Section::Usage => usage::usage_rows(ui, s, look),
                        Section::Routines => super::cue::routine_rows(ui, s, look),
                        Section::Prompts => prompts::prompt_rows(ui, s, look),
                        Section::Servers => servers::server_rows(ui, s, look),
                        Section::Phones => phones::phone_rows(ui, s, look),
                        Section::Shortcuts => shortcuts::shortcut_rows(ui, s, look),
                        Section::Archive | Section::Storage | Section::Workflows => {}
                        Section::About => about_rows(ui, s, look),
                    });
                });
        });
    });
}

/// Window-covering dialogs for shortcut recording and confirmations.
pub fn settings_overlay(ui: &mut Ui<'_>, s: &State, look: &Look) {
    if let Some(edit) = &s.library.edit {
        prompts::template_popup(ui, s, look, edit);
        return;
    }
    if let Some(r) = &s.page.recorder {
        shortcuts::record_popup(ui, s, r, look);
        return;
    }
    let Some(what) = s.page.confirm else {
        return;
    };
    let programs = |n: usize| match n {
        0 => String::new(),
        1 => t!("1 program is still running and will be stopped.").into(),
        n => t!("{n} programs are still running and will be stopped.", n),
    };
    let running = match what {
        Confirmation::Update => programs(s.running_programs(None)),
        Confirmation::Quit => {
            let mut text = programs(s.running_programs(None));
            if s.cue_waits() {
                text.push(' ');
                text.push_str(t!("Cues only run while Nimbeam is open."))
            }
            text.trim_start().into()
        }
        Confirmation::Unsaved => match s.unsaved.len() {
            1 => t!("1 conversation could not be saved.").into(),
            n => t!("{n} conversations could not be saved.", n),
        },
        Confirmation::Archive(id) => programs(s.running_programs(Some(id))),
        Confirmation::Delete(id) => s
            .page
            .archive
            .as_ref()
            .and_then(|list| list.iter().find(|t| t.id == id))
            .map(|t| format!("{}\n{}", t.title, project_name(&s.settings, t.home())))
            .unwrap_or_default(),
        Confirmation::Store => {
            let folder = if s.page.target.is_empty() {
                &s.page.data
            } else {
                &s.page.target
            };
            let mut text = t!("Nimbeam moves them to {folder} and opens again.", folder);
            if !s.stage.live.is_empty() || s.running_programs(None) > 0 {
                text.push(' ');
                text.push_str(t!("Running agents and programs stop."))
            }
            text
        }
        Confirmation::DeleteAfter(days) => {
            t!(
                "Archived threads are permanently deleted after {days} days.",
                days
            )
        }
        Confirmation::Computer => {
            let size = crate::runtime::computer_download();
            let mut text = t!(
                "Agents can see and operate the apps you allow. The provider of the model receives what their windows show. This installs Cua Driver ({size} MB).",
                size
            );
            if cfg!(target_os = "macos") {
                text.push(' ');
                text.push_str(t!("macOS asks for two permissions."))
            }
            text
        }
        _ => String::new(),
    };
    let working =
        !s.stage.live.is_empty() || !s.stage.jobs.is_empty() || !s.stage.preparations.is_empty();
    let (title, accept, warning) = match what {
        Confirmation::Shortcuts => (t!("Reset all shortcuts?"), t!("Reset"), ""),
        Confirmation::Quit if working => {
            (t!("Quit and stop running agents?"), t!("Quit"), &*running)
        }
        Confirmation::Update => (
            t!("Restart and stop what is running?"),
            t!("Restart"),
            &*running,
        ),
        Confirmation::Quit => (t!("Quit Nimbeam?"), t!("Quit"), &*running),
        Confirmation::Unsaved => (t!("Quit without saving?"), t!("Quit"), &*running),
        Confirmation::Store => (t!("Move conversations?"), t!("Move"), &*running),
        Confirmation::DeleteAfter(_) => (t!("Delete archived threads?"), t!("Delete"), &*running),
        Confirmation::Archive(_) => (t!("Archive this thread?"), t!("Archive"), &*running),
        Confirmation::Delete(_) => (
            t!("Permanently delete this thread?"),
            t!("Delete"),
            &*running,
        ),
        Confirmation::Template => (
            t!("Remove this prompt?"),
            t!("Remove"),
            s.library.removing.as_str(),
        ),
        Confirmation::Workflow => (t!("Remove this workflow?"), t!("Remove"), ""),
        Confirmation::Remove => {
            let title = s.page.removing.as_ref().map_or("", |(title, _)| title);
            (title, t!("Remove"), "")
        }
        Confirmation::ResetAppearance => (t!("Reset appearance?"), t!("Reset"), ""),
        Confirmation::Bypass => (
            t!("Allow Bypass mode?"),
            t!("Allow"),
            t!("In Bypass mode, agents can run any command and change any file without asking."),
        ),
        Confirmation::Computer => (t!("Turn on computer use?"), t!("Turn on"), &*running),
    };
    let tone = match what {
        Confirmation::Delete(_)
        | Confirmation::DeleteAfter(_)
        | Confirmation::Template
        | Confirmation::Workflow
        | Confirmation::Remove
        | Confirmation::Unsaved
        | Confirmation::Bypass => FAULT,
        _ => INK,
    };
    let later = (what == Confirmation::Update).then(|| t!("When finished"));
    if let Some(answer) = choice_popup(ui, look, title, (accept, tone), warning, later) {
        s.send(match answer {
            Answer::Accept => Msg::Preference(Preference::Confirm(what)),
            Answer::Other => Msg::Updates(UpdateMsg::Later),
            Answer::Cancel => Msg::Dismiss,
        });
    }
}

fn setting_value_row(ui: &mut Ui<'_>, s: &State, look: &Look, setting: Setting, value: &str) {
    let open = s.page.menu == Some(setting);
    let r = value_row(ui, look, setting_label(setting), value, open);
    on(s, r, || Msg::Preference(Preference::Menu(setting)));
    if open {
        setting_menu(ui, s, look, setting, r.rect());
    }
}

fn setting_switch(
    ui: &mut Ui<'_>,
    s: &State,
    look: &Look,
    label: &str,
    on_value: bool,
    msg: impl FnOnce() -> Preference,
) {
    if switch_row(ui, look, label, on_value).changed() {
        s.send(Msg::Preference(msg()));
    }
}

fn general_rows(ui: &mut Ui<'_>, s: &State, look: &Look) {
    let p = &s.settings.prefs;
    let known = s.page.languages.iter().find(|(id, _)| *id == p.language);
    let language = match known {
        _ if p.language.is_empty() => t!("System default"),
        Some((_, name)) => name,
        None => &p.language,
    };
    setting_value_row(ui, s, look, Setting::Language, language);
    if cfg!(any(target_os = "macos", windows)) {
        let editor = if p.editor.is_empty() {
            t!("System default")
        } else {
            &p.editor
        };
        setting_value_row(ui, s, look, Setting::Editor, editor);
    }
    group(ui, look, t!("Notifications"));
    setting_switch(
        ui,
        s,
        look,
        t!("Agent needs an answer"),
        p.notify_asks,
        || Preference::Asks,
    );
    setting_switch(ui, s, look, t!("Agent finishes"), p.notify_ends, || {
        Preference::Ends
    });
    setting_switch(
        ui,
        s,
        look,
        t!("Pull request needs attention"),
        p.notify_pulls,
        || Preference::Pulls,
    );
    let badge = if cfg!(target_os = "macos") {
        t!("Dock badge")
    } else {
        t!("Taskbar badge")
    };
    setting_switch(ui, s, look, badge, p.badge, || Preference::Badge);
    group(ui, look, t!("Network"));
    let proxy = match p.proxy.as_str() {
        "" => t!("System"),
        nimbeam_core::PROXY_OFF => t!("Off"),
        address => address,
    };
    setting_value_row(ui, s, look, Setting::Proxy, proxy);
    let mut folders = s.settings.projects.iter().map(|p| p.folder.as_str());
    if p.end_with_connection
        || folders.any(nimbeam_core::is_remote)
        || s.stage
            .threads
            .iter()
            .any(|t| nimbeam_core::is_remote(&t.folder))
    {
        let label = t!("End agents on hosts when the connection is lost");
        let r = switch_row(ui, look, label, p.end_with_connection);
        hint_label(
            ui,
            look,
            &r,
            t!("Counts for agents started from now on"),
            "",
        );
        if r.changed() {
            s.send(Msg::Preference(Preference::EndWithConnection))
        }
    }
    group(ui, look, t!("Confirm" @ "section"));
    setting_switch(ui, s, look, t!("Before deleting"), p.confirm_delete, || {
        Preference::ConfirmDelete
    });
    setting_switch(
        ui,
        s,
        look,
        t!("Before quitting while something runs or waits"),
        p.confirm_quit,
        || Preference::ConfirmQuit,
    );
}

/// How new threads start and what their agents may do.
fn thread_rows(ui: &mut Ui<'_>, s: &State, look: &Look) {
    let p = &s.settings.prefs;
    let folder = if p.folder.is_empty() {
        t!("Last used").into()
    } else {
        project_name(&s.settings, &p.folder)
    };
    setting_value_row(ui, s, look, Setting::Folder, &folder);
    let send = shortcuts::send_value(s);
    setting_value_row(ui, s, look, Setting::Send, &send);
    let r = switch_row(ui, look, t!("Suggest the next prompt"), p.suggest);
    hint_label(ui, look, &r, t!("One short request after each turn"), "");
    if r.changed() {
        s.send(Msg::Preference(Preference::Suggest))
    }
    let label = t!("Continue when the limit resets");
    let r = switch_row(ui, look, label, p.resume_after_limit);
    hint_label(ui, look, &r, t!("Once for each interrupted turn"), "");
    if r.changed() {
        s.send(Msg::Preference(Preference::ResumeAfterLimit))
    }
    let r = switch_row(ui, look, t!("Stay awake while agents work"), p.keep_awake);
    hint_label(ui, look, &r, t!("Only while plugged in"), "");
    if r.changed() {
        s.send(Msg::Preference(Preference::KeepAwake))
    }
    group(ui, look, t!("Permissions"));
    let mode = mode_label(current_mode(s, true));
    setting_value_row(ui, s, look, Setting::Mode, mode);
    setting_switch(ui, s, look, t!("Allow Bypass mode"), p.allow_bypass, || {
        if p.allow_bypass {
            Preference::DisableBypass
        } else {
            Preference::Ask(Confirmation::Bypass)
        }
    });
    computer_rows(ui, s, look)
}

/// How Orchestra chooses the models of its parts, with the one it takes for coding.
fn orchestra_rows(ui: &mut Ui<'_>, s: &State, look: &Look) {
    let agents = s.stage.agents();
    if agents.is_empty() {
        return;
    }
    let p = &s.settings.prefs;
    group(ui, look, t!("Orchestra"));
    if let Some(m) = s.stage.coding_model() {
        setting_row(ui, look, t!("Choice of models"), |ui| {
            super::score::policies(ui, s, look, p.orchestra, |policy| {
                Msg::Preference(Preference::Orchestra(policy))
            })
        });
        let effort = super::menus::effort_label(&m.effort);
        let model = [m.name.as_str(), effort].join(" ");
        ui.row().w_fill().px(8).pb(6).children(|ui| {
            let text = t!("Coding goes to {model}", model = model.trim_end());
            caption(ui, look, &text, 12., Face::Regular, SOFT).w_fill();
        });
    } else if s.ranks.loading.is_some() || s.models.searching {
        setting_row(ui, look, t!("Choice of models"), |ui| {
            pulse(ui, look, FAINT, 16.)
        })
    } else {
        let names: Vec<_> = agents.iter().map(|agent| agent.label()).collect();
        meter_note(
            ui,
            look,
            &t!("No scores for {names}.", names = names.join(", ")),
        );
    }
    setting_switch(
        ui,
        s,
        look,
        t!("Start without asking"),
        p.orchestra_auto,
        || Preference::OrchestraAuto,
    );
}

fn config_row(ui: &mut Ui<'_>, s: &State, look: &Look) {
    setting_row(ui, look, "config.json", |ui| {
        if !s.page.config.problem.is_empty() {
            let r = chip(ui, look, t!("Restore last good"), |_| {});
            on(s, r, || Msg::Preference(Preference::RestoreConfig));
        }
        ui.row().w(Sizing::Fit).gap(6).children(|ui| {
            let edit = icon_button(ui, look, "square.and.pencil", t!("Open in editor"));
            on(s, edit, || Msg::Preference(Preference::OpenConfig));
            let reveal = icon_button(ui, look, "folder", tr(crate::REVEAL));
            on(s, reveal, || Msg::Preference(Preference::RevealConfig));
        });
    });
}

/// Whether agents may operate applications, and what is still missing for it.
fn computer_rows(ui: &mut Ui<'_>, s: &State, look: &Look) {
    let on_value = s.settings.prefs.computer;
    setting_switch(ui, s, look, t!("Computer use"), on_value, || {
        if on_value {
            Preference::DisableComputer
        } else {
            Preference::Ask(Confirmation::Computer)
        }
    });
    if !on_value {
        return;
    }
    let c = &s.computer;
    if let Some(level) = c.loading {
        setting_row(ui, look, t!("Installing Cua Driver"), |ui| {
            let level = ui.animate("installing", level);
            level_bar(ui, look, Some(level), ACCENT, BAR_W);
        });
    } else if c.installed == Some(false) {
        let label = if c.problem.is_empty() {
            t!("Cua Driver is missing")
        } else {
            &c.problem
        };
        setting_row(ui, look, label, |ui| {
            let r = chip(ui, look, t!("Install"), |_| {});
            on(s, r, || {
                Msg::Preference(Preference::Computer(ComputerWork::Install))
            })
        });
    } else if cfg!(target_os = "macos") && c.installed == Some(true) {
        setting_row(ui, look, t!("Permissions of macOS"), |ui| match c.granted {
            _ if c.asking => spinner(ui, look, 14., SOFT, t!("Waiting for macOS")),
            Some(true) => {
                caption(ui, look, t!("Allowed"), 13., Face::Regular, SOFT);
            }
            Some(false) => {
                let r = chip(ui, look, t!("Set up"), |_| {});
                on(s, r, || {
                    Msg::Preference(Preference::Computer(ComputerWork::Grant))
                })
            }
            None => spinner(ui, look, 14., SOFT, t!("Checking")),
        });
    }
    setting_switch(
        ui,
        s,
        look,
        t!("Click and type in browsers"),
        s.settings.prefs.computer_browsers,
        || Preference::ComputerBrowsers,
    );
}

fn appearance_rows(ui: &mut Ui<'_>, s: &State, look: &Look) {
    let a = &s.settings.appearance;
    setting_value_row(
        ui,
        s,
        look,
        Setting::Theme,
        theme_label(s.settings.prefs.theme),
    );
    let theme = s.settings.prefs.theme;
    if theme != nimbeam_core::Theme::Dark {
        setting_value_row(ui, s, look, Setting::LightTheme, &a.light_theme);
    }
    if theme != nimbeam_core::Theme::Light {
        setting_value_row(ui, s, look, Setting::DarkTheme, &a.dark_theme);
    }
    let accent = accent_hex(s);
    setting_value_row(ui, s, look, Setting::Accent, &accent);
    background_row(ui, s, look);
    menu_rule(ui, look);
    font_section(
        ui,
        s,
        look,
        Setting::InterfaceFont,
        &a.interface_font,
        [
            t!("Interface size"),
            t!("Decrease interface size"),
            t!("Increase interface size"),
        ],
        a.interface_points() as u64,
    );
    font_section(
        ui,
        s,
        look,
        Setting::TextFont,
        &a.text_font,
        [
            t!("Conversation text size"),
            t!("Decrease conversation text size"),
            t!("Increase conversation text size"),
        ],
        s.points(),
    );
    font_section(
        ui,
        s,
        look,
        Setting::CodeFont,
        &a.code_font,
        [
            t!("Code size"),
            t!("Decrease code size"),
            t!("Increase code size"),
        ],
        s.code_points(),
    );
    ui.row()
        .w_fill()
        .h(40)
        .items_center()
        .justify_end()
        .children(|ui| {
            let r = chip(ui, look, t!("Reset appearance"), |_| {});
            on(s, r, || {
                Msg::Preference(Preference::Ask(Confirmation::ResetAppearance))
            });
        });
}

fn font_section(
    ui: &mut Ui<'_>,
    s: &State,
    look: &Look,
    setting: Setting,
    family: &str,
    size_labels: [&str; 3],
    size: u64,
) {
    let open = s.page.menu == Some(setting);
    let range = match setting {
        Setting::InterfaceFont => 11..=15,
        Setting::TextFont => 12..=18,
        _ => 11..=17,
    };
    let (menu, change) = font_rows(
        ui,
        look,
        setting_label(setting),
        family,
        size_labels,
        (size, range),
        open,
    );
    on(s, menu, || Msg::Preference(Preference::Menu(setting)));
    if open {
        setting_menu(ui, s, look, setting, menu.rect());
    }
    let (points, face) = match setting {
        Setting::TextFont => (look.size, Face::Regular),
        _ => (13., Face::Mono),
    };
    if setting != Setting::InterfaceFont {
        ui.row().w_fill().px(8).pb(8).children(|ui| {
            let sample = "Aa Bb 123 {} => 你好";
            ink(ui, look, sample, points, face, SOFT, true).w_fill();
        });
    }
    if let Some(next) = change {
        let pref = if setting == Setting::TextFont {
            Preference::Size(next)
        } else {
            Preference::FontSize(setting, next)
        };
        s.send(Msg::Preference(pref));
    }
}

/// A page whose list scrolls by itself.
fn list_page(ui: &mut Ui<'_>, s: &State, look: &Look, content: impl FnOnce(&mut Ui<'_>)) {
    ui.key(s.page.section.scroll_name(), |ui| {
        let alpha = arriving(ui);
        let pad = column_pad(look, 12., 24., 520.);
        ui.row()
            .fill()
            .opacity(alpha)
            .pl(pad.left)
            .pr(pad.right)
            .pt(pad.top)
            .pb(pad.bottom)
            .children(|ui| {
                let mut col = ui.column().fill().gap(2);
                if let Some(bg) = picture_paper(s, look) {
                    col = col.bg(bg).rounded(8);
                }
                col.children(content);
            });
    });
}

/// When threads are archived and deleted, with the archived ones.
fn archive_page(ui: &mut Ui<'_>, s: &State, look: &Look) {
    let p = &s.settings.prefs;
    let after = days_label(p.archive_after);
    setting_value_row(ui, s, look, Setting::ArchiveAfter, &after);
    if p.archive_after > 0 {
        let after = days_label(p.delete_after);
        setting_value_row(ui, s, look, Setting::DeleteAfter, &after);
    }
    menu_rule(ui, look);
    let Some(archive) = &s.page.archive else {
        return;
    };
    if archive.is_empty() {
        ui.row().w_fill().px(8).py(6).children(|ui| {
            let text = t!("No archived threads");
            caption(ui, look, text, 13., Face::Regular, FAINT);
        });
        return;
    }
    ui.list(archive.len())
        .fill()
        .row_height(54)
        .row_key(|i| archive[i].id)
        .show(|ui, i| {
            let t = &archive[i];
            let folder = project_name(&s.settings, t.home());
            let (restore, delete) = archived_row(ui, look, t.id, &t.title, &folder);
            on_single(s, restore, || Msg::Preference(Preference::Restore(t.id)));
            on(s, delete, || {
                Msg::Preference(Preference::Ask(Confirmation::Delete(t.id)))
            });
        });
}

fn storage_page(ui: &mut Ui<'_>, s: &State, look: &Look) {
    let names = std::path::Path::new(&s.page.store).components().rev();
    let mut names = names.filter_map(|c| c.as_os_str().to_str());
    let place = if s.page.store == s.page.data {
        t!("Default")
    } else {
        names.find(|name| *name != "Nimbeam").unwrap_or_default()
    };
    setting_value_row(ui, s, look, Setting::Store, place);
    ui.row()
        .w_fill()
        .px(8)
        .gap(6)
        .items_center()
        .children(|ui| {
            ink(ui, look, &s.page.store, 12., Face::Regular, SOFT, false).w_fill();
            let r = icon_button(ui, look, "folder", tr(crate::REVEAL));
            on(s, r, || Msg::Preference(Preference::RevealStore));
        });
    menu_rule(ui, look);
    let Some(sizes) = &s.page.sizes else {
        setting_row(ui, look, t!("Total"), |ui| {
            caption(ui, look, t!("Measuring…"), 12., Face::Regular, FAINT);
        });
        return;
    };
    setting_row(ui, look, t!("Total"), |ui| {
        let parts = t!(
            "Conversations {conversations}, files {files}",
            conversations = size_label(sizes.conversations),
            files = size_label(sizes.files)
        );
        digits(ui, look, &parts, 12., Face::Regular, SOFT);
        let total = size_label(sizes.conversations + sizes.files);
        digits(ui, look, &total, 13., Face::Semibold, INK).w(72);
    });
    let total = sizes.conversations + sizes.files;
    let other = total.saturating_sub(sizes.threads.iter().map(|t| t.bytes).sum());
    if other > 0 {
        setting_row(ui, look, t!("Other data"), |ui| {
            digits(ui, look, &size_label(other), 13., Face::Regular, SOFT).w(72);
        });
    }
    if sizes.threads.is_empty() {
        ui.row().w_fill().px(8).py(6).children(|ui| {
            caption(ui, look, t!("No stored threads"), 13., Face::Regular, FAINT);
        });
        return;
    }
    ui.list(sizes.threads.len())
        .fill()
        .row_height(48)
        .row_key(|i| (sizes.threads[i].id, sizes.threads[i].archived))
        .show(|ui, i| {
            let t = &sizes.threads[i];
            let folder = project_name(&s.settings, &t.folder);
            let r = size_row(ui, look, t, &folder);
            on(s, r, || {
                if t.archived {
                    Msg::Preference(Preference::Show(Section::Archive))
                } else {
                    Msg::Open(t.id)
                }
            });
        });
}

fn update_rows(ui: &mut Ui<'_>, s: &State, look: &Look) {
    let u = &s.updates;
    let label = match &u.found {
        _ if !u.problem.is_empty() => u.problem.clone(),
        _ if u.later => t!("Restarts when everything has finished").into(),
        Some(new) => t!("Nimbeam {version} is available", version = new.version),
        None if u.looked => t!("Nimbeam is up to date").into(),
        None => t!("Updates").into(),
    };
    setting_row(ui, look, &label, |ui| {
        if u.found.is_some() {
            let r = icon_button(ui, look, "arrow.up.right", t!("What's new"));
            on(s, r, || Msg::Updates(UpdateMsg::Page))
        }
        match &u.step {
            UpdateStep::Looking => spinner(ui, look, 14., SOFT, t!("Checking")),
            UpdateStep::Loading(level) => {
                let level = ui.animate("update", *level);
                level_bar(ui, look, Some(level), ACCENT, BAR_W);
            }
            UpdateStep::Ready(_) => {
                let r = chip(ui, look, t!("Restart"), |_| {});
                on(s, r, || Msg::Updates(UpdateMsg::Go))
            }
            UpdateStep::Idle => {
                let r = icon_button(ui, look, "arrow.clockwise", t!("Check now"));
                on(s, r, || Msg::Updates(UpdateMsg::Look));
                if u.found.as_ref().is_some_and(|new| new.place.is_some()) {
                    let r = chip(ui, look, t!("Update"), |_| {});
                    on(s, r, || Msg::Updates(UpdateMsg::Go))
                }
            }
        }
    });
    let hourly = s.settings.prefs.updates;
    setting_switch(
        ui,
        s,
        look,
        t!("Check for updates every hour"),
        hourly,
        || Preference::Updates,
    );
}

fn about_rows(ui: &mut Ui<'_>, s: &State, look: &Look) {
    setting_row(ui, look, NAME, |ui| {
        digits(ui, look, VERSION, 13., Face::Medium, SOFT);
    });
    ui.row().w_fill().px(8).pb(6).children(|ui| {
        ink(ui, look, tr(TAGLINE), 13., Face::Regular, SOFT, false).w_fill();
    });
    menu_rule(ui, look);
    update_rows(ui, s, look);
    menu_rule(ui, look);
    setting_row(ui, look, t!("Data folder"), |ui| {
        let r = icon_button(ui, look, "folder", tr(crate::REVEAL));
        on(s, r, || Msg::Preference(Preference::Reveal));
    });
    ui.row().w_fill().px(8).pb(6).children(|ui| {
        ink(ui, look, &s.page.data, 12., Face::Regular, SOFT, false).w_fill();
    });
    config_row(ui, s, look);
    menu_rule(ui, look);
    ui.row().w_fill().px(8).children(|ui| {
        ink(
            ui,
            look,
            t!("Nimbeam collects no data."),
            13.,
            Face::Regular,
            SOFT,
            false,
        )
        .w_fill();
    });
}
