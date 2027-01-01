//! Runs the setup command of a project in a new copy of its repository.

use super::{
    Wake,
    process::{CAPTURE_BYTES, Message, Output, Process},
};
use crate::remote;
use nimbeam_locale::t;
use std::{io, process::Command};

const TAIL_BYTES: usize = 8192;
const TAIL_LINES: usize = 12;

/// The variable with the folder a copy was made from.
pub const ORIGIN_VARIABLE: &str = "NIMBEAM_ORIGIN";

/// A running setup command. Dropping it ends the program and its children.
pub struct SetupRun {
    child: Process,
    tail: Vec<u8>,
}

/// Why a setup did not succeed, and the last lines it wrote.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct SetupError {
    pub reason: String,
    pub output: String,
}

#[cfg(windows)]
fn shell(command: &str) -> Command {
    use std::os::windows::process::CommandExt;
    let mut cmd = Command::new(super::locate::windows_shell());
    cmd.raw_arg(format!("/d /s /c \"{command}\""));
    cmd
}

#[cfg(unix)]
fn shell(command: &str) -> Command {
    let shell = super::login::login_shell();
    // Without job control every child stays in the process group that is ended with the setup.
    let quiet = match std::path::Path::new(&shell)
        .file_name()
        .and_then(|n| n.to_str())
    {
        Some("fish") => "status job-control none\n",
        Some("bash" | "zsh" | "sh" | "dash" | "ksh") => "set +m\n",
        _ => "",
    };
    let mut cmd = Command::new(shell);
    cmd.args(["-ilc", &format!("{quiet}{command}")]);
    super::login::leave_terminal(&mut cmd);
    cmd
}

pub(crate) fn setup_command(command: &str, copy: &str, origin: &str) -> Command {
    let mut cmd = shell(command);
    cmd.current_dir(copy)
        .env_remove(crate::DEEPSEEK_VARIABLE)
        .env_remove(crate::GO_VARIABLE)
        .env(ORIGIN_VARIABLE, origin);
    super::use_proxy(&mut cmd);
    cmd
}

pub fn run_setup(command: &str, copy: &str, origin: &str, wake: &Wake) -> io::Result<SetupRun> {
    let child = if remote::is_remote(copy) {
        let order = remote::Prepare {
            command: command.into(),
            copy: remote::own_path(copy).into(),
            origin: remote::own_path(origin).into(),
        };
        Process::remote(copy, "setup", &order, wake)?
    } else {
        let cmd = setup_command(command, copy, origin);
        Process::spawn(cmd, false, Output::Lines(CAPTURE_BYTES), true, &[], wake)?
    };
    Ok(SetupRun {
        child,
        tail: vec![],
    })
}

impl SetupRun {
    /// The result once the command has ended.
    pub fn poll(&mut self) -> Option<Result<(), SetupError>> {
        while let Some(msg) = self.child.receive() {
            match msg {
                Message::Out(bytes) | Message::Error(bytes) => {
                    let new = &bytes.0[bytes.0.len().saturating_sub(TAIL_BYTES)..];
                    self.tail.extend_from_slice(new);
                    let old = self.tail.len().saturating_sub(TAIL_BYTES);
                    self.tail.drain(..old);
                }
                Message::Failed => (self.child.eof, self.child.error_eof) = (true, true),
                _ => {}
            }
        }
        let child = &self.child;
        if !child.exited {
            return None;
        }
        if child.code == Some(0) {
            return Some(Ok(()));
        }
        (child.eof && child.error_eof).then(|| {
            Err(SetupError {
                reason: child.code.map_or(t!("Ended by a signal").into(), |code| {
                    t!("Exit code {code}", code)
                }),
                output: last_lines(&self.tail),
            })
        })
    }
}

/// The end of the output without escape sequences and overwritten text.
fn last_lines(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    let mut plain = String::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            '\x1b' => match chars.next() {
                Some('[') => drop(chars.find(|c| matches!(c, '\x40'..='\x7e'))),
                Some(']') => drop(chars.find(|c| matches!(c, '\x07' | '\x1b'))),
                _ => {}
            },
            '\n' | '\t' | '\r' => plain.push(c),
            c if c.is_control() => {}
            c => plain.push(c),
        }
    }
    let lines: Vec<_> = plain
        .lines()
        .map(|line| line.rsplit('\r').find(|s| !s.is_empty()).unwrap_or(""))
        .filter(|line| !line.trim().is_empty())
        .collect();
    lines[lines.len().saturating_sub(TAIL_LINES)..].join("\n")
}
