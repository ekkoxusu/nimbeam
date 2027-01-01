use crate::*;
use nimbeam_core::position;
use nimbeam_locale::t;
pub enum FileMsg {
    Input(EditorMsg),
    Lines(LineEdit),
    Wheel(f32, f32),
    Find,
    Query(String),
    Next(bool),
    Reference,
    External,
    DefaultApp,
    Save,
    Reload,
    Keep,
    Close,
    Quit,
    Discard,
    Cancel,
    Escape,
    Finish,
}
#[derive(Default)]
pub struct FilePanel {
    pub folder: String,
    pub link: String,
    pub path: String,
    pub language: String,
    pub message: String,
    pub readonly: bool,
    pub original: String,
    pub stamp: Option<FileStamp>,
    pub other: Option<String>,
    pub doc: Document,
    pub page: FilePage,
    pub search: Find,
    pub cut: Option<Selection>,
    pub paste: bool,
    pub external: Option<Destination>,
    pub save: bool,
    pub reload: bool,
    pub resolving: bool,
    pub closing: bool,
    pub quitting: bool,
    pub focus: bool,
}
impl FilePanel {
    pub fn open(&self) -> bool {
        !self.path.is_empty()
    }
    pub fn editable(&self) -> bool {
        !self.readonly && self.message.is_empty()
    }
    fn find(&mut self, back: bool, first: bool) {
        let query = &self.search.field;
        if query.is_empty() {
            return;
        }
        let start = if first {
            Position::default()
        } else if back {
            self.doc.sel.start()
        } else {
            self.doc.sel.end()
        };
        let n = self.doc.lines.len();
        for step in 0..=n {
            let row = (start.row + if back { n - step } else { step }) % n;
            let line = &self.doc.lines[row];
            let mut from = if !back && step == 0 { start.col } else { 0 };
            let to = if back && step == 0 {
                start.col
            } else {
                line_end(line)
            };
            let mut hit = None;
            while from < to
                && let Some(at) = position(line, query, from)
                && at + query.len() <= to
            {
                hit = Some(at);
                if !back {
                    break;
                }
                from = at + query.len()
            }
            if let Some(at) = hit {
                let col = after_insert(line, at + query.len());
                self.doc.go(Position { row, col: at }, false);
                self.doc.go(Position { row, col }, true);
                self.page.reveal = true;
                self.search.count = 1;
                return;
            }
        }
        self.search.count = 0
    }
    fn edit(&mut self, action: EditKey, copy: &mut Option<String>) {
        let sel = self.doc.sel;
        match action {
            EditKey::Move {
                unit,
                right,
                extend,
            } => {
                let pos = if !extend && unit == CaretUnit::Grapheme && !sel.empty() {
                    if right { sel.end() } else { sel.start() }
                } else {
                    self.doc.step(right, unit)
                };
                self.doc.go(pos, extend)
            }
            EditKey::SelectAll => {
                self.doc.go(Position::default(), false);
                self.doc.go(self.doc.last(), true)
            }
            EditKey::Copy | EditKey::Cut => {
                if !sel.empty() {
                    *copy = Some(self.doc.range(sel.start(), sel.end()));
                    self.cut = (action == EditKey::Cut && self.editable()).then_some(sel)
                }
            }
            EditKey::Delete { unit, right } => {
                if self.editable() {
                    let range = if sel.empty() {
                        Selection {
                            anchor: sel.caret,
                            caret: self.doc.step(right, unit),
                        }
                    } else {
                        sel
                    };
                    self.doc
                        .replace(range.start(), range.end(), "", None, false)
                }
            }
            EditKey::Undo | EditKey::Redo => {
                if self.editable() {
                    self.doc.history(action == EditKey::Redo)
                }
            }
            EditKey::Paste => self.paste = self.editable(),
            EditKey::Pass => {}
        }
    }
    fn input(&mut self, input: EditorMsg, copy: &mut Option<String>) {
        use EditorMsg::*;
        if !matches!(input, Focus(_) | Release | Scroll(_) | Drag(..) | Down(..)) {
            self.page.reveal = true
        }
        match input {
            Type(text, time) => {
                if self.editable() {
                    let composed = !self.page.marked.is_empty() || time <= self.page.ended;
                    if composed {
                        self.page.ended = time
                    }
                    self.page.marked.clear();
                    self.doc.insert(&text, (!composed).then_some(time))
                }
            }
            Mark(text, caret, time) => {
                if self.editable() {
                    self.page.ended = if text.is_empty() { time } else { 0 };
                    self.page.cursor = edit_snap(&text, caret);
                    self.page.marked = text;
                    self.doc.typing = None
                }
            }
            InsertLine => {
                if self.editable() {
                    self.doc.edit_lines(LineEdit::Enter, &self.language)
                }
            }
            Vertical(down, mods) => self.doc.vertical(down, mods),
            Edit(edit) => self.edit(edit, copy),
            Focus(on) => {
                self.page.focused = on;
                if !on {
                    self.page.marked.clear();
                    self.page.drag = None;
                    self.doc.typing = None
                }
            }
            Down(x, y, clicks, shift) => {
                self.page.marked.clear();
                self.aim(x, y, clicks, shift);
                self.page.drag = Some(FileDrag {
                    anchor: self.doc.sel.anchor,
                    x,
                    y,
                })
            }
            Drag(x, y) => {
                if let Some(d) = self.page.drag {
                    self.page.drag = Some(FileDrag { x, y, ..d });
                    self.aim(x, y, 1, true)
                }
            }
            Release => self.page.drag = None,
            Scroll(dy) => self.page.scroll(0., dy, self.doc.lines.len()),
        }
    }
}
pub fn file_cut(f: &mut FilePanel, text: &str, written: bool) {
    if let Some(sel) = f.cut.take()
        && written
        && f.editable()
        && sel == f.doc.sel
        && text == f.doc.range(sel.start(), sel.end())
    {
        f.doc.insert("", None);
        f.page.reveal = true
    }
}
fn finish_file(s: &mut State) {
    let quit = s.file.quitting;
    s.file = FilePanel::default();
    if !quit {
        s.focus = Some(Focus::Composer)
    } else if !s.restart && s.asks_to_quit() {
        preference(s, Preference::Ask(Confirmation::Quit))
    } else {
        s.quit = true
    }
}
pub fn saved_document(s: &mut State) -> bool {
    if !s.file.doc.dirty() && s.file.page.marked.is_empty() {
        return true;
    }
    s.file.search.open = false;
    s.notice = t!("Save changes before opening.").into();
    false
}
pub fn update_file(s: &mut State, msg: FileMsg) {
    use FileMsg::*;
    if !s.file.open()
        || s.file.closing
            && !matches!(
                msg,
                Cancel
                    | Escape
                    | Close
                    | Quit
                    | Discard
                    | Save
                    | Finish
                    | Keep
                    | Reload
                    | External
                    | Input(EditorMsg::Focus(_))
            )
    {
        return;
    }
    if matches!(msg, DefaultApp) && !saved_document(s) {
        return;
    }
    let f = &mut s.file;
    match msg {
        Input(input) => f.input(input, &mut s.copy),
        Lines(command) => {
            if f.editable() {
                f.doc.edit_lines(command, &f.language);
                f.page.reveal = true
            }
        }
        Wheel(dx, dy) => f.page.scroll(dx, dy, f.doc.lines.len()),
        Reference => {
            if !f.doc.sel.empty() {
                if f.doc.dirty() || !f.page.marked.is_empty() || f.other.is_some() {
                    f.search.open = false;
                    s.notice = t!("Save the file first").into();
                    return;
                }
                reference_lines(&mut s.composer, f);
                finish_file(s)
            }
        }
        External | DefaultApp => {
            let link = f.link.clone();
            f.external = Some(if matches!(msg, DefaultApp) {
                Destination::DefaultApp(link)
            } else {
                Destination::Link(link)
            });
            s.reading.pending = true
        }
        Find => {
            if f.other.is_some() {
                s.focus = Some(Focus::Menu("reload"))
            } else {
                f.search.open = true;
                s.focus = Some(Focus::Menu("query"))
            }
        }
        Query(change) => {
            f.search.field = change;
            f.find(false, true)
        }
        Next(back) => f.find(back, false),
        Save => {
            if f.editable() {
                f.resolving = f.other.is_some();
                f.save = !f.resolving;
                if f.resolving {
                    s.focus = Some(Focus::Menu("keep"))
                }
            }
        }
        Keep => {
            if let Some(text) = f.other.take() {
                f.original = text;
                f.doc.saved = u64::MAX;
                f.save = f.resolving;
                f.resolving = false;
                s.focus = Some(Focus::Menu("file"))
            }
        }
        Reload => {
            if f.other.is_some() {
                f.reload = true;
                f.resolving = false;
                s.focus = Some(Focus::Menu("file"))
            }
        }
        Finish => {
            if !f.doc.dirty() {
                finish_file(s)
            }
        }
        Discard => {
            if f.closing {
                finish_file(s)
            }
        }
        Escape | Close | Quit | Cancel => {
            if matches!(msg, Cancel) || matches!(msg, Escape) && (f.closing || f.search.open) {
                f.closing = false;
                f.resolving = false;
                f.quitting = false;
                f.search.open = false;
                s.focus = Some(Focus::Menu("file"))
            } else {
                f.quitting = matches!(msg, Quit);
                if !f.doc.dirty() {
                    finish_file(s);
                    return;
                }
                f.closing = true;
                f.resolving = false;
                f.page.drag = None;
                f.search.open = false;
                s.focus = Some(Focus::Menu("cancel"))
            }
        }
    }
}
