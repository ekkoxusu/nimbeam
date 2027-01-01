//! Integration tests for the single-binary terminal helper: child processes and environment.

#![cfg(unix)]

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use cpui::{App, Frame, Key, Rect, Shortcut, Sizing, Ui};
use cpui_test::{Harness, Role, Setup};
use nimbeam::Look;
use nimbeam::terminal::{HELPER_ARG, Terminals};
use nimbeam::view::terminal::{GRID_TAG, TerminalAction, paint, panel};
use nimbeam_core::Appearance;
use winc_pty::protocol::{Decoder, FromHelper, Line, MAGIC, Message, Size, ToHelper, VERSION};

const BIN: &str = env!("CARGO_BIN_EXE_nimbeam");

fn temp_sandbox(name: &str) -> (PathBuf, PathBuf) {
    let base = std::env::temp_dir().join(format!("nimbeam-term-{name}-{}", std::process::id()));
    let home = base.join("home");
    let work = base.join("work");
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&work).unwrap();
    (base, work)
}

fn clean_env(home: &Path) -> Vec<(Vec<u8>, Vec<u8>)> {
    let mut env = vec![
        (
            b"HOME".to_vec(),
            home.as_os_str().as_encoded_bytes().to_vec(),
        ),
        (b"PATH".to_vec(), b"/usr/bin:/bin:/usr/sbin:/sbin".to_vec()),
        (b"SHELL".to_vec(), b"/bin/sh".to_vec()),
        (b"NIMBEAM_HOME".to_vec(), b"/tmp/should-not-leak".to_vec()),
        (
            b"CLAUDE_CONFIG_DIR".to_vec(),
            b"/tmp/claude-secret".to_vec(),
        ),
        (b"CODEX_HOME".to_vec(), b"/tmp/codex-secret".to_vec()),
        (b"ANTHROPIC_API_KEY".to_vec(), b"sk-ant-secret".to_vec()),
        (b"OPENAI_API_KEY".to_vec(), b"sk-openai-secret".to_vec()),
        (b"DEEPSEEK_API_KEY".to_vec(), b"sk-deepseek-secret".to_vec()),
        (b"OPENCODE_API_KEY".to_vec(), b"sk-opencode-secret".to_vec()),
    ];
    if let Some(user) = std::env::var_os("USER") {
        env.push((b"USER".to_vec(), user.as_encoded_bytes().to_vec()));
    }
    env
}

fn alive(pid: i32) -> bool {
    #[allow(unsafe_code)]
    // SAFETY: signal 0 only checks whether the process exists.
    let result = unsafe { libc::kill(pid, 0) };
    result == 0
}

struct TermApp {
    look: Look,
    terminals: Terminals,
    conv: u64,
    action: TerminalAction,
}

impl App for TermApp {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        ui.column().w_fill().h_fill().children(|ui| {
            ui.row().w_fill().h(Sizing::FILL).children(|ui| {
                ui.text("Conversation");
            });
            let act = panel(ui, &self.look, &mut self.terminals, self.conv, 140., None);
            if act.open_url.is_some() || act.open_file.is_some() {
                self.action = act;
            }
        });
    }

    fn paint(&mut self, tag: u32, frame: &mut Frame<'_>, rect: Rect) {
        if tag == GRID_TAG {
            paint(&mut self.terminals, &self.look, self.conv, frame, rect);
        }
    }
}

#[test]
fn closing_a_tab_also_ends_a_foreground_job_that_ignores_hangup() {
    let (base, work) = temp_sandbox("hangup");
    let home = base.join("home");
    let mut child = Command::new(BIN)
        .arg(HELPER_ARG)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn single-binary helper");
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = child.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let mut decoder = Decoder::default();
        let mut buf = [0u8; 65_536];
        loop {
            let n = match stdout.read(&mut buf) {
                Ok(0) | Err(_) => return,
                Ok(n) => n,
            };
            decoder.push(&buf[..n]);
            while let Some(msg) = decoder.next_message::<FromHelper>().unwrap() {
                if tx.send(msg).is_err() {
                    return;
                }
            }
        }
    });

    match rx.recv_timeout(Duration::from_secs(5)).unwrap() {
        FromHelper::Hello { magic, version, .. } => {
            assert_eq!(magic, MAGIC);
            assert_eq!(version, VERSION);
        }
        other => panic!("unexpected greeting: {other:?}"),
    }

    let mut send = |msg: ToHelper| {
        let mut bytes = Vec::new();
        msg.encode(&mut bytes);
        stdin.write_all(&bytes).unwrap();
        stdin.flush().unwrap();
    };
    let job = r#"$SIG{HUP} = sub { print "ignored\n" }; $| = 1; print "$$\n"; sleep 100 while 1"#;
    send(ToHelper::Spawn {
        tab: 1,
        program: Some(b"/bin/sh".to_vec()),
        args: vec![
            b"-c".to_vec(),
            format!("set -m; perl -e '{job}'").into_bytes(),
        ],
        login: false,
        cwd: work.as_os_str().as_encoded_bytes().to_vec(),
        env: clean_env(&home),
        scrollback: 100,
        size: Size {
            cols: 40,
            rows: 6,
            width: 320,
            height: 96,
        },
        integration: None,
        banner: Vec::new(),
        replay: Vec::new(),
        record: None,
        keep: None,
    });

    let mut screen = vec![Line::default(); 6];
    let deadline = Instant::now() + Duration::from_secs(10);
    let pid: i32 = loop {
        assert!(Instant::now() < deadline, "timed out waiting for job pid");
        let msg = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        if let FromHelper::Frame { tab, frame } = msg {
            if frame.full || screen.len() != usize::from(frame.rows) {
                screen = vec![Line::default(); usize::from(frame.rows)];
            }
            let len = screen.len();
            screen.rotate_left(usize::from(frame.scroll).min(len));
            for (r, line) in frame.lines {
                screen[usize::from(r)] = line;
            }
            send(ToHelper::Credit { tab });
            let text: String = screen
                .iter()
                .map(Line::trimmed)
                .collect::<Vec<_>>()
                .join("\n");
            if let Some(pid) = text
                .trim()
                .lines()
                .last()
                .and_then(|l| l.parse::<i32>().ok())
            {
                break pid;
            }
        }
    };

    send(ToHelper::Close { tab: 1 });
    let deadline = Instant::now() + Duration::from_secs(10);
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        assert!(Instant::now() < deadline, "helper did not exit");
        thread::sleep(Duration::from_millis(10));
    };
    assert!(status.success());
    assert!(!alive(pid), "foreground job ignoring SIGHUP is still alive");
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn real_shell_in_tmpdir_respects_folder_env_running_title_and_clean_exit() {
    let (base, work) = temp_sandbox("shell");
    let home = base.join("home");
    let woken = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&woken);
    let mut terminals = Terminals::with_helper(
        PathBuf::from(BIN),
        Arc::new(move || flag.store(true, Ordering::Release)),
    );
    assert!(terminals.helper_pid().is_none());
    assert!(terminals.next_due().is_none());
    terminals.set_env_override(Some(clean_env(&home)));

    let look = Look::of(&Appearance::default(), false, 14, &[]);
    let mut h = Harness::with(
        Setup::new()
            .size(720, 420)
            .theme(look.theme())
            .fonts(look.fonts.clone()),
        TermApp {
            look,
            terminals,
            conv: 42,
            action: TerminalAction::default(),
        },
    );
    h.app.terminals.open(42, work.clone());
    let helper_pid = h.app.terminals.helper_pid().expect("helper started") as i32;

    let pump = |h: &mut Harness<TermApp>, wait: Duration| {
        let deadline = Instant::now() + wait;
        while Instant::now() < deadline {
            if h.app.terminals.poll() {
                h.frame();
                return true;
            }
            thread::sleep(Duration::from_millis(10));
        }
        false
    };
    fn wait_for(h: &mut Harness<TermApp>, mut pred: impl FnMut(&mut Harness<TermApp>) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            h.app.terminals.poll();
            h.frame();
            if pred(h) {
                return;
            }
            thread::sleep(Duration::from_millis(15));
        }
        panic!("timed out waiting for terminal condition");
    }

    // Wait for helper handshake and first shell frame.
    wait_for(&mut h, |_| woken.load(Ordering::Acquire));
    thread::sleep(Duration::from_millis(120));
    h.app.terminals.poll();
    h.frame();

    // Focus terminal grid and run a command verifying pwd, env scrubbing, OSC title, and OSC 52 safety.
    let grid = h.get(Role::Terminal, "Terminal").rect();
    h.click_at((grid.x + 12.0, grid.y + 12.0));
    h.type_text("pwd; echo \"L:$NIMBEAM_HOME:$ANTHROPIC_API_KEY:$CODEX_HOME:$TERM_PROGRAM\"; printf '\\033]52;c;c2VjcmV0\\007\\033]0;nimbeam-ok\\007'");
    h.key(Key::Enter);

    let tab_named = |h: &Harness<TermApp>, name: &str| h.find(Role::Button, name).is_some();
    wait_for(&mut h, |h| tab_named(h, "nimbeam-ok"));
    let copy = if cfg!(target_os = "macos") {
        Shortcut::command('c')
    } else {
        Shortcut::new('c').ctrl().shift()
    };
    let deadline = Instant::now() + Duration::from_secs(5);
    let text = loop {
        h.app.terminals.poll();
        h.frame();
        h.drag_at(
            (grid.x + 2.0, grid.y + 2.0),
            (grid.x + grid.w - 2.0, grid.y + grid.h - 2.0),
        );
        let copied = h.shortcut(copy).clipboard;
        let text = copied.unwrap_or_default();
        if text.contains("L::::nimbeam") || Instant::now() >= deadline {
            break text;
        }
        thread::sleep(Duration::from_millis(15));
    };
    let canon_work = std::fs::canonicalize(&work).unwrap();
    assert!(
        text.contains(&canon_work.to_string_lossy().to_string())
            || text.contains(&work.to_string_lossy().to_string()),
        "expected pwd in output: {text}"
    );
    assert!(
        text.contains("L::::nimbeam"),
        "leaked env in output: {text}"
    );

    // Clear the title, start a foreground process and confirm the tab takes its name.
    h.click_at((grid.x + 12.0, grid.y + 12.0));
    h.type_text("printf '\\033]0;\\007'; sleep 30");
    h.key(Key::Enter);
    wait_for(&mut h, |h| tab_named(h, "sleep"));
    assert_eq!(h.app.terminals.shells(), [(42, true)]);

    // Interrupt with Ctrl+C and confirm the shell is in front again.
    h.shortcut(Shortcut::new('c').ctrl());
    wait_for(&mut h, |h| !tab_named(h, "sleep"));
    wait_for(&mut h, |h| h.app.terminals.shells() == [(42, false)]);

    // A program in the background counts although the shell is in front.
    h.type_text("sleep 3 &");
    h.key(Key::Enter);
    wait_for(&mut h, |h| h.app.terminals.shells() == [(42, true)]);
    assert!(!tab_named(&h, "sleep"));
    wait_for(&mut h, |h| h.app.terminals.shells() == [(42, false)]);

    // Close conversation and verify helper exits cleanly with no leftover process.
    h.app.terminals.close_conversation(42);
    let _ = pump(&mut h, Duration::from_millis(50));
    assert!(h.app.terminals.helper_pid().is_none());
    let deadline = Instant::now() + Duration::from_secs(5);
    while alive(helper_pid) && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(15));
    }
    assert!(!alive(helper_pid), "helper process still alive after close");
    let _ = std::fs::remove_dir_all(&base);
}
