//! 辅助进程的单元测试：覆盖历史回答分条、粘贴的收发判断、行的编码长度和待写入的字节。

use super::*;

fn line(text: &str) -> Line {
    Line {
        text: text.into(),
        ..Line::default()
    }
}

#[test]
fn a_long_history_reply_is_split_without_losing_lines() {
    let lines: Vec<Line> = (0..10).map(|i| line(&format!("line{i}"))).collect();
    let limit = lines[0].encoded_len() * 3;
    let chunks = split_lines(100, lines, limit);
    let starts: Vec<u64> = chunks.iter().map(|c| c.0).collect();
    assert_eq!(starts, [100, 103, 106, 109]);
    let more: Vec<bool> = chunks.iter().map(|c| c.2).collect();
    assert_eq!(more, [true, true, true, false]);
    let text: Vec<&str> = chunks
        .iter()
        .flat_map(|c| &c.1)
        .map(Line::trimmed)
        .collect();
    assert_eq!(text.len(), 10);
    assert_eq!(text[9], "line9");
}

#[test]
fn a_paste_is_kept_or_dropped_whole() {
    const MB: usize = 1 << 20;
    let mut pasting = None;
    let pending = 15 * MB;
    assert!(!admit(&mut pasting, pending, MB, 2 * MB as u64));
    assert!(!admit(&mut pasting, pending - MB, MB, MB as u64));
    assert!(!admit(&mut pasting, 0, MB, 0));
    assert!(admit(&mut pasting, 0, 1, 0));
    assert!(admit(&mut pasting, 0, MB, 2 * MB as u64));
    assert!(admit(&mut pasting, 15 * MB, MB, MB as u64));
    assert!(admit(&mut pasting, 16 * MB, MB, 0));
    assert_eq!(pasting, None);
}

#[cfg(unix)]
#[test]
#[allow(unsafe_code)]
fn inherited_descriptors_are_closed_on_exec() {
    use std::os::fd::AsRawFd;
    let file = std::fs::File::open("/dev/null").unwrap();
    // SAFETY: dup clones a valid descriptor and it is closed below.
    let fd = unsafe { libc::dup(file.as_raw_fd()) };
    assert!(fd > 2);
    // SAFETY: fcntl only queries descriptor flags on fd.
    let flags = |fd| unsafe { libc::fcntl(fd, libc::F_GETFD) };
    assert_eq!(flags(fd) & libc::FD_CLOEXEC, 0);
    assert!(pty::close_inherited_on_exec() > 0);
    assert_ne!(flags(fd) & libc::FD_CLOEXEC, 0);
    // SAFETY: fd was created by dup above and is closed once.
    unsafe { libc::close(fd) };
}

#[test]
fn pending_input_keeps_the_unwritten_bytes_in_order() {
    let mut input = PendingInput::default();
    input.extend(b"abcdef");
    input.advance(2);
    assert_eq!(input.bytes(), b"cdef");
    input.extend(b"gh");
    assert_eq!(input.bytes(), b"cdefgh");
    input.advance(3);
    assert_eq!(input.start, 0);
    assert_eq!(input.bytes(), b"fgh");
    assert_eq!(input.len(), 3);
    input.advance(3);
    assert!(input.is_empty());
}

#[test]
fn the_shell_environment_drops_the_outer_session_and_declares_utf8() {
    let pair = |k: &str, v: &str| (k.as_bytes().to_vec(), v.as_bytes().to_vec());
    let env = environment(vec![
        pair("PATH", "/bin"),
        pair("TMUX", "/tmp/tmux-1/default,1,0"),
        pair("TMUX_PANE", "%1"),
        pair("COLUMNS", "80"),
        pair("VSCODE_INJECTION", "1"),
        pair("KITTY_WINDOW_ID", "3"),
        pair("TERM", "screen"),
        pair("NIMBEAM_HOME", "/tmp/nb"),
        pair("CLAUDE_CONFIG_DIR", "/tmp/claude"),
        pair("CODEX_HOME", "/tmp/codex"),
        pair("ANTHROPIC_API_KEY", "sk-test"),
        pair("OPENAI_API_KEY", "sk-openai"),
        pair("DEEPSEEK_API_KEY", "sk-ds"),
        pair("OPENCODE_API_KEY", "fixture-go"),
        pair("SSH_AUTH_SOCK", "/tmp/agent"),
    ]);
    let get = |key: &str| lookup(&env, key.as_bytes());
    for gone in [
        "TMUX",
        "TMUX_PANE",
        "COLUMNS",
        "VSCODE_INJECTION",
        "KITTY_WINDOW_ID",
        "NIMBEAM_HOME",
        "CLAUDE_CONFIG_DIR",
        "CODEX_HOME",
        "ANTHROPIC_API_KEY",
        "OPENAI_API_KEY",
        "DEEPSEEK_API_KEY",
        "OPENCODE_API_KEY",
    ] {
        assert_eq!(get(gone), None, "{gone}");
    }
    assert_eq!(get("PATH"), Some(&b"/bin"[..]));
    assert_eq!(get("SSH_AUTH_SOCK"), Some(&b"/tmp/agent"[..]));
    assert_eq!(get("TERM"), Some(&b"xterm-256color"[..]));
    assert_eq!(get("TERM_PROGRAM"), Some(&b"nimbeam"[..]));
    let utf8: &[u8] = if cfg!(target_os = "macos") {
        b"UTF-8"
    } else {
        b"C.UTF-8"
    };
    assert_eq!(get("LC_CTYPE"), Some(utf8));

    let env = environment(vec![pair("LANG", "zh_CN.UTF-8")]);
    assert_eq!(lookup(&env, b"LC_CTYPE"), None);
}

#[cfg(unix)]
#[test]
fn background_budget_caps_feed_work_per_turn() {
    let payload = vec![b'x'; BACKGROUND_BUDGET * 3];

    let mut bg = Terminal::new(80, 24, 100);
    let mut total = 0;
    let fed_bg = feed(&mut bg, &payload, &mut total, BACKGROUND_BUDGET);
    assert_eq!(fed_bg, BACKGROUND_BUDGET);
    assert_eq!(total, BACKGROUND_BUDGET);

    let mut fg = Terminal::new(80, 24, 100);
    let mut total = 0;
    let fed_fg = feed(&mut fg, &payload, &mut total, READ_BUDGET);
    assert_eq!(fed_fg, payload.len());
}
