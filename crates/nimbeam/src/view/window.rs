use super::{
    diff_pick::DiffPick,
    dock::dock,
    feed::{feed, status},
    host::host_dialog,
    import::import_dialog,
    pictures::picture_popup,
    project::{command_button, project_dialog, setup_card},
    pull::pull_dialog,
    question::question,
    review::{file_panel, remove_copy, restore_dialog, review},
    settings::{settings, settings_head, settings_overlay, settings_side},
    theme::{Face, caption, ink},
    timeline::{sidebar, timeline_popup},
    welcome::welcome,
    widgets::*,
};
use crate::*;
use cpui::{Color, Container, Key, KeyCode, Place, Shortcut, Side, Sizing, Ui};
use nimbeam_locale::{mark, t, tr};
use std::collections::HashSet;

/// Draws the whole window.
pub fn window(s: &mut State, ui: &mut Ui<'_>, scene: &mut Scene) {
    if let Some(terminals) = &mut scene.terminals {
        let gone = |id: &u64| s.stage.find(*id).is_none();
        for id in terminals
            .groups
            .keys()
            .copied()
            .filter(gone)
            .collect::<Vec<_>>()
        {
            terminals.close_conversation(id);
            s.terminals.remove(&id);
        }
        if let Some(id) = terminals.visible()
            && (s.in_settings || Some(id) != s.current || !s.terminals.contains(&id))
        {
            if !s.in_settings && Some(id) == s.current && s.focus.is_none() {
                s.focus(Focus::Composer)
            }
            terminals.hide();
            terminals.grid_focused = false
        }
    }
    let typing = scene.terminals.as_ref().is_some_and(|t| t.grid_focused);
    keys(s, ui, typing);
    let paper = scene.look.color(PAPER);
    let corner = scene.look.corner;
    let line = scene.look.color(LINE);
    let whole = ui.stack().fill().bg(paper);
    let whole = whole.when(corner > 0., |whole| {
        whole.rounded(corner).overflow_hidden().border(1, line)
    });
    whole.children(|ui| {
        desk(ui, s, &scene.look);
        let shown = s.shown_side();
        let width = s.sidebar_width();
        ui.row().fill().items_stretch().children(|ui| {
            if shown > 0. {
                let left = pixel(ui, width * (shown - 1.));
                let place = ui.column().w(width * shown).h_fill();
                place.children(|ui| {
                    ui.column()
                        .w(width)
                        .h_fill()
                        .offset(left, 0)
                        .opacity(shown)
                        .disabled(!s.has_side())
                        .children(|ui| {
                            if s.in_settings && !s.lists_threads() {
                                settings_side(ui, s, &scene.look)
                            } else {
                                sidebar(ui, s, &scene.look)
                            }
                        });
                });
            }
            ui.key("page", |ui| {
                ui.column().fill().children(|ui| page(ui, s, scene))
            });
        });
        if s.has_side() {
            side_handle(ui, s, &scene.look)
        }
        if !s.in_settings && !s.notice.is_empty() {
            notice(ui, s, &scene.look)
        }
        let look = &scene.look;
        settings_overlay(ui, s, look);
        picture_popup(ui, s, look);
        timeline_popup(ui, s, look);
        project_dialog(ui, s, look);
        pull_dialog(ui, s, look);
        import_dialog(ui, s, look);
        host_dialog(ui, s, look);
        if s.history.asking {
            restore_dialog(ui, s, look)
        }
        if s.git.confirm {
            remove_copy(ui, s, look)
        }
        file_panel(ui, s, look);
        if let Some(repository) = s.git.untrusted.first() {
            let key = (repository.root.as_str(), repository.fingerprint);
            ui.key(key, |ui| trust_dialog(ui, s, look, repository))
        }
        if s.own_buttons {
            window_buttons(ui, look)
        }
        leave_menus(ui, s)
    });
}

/// Changes the width of the sidebar while its edge is dragged.
fn side_handle(ui: &mut Ui<'_>, s: &State, look: &Look) {
    let handle = ui.row().absolute().left(look.side - 4.).top(0).bottom(0);
    let r = handle.children(|ui| {
        ui.canvas(7, Sizing::FILL)
            .aria_role(cpui::accesskit::Role::Splitter)
            .aria_label(t!("Resize sidebar"))
            .paint(|_| {})
    });
    if r.hovered() || r.pressed() {
        ui.set_cursor(cpui::CursorIcon::ResizeHorizontal);
    }
    let Some((x, _)) = ui.pointer() else { return };
    let input = ui.input();
    let width = s.sidebar_width();
    if r.pressed() && input.pressed {
        ui.local_mut("side_grab", || 0., |grab| *grab = x - width);
    } else if r.pressed() {
        let to = x - ui.local("side_grab", || 0.);
        if to != width {
            s.send(Msg::Timeline(TimelineMsg::Width(to)))
        }
    } else if s.timeline.width.is_some() {
        s.send(Msg::Timeline(TimelineMsg::KeepWidth))
    }
}

/// The width of the buttons of the window.
pub(super) const BUTTONS: f32 = 3. * 46.;

/// Aligns the bar with the reading column and leaves a drag area before the window controls.
pub(super) fn top_bar<'u, 'a>(
    ui: &'u mut Ui<'a>,
    s: &State,
    look: &Look,
    pad: cpui::Edges,
) -> Container<'u, 'a> {
    let shown = s.shown_side();
    let mut left = pad.left + SHEET_GAP * (1. - shown);
    if !s.own_buttons {
        let buttons = ui.title_bar_insets().left + look.spacing(16.);
        left = left.max(buttons - s.sidebar_width() * shown);
    }
    let mut right = SHEET_GAP + pad.right;
    if s.own_buttons {
        right = right.max(BUTTONS + BAR_H);
    }
    ui.row()
        .w_fill()
        .h(BAR_H)
        .pl(left)
        .pr(right)
        .gap(look.spacing(6.))
        .items_center()
        .drag_window()
}

/// Gives the title first use of the space left by the tools.
pub(super) fn bar_title(ui: &mut Ui<'_>, look: &Look, title: &str, details: &[(&str, &str)]) {
    let gap = look.spacing(12.);
    ui.row()
        .w_fill()
        .items_center()
        .gap(gap)
        .pr(look.spacing(8.))
        .children(|ui| {
            let fonts = ui.font_system().clone();
            let width = |ui: &mut Ui<'_>, text: &str, face| {
                let font = look.font(13., face, false);
                ui.local((look.revision, text, font.weight), || {
                    fonts.measure(font, text).ceil()
                })
            };

            caption(ui, look, title, 13., Face::Semibold, INK)
                .layout_priority(2.)
                .aria_role(cpui::accesskit::Role::Heading);
            if details.is_empty() {
                return;
            }
            let mut left = ui.available_width() - width(ui, title, Face::Semibold);
            let mut first = true;
            for (index, &(mark, text)) in details.iter().enumerate() {
                if text.is_empty() {
                    continue;
                }
                let space = look.spacing(4.);
                let ruled = first || mark.is_empty();
                let mut icon = if ruled { 1. + gap } else { 0. };
                if !mark.is_empty() {
                    icon += symbol_box(mark, 14.) + space
                }
                left -= gap + icon;
                if left <= 0. {
                    break;
                }
                let needed = width(ui, text, Face::Medium);
                if left < needed.min(look.spacing(56.)) {
                    break;
                }
                ui.row()
                    .items_center()
                    .layout_priority(1. - index as f32)
                    .gap(gap)
                    .children(|ui| {
                        if ruled {
                            ui.row().size(1, 14).bg(look.color(OFF)).children(|_| {});
                        }
                        ui.row().items_center().gap(space).children(|ui| {
                            if !mark.is_empty() {
                                symbol(ui, look, mark, 14., SOFT);
                            }
                            caption(ui, look, text, 13., Face::Medium, INK);
                        });
                    });
                first = false;
                left -= needed;
            }
        });
}

/// The left edge of a menu at a button of the top bar.
pub fn bar_menu(s: &State, at: cpui::Rect, width: f32) -> f32 {
    if s.own_buttons {
        at.x
    } else {
        at.x + at.w - width
    }
}

/// Minimize, maximize and close, over everything else in the corner of the window.
fn window_buttons(ui: &mut Ui<'_>, look: &Look) {
    let maximized = ui.window_maximized();
    let tone = if ui.window_focused() { SOFT } else { FAINT };
    let (size, label) = if maximized {
        ("Restore", t!("Restore" @ "window"))
    } else {
        ("Maximize", t!("Maximize"))
    };
    ui.overlay(Place::Edge(Side::Right)).children(|ui| {
        ui.row().children(|ui| {
            if window_button(ui, look, "minus", t!("Minimize"), tone) {
                ui.minimize_window()
            }
            if window_button(ui, look, size, label, tone) {
                ui.set_window_maximized(!maximized)
            }
            if window_button(ui, look, "xmark", t!("Close"), tone) {
                ui.request_close()
            }
        })
    })
}

fn window_button(ui: &mut Ui<'_>, look: &Look, icon: &str, label: &str, tone: Tone) -> bool {
    let theme = cpui::Theme {
        control_height: BAR_H,
        ..ui.theme()
    };
    ui.key(icon, |ui| {
        let close = icon == "xmark";
        let lit = ui.local("lit", || false);
        let (hover, held) = if close {
            (Color::hex(0xc42b1c), Color::hex(0xb3271a))
        } else {
            (look.color(HOVER), look.color(look.chosen()))
        };
        let button = ui
            .row()
            .size(46, BAR_H)
            .center()
            .bg(hover.alpha(0.))
            .when(close, |b| b.rounded_tr(look.corner))
            .hover(|s| s.bg(hover))
            .active(|s| s.bg(held));
        let r = button.children(|ui| {
            let color = if close && lit {
                Color::hex(0xffffff)
            } else {
                look.color(tone)
            };
            symbol_in(ui, look, icon, 12., color);
            ui.row().absolute().inset(0).children(|ui| {
                ui.with_theme(theme, |ui| {
                    let button = ui.button("").link().w_fill().aria_label(label);
                    let button = button.tab_stop(false);
                    let sizes = matches!(icon, "Maximize" | "Restore");
                    button.when(sizes, |b| b.maximize_button()).response()
                })
            })
        });
        if lit != r.hovered() {
            ui.local_mut("lit", || false, |lit| *lit = r.hovered());
            ui.request_repaint()
        }
        hint_label(ui, look, &r, label, "");
        r.clicked()
    })
}

fn page(ui: &mut Ui<'_>, s: &mut State, scene: &mut Scene) {
    if s.in_settings {
        settings_head(ui, s, &scene.look);
        sheet(ui, s, scene, |ui, s, scene| settings(ui, s, &scene.look));
        return;
    }
    if let Some(i) = s.remote() {
        super::remote::page(ui, s, i, scene);
        return;
    }
    let Some(i) = s.at() else {
        let look = &scene.look;
        top_bar(ui, s, look, column_pad(look, 0., 0., 0.)).children(|ui| {
            bar_title(ui, look, t!("New thread"), &[]);
            if s.timeline.hidden {
                waiting_button(ui, s, look);
                settings_button(ui, s, look)
            }
        });
        sheet(ui, s, scene, |ui, s, scene| {
            welcome(ui, s, &scene.look);
            dock(ui, s, scene, BAR_H + SHEET_GAP + 2. + 36.);
        });
        return;
    };
    header(ui, s, i, &scene.look);
    sheet(ui, s, scene, |ui, s, scene| conversation(ui, s, i, scene))
}

pub(super) const ABOVE_DOCK: f32 = BAR_H + SHEET_GAP + 2. + 30.;

fn conversation(ui: &mut Ui<'_>, s: &mut State, i: usize, scene: &mut Scene) {
    let changes = slide(ui, "changes", s.review.open);
    let distance = f32::from(s.review.open) - changes;
    let shift = pixel(ui, scene.look.spacing(5.) * distance);
    let stack = ui.stack().fill().offset(shift, 0);
    stack.children(|ui| {
        ui.column().fill().children(|ui| {
            if s.review.open {
                review(ui, s, i, &scene.look, &mut scene.changes)
            } else {
                scene.changes = DiffPick::default();
                if s.reading.search.open {
                    ui.row().size(1, find_height(&scene.look)).children(|_| {});
                }
                feed(ui, s, i, scene)
            }
            status(ui, s, i, &scene.look)
        });
        if !s.review.open {
            find_bar(ui, s, &scene.look)
        }
        // The question lies over the transcript, so nothing moves when it comes and goes.
        let id = s.stage.threads[i].id;
        if s.stage.question(id).is_some() {
            ui.column()
                .absolute()
                .left(24)
                .right(24)
                .bottom(10)
                .items_center()
                .children(|ui| {
                    let (look, feed) = (&scene.look, &mut scene.feed);
                    feed.question = question(ui, s, id, look, &mut feed.asked)
                })
        } else if !s.review.open && s.project.failed(id) {
            ui.column()
                .absolute()
                .left(24)
                .right(24)
                .bottom(10)
                .items_center()
                .children(|ui| scene.feed.question = setup_card(ui, s, id, &scene.look))
        }
    });
    // The top bar, the edges of the sheet, the status line and the prompt box stay in view.
    let fixed = ABOVE_DOCK
        + if s.review.open {
            super::review::review_height(s)
        } else {
            let look = &scene.look;
            let line =
                look.line_height(ui.font_system(), look.font(look.size, Face::Regular, true));
            let find = if s.reading.search.open {
                find_height(look)
            } else {
                0.
            };
            12. + 2. * line + find
        };
    let above = ABOVE_DOCK + dock(ui, s, scene, fixed);
    shell(ui, s, i, scene, above)
}

/// The terminal of the open thread, under the prompt.
fn shell(ui: &mut Ui<'_>, s: &mut State, i: usize, scene: &mut Scene, above: f32) {
    let Some(terminals) = &mut scene.terminals else {
        return;
    };
    let thread = &s.stage.threads[i];
    let id = thread.id;
    if s.terminals.contains(&id) && !terminals.is_open(id) {
        terminals.open(id, thread.folder.as_str().into())
    }
    terminals.take_focus |= s.focus == Some(Focus::Menu("terminal"));
    let reserve = s.review.open.then(|| super::review::review_height(s));
    let action = super::terminal::panel(ui, &scene.look, terminals, id, above, reserve);
    if s.terminals.contains(&id) && !terminals.is_open(id) {
        s.terminals.remove(&id);
        s.focus(Focus::Composer);
        ui.request_repaint()
    }
    let file = action.open_file.map(|file| match file.line {
        Some(line) => format!("{}:{line}", file.path.display()),
        None => file.path.display().to_string(),
    });
    for link in action.open_url.into_iter().chain(file) {
        s.send(Msg::Read(Read::Open(Destination::Link(link))))
    }
}

pub fn keys(s: &State, ui: &mut Ui<'_>, terminal: bool) {
    let pressed: Vec<Shortcut> = ui.input().shortcuts.clone();
    for key in pressed {
        // Escape belongs to the open menu or field first.
        if key.key == Key::Escape.into() {
            continue;
        }
        // A focused terminal keeps its own keys and everything without the Command key.
        let own = matches!(key.key, KeyCode::Char('a' | 'c' | 'f' | 'k' | 'v'));
        let msg = window_keys(s, key)
            .filter(|msg| !terminal || matches!(msg, Msg::Terminal) || key.mods.cmd && !own);
        let Some(msg) = msg else { continue };
        if key.mods.shift && primary(key.mods) {
            let claimed = match key.key {
                KeyCode::Char('a') => Some(Key::SelectAll),
                KeyCode::Char('c') => Some(Key::Copy),
                KeyCode::Char('x') => Some(Key::Cut),
                _ => None,
            };
            if let Some(edit) = claimed {
                ui.take_key(edit);
                s.send(msg);
                continue;
            }
        }
        if ui.shortcut_pressed(key) {
            s.send(msg)
        }
    }
}
/// Escape after every menu and field has had its turn.
pub fn escape(s: &State, ui: &mut Ui<'_>) {
    if ui.take_key(Key::Escape)
        && let Some(msg) = window_keys(s, Shortcut::new(Key::Escape))
    {
        s.send(msg)
    }
}

/// How many other threads wait for an answer.
fn waiting_button(ui: &mut Ui<'_>, s: &State, look: &Look) {
    let questions = s.stage.questions.iter().map(|q| q.seat.thread);
    let others: HashSet<u64> = questions.filter(|&id| s.current != Some(id)).collect();
    if others.is_empty() {
        return;
    }
    let count = others.len().to_string();
    let r = menu_item(ui, look, false, 8.).h(26).gap(6).children(|ui| {
        pulse(ui, look, WAIT, 6.);
        digits(ui, look, &count, 12., Face::Medium, INK);
        action(ui, &t!("Next question, {count} waiting", count), false, 26.)
    });
    hint_label(ui, look, &r, t!("Next question"), "");
    on(s, r, || Msg::Timeline(TimelineMsg::Question))
}

/// The next step to a new version of Nimbeam.
pub fn update_button(ui: &mut Ui<'_>, s: &State, look: &Look) {
    let Some(new) = &s.updates.found else { return };
    let version = &new.version;
    let (icon, label) = match &s.updates.step {
        UpdateStep::Loading(level) => {
            let percent = (level * 100.) as u32;
            let label = t!(
                "Downloading Nimbeam {version}, {percent}%",
                version,
                percent
            );
            return spinner(ui, look, 14., ACCENT, &label);
        }
        UpdateStep::Ready(_) if s.updates.later => (
            "arrow.clockwise",
            t!("Restarts when everything has finished").into(),
        ),
        UpdateStep::Ready(_) => ("arrow.clockwise", t!("Restart to update").into()),
        _ if new.place.is_none() => (
            "square.and.arrow.down",
            t!("Nimbeam {version} is available", version),
        ),
        _ => (
            "square.and.arrow.down",
            t!("Update to Nimbeam {version}", version),
        ),
    };
    let r = toggle(ui, look, icon, &label, false, ACCENT);
    on(s, r, || Msg::Updates(UpdateMsg::Go))
}

fn settings_button(ui: &mut Ui<'_>, s: &State, look: &Look) {
    update_button(ui, s, look);
    let r = icon_button(ui, look, "gearshape", t!("Settings"));
    on(s, r, || {
        Msg::Preference(Preference::Show(s.settings_section()))
    })
}

fn header(ui: &mut Ui<'_>, s: &State, i: usize, look: &Look) {
    let t = &s.stage.threads[i];
    top_bar(ui, s, look, column_pad(look, 0., 0., 0.)).children(|ui| {
        let project = project_name(&s.settings, t.home());
        let mark = if nimbeam_core::is_remote(t.home()) {
            "server"
        } else {
            "folder"
        };
        bar_title(
            ui,
            look,
            &t.title,
            &[
                (mark, &project),
                ("arrow.triangle.branch", &s.reading.branch),
            ],
        );
        if s.timeline.hidden {
            waiting_button(ui, s, look);
            settings_button(ui, s, look);
            ui.row().size(look.spacing(4.), 1).children(|_| {});
        }
        pages(ui, s, look);
        let r = toggle(
            ui,
            look,
            "folder",
            t!("Folder actions"),
            s.reading.menu,
            SOFT,
        );
        on(s, r, || Msg::Read(Read::Menu));
        if s.reading.menu {
            folder_menu(ui, s, look, t.home(), r.rect())
        }
        command_button(ui, s, look, i);
        if s.can_apply() && s.undo_reject().is_some() {
            let r = icon_button(ui, look, "arrow.counterclockwise", t!("Undo reject"));
            on(s, r, || Msg::UndoReject)
        }
        let open = s.terminals.contains(&t.id);
        let tone = if open { ACCENT } else { SOFT };
        let r = toggle(ui, look, "terminal", t!("Terminal"), open, tone);
        on(s, r, || Msg::Terminal);
        let open = s.review.open;
        let tone = if open { ACCENT } else { SOFT };
        let r = toggle(ui, look, "plusminus", t!("Changes"), open, tone);
        on(s, r, || Msg::Changes);
    });
}
fn pages(ui: &mut Ui<'_>, s: &State, look: &Look) {
    let Some((label, msg)) = pages_button(&s.reading.pages) else {
        return;
    };
    let r = toggle(ui, look, "globe", &label, s.reading.pages.open, SOFT);
    on(s, r, || Msg::Read(msg));
    if s.reading.pages.open {
        let at = r.rect();
        let at = cpui::Rect::new(bar_menu(s, at, 260.), at.y, 260., at.h);
        menu_at(ui, s, look, at, 260., |ui| {
            for (url, msg) in pages_menu(&s.reading.pages) {
                let r = ui.key(&url, |ui| menu_line(ui, look, "globe", &url, ""));
                on(s, r, || Msg::Read(msg))
            }
        })
    }
}
fn folder_menu(ui: &mut Ui<'_>, s: &State, look: &Look, home: &str, at: cpui::Rect) {
    let editor = shortcut(s, "Open in editor");
    let at = cpui::Rect::new(bar_menu(s, at, 208.), at.y, 208., at.h);
    menu_at(ui, s, look, at, 208., |ui| {
        for (mark, label, msg, keys) in [
            (
                "square.and.pencil",
                mark!("Open in Editor"),
                Read::Open(Destination::Editor),
                editor.as_str(),
            ),
            (
                "terminal",
                mark!("Open in Terminal"),
                Read::Open(Destination::Terminal),
                "",
            ),
            ("folder", crate::REVEAL, Read::Open(Destination::Finder), ""),
            ("doc.on.doc", mark!("Copy path"), Read::Path, ""),
        ] {
            if matches!(msg, Read::Open(Destination::Editor)) && s.settings.prefs.editor.is_empty()
            {
                continue;
            }
            let r = ui.key(label, |ui| menu_line(ui, look, mark, tr(label), keys));
            on(s, r, || Msg::Read(msg))
        }
        let r = menu_line(ui, look, "gearshape", t!("Project settings"), "");
        on(s, r, || Msg::Project(ProjectMsg::Open(home.into())))
    })
}

/// Lies over the content, so nothing moves when it comes and goes.
fn notice(ui: &mut Ui<'_>, s: &State, look: &Look) {
    let (w, h) = ui.window_size();
    let sheet = s.shown_sheet(w, h);
    let gap = look.spacing(8.);
    let mut top = BAR_H + gap;
    if s.reading.search.open && !s.review.open && s.at().is_some() {
        top += 26. + 2. * MENU_PAD + gap;
    }
    ui.row()
        .absolute()
        .top(top)
        .left(sheet.x + 24.)
        .right(SHEET_GAP + 24.)
        .justify_center()
        .children(|ui| {
            let alpha = arriving(ui);
            surface(ui.column(), look, 10., alpha)
                .max_w(480)
                .px(12)
                .py(8)
                .shadow(12, 3, Color::hex(0).alpha(0.12))
                .children(|ui| {
                    ink(ui, look, &s.notice, 13., Face::Regular, INK, false);
                })
        });
}

/// The height that the search in the open thread takes above the text.
fn find_height(look: &Look) -> f32 {
    look.spacing(8.) + 40.
}

/// The search in the open thread.
fn find_bar(ui: &mut Ui<'_>, s: &State, look: &Look) {
    let f = &s.reading.search;
    if !f.open {
        return;
    }
    ui.key("find", |ui| {
        let pad = column_pad(look, 0., 0., 0.);
        let area = ui.row().absolute().top(look.spacing(8.));
        area.right(pad.right - MENU_PAD).children(|ui| {
            panel(ui, look, 1.)
                .flex_row()
                .items_center()
                .w(332)
                .pl(12)
                .children(|ui| {
                    let r = field(ui, look, t!("Find in thread"), &f.field, |text| {
                        s.send(Msg::Read(Read::Query(text)))
                    });
                    claim(ui, s, &r, Focus::Menu("find"));
                    if r.focused() {
                        for (id, back) in [("field_confirm", false), ("field_previous", true)] {
                            if pressed(ui, s, id) {
                                s.send(Msg::Read(Read::Move(back)))
                            }
                        }
                    }
                    let count = match (f.field.is_empty(), f.count) {
                        (true, _) => String::new(),
                        (_, 0) => t!("{at} of {n}", at = 0, n = 0),
                        (_, n) => t!("{at} of {n}", at = f.current + 1, n),
                    };
                    digits(ui, look, &count, 13., Face::Regular, SOFT);
                    let r = icon_button(ui, look, "chevron.up", t!("Previous match"));
                    on(s, r, || Msg::Read(Read::Move(true)));
                    let r = icon_button(ui, look, "chevron.down", t!("Next match"));
                    on(s, r, || Msg::Read(Read::Move(false)));
                    let r = icon_button(ui, look, "xmark", t!("Close find"));
                    on(s, r, || Msg::Read(Read::Close))
                });
        });
    });
}

/// Lists the programs a repository starts by itself and asks whether to trust them.
fn trust_dialog(ui: &mut Ui<'_>, s: &State, look: &Look, repository: &nimbeam_core::Untrusted) {
    let (w, h) = ui.window_size();
    let width = 480f32.min(w - 24.);
    if !ui.local_mut("seen", || false, |seen| std::mem::replace(seen, true)) {
        ui.clear_focus()
    }
    // The second click of a double click belongs to the dialog before this one.
    if veil(ui, look, t!("Close dialog")).clicks() == 1 || ui.take_key(Key::Escape) {
        s.send(Msg::Dismiss)
    }
    popup(ui, look, (w - width) / 2., h / 4., width, false, |ui| {
        ui.column().w_fill().p(12).gap(10).children(|ui| {
            caption(
                ui,
                look,
                &t!("Trust {folder}?", folder = folder_name(&repository.root)),
                14.,
                Face::Semibold,
                INK,
            );
            let path = nimbeam_core::shown_folder(&repository.root);
            ink(ui, look, &path, 12., Face::Mono, INK, false)
                .w_fill()
                .selectable();
            ink(
                ui,
                look,
                t!("Its settings or hooks start programs during Git operations:"),
                13.,
                Face::Regular,
                SOFT,
                false,
            )
            .w_fill();
            ui.scroll()
                .w_fill()
                .h(Sizing::Fit)
                .max_h((h / 3.).max(60.))
                .children(|ui| {
                    ui.column().w_fill().gap(4).children(|ui| {
                        for item in &repository.items {
                            ink(ui, look, item, 12., Face::Mono, INK, false).w_fill();
                        }
                    });
                });
            ui.row().w_fill().justify_end().gap(8).children(|ui| {
                if chip(ui, look, t!("Cancel"), |_| {}).clicks() == 1 {
                    s.send(Msg::Dismiss)
                }
                if main_button(ui, look, t!("Trust"), INK).clicks() == 1 {
                    s.send(Msg::Git(GitMsg::Trust))
                }
            });
        });
    });
}
