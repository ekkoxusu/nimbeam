//! Interactive terminal operations: input, paste, copy, search, resizing, and links.

use std::path::Path;
use std::time::Instant;

use winc_pty::input;
use winc_pty::protocol::{Line, Size, ToHelper};

use super::find::TermFind;
use super::link::{LinkTarget, TermLink, link_at};
use super::tab::{Point, Selection, TabEnd, TermTab, Unit};
use super::{
    ConversationGroup, INPUT_CHUNK, PendingPaste, PendingSpawn, REQUEST_LINES, RESIZE_SETTLE,
    RESIZE_WAIT, Request, Terminals, earliest,
};

impl Terminals {
    pub(crate) fn group(&self, conversation: u64) -> Option<&ConversationGroup> {
        self.groups.get(&conversation)
    }

    pub(crate) fn active_tab(&self, conversation: u64) -> Option<&TermTab> {
        self.groups.get(&conversation)?.active_tab()
    }

    pub(crate) fn active_tab_mut(&mut self, conversation: u64) -> Option<&mut TermTab> {
        self.groups.get_mut(&conversation)?.active_tab_mut()
    }

    pub(crate) fn select_tab(&mut self, conversation: u64, index: usize) {
        self.send_blur_visible();
        let Some(group) = self.groups.get_mut(&conversation) else {
            return;
        };
        if index >= group.tabs.len() || group.active == index {
            return;
        }
        group.active = index;
        if let Some(tab) = group.active_tab_mut()
            && std::mem::take(&mut tab.credit_due)
            && let Some(client) = &self.client
        {
            client.send(&ToHelper::Credit { tab: tab.id });
        }
        self.focus_sent = false;
        self.pending_paste = None;
        self.link = None;
        self.pointed = None;
        self.bump();
    }

    /// Moves a tab before the one at `before`, or to the end.
    pub(crate) fn move_tab(&mut self, conversation: u64, id: u16, before: usize) {
        let Some(group) = self.groups.get_mut(&conversation) else {
            return;
        };
        let active = group.active_tab().map(|t| t.id);
        let Some(from) = group.tabs.iter().position(|t| t.id == id) else {
            return;
        };
        let tab = group.tabs.remove(from);
        let to = before - usize::from(before > from);
        group.tabs.insert(to.min(group.tabs.len()), tab);
        let active = group.tabs.iter().position(|t| Some(t.id) == active);
        group.active = active.unwrap_or_default();
        self.bump();
    }

    pub(crate) fn sync_size(&mut self, conversation: u64, size: Size, slack: f32, dragging: bool) {
        if size.cols == 0 || size.rows == 0 {
            return;
        }
        self.last_size = size;
        if let Some(group) = self.groups.get_mut(&conversation) {
            for tab in &mut group.tabs {
                tab.set_view_size(usize::from(size.rows), slack);
            }
            if let Some(tab) = group.active_tab_mut() {
                tab.ahead = dragging;
            }
        }
        if dragging {
            self.fetch_history(conversation);
        }
        self.apply_resize_step(conversation, size, dragging, Instant::now());
    }

    pub(super) fn apply_resize_step(
        &mut self,
        conversation: u64,
        size: Size,
        dragging: bool,
        now: Instant,
    ) {
        if !self.ready || self.client.is_none() {
            return;
        }
        let mut send_resize = None;
        let mut due = None;
        if let Some(tab) = self.active_tab_mut(conversation) {
            let last = tab.settling;
            let changed = last.is_none_or(|(seen, _)| seen != size);
            if changed {
                tab.settling = Some((size, now));
            }
            if tab.size != size && tab.ended.is_none() {
                let quiet = last.is_none_or(|(_, at)| now >= at + RESIZE_SETTLE);
                let settled = tab
                    .settling
                    .is_some_and(|(_, at)| now >= at + RESIZE_SETTLE);
                if dragging || !(changed && quiet || settled) {
                    let at = if dragging {
                        now
                    } else {
                        tab.settling.map_or(now, |(_, at)| at)
                    };
                    due = earliest(due, Some(at + RESIZE_SETTLE));
                } else {
                    match tab.resizing {
                        Some(sent) if now < sent + RESIZE_WAIT => {
                            due = earliest(due, Some(sent + RESIZE_WAIT));
                        }
                        _ => {
                            tab.size = size;
                            tab.resizing = Some(now);
                            send_resize = Some((tab.id, size));
                        }
                    }
                }
            }
        }
        if let Some((tab_id, size)) = send_resize
            && let Some(client) = &self.client
        {
            client.send(&ToHelper::Resize { tab: tab_id, size });
        }
        self.resize_due = due;
    }

    pub(crate) fn write_input(&mut self, conversation: u64, bytes: &[u8]) -> bool {
        if bytes.is_empty() {
            return false;
        }
        let Some(tab) = self.active_tab_mut(conversation) else {
            return false;
        };
        if tab.ended.is_some() {
            return false;
        }
        let id = tab.id;
        tab.typed = true;
        if bytes.contains(&b'\r') || bytes.contains(&b'\n') {
            tab.entered.get_or_insert_with(Instant::now);
            if tab.shell.is_some() {
                tab.busy = true
            }
            if let Some((_, again)) = &mut tab.watch {
                *again = true
            }
        }
        tab.scroll = 0;
        tab.scroll_frac = 0.0;
        let credit = std::mem::take(&mut tab.credit_due);
        let Some(client) = &self.client else {
            return false;
        };
        let mut rest = bytes.len() as u64;
        for chunk in bytes.chunks(INPUT_CHUNK) {
            rest -= chunk.len() as u64;
            client.send(&ToHelper::Input {
                tab: id,
                bytes: chunk.to_vec(),
                rest,
            });
        }
        if credit {
            client.send(&ToHelper::Credit { tab: id });
        }
        self.bump();
        true
    }

    // Pastes text immediately or opens confirmation when pasting multiple lines without bracketed paste.
    pub(crate) fn paste_text(&mut self, conversation: u64, text: String) -> bool {
        let Some(tab) = self.active_tab(conversation) else {
            return false;
        };
        let (tab_id, modes) = (tab.id, tab.modes);
        if input::paste_needs_confirm(&text, modes) {
            let lines = text.lines().count().max(2);
            self.pending_paste = Some(PendingPaste {
                conversation,
                tab_id,
                text,
                lines,
            });
            self.bump();
            return false;
        }
        let mut bytes = Vec::new();
        input::paste(&text, modes, &mut bytes);
        self.write_input(conversation, &bytes)
    }

    pub(crate) fn confirm_paste(&mut self, accept: bool) {
        let Some(pending) = self.pending_paste.take() else {
            return;
        };
        if !accept {
            self.bump();
            return;
        }
        let Some(tab) = self
            .active_tab(pending.conversation)
            .filter(|t| t.id == pending.tab_id)
        else {
            self.bump();
            return;
        };
        let modes = tab.modes;
        let mut bytes = Vec::new();
        input::paste(&pending.text, modes, &mut bytes);
        self.write_input(pending.conversation, &bytes);
    }

    // Returns selected text immediately if cached, otherwise requests missing scrollback lines.
    pub(crate) fn request_copy(&mut self, conversation: u64) -> Option<String> {
        let tab = self.active_tab(conversation)?;
        match tab.selected_text() {
            Ok(text) => text,
            Err(range) => {
                let id = tab.id;
                if !self.waiting(id, Request::Copy) {
                    self.request_range(id, range, Request::Copy);
                }
                None
            }
        }
    }

    pub(crate) fn take_copied_text(&mut self) -> Option<String> {
        self.copied_text.take()
    }

    pub(crate) fn clear_active(&mut self, conversation: u64) {
        let Some(id) = self.active_tab(conversation).map(|t| t.id) else {
            return;
        };
        if let Some(client) = &self.client {
            client.send(&ToHelper::Clear { tab: id });
        }
        self.bump();
    }

    pub(crate) fn restart_active(&mut self, conversation: u64) {
        let Some(group) = self.groups.get(&conversation) else {
            return;
        };
        let Some(tab) = group.active_tab().filter(|tab| self.can_restart(tab)) else {
            return;
        };
        let replaces = Some(tab.id);
        if self.want.iter().all(|w| w.replaces != replaces) {
            let folder = if tab.cwd.is_empty() {
                group.folder.clone()
            } else {
                super::bytes_path(&tab.cwd)
            };
            self.want.push(PendingSpawn {
                conversation,
                folder,
                replaces,
                service: tab.service.clone(),
            });
        }
        self.ensure_helper();
        self.flush_spawns();
        self.bump();
    }

    /// Whether Enter starts the program of an ended tab again. A command that was cut off stays ended.
    pub(crate) fn can_restart(&self, tab: &TermTab) -> bool {
        tab.service.is_none() || !self.crashed && tab.ended != Some(TabEnd::Disconnected)
    }

    pub(crate) fn set_focus(&mut self, conversation: u64, focused: bool) {
        self.grid_focused = focused;
        if self.focus_sent == focused {
            return;
        }
        let Some((id, modes)) = self.active_tab(conversation).map(|t| (t.id, t.modes)) else {
            return;
        };
        let mut bytes = Vec::new();
        input::focus(focused, modes, &mut bytes);
        self.focus_sent = focused;
        if !bytes.is_empty()
            && let Some(client) = &self.client
        {
            client.send(&ToHelper::Input {
                tab: id,
                bytes,
                rest: 0,
            });
        }
    }

    pub(super) fn send_blur_visible(&mut self) {
        if let Some(conv) = self.visible {
            self.set_focus(conv, false);
        }
    }

    pub(crate) fn fetch_history(&mut self, conversation: u64) {
        let Some(tab) = self.active_tab_mut(conversation) else {
            return;
        };
        if let Some(range) = tab.missing()
            && tab.requested != Some(range)
        {
            tab.requested = Some(range);
            let id = tab.id;
            self.request_range(id, range, Request::View);
        }
    }

    pub(super) fn request_range(&mut self, tab: u16, range: (u64, u64), purpose: Request) {
        let Some(client) = &self.client else {
            return;
        };
        let mut start = range.0;
        while start < range.1 {
            let end = (start + REQUEST_LINES).min(range.1);
            self.next_request = self.next_request.wrapping_add(1);
            let id = self.next_request;
            self.requests.push((id, tab, purpose));
            client.send(&ToHelper::History {
                tab,
                id,
                start,
                end,
            });
            start = end;
        }
    }

    fn waiting(&self, tab: u16, purpose: Request) -> bool {
        self.requests
            .iter()
            .any(|&(_, t, p)| t == tab && p == purpose)
    }

    pub(super) fn handle_history(
        &mut self,
        id: u16,
        request: u32,
        start: u64,
        lines: Vec<Line>,
        more: bool,
    ) -> bool {
        let Some(at) = self.requests.iter().position(|r| r.0 == request) else {
            return false;
        };
        let purpose = if more {
            self.requests[at].2
        } else {
            self.requests.remove(at).2
        };
        match purpose {
            Request::Find => {
                let done = !self.waiting(id, Request::Find);
                if let Some(find) = self.find.as_mut().filter(|f| f.tab == id)
                    && find.push_chunk(start, lines, done)
                {
                    self.rescan_find(id, true);
                }
                true
            }
            Request::Service => {
                self.take_output(id, lines, !more);
                true
            }
            Request::View | Request::Copy => {
                if let Some(tab) = self.tab_by_id_mut(id) {
                    tab.store_history(start, lines);
                }
                if purpose == Request::Copy && !self.waiting(id, Request::Copy) {
                    self.copied_text = self.tab_by_id_mut(id).and_then(|tab| {
                        let text = tab.selected_text_lossy();
                        if std::mem::take(&mut tab.clear_after_copy) {
                            tab.selection = None;
                        }
                        text
                    });
                }
                true
            }
        }
    }

    pub(crate) fn open_find(&mut self, conversation: u64) {
        let Some(tab) = self.active_tab(conversation) else {
            return;
        };
        let (id, history) = (tab.id, tab.history);
        let selected = tab.selection_range();
        let seed = selected
            .filter(|(a, b)| a.line == b.line)
            .and_then(|_| tab.selected_text_lossy())
            .filter(|t| !t.contains(['\n', '\r']) && !t.trim().is_empty() && t.len() <= 200);
        let opened = self.find.as_ref().is_none_or(|f| f.tab != id);
        if opened {
            let loaded = history.0 >= history.1;
            self.find = Some(TermFind::new(
                id,
                loaded,
                seed.clone(),
                selected.map(|(a, _)| a),
            ));
            if !loaded {
                self.request_range(id, history, Request::Find);
            }
        } else if let Some(find) = &mut self.find {
            find.focus_input = true;
            if let Some(seed) = seed {
                find.query = seed;
            }
        }
        self.rescan_find(id, true);
        self.bump();
    }

    pub(crate) fn close_find(&mut self) {
        if self.find.take().is_some() {
            self.requests.retain(|r| r.2 != Request::Find);
            self.bump();
        }
    }

    pub(crate) fn find_changed(&mut self, conversation: u64) {
        let Some(id) = self.active_tab(conversation).map(|t| t.id) else {
            return;
        };
        self.rescan_find(id, false);
        self.bump();
    }

    pub(crate) fn find_step(&mut self, conversation: u64, older: bool) {
        let Some(id) = self.active_tab(conversation).map(|t| t.id) else {
            return;
        };
        if let Some(find) = self.find.as_mut().filter(|f| f.tab == id)
            && find.step(older).is_some()
        {
            self.reveal_find_match(id);
            self.bump();
        }
    }

    pub(super) fn on_tab_renumbered(&mut self, id: u16) {
        let Some(history) = self.tab_by_id(id).map(|t| t.history) else {
            return;
        };
        if let Some(find) = self.find.as_mut().filter(|f| f.tab == id) {
            let loaded = history.0 >= history.1;
            find.clear_chunks(loaded);
            self.requests
                .retain(|&(_, tab, purpose)| (tab, purpose) != (id, Request::Find));
            if !loaded {
                self.request_range(id, history, Request::Find);
            }
            self.rescan_find(id, false);
        }
    }

    fn rescan_find(&mut self, id: u16, keep_near: bool) {
        let mut find = match self.find.take() {
            Some(f) if f.tab == id => f,
            other => {
                self.find = other;
                return;
            }
        };
        let revealed = self.tab_by_id(id).is_some_and(|tab| {
            find.restart(tab, keep_near);
            find.scan_initial(tab)
        });
        self.find = Some(find);
        if revealed {
            self.reveal_find_match(id);
        }
    }

    pub(super) fn tick_find(&mut self, now: Instant) -> bool {
        let Some(id) = self.find.as_ref().map(|f| f.tab) else {
            return false;
        };
        let mut find = match self.find.take() {
            Some(f) => f,
            None => return false,
        };
        let fetch = self
            .tab_by_id(id)
            .and_then(|tab| find.prepare_refresh(tab, now));
        let mut revealed = false;
        let mut worked = fetch.is_some();
        if fetch.is_none() && find.needs_scan() {
            worked = true;
            revealed = self.tab_by_id(id).is_some_and(|tab| find.scan_step(tab));
        }
        self.find = Some(find);
        if let Some(range) = fetch {
            self.request_range(id, range, Request::Find);
        }
        if revealed {
            self.reveal_find_match(id);
        }
        worked
    }

    fn reveal_find_match(&mut self, id: u16) {
        let found = self
            .find
            .as_ref()
            .filter(|f| f.tab == id)
            .and_then(TermFind::current_match);
        if let Some(tab) = self.tab_by_id_mut(id) {
            if let Some((start, end)) = found {
                tab.selection = Some(Selection {
                    anchor: start,
                    head: end,
                    unit: Unit::Char,
                });
                tab.reveal(start.line);
            } else {
                tab.selection = None;
            }
        }
        if let Some(conv) = self.visible {
            self.fetch_history(conv);
        }
    }

    pub(crate) fn update_link(&mut self, conversation: u64, point: Option<Point>, held: bool) {
        let pointed = point.and_then(|point| {
            let group = self.groups.get(&conversation)?;
            let tab = group.active_tab()?;
            let root = (!group.folder.as_os_str().is_empty()).then_some(group.folder.as_path());
            let remote = nimbeam_core::is_remote(&group.folder.to_string_lossy());
            let exists = |path: &Path| !remote && path.exists();
            let (start, end, target) = link_at(tab, point.line, point.col, root, held, &exists)?;
            Some(TermLink {
                tab: tab.id,
                line: point.line,
                start,
                end,
                target,
            })
        });
        let link = pointed.clone().filter(|_| held);
        if pointed != self.pointed || link != self.link {
            self.pointed = pointed;
            self.link = link;
            self.bump();
        }
    }

    pub(crate) fn take_clicked_link(&mut self) -> Option<LinkTarget> {
        let link = self.link.take()?;
        self.bump();
        Some(link.target)
    }
}
