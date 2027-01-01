use crate::{app::Remote, host::Host, session::Line, view::theme};
use cpui::accesskit::Role;
use cpui_test::{Harness, Setup};
use nimbeam_link::*;
use std::{cell::RefCell, path::PathBuf, rc::Rc, time::Duration};

#[derive(Default)]
struct Desk {
    opened: RefCell<Vec<String>>,
    picker: std::cell::Cell<bool>,
}

impl Host for Rc<Desk> {
    fn picker(&self) -> bool {
        self.picker.get()
    }
    fn name(&self) -> String {
        "Pixel".into()
    }
    fn kind(&self) -> &'static str {
        "android"
    }
    fn open(&self, address: &str) {
        self.opened.borrow_mut().push(address.into())
    }
    fn link(&self) -> Option<String> {
        None
    }
    fn deep(&self, _: bool) {}
}

struct Folder(PathBuf);
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn folder(name: &str) -> Folder {
    let path = std::env::temp_dir().join(format!("nimbeam-phone-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&path).unwrap();
    // The harness asserts English labels regardless of the host system language.
    std::fs::write(path.join("language.json"), r#"["",{}]"#).unwrap();
    Folder(path)
}

/// The app of a paired phone without a real connection.
fn app(name: &str, dark: bool, scale: f32) -> (Harness<Remote>, Folder, Rc<Desk>) {
    let folder = folder(name);
    let kept = format!(
        r#"{{"key":"{}","computer":"{}","name":"Studio","addresses":[]}}"#,
        Identity::new().unwrap().text(),
        "00".repeat(KEY_BYTES),
    );
    let desk = Rc::new(Desk::default());
    let remote = Remote::new(folder.0.clone(), desk.clone());
    std::fs::write(folder.0.join("computer.json"), kept).unwrap();
    let setup = Setup::new()
        .size(390, 780)
        .scale(scale)
        .theme(theme(dark, &Colors::default()));
    let mut h = Harness::with(setup, remote);
    h.app.phone = None;
    h.app.session.line = Line::Up;
    (h, folder, desk)
}

fn hear(h: &mut Harness<Remote>, update: Update) {
    let now = h.app.now;
    h.app
        .session
        .hear(ClientEvent::Update(Box::new(update)), now);
    h.frame();
    h.frame();
}

fn row(id: u64, title: &str, logo: &str, status: Status, note: &str) -> Row {
    Row {
        id,
        title: title.into(),
        project: "parser".into(),
        agent: logo.into(),
        logo: logo.into(),
        status,
        note: note.into(),
        run: "r1".into(),
        at_ms: 1_798_300_000_000 - 65 * 60_000,
        ..Default::default()
    }
}

fn styled(text: &str, tone: &str, look: &str, link: &str) -> Span {
    Span {
        text: text.into(),
        tone: tone.into(),
        look: look.into(),
        link: link.into(),
    }
}

fn threads() -> Update {
    Update::Threads {
        now_ms: 1_798_300_000_000,
        rows: vec![
            row(
                3,
                "Fix the parser",
                "Claude",
                Status::Asks,
                "Edit src/cache.rs",
            ),
            row(
                5,
                "Write the release notes for version two",
                "Codex",
                Status::Working,
                "Read CHANGELOG.md",
            ),
            row(
                7,
                "Explain the cache",
                "Gemini",
                Status::Unread,
                "The first read only checks the size.",
            ),
            row(
                8,
                "Tidy the build",
                "OpenCode",
                Status::Failed,
                "The run has failed.",
            ),
            row(
                9,
                "把缓存的说明写清楚",
                "Claude",
                Status::Idle,
                "改好了，测试都通过",
            ),
        ],
    }
}

fn blocks() -> Vec<Block> {
    let cells = |kind, cells| Block {
        kind,
        cells,
        ..Block::default()
    };
    let step = |text: &str, running| {
        Block::line(
            Kind::Step {
                running,
                failed: false,
                step: Some(1),
            },
            text,
        )
    };
    let table = |a: &str, b: &str, head| {
        cells(
            Kind::Table { head },
            vec![vec![Span::plain(a)], vec![Span::plain(b)]],
        )
    };
    vec![
        Block::line(
            Kind::Prompt,
            "Why does load read the file twice?\nLook at src/cache.rs.",
        ),
        step("Read  src/cache.rs", false),
        step("Read  src/lib.rs", false),
        step("Search  load(", false),
        step("Run  cargo test cache", false),
        step("Edit  src/cache.rs", true),
        Block::line(Kind::Heading(2), "What happens"),
        cells(
            Kind::Text,
            vec![vec![
                Span::plain("The first read only checks the "),
                styled("size", "", "b", ""),
                Span::plain(", see "),
                styled("load", "", "c", ""),
                Span::plain(" and the "),
                styled("documentation", "", "", "https://example.com/docs"),
                Span::plain("."),
            ]],
        ),
        cells(
            Kind::Item,
            vec![
                vec![Span::plain("1.")],
                vec![Span::plain(
                    "Open the file once and keep the handle for the second step",
                )],
            ],
        ),
        cells(
            Kind::Item,
            vec![vec![Span::plain("2.")], vec![Span::plain("Read the rest")]],
        ),
        cells(
            Kind::Code { first: true },
            vec![vec![
                styled("fn", "syntax_keyword", "", ""),
                styled(" load", "syntax_call", "", ""),
                Span::plain("(path: &Path) -> Vec<u8> {"),
            ]],
        ),
        Block::line(
            Kind::Code { first: false },
            "    std::fs::read(path).unwrap_or_default()",
        ),
        Block::line(Kind::Code { first: false }, "}"),
        table("Case", "Time", true),
        table("Before", "12 ms", false),
        table("After", "6 ms", false),
        Block {
            quotes: 1,
            ..Block::line(Kind::Text, "Quoted from the notes.")
        },
        Block::line(Kind::Media, "diagram.png"),
        Block::line(Kind::Fault, "The connection to the agent was lost."),
        Block::line(Kind::Part(Status::Unread), "Plan"),
        cells(
            Kind::Part(Status::Working),
            vec![
                vec![Span::plain("Build")],
                vec![Span::plain("Edit src/cache.rs")],
            ],
        ),
    ]
}

/// The blocks of a page with a word that is wider than the page in every place.
fn long() -> Vec<Block> {
    let mut blocks = blocks();
    for span in blocks.iter_mut().flat_map(|b| b.cells.iter_mut().flatten()) {
        if span.text.len() > 3 {
            span.text = span.text.replace(' ', "") + &"abcdefghij".repeat(8)
        }
    }
    blocks
}

fn page(ask: Option<Card>, queue: &[&str]) -> Update {
    Update::Page {
        thread: 3,
        keep: 0,
        blocks: blocks(),
        more: true,
        queue: queue
            .iter()
            .map(|text| Waiting {
                text: text.to_string(),
                now: true,
                ..Default::default()
            })
            .collect(),
        setup: catalogue().projects.remove(0).setup,
        context: Some(42),
        suggestion: String::new(),
        ask: ask.map(Box::new),
    }
}

fn card() -> Card {
    let line = |added, removed, text: &str| Block::line(Kind::Diff { added, removed }, text);
    let choice = |name: &str, reply, main| Choice {
        name: name.into(),
        reply,
        main,
    };
    Card {
        ask: "a".into(),
        seen: "1".into(),
        agent: "Claude".into(),
        logo: "Claude".into(),
        title: "File edit".into(),
        detail: vec![
            Block::line(Kind::Text, "src/cache.rs"),
            line(false, false, " fn load(path: &Path) -> Vec<u8> {"),
            line(
                false,
                true,
                "-    let size = std::fs::read(path).unwrap_or_default().len();",
            ),
            line(true, false, "+    std::fs::read(path).unwrap_or_default()"),
            line(false, false, " }"),
        ],
        choices: vec![
            choice("Deny", Reply::Deny, false),
            choice("Allow", Reply::Allow, true),
        ],
        ..Card::default()
    }
}

fn form() -> Card {
    let pick = |label: &str, description: &str| Pick {
        label: label.into(),
        description: description.into(),
        preview: String::new(),
    };
    let mut card = card();
    card.seen = "2".into();
    card.title = "Question".into();
    card.detail.clear();
    card.form = vec![
        Item {
            header: "Storage".into(),
            text: "Where should the cache live?".into(),
            custom: true,
            options: vec![
                pick("Memory", "Fast, gone after a restart"),
                pick("Disk", "Kept between runs"),
            ],
            ..Item::default()
        },
        Item {
            header: "Size".into(),
            text: "How many entries?".into(),
            kind: "integer".into(),
            ..Item::default()
        },
    ];
    card.choices = vec![Choice {
        name: "Send".into(),
        reply: Reply::Send { items: vec![] },
        main: true,
    }];
    card
}

/// Checks that no text runs out of the page and a finger can hit every button, and writes the page
/// as a picture into the folder `NIMBEAM_SHOTS`.
fn picture(h: &Harness<Remote>, name: &str) {
    let width = if name.contains("wide") { 1024. } else { 390. };
    // Elements report only what a scrolled page shows of them, and a tall window shows all.
    let tall = h.snapshot().height > 3000;
    for text in h.all(Role::Label) {
        let r = text.rect();
        assert!(
            r.x > 0. && r.x + r.w < width,
            "{name}: {:?} {r:?}",
            text.name()
        );
    }
    for button in h.all(Role::Button) {
        let r = button.rect();
        let line = button.name().is_some_and(|n| n.contains("\n> "));
        assert!(
            (line || !tall || r.h >= 43.9) && r.w >= 43.9 && r.x >= 0. && r.x + r.w <= width + 0.1,
            "{name}: {:?} {r:?}",
            button.name()
        );
    }
    let Some(folder) = std::env::var_os("NIMBEAM_SHOTS") else {
        return;
    };
    std::fs::create_dir_all(&folder).unwrap();
    let shot = h.snapshot();
    let pixels: Vec<u8> = shot
        .pixels
        .iter()
        .flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8, 255])
        .collect();
    let image = cpui::Bitmap::from_rgba(shot.width, shot.height, pixels).unwrap();
    let image = cpui::ClipboardImage::from_bitmap(&image).unwrap();
    let png = image.png();
    std::fs::write(PathBuf::from(folder).join(format!("phone-{name}.png")), png).unwrap()
}

#[test]
fn a_request_is_read_and_answered() {
    let (mut h, _folder, desk) = app("answer", false, 1.);
    hear(&mut h, threads());
    h.click(
        Role::Button,
        "Fix the parser, parser waits for you, Edit src/cache.rs",
    );
    assert!(h.app.session.open.is_some());
    hear(&mut h, page(Some(card()), &[]));
    h.click(Role::Button, "Allow");
    assert!(
        h.app.session.acts.is_empty(),
        "the answers are locked at first"
    );
    h.advance(Duration::from_millis(600));
    h.click(Role::Button, "Allow");
    let id = h.app.session.acts[0].id.clone();
    assert!(h.find(Role::Button, "Allow").is_none());
    hear(
        &mut h,
        Update::Result {
            id,
            outcome: Outcome::Done,
        },
    );
    hear(&mut h, page(None, &[]));
    h.click(Role::MultilineTextInput, "Message");
    h.advance(Duration::from_secs(6));
    h.type_text("Next");
    assert_eq!(h.app.session.drafts[&Some(3)].text, "Next");
    h.app.session.drafts.clear();

    // A form can be sent once everything is filled in.
    hear(&mut h, page(Some(form()), &[]));
    h.advance(Duration::from_millis(600));
    h.click(Role::Button, "Disk, not selected");
    h.click(Role::Button, "Send");
    assert!(h.app.session.acts.is_empty());
    h.click(Role::TextInput, "Size");
    h.type_text("20");
    h.click(Role::Button, "Send");
    assert_eq!(h.app.session.acts.len(), 1);
    assert!(desk.opened.borrow().is_empty());
    h.key(cpui::Key::Escape);
    h.key(cpui::Key::Escape);
    assert!(h.app.session.open.is_none());
}

#[test]
fn every_page_fits() {
    for (tag, dark, height) in [
        ("light", false, 780),
        ("dark", true, 780),
        ("tall", true, 6000),
    ] {
        let (mut h, _folder, _) = app(&format!("pages-{tag}"), dark, 2.);
        h.resize(390, height);
        hear(&mut h, threads());
        picture(&h, &format!("list-{tag}"));
        h.app.session.show(Some(3));
        hear(&mut h, page(None, &["Then update the notes"]));
        h.advance(Duration::from_millis(500));
        picture(&h, &format!("end-{tag}"));
        h.scroll_at((200., 400.), 0., -3000.);
        h.advance(Duration::from_millis(500));
        picture(&h, &format!("start-{tag}"));
        let (mut next, text) = (
            page(None, &[]),
            "Yes, run all tests and then write the changelog",
        );
        if let Update::Page { suggestion, .. } = &mut next {
            *suggestion = text.into()
        }
        hear(&mut h, next);
        picture(&h, &format!("next-{tag}"));
        h.click(Role::Button, text);
        assert_eq!(h.app.session.drafts[&Some(3)].text, text);
        assert!(h.app.session.acts.is_empty());
        h.app.session.drafts.clear();
        hear(&mut h, page(Some(card()), &[]));
        h.advance(Duration::from_millis(600));
        picture(&h, &format!("ask-{tag}"));
        h.click(Role::Button, "Allow");
        h.app.session.hear(ClientEvent::Lost, Duration::ZERO);
        h.frame();
        picture(&h, &format!("open-{tag}"));
        h.app.session.acts.clear();
        h.app.session.line = Line::Up;
        hear(&mut h, page(Some(form()), &[]));
        h.advance(Duration::from_millis(600));
        picture(&h, &format!("form-{tag}"));
        let (mut words, mut long_card) = (page(None, &[]), card());
        long_card.detail = long();
        long_card.form = form().form;
        long_card.form[0].options[0].label = "abcdefghij".repeat(8);
        if let Update::Page { blocks, ask, .. } = &mut words {
            *blocks = long();
            *ask = Some(Box::new(long_card))
        }
        hear(&mut h, words);
        for at in [0., 700., 1400., 5000.] {
            h.scroll_at((200., 200.), 0., -5000.);
            h.scroll_at((200., 200.), 0., at);
            h.scroll_at((200., 600.), 0., at);
            h.advance(Duration::from_millis(600));
            picture(&h, &format!("long-{tag}"))
        }
        h.app.session.show(None);
        h.app.session.line = Line::Down;
        h.frame();
        picture(&h, &format!("down-{tag}"));

        let empty = folder(&format!("pair-{tag}"));
        let setup = Setup::new()
            .size(390, 780)
            .scale(2.)
            .theme(theme(dark, &Colors::default()));
        let mut h = Harness::with(
            setup,
            Remote::new(empty.0.clone(), Rc::new(Desk::default())),
        );
        h.frame();
        picture(&h, &format!("pair-{tag}"))
    }
}

fn catalogue() -> Offer {
    let high = Named {
        id: "high".into(),
        name: "High".into(),
    };
    let setup = nimbeam_link::Setup {
        folder: "/nimbeam".into(),
        agent: "Claude".into(),
        model: "opus".into(),
        effort: "high".into(),
        ..Default::default()
    };
    Offer {
        language: String::new(),
        colors: Colors::default(),
        projects: vec![Project {
            pinned: false,
            folder: setup.folder.clone(),
            name: "nimbeam".into(),
            copies: true,
            setup,
        }],
        agents: vec![
            Agent {
                id: "Claude".into(),
                name: "Claude".into(),
                logo: "Claude".into(),
                models: vec![Model {
                    id: "opus".into(),
                    name: "Opus 5.6".into(),
                    efforts: vec![high],
                }],
                modes: vec![Mode::ReadOnly, Mode::Ask, Mode::Auto],
                ..Default::default()
            },
            Agent {
                id: "Codex".into(),
                name: "Codex".into(),
                logo: "Codex".into(),
                modes: vec![Mode::ReadOnly, Mode::Ask],
                ..Default::default()
            },
        ],
        workflows: vec![],
        spare: Some(vec![Agent {
            id: "OpenCode".into(),
            name: "OpenCode".into(),
            logo: "OpenCode".into(),
            ..Default::default()
        }]),
    }
}

fn inbox() -> Update {
    let mut command = card();
    command.title = "Run".into();
    command.detail = vec![Block::line(
        Kind::Code { first: true },
        "cargo test --workspace",
    )];
    let mut question = form();
    question.ask = "question".into();
    question.form = vec![Item {
        text: "Which version should the notes cover?".into(),
        options: ["0.4.0", "0.3.9", "Both"]
            .map(|label| Pick {
                label: label.into(),
                ..Default::default()
            })
            .into(),
        ..Default::default()
    }];
    let now_ms = 1_798_300_000_000;
    let mut rows = vec![
        row(3, "Fix the parser", "Claude", Status::Asks, "Run"),
        row(4, "Release notes", "Codex", Status::Asks, "Question"),
        row(
            5,
            "Speed up the search",
            "Codex",
            Status::Working,
            "Running cargo bench",
        ),
        row(
            6,
            "Dark mode for the docs",
            "Claude",
            Status::Working,
            "Editing theme.css",
        ),
        row(7, "Explain the cache", "Gemini", Status::Unread, ""),
        row(8, "Icons for the toolbar", "Claude", Status::Unread, ""),
        row(9, "Tidy the build script", "Claude", Status::Idle, ""),
        row(10, "Flaky network test", "Codex", Status::Idle, ""),
        row(11, "Move the settings page", "Claude", Status::Idle, ""),
    ];
    for (r, minutes) in rows.iter_mut().zip([2, 6, 8, 1, 1, 1, 120, 300, 1440]) {
        r.project = "nimbeam".into();
        r.at_ms = now_ms - minutes * 60000;
    }
    rows[0].ask = Some(Box::new(command));
    rows[1].ask = Some(Box::new(question));
    Update::Threads { now_ms, rows }
}

fn chat() -> Update {
    let mut blocks = vec![
        Block::line(
            Kind::Prompt,
            "Make the lexer accept nested comments and add a test for it.",
        ),
        Block::line(
            Kind::Text,
            "Block comments now nest. The lexer keeps a depth and only leaves the comment at zero.",
        ),
    ];
    for i in 0..8 {
        blocks.push(Block::line(
            Kind::Step {
                running: false,
                failed: false,
                step: Some(i),
            },
            if i < 6 {
                "Read  src/lexer.rs"
            } else {
                "Run  cargo test"
            },
        ))
    }
    blocks.push(Block {
        cells: vec![vec![
            Span::plain("An unclosed comment now points at the "),
            styled("/*", "", "c", ""),
            Span::plain(" that opened it, not at the end of the file."),
        ]],
        ..Block::default()
    });
    blocks.push(Block::line(
        Kind::Step {
            running: true,
            failed: false,
            step: None,
        },
        "Editing  src/lexer.rs",
    ));
    Update::Page {
        thread: 3,
        keep: 0,
        blocks,
        more: false,
        queue: vec![],
        ask: None,
        setup: catalogue().projects.remove(0).setup,
        context: Some(42),
        suggestion: String::new(),
    }
}

fn diff() -> (Changes, Place) {
    let files = [
        ("src/lexer.rs", 38, 9),
        ("src/error.rs", 12, 3),
        ("tests/comments.rs", 46, 0),
        ("CHANGELOG.md", 2, 0),
    ]
    .into_iter()
    .map(|(p, added, removed)| File {
        path: p.into(),
        added,
        removed,
    })
    .collect();
    let lines = [
        (41, " ", "let start = self.at;"),
        (42, "-", "while !self.eat(\"*/\") {"),
        (42, "+", "let mut depth = 1;"),
        (43, "+", "while depth > 0 {"),
        (44, "+", "  if self.eat(\"/*\") {"),
        (45, "+", "    depth += 1;"),
        (46, " ", "  }"),
    ]
    .into_iter()
    .map(|(number, sign, text)| nimbeam_link::Line {
        number,
        sign: sign.into(),
        text: text.into(),
        spans: vec![],
    })
    .collect();
    (
        Changes {
            thread: 3,
            ready: true,
            seen: "snapshot".into(),
            files,
            ..Default::default()
        },
        Place {
            id: "place".into(),
            lines,
        },
    )
}

fn screens(h: &mut Harness<Remote>, tag: &str) {
    use crate::session::Panel;
    let shot = |h: &mut Harness<Remote>, name: &str| {
        h.frame();
        h.frame();
        if name.starts_with("short") {
            h.frame();
            h.frame();
            let label = if name == "short" { "Start" } else { "Stop" };
            let r = h.get(Role::Button, label).rect();
            assert!(r.y + r.h <= 458., "{name} {tag} {r:?}");
        }
        picture(h, &format!("{name}-{tag}"));
        let mid = if tag == "wide" { 512. } else { 195. };
        let edge = if tag == "wide" { 172. } else { 20. };
        let near = |a: f32, b: f32| assert!((a - b).abs() < 0.6, "{name} {tag} {a} != {b}");
        let rect = |id| h.get(Role::Button, id).rect();
        match name {
            "home" => {
                near(rect("New task").x, edge);
                let (deny, allow) = (rect("Deny"), rect("Allow"));
                near(deny.x, edge + 16.);
                near(allow.x + allow.w, 2. * mid - edge - 16.);
                near(allow.x - deny.x - deny.w, 12.);
                near(deny.w, allow.w);
                let options = [rect("0.4.0"), rect("0.3.9"), rect("Both")];
                for pair in options.windows(2) {
                    near(pair[1].x - pair[0].x - pair[0].w, 8.);
                    near(pair[0].w, pair[1].w);
                }
            }
            "chat" | "new" | "changes" => {
                let r = h
                    .get(
                        Role::Heading,
                        if name == "new" {
                            "New task"
                        } else {
                            "Fix the parser"
                        },
                    )
                    .rect();
                near(r.x + r.w / 2., mid);
                if name == "changes" {
                    near(rect("Commit 4 files").x, edge)
                }
                if name == "new" {
                    near(rect("Start").x + rect("Start").w, 2. * mid - edge)
                }
            }
            _ => {}
        }
        if h.app.session.panel.is_some()
            && let Some(title) = h.all(Role::Heading).first()
        {
            let r = title.rect();
            near(r.x + r.w / 2., mid);
        }
    };
    let panel = |h: &mut Harness<Remote>, p, name: &str| {
        h.app.session.present(p);
        shot(h, name);
        h.key(cpui::Key::Escape);
        h.frame();
    };
    shot(h, "loading");
    for version in [VERSION - 1, VERSION + 1, VERSION] {
        hear(
            h,
            Update::Welcome {
                version,
                addresses: vec![],
                computer: "Studio".into(),
            },
        );
        if version != VERSION {
            shot(
                h,
                if version < VERSION {
                    "update-computer"
                } else {
                    "update-app"
                },
            );
        }
    }
    hear(
        h,
        Update::Threads {
            now_ms: 0,
            rows: vec![],
        },
    );
    shot(h, "empty");
    h.app.session.offer = catalogue();
    h.app.session.meters = vec![
        Meter {
            agent: "Claude".into(),
            logo: "Claude".into(),
            limits: vec![
                Limit {
                    name: "Session".into(),
                    used: 63,
                    reset: "Resets in 2 hours".into(),
                },
                Limit {
                    name: "Weekly".into(),
                    used: 18,
                    reset: "Resets on Friday".into(),
                },
            ],
            ..Default::default()
        },
        Meter {
            agent: "Codex".into(),
            logo: "Codex".into(),
            note: "No usage data yet".into(),
            ..Default::default()
        },
    ];
    hear(h, inbox());
    shot(h, "home");
    panel(h, Panel::Computers, "computers");
    panel(h, Panel::Forget(h.app.kept[0].computer.clone()), "forget");
    panel(h, Panel::Usage, "usage");
    h.app.session.present(Panel::Search);
    h.app.session.input = "parser".into();
    h.app.session.found = Some(Found::Threads(vec![Hit {
        title: "Fix the parser".into(),
        project: "nimbeam".into(),
        thread: 3,
        logo: "Claude".into(),
        excerpt: "Make the lexer accept nested comments".into(),
    }]));
    shot(h, "search");
    h.key(cpui::Key::Escape);
    h.frame();
    h.click(Role::Button, "New task");
    shot(h, "new");
    panel(h, Panel::Project, "project");
    h.app.session.present(Panel::Folders);
    h.app.session.found = Some(Found::Folders(Folders {
        path: "/Users/ada/Code".into(),
        up: Some("/Users/ada".into()),
        list: ["nimbeam", "parser", "website"]
            .map(|name| Named {
                id: format!("/Users/ada/Code/{name}"),
                name: name.into(),
            })
            .into(),
    }));
    shot(h, "folders");
    h.key(cpui::Key::Escape);
    panel(h, Panel::Spare, "spare");
    panel(h, Panel::Agent, "agent");
    let offer = h.app.session.offer.clone();
    h.app.session.offer.projects.clear();
    h.app.session.offer.agents.clear();
    shot(h, "first");
    h.app.session.offer = offer;
    panel(h, Panel::Access, "access");
    h.app.session.offer.workflows.push("Release".into());
    shot(h, "workflows");
    panel(h, Panel::Workflow, "workflow");
    h.app.session.show(Some(3));
    hear(h, chat());
    shot(h, "chat");
    panel(h, Panel::Menu, "menu");
    panel(h, Panel::Rename, "rename");
    panel(h, Panel::Stop("r1".into()), "stop");
    h.app.session.present(Panel::Step(2));
    h.app.session.found = Some(Found::Step(vec![
        Block::line(Kind::Code { first: true }, "cargo test --workspace"),
        Block::line(Kind::Text, "Tests passed"),
    ]));
    shot(h, "step");
    h.key(cpui::Key::Escape);
    let o = h.app.session.open.as_mut().unwrap();
    o.queue.push(Waiting {
        ticket: 2,
        text: "Check the tests".into(),
        now: true,
        ..Default::default()
    });
    o.setup.mode = Mode::Bypass;
    shot(h, "waiting");
    panel(h, Panel::Queue(2), "queue");
    panel(h, Panel::Edit(2), "edit");
    h.click(Role::Button, "Changes");
    let (changes, place) = diff();
    hear(h, Update::Changes(changes));
    let path = "src/lexer.rs".to_string();
    h.app
        .session
        .open
        .as_mut()
        .unwrap()
        .files
        .insert(path.clone(), Found::File(vec![place]));
    shot(h, "changes");
    panel(
        h,
        Panel::Discard("snapshot".into(), path, "place".into()),
        "discard",
    );
    panel(h, Panel::Commit("snapshot".into()), "commit");
    panel(
        h,
        Panel::Remark("src/lexer.rs:43\n> + while depth > 0 {".into()),
        "remark",
    );
    hear(
        h,
        Update::Changes(Changes {
            thread: 3,
            ready: true,
            ..Default::default()
        }),
    );
    shot(h, "unchanged");
    h.app.session.show(None);
    h.app.session.rows.drain(..2);
    shot(h, "earlier");
    h.app.session.rows[0].project = "website".into();
    shot(h, "filter");
    hear(h, inbox());
    h.app.session.rows[0].ask.as_mut().unwrap().detail = vec![Block::line(
        Kind::Code { first: true },
        "cargo test --workspace ".repeat(20),
    )];
    h.app.session.rows[1].ask = Some(Box::new(form()));
    shot(h, "preview");
    assert!(h.find(Role::Button, "Show all").is_some());
    h.app.session.rows[0].title =
        "Fix the parser and report the results of the test suite".repeat(2);
    h.app.session.show(Some(3));
    hear(h, chat());
    shot(h, "title");
    h.app.session.show(None);
    h.app.adding = true;
    shot(h, "add");
    h.app.offer = Some(Invitation {
        computer: [0; KEY_BYTES],
        secret: [0; SECRET_BYTES],
        addresses: vec!["192.168.1.1:47823".into()],
    });
    shot(h, "invitation");
    h.app.offer = None;
    h.app.adding = false;
    h.app.session.new = true;
    let photo = crate::session::Photo {
        file: String::new(),
        bytes: vec![],
        preview: h.app.look.icon.clone(),
    };
    h.app
        .session
        .drafts
        .entry(None)
        .or_default()
        .photos
        .push(photo);
    shot(h, "photos");
    h.resize(if tag == "wide" { 1024 } else { 390 }, 480);
    shot(h, "short");
    h.app.session.show(Some(3));
    hear(h, page(Some(form()), &[]));
    shot(h, "short-form");
    h.app.session.show(None);
    h.app.session.hear(ClientEvent::Lost, Duration::ZERO);
    shot(h, "offline");
}

#[test]
fn inbox_and_sheets_fit() {
    for (tag, dark, width, height, scale) in [
        ("dark", true, 390, 844, 1.),
        ("light", false, 390, 844, 1.),
        ("large", true, 390, 844, 1.6),
        ("wide", false, 1024, 844, 1.),
        ("tall", false, 390, 4000, 1.),
    ] {
        let (mut h, _dir, desk) = app(tag, dark, 1.);
        desk.picker.set(true);
        h.ctx.set_text_scale(cpui::TextScale::Fixed(scale));
        h.ctx.set_insets(cpui::Edges {
            top: 46.,
            bottom: 22.,
            ..cpui::Edges::all(0)
        });
        h.resize(width, height);
        screens(&mut h, tag)
    }
}

#[test]
fn moved_cards_and_changed_requests_do_not_take_a_tap() {
    let (mut h, _dir, _) = app("locks", true, 1.);
    hear(&mut h, inbox());
    h.advance(Duration::from_millis(600));
    h.click(Role::Button, "Both");
    assert!(
        matches!(&h.app.session.acts[0].action,Action::Answer{ask,reply:Reply::Send{items},..} if ask=="question" && items[0].selected==[2])
    );
    h.app.session.rows.swap(0, 1);
    h.frame();
    h.frame();
    h.click(Role::Button, "Allow");
    assert_eq!(h.app.session.acts.len(), 1);
    h.advance(Duration::from_millis(600));
    let target = h.get(Role::Button, "Allow").rect();
    let point = (target.x + 12., target.y + 12.);
    h.press_at(point);
    h.app.session.rows[1].ask.as_mut().unwrap().seen = "changed".into();
    h.frame();
    h.advance(Duration::from_millis(600));
    h.release_at(point);
    assert_eq!(h.app.session.acts.len(), 1);
    h.click(Role::Button, "Allow");
    assert!(matches!(&h.app.session.acts[1].action,Action::Answer{seen,..} if seen=="changed"));
}

#[test]
fn switching_computers_keeps_drafts_separate() {
    let (mut h, dir, desk) = app("switch", false, 1.);
    let path = dir.0.join("computer.json");
    let mut second: crate::app::Kept =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    second.computer = "11".repeat(KEY_BYTES);
    second.name = "Laptop".into();
    h.app.kept.push(second);
    h.app.session.drafts.entry(Some(3)).or_default().text = "Private draft".into();
    h.app.session.present(crate::session::Panel::Computers);
    h.frame();
    h.frame();
    h.click(Role::Button, "Laptop");
    assert_eq!(h.app.session.computer, "Laptop");
    assert!(h.app.session.drafts.is_empty());
    let saved = std::fs::read_to_string(&path).unwrap();
    assert!(!saved.contains("Private draft"));
    h.advance(Duration::from_secs(2));
    h.frame();
    let mut restored = Harness::new(Remote::new(dir.0.clone(), desk));
    assert_eq!(restored.app.session.computer, "Laptop");
    restored
        .app
        .session
        .present(crate::session::Panel::Computers);
    restored.frame();
    restored.frame();
    restored.click(Role::Button, "Studio");
    let draft = &restored.app.session.drafts[&Some(3)];
    assert_eq!(draft.text, "Private draft");
    h.app.session.present(crate::session::Panel::Computers);
    h.frame();
    h.frame();
    h.click(Role::Button, "Studio");
    assert_eq!(h.app.session.drafts[&Some(3)].text, "Private draft");

    // A second code comes before the first is answered, for a computer that is listed.
    for _ in 0..2 {
        h.app.offer = Some(Invitation {
            computer: [0; KEY_BYTES],
            secret: [1; 16],
            addresses: vec!["studio.local:4180".into()],
        });
        h.frame();
        h.frame();
        h.click(Role::Button, "Connect");
        assert!(h.app.pairing());
    }
    h.app.session.addresses = Some(vec![]);
    h.frame();
    assert!(!h.app.pairing());
    assert_eq!(h.app.session.drafts[&Some(3)].text, "Private draft");
}

#[test]
fn the_colors_of_the_computer_are_kept_for_the_next_start() {
    let (mut h, folder, desk) = app("colors", false, 1.);
    let mut offer = catalogue();
    offer.colors.always_dark = Some(true);
    let accent = ("accent".into(), "#ff8800ff".into());
    offer.colors.dark.extend([accent]);
    hear(&mut h, Update::Offer(offer));
    h.advance(Duration::from_secs(1));
    let shown = cpui::Color::hex(0xff8800);
    assert!(h.app.look.dark && h.app.look.named("accent") == Some(shown));

    let setup = Setup::new().theme(theme(false, &Colors::default()));
    let mut h = Harness::with(setup, Remote::new(folder.0.clone(), desk));
    h.advance(Duration::from_secs(1));
    assert!(h.app.look.dark && h.app.look.named("accent") == Some(shown));
}
