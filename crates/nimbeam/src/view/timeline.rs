use super::{
    search::search_box,
    theme::{Face, caption},
    thread_menu::{
        away_group, mark_name, thread_buttons, thread_mark, thread_menu, thread_name, undo_pill,
    },
    widgets::*,
};
use crate::*;
use cpui::{Align, Key, Rect, Response, Side, Ui};
use nimbeam_locale::{mark, t, tr};

const THREAD_LEFT: f32 = 32.;
const INDENT: f32 = 14.;
const MAX_INDENT: usize = 3;
type Guides = [bool; MAX_INDENT + 1];
const SIDEBAR_GAP: f32 = 2.;

#[derive(Clone, Copy)]
enum SidebarItem {
    Thread(ThreadRow, Guides),
    Folder(usize),
    Away(bool, usize),
    Pins,
    /// A computer that this one controls.
    Computer(usize),
    /// A thread of a computer.
    Remote(usize, usize),
}

#[derive(Clone, Copy, Hash, PartialEq, Eq)]
enum SidebarKey {
    Pins,
    Folder(u64),
    Thread(u64),
    Away(bool),
    Computer(usize),
    Remote(usize, u64),
}

#[derive(Clone, Copy)]
struct SidebarRow {
    item: SidebarItem,
    key: SidebarKey,
    pinned: bool,
}

/// The pinned thread that is being dragged.
struct DraggedPin(u64);

impl SidebarRow {
    fn focusable(self) -> bool {
        !matches!(self.item, SidebarItem::Pins)
    }
}

fn sidebar_items(s: &State) -> Vec<SidebarRow> {
    let (rows, pins) = thread_order(s);
    let mut list = Vec::with_capacity(s.stage.threads.len() + 8);
    let mut push = |item, key, pinned| list.push(SidebarRow { item, key, pinned });
    if pins > 0 {
        push(SidebarItem::Pins, SidebarKey::Pins, false)
    }
    for (k, &row) in rows.iter().enumerate() {
        let i = row.i;
        let t = &s.stage.threads[i];
        if k >= pins {
            if k == pins || t.home() != s.stage.threads[rows[k - 1].i].home() {
                push(SidebarItem::Folder(i), SidebarKey::Folder(t.id), false)
            }
            if !row.shown {
                continue;
            }
        }
        push(
            SidebarItem::Thread(row, Guides::default()),
            SidebarKey::Thread(t.id),
            k < pins,
        )
    }
    // Trace each line back from the last child to its parent's chevron.
    let mut lines = Guides::default();
    for item in list.iter_mut().rev() {
        if let SidebarItem::Thread(row, below) = &mut item.item {
            *below = lines;
            lines[row.depth.min(MAX_INDENT + 1)..].fill(false);
            if row.depth > 0 {
                lines[(row.depth - 1).min(MAX_INDENT)] = true;
            }
        }
    }
    for snoozed in [true, false] {
        let away = away_rows(s, snoozed);
        if away.is_empty() {
            continue;
        }
        let item = SidebarItem::Away(snoozed, away.len());
        list.push(SidebarRow {
            item,
            key: SidebarKey::Away(snoozed),
            pinned: false,
        });
        if snoozed && s.inbox.snoozed || !snoozed && s.inbox.settled {
            for i in away {
                let key = SidebarKey::Thread(s.stage.threads[i].id);
                list.push(SidebarRow {
                    item: SidebarItem::Thread(ThreadRow::plain(i), Guides::default()),
                    key,
                    pinned: false,
                });
            }
        }
    }
    for (c, computer) in s.remotes.list.iter().enumerate() {
        list.push(SidebarRow {
            item: SidebarItem::Computer(c),
            key: SidebarKey::Computer(c),
            pinned: false,
        });
        if s.remotes.folded.contains(&computer.computer) {
            continue;
        }
        let rows = computer.session.rows.iter().enumerate();
        list.extend(rows.map(|(k, row)| SidebarRow {
            item: SidebarItem::Remote(c, k),
            key: SidebarKey::Remote(c, row.id),
            pinned: false,
        }))
    }
    list
}

/// Draws the thread sidebar with virtualized fixed-height rows and the footer.
pub fn sidebar(ui: &mut Ui<'_>, s: &mut State, look: &Look) {
    let items = sidebar_items(s);
    let item_h = look.spacing(32.).max(30.);
    let row_h = item_h + SIDEBAR_GAP;
    let reveal_id = match s.focus {
        Some(Focus::Thread(id, _)) => Some(id),
        _ => s.timeline.reveal,
    };
    let mut pending_focus = ui.local("sidebar_pending_focus", || None::<SidebarKey>);
    let mut focused_row = None;
    let mut revealed_in_view = false;
    let mut menu_rect = None;

    ui.column()
        .w(s.sidebar_width())
        .h_fill()
        .p(10)
        .pt(0)
        .gap(8)
        .children(|ui| {
            sidebar_header(ui, s, look);
            sidebar_pages(ui, s, look);
            if items.is_empty() {
                ui.row().w_fill().px(8).py(look.spacing(8.)).children(|ui| {
                    caption(ui, look, t!("No threads yet"), 12., Face::Regular, SOFT);
                });
            }
            let list = ui
                .list(items.len())
                .fill()
                .row_height(row_h)
                .row_key(|k| items[k].key)
                .show(|ui, k| {
                    let row = items[k];
                    ui.column()
                        .w_fill()
                        .h_fill()
                        .pb(SIDEBAR_GAP)
                        .children(|ui| {
                            let out = match row.item {
                                SidebarItem::Pins => {
                                    pins_heading(ui, look, item_h);
                                    RowOutcome::default()
                                }
                                SidebarItem::Folder(i) => folder_row(
                                    ui,
                                    s,
                                    look,
                                    s.stage.threads[i].home(),
                                    row.key,
                                    item_h,
                                ),
                                SidebarItem::Thread(thread, below) => {
                                    let id = s.stage.threads[thread.i].id;
                                    guides(ui, look, thread, below, item_h);
                                    revealed_in_view |= reveal_id == Some(id);
                                    let out = thread_row(ui, s, look, thread, row.key, item_h);
                                    if s.timeline.menu == Some(id) {
                                        menu_rect = Some(out.rect);
                                    }
                                    out
                                }
                                SidebarItem::Computer(c) => {
                                    computer_row(ui, s, look, c, row.key, item_h)
                                }
                                SidebarItem::Remote(c, k) => remote_row(ui, s, look, c, k, item_h),
                                SidebarItem::Away(snoozed, count) => {
                                    let (main, rect) =
                                        away_group(ui, s, look, snoozed, count, item_h);
                                    RowOutcome {
                                        focused: main.is_some_and(|r| r.focused()),
                                        main,
                                        rect,
                                    }
                                }
                            };
                            if row.pinned
                                && let (Some(main), SidebarKey::Thread(id)) = (&out.main, row.key)
                            {
                                let held = ui.drag_source(main, || DraggedPin(id));
                                if let Some((DraggedPin(from), after)) =
                                    landing(ui, look, main, held, false)
                                {
                                    s.send(Msg::Timeline(TimelineMsg::Arrange(from, id, after)));
                                }
                            }
                            if let Some(main) = out.main
                                && pending_focus == Some(row.key)
                            {
                                ui.focus(&main);
                                pending_focus = None;
                            }
                            if out.focused && s.timeline.renaming.is_none() {
                                focused_row = Some(k);
                            }
                        });
                });

            let dragged = ui.drag_payload().map(|pin: &DraggedPin| pin.0);
            if let Some(i) = dragged.and_then(|id| s.stage.find(id)) {
                ui.drag_preview(|ui| {
                    let title = &s.stage.threads[i].title;
                    ui.row()
                        .max_w(s.sidebar_width())
                        .px(4)
                        .py(2)
                        .gap(8)
                        .items_center()
                        .children(|ui| {
                            face(ui, s, look, s.stage.threads[i].conductor, 16.);
                            caption(ui, look, title, 13., Face::Regular, INK);
                        });
                });
            }

            if list.hovered() && s.held.is_none() {
                s.send(Msg::HoldTimeline(true));
            } else if !list.hovered() && s.held.is_some() && s.timeline.menu.is_none() {
                s.send(Msg::HoldTimeline(false));
            }

            move_sidebar_focus(ui, s, &items, &list, focused_row, &mut pending_focus);
            ui.local_mut(
                "sidebar_pending_focus",
                || None::<SidebarKey>,
                |slot| {
                    *slot = pending_focus;
                },
            );

            if let Some(id) = reveal_id
                && let Some(target) = thread_position(&items, id)
            {
                ui.scroll_to_row(&list, target);
                if revealed_in_view || s.timeline.renaming != Some(id) {
                    s.timeline.reveal = None
                }
            }
            if let Some(id) = s.timeline.menu {
                if menu_rect.is_none()
                    && let Some(target) = thread_position(&items, id)
                {
                    ui.scroll_to_row(&list, target);
                }
                thread_menu(ui, s, look, id, menu_rect);
            }
            sidebar_footer(ui, s, look);
        });
}

fn sidebar_header(ui: &mut Ui<'_>, s: &State, look: &Look) {
    ui.row()
        .w_fill()
        .h(45)
        .items_end()
        .justify_end()
        .pr(2)
        .pb(6)
        .drag_window()
        .children(|ui| {
            let r = icon_button(ui, look, "magnifyingglass", t!("Search threads"));
            on(s, r, || Msg::Timeline(TimelineMsg::Search));
        });
}

/// A new thread and the pages beside the threads.
fn sidebar_pages(ui: &mut Ui<'_>, s: &State, look: &Look) {
    ui.column().w_fill().gap(SIDEBAR_GAP).children(|ui| {
        let keys = shortcut(s, "New thread");
        let r = page_row(
            ui,
            look,
            "square.and.pencil",
            t!("New thread"),
            &keys,
            s.current.is_none() && s.remote().is_none() && !s.in_settings,
        );
        on(s, r, || Msg::New);
        for section in SECTIONS.into_iter().filter(|s| s.is_page()) {
            let open = s.in_settings && s.page.section == section;
            let r = page_row(ui, look, section.icon(), section.title(), "", open);
            on(s, r, || {
                if open {
                    Msg::Settings(false)
                } else {
                    Msg::Preference(Preference::Show(section))
                }
            })
        }
    })
}

fn page_row(
    ui: &mut Ui<'_>,
    look: &Look,
    icon: &str,
    label: &str,
    keys: &str,
    open: bool,
) -> Response {
    let height = look.spacing(30.).max(28.);
    ui.key(icon, |ui| {
        let row = menu_item(ui, look, open, 8.).w_fill().h(height).gap(8);
        row.children(|ui| {
            let mark = ui.row().size(16, 16).center();
            mark.children(|ui| symbol(ui, look, icon, 14., SOFT));
            caption(ui, look, label, 13., Face::Regular, INK).w_fill();
            if !keys.is_empty() {
                caption(ui, look, keys, 12., Face::Regular, FAINT);
            }
            action(ui, label, open, height)
        })
    })
}

fn sidebar_footer(ui: &mut Ui<'_>, s: &State, look: &Look) {
    ui.row().w_fill().h(26).items_center().children(|ui| {
        let r = ui
            .row()
            .pl(2)
            .children(|ui| icon_button(ui, look, "gearshape", t!("Settings")));
        on(s, r, || {
            Msg::Preference(Preference::Show(s.settings_section()))
        });
        super::window::update_button(ui, s, look);
        ui.spacer();
        if let Some(item) = s.inbox.undo {
            undo_pill(ui, s, look, item);
        }
    });
}

fn pins_heading(ui: &mut Ui<'_>, look: &Look, height: f32) {
    ui.row()
        .w_fill()
        .h(height)
        .px(8)
        .gap(8)
        .items_center()
        .children(|ui| {
            lead_mark(ui, |ui| symbol(ui, look, "pin", 13., SOFT));
            caption(ui, look, t!("Pinned"), 13., Face::Medium, SOFT)
                .aria_role(cpui::accesskit::Role::Heading);
        });
}

fn move_sidebar_focus(
    ui: &mut Ui<'_>,
    s: &State,
    items: &[SidebarRow],
    list: &Response,
    focused_row: Option<usize>,
    pending_focus: &mut Option<SidebarKey>,
) {
    if let Some(k) = focused_row
        && s.timeline.renaming.is_none()
        && s.timeline.menu.is_none()
        && !s.timeline.search.open
    {
        let step = if ui.take_key(Key::Down) {
            1
        } else if ui.take_key(Key::Up) {
            -1
        } else {
            0
        };
        if step != 0
            && let Some(target) = adjacent_focusable(items, k, step)
        {
            *pending_focus = Some(items[target].key);
            ui.scroll_to_row(list, target);
            ui.request_repaint();
        }
    }
    if let Some(key) = *pending_focus {
        if let Some(target) = items.iter().position(|r| r.key == key) {
            ui.scroll_to_row(list, target);
        } else {
            *pending_focus = None;
        }
    }
}

/// Draws the search palette and fallback thread menu when the sidebar is hidden.
pub fn timeline_popup(ui: &mut Ui<'_>, s: &State, look: &Look) {
    if s.timeline.search.open {
        search_box(ui, s, look);
        return;
    }
    if !s.lists_threads()
        && let Some(id) = s.timeline.menu
    {
        thread_menu(ui, s, look, id, None);
    }
}

#[derive(Default)]
struct RowOutcome {
    main: Option<Response>,
    focused: bool,
    rect: Rect,
}

fn thread_position(items: &[SidebarRow], id: u64) -> Option<usize> {
    items.iter().position(|r| r.key == SidebarKey::Thread(id))
}

fn adjacent_focusable(items: &[SidebarRow], from: usize, step: isize) -> Option<usize> {
    let mut i = from as isize + step;
    while i >= 0 && (i as usize) < items.len() {
        if items[i as usize].focusable() {
            return Some(i as usize);
        }
        i += step;
    }
    None
}

fn folder_row(
    ui: &mut Ui<'_>,
    s: &State,
    look: &Look,
    path: &str,
    key: SidebarKey,
    height: f32,
) -> RowOutcome {
    let folded = s.settings.prefs.folded.iter().any(|p| p == path);
    let draft = s.has_draft(path);
    let name = project_name(&s.settings, path);
    let click_label = if folded {
        t!("Expand {name}", name = path)
    } else {
        t!("Collapse {name}", name = path)
    };
    let prev_show = ui.local(("folder_show", key), || false);
    let mut main_r = None;
    let mut btn_focused = false;
    let (_, row_r) = menu_item(ui, look, false, 0.)
        .w_fill()
        .h(height)
        .pl(8)
        .pr(4)
        .gap(8)
        .children_with_response(|ui| {
            let r = action(ui, &click_label, false, height);
            on(s, r, || Msg::Timeline(TimelineMsg::Fold(path.to_owned())));
            let show = prev_show || r.focused();
            main_r = Some(r);
            let icon = if nimbeam_core::is_remote(path) {
                "server"
            } else if folded {
                "folder"
            } else {
                "folder.open"
            };
            let mark = ui.row().size(16, 16).center();
            mark.children(|ui| symbol(ui, look, icon, 14., SOFT));
            caption(ui, look, &name, 13., Face::Medium, SOFT).w_fill();
            if show {
                hint_at(
                    ui,
                    look,
                    &r,
                    &nimbeam_core::shown_folder(path),
                    Side::Right,
                    Align::Center,
                );
                let b = icon_button(ui, look, "gearshape", &t!("Settings of {name}", name));
                btn_focused = b.focused();
                on(s, b, || Msg::Project(ProjectMsg::Open(path.to_owned())));
                let b = icon_button(ui, look, "plus", &t!("New thread in {name}", name));
                btn_focused |= b.focused();
                on(s, b, || Msg::Timeline(TimelineMsg::Start(path.to_owned())));
            } else if draft {
                lead_mark(ui, |ui| symbol(ui, look, "pencil", 11., FAINT));
            }
        });
    let focused = main_r.is_some_and(|r| r.focused()) || btn_focused;
    let now_show = row_r.hovered() || focused;
    if now_show != prev_show {
        ui.local_mut(("folder_show", key), || false, |slot| *slot = now_show);
        ui.request_repaint();
    }
    RowOutcome {
        main: main_r,
        focused,
        rect: row_r.rect(),
    }
}

/// A computer that this one controls, over its threads.
fn computer_row(
    ui: &mut Ui<'_>,
    s: &State,
    look: &Look,
    c: usize,
    key: SidebarKey,
    height: f32,
) -> RowOutcome {
    let remote = &s.remotes.list[c];
    let up = remote.session.up();
    let fold = if s.remotes.folded.contains(&remote.computer) {
        t!("Expand {name}", name = remote.name)
    } else {
        t!("Collapse {name}", name = remote.name)
    };
    let state = if up {
        t!("Connected")
    } else {
        t!("Not connected")
    };
    let shown = ui.local(("computer_show", key), || false);
    let (mut main, mut focused) = (None, false);
    let row = menu_item(ui, look, false, 0.).w_fill().h(height);
    let (_, area) = row.pl(8).pr(4).gap(8).children_with_response(|ui| {
        let label = format!("{fold}, {state}");
        let r = action(ui, &label, false, height);
        hint_at(ui, look, &r, state, Side::Right, Align::Center);
        on(s, r, || {
            Msg::Remotes(RemotesMsg::Fold(remote.computer.clone()))
        });
        focused = r.focused();
        main = Some(r);
        let tone = if up { SOFT } else { FAINT };
        let mark = ui.row().size(16, 16).center();
        mark.children(|ui| symbol(ui, look, "desktop", 14., tone));
        caption(ui, look, &remote.name, 13., Face::Medium, tone).w_fill();
        if up && (shown || focused) {
            let r = icon_button(
                ui,
                look,
                "plus",
                &t!("New thread on {name}", name = remote.name),
            );
            focused |= r.focused();
            on(s, r, || {
                Msg::Remotes(RemotesMsg::Open(remote.computer.clone(), None))
            })
        } else if !up {
            ui.row()
                .w(28)
                .center()
                .children(|ui| dot(ui, look, OFF, 6.))
        }
    });
    let show = area.hovered() || focused;
    if show != shown {
        ui.local_mut(("computer_show", key), || false, |slot| *slot = show);
        ui.request_repaint();
    }
    RowOutcome {
        main,
        focused,
        rect: area.rect(),
    }
}

fn remote_row(
    ui: &mut Ui<'_>,
    s: &State,
    look: &Look,
    c: usize,
    k: usize,
    height: f32,
) -> RowOutcome {
    let remote = &s.remotes.list[c];
    let row = &remote.session.rows[k];
    let open = s.remote() == Some(c) && remote.session.thread() == Some(row.id);
    let tone = if remote.session.up() { INK } else { SOFT };
    let line = menu_item(ui, look, open, 0.).w_fill().h(height);
    let line = line.pl(THREAD_LEFT).pr(8).gap(8);
    let (main, area) = line.children_with_response(|ui| {
        let mut label = row.title.clone();
        let status = match row.status {
            nimbeam_link::Status::Working => mark!("Working"),
            nimbeam_link::Status::Asks => mark!("Waiting for an answer"),
            nimbeam_link::Status::Unread if !open => mark!("Unread"),
            nimbeam_link::Status::Failed => mark!("Failed"),
            _ => "",
        };
        if !status.is_empty() {
            label.push_str(", ");
            label.push_str(tr(status));
        }
        if !row.note.is_empty() && row.note != status {
            label.push_str(", ");
            label.push_str(&row.note);
        }
        let r = action(ui, &label, open, height);
        hint_at(ui, look, &r, &label, Side::Right, Align::Center);
        on(s, r, || {
            Msg::Remotes(RemotesMsg::Open(remote.computer.clone(), Some(row.id)))
        });
        super::remote::logo(ui, look, &row.logo, &row.agent, 16.);
        let weight = if open { Face::Medium } else { Face::Regular };
        caption(ui, look, &row.title, 13., weight, tone).w_fill();
        if row.status != nimbeam_link::Status::Idle
            && !(open && row.status == nimbeam_link::Status::Unread)
        {
            lead_mark(ui, |ui| super::remote::state_mark(ui, look, row.status));
        }
        r
    });
    RowOutcome {
        focused: main.focused(),
        main: Some(main),
        rect: area.rect(),
    }
}

fn guides(ui: &mut Ui<'_>, look: &Look, row: ThreadRow, below: Guides, height: f32) {
    let width = 1. / ui.scale_factor();
    let mid = height / 2.;
    for (level, continues) in below.into_iter().enumerate() {
        let incoming =
            row.depth > level && (continues || level + 1 == row.depth.min(MAX_INDENT + 1));
        if !incoming && !continues {
            continue;
        }
        let x = pixel(ui, THREAD_LEFT - 10. + INDENT * level as f32);
        let arrow = row.children > 0 && level == row.depth.min(MAX_INDENT);
        let mut line = |top, end| {
            ui.row()
                .absolute()
                .left(x)
                .top(top)
                .w(width)
                .h(end - top)
                .bg(look.color(LINE))
                .children(|_| {});
        };
        if incoming && continues && !arrow {
            line(0., height + SIDEBAR_GAP);
        } else {
            if incoming {
                line(0., if arrow { mid - 7. } else { mid });
            }
            if continues {
                line(if arrow { mid + 7. } else { mid }, height + SIDEBAR_GAP);
            }
        }
    }
}

fn thread_row(
    ui: &mut Ui<'_>,
    s: &State,
    look: &Look,
    row: ThreadRow,
    key: SidebarKey,
    height: f32,
) -> RowOutcome {
    let i = row.i;
    let t = &s.stage.threads[i];
    let id = t.id;
    let on_row = s.current == Some(id) && !s.in_settings;
    let left = THREAD_LEFT + INDENT * row.depth.min(MAX_INDENT) as f32;
    let weight = if on_row { Face::Medium } else { Face::Regular };
    let text = s.sidebar_width() - 20. - left - 24. - 4.;
    let busy = s.stage.busy(id) || s.project.preparing(id);
    let when = s.inbox.labels.get(&id).map(String::as_str).unwrap_or("");
    let prev_show = ui.local(("thread_show", key), || false);
    let mut main_r = None;
    let mut btn_focused = false;

    let (_, row_r) = menu_item(ui, look, on_row, 0.)
        .w_fill()
        .h(height)
        .pl(left)
        .pr(4)
        .gap(8)
        .children_with_response(|ui| {
            if s.timeline.renaming == Some(id) {
                thread_name(ui, s, look, id);
                return;
            }
            let cues = !t.cues.is_empty();
            let status = mark_name(s, id, busy, cues);
            let mut click_label = match row.parent {
                Some(p) => std::borrow::Cow::Owned(t!(
                    "{thread}, fork of {parent}",
                    thread = t.title,
                    parent = s.stage.threads[p].title
                )),
                None => std::borrow::Cow::Borrowed(t.title.as_str()),
            };
            if !status.is_empty() {
                click_label += ", ";
                click_label += status;
            }
            if !when.is_empty() {
                click_label =
                    t!("{thread}, wakes {time}", thread = click_label, time = when).into();
            }
            let r = action(ui, &click_label, on_row, height);
            let show =
                (prev_show || r.focused() || s.timeline.menu == Some(id)) && !ui.is_dragging();
            let two = show
                && !(row.folded && row.children > 0)
                && ui
                    .font_system()
                    .measure(look.font(13., weight, false), &t.title)
                    <= text - 72.
                && (when.is_empty()
                    || ui
                        .font_system()
                        .measure(look.font(11., Face::Regular, false), when)
                        <= text - 72.);
            let cut = show && !two;
            let hint = match (cut, status.is_empty()) {
                (true, true) => t.title.as_str(),
                (true, false) => &format!("{}, {status}", t.title),
                (false, _) => status,
            };
            if !hint.is_empty() {
                hint_at(ui, look, &r, hint, Side::Right, Align::Center);
            }
            on(s, r, || Msg::Open(id));
            claim(ui, s, &r, Focus::Thread(id, false));
            if row.children > 0 {
                let label = if row.folded {
                    t!("Expand forks of {thread}", thread = t.title)
                } else {
                    t!("Collapse forks of {thread}", thread = t.title)
                };
                let b = ui
                    .row()
                    .absolute()
                    .left(left - 18.)
                    .top((height - 24.) / 2.)
                    .size(16, 24)
                    .center()
                    .children(|ui| {
                        symbol(ui, look, super::steps::fold_mark(!row.folded), 9., FAINT);
                        action(ui, &label, false, 24.)
                    });
                btn_focused = b.focused();
                let arrow = if row.folded { Key::Right } else { Key::Left };
                let pressed = (r.focused() || btn_focused) && ui.take_key(arrow);
                if b.clicked() || pressed {
                    s.send(Msg::Timeline(TimelineMsg::FoldThread(id)));
                    if pressed {
                        s.send(Msg::MoveFocus(Focus::Thread(id, false)));
                    }
                }
            }
            if r.focused() && !(row.children > 0 && row.folded) && pressed(ui, s, "menu_expand") {
                s.send(Msg::Timeline(TimelineMsg::More(id)));
            }
            main_r = Some(r);

            let away = t.inbox.place != nimbeam_core::Place::Active;
            let logo = ui.row().opacity(if away { 0.5 } else { 1. });
            logo.children(|ui| face(ui, s, look, t.conductor, 16.));
            if when.is_empty() {
                caption(ui, look, &t.title, 13., weight, INK).w_fill();
            } else {
                ui.column().w_fill().children(|ui| {
                    caption(ui, look, &t.title, 13., weight, INK)
                        .w_fill()
                        .line_height(16);
                    caption(ui, look, when, 11., Face::Regular, SOFT)
                        .w_fill()
                        .line_height(14);
                });
            }
            if row.children > 0 && row.folded {
                let count = row.children.to_string();
                ui.row().min_w(16).center().children(|ui| {
                    digits(ui, look, &count, 12., Face::Regular, SOFT);
                });
            }
            if show {
                btn_focused |= thread_buttons(ui, s, look, i, two)
            } else if !status.is_empty() {
                ui.row()
                    .pr(4)
                    .children(|ui| lead_mark(ui, |ui| thread_mark(ui, s, look, id, busy, cues)))
            }
        });

    if row_r.secondary_clicked() || main_r.is_some_and(|r| r.secondary_clicked()) {
        s.send(Msg::Timeline(TimelineMsg::More(id)));
    }
    let focused = main_r.is_some_and(|r| r.focused()) || btn_focused;
    let now_show = row_r.hovered() || focused || s.timeline.menu == Some(id);
    if now_show != prev_show {
        ui.local_mut(("thread_show", key), || false, |slot| *slot = now_show);
        ui.request_repaint();
    }
    RowOutcome {
        main: main_r,
        focused,
        rect: row_r.rect(),
    }
}
