pub const GO_VARIABLE: &str = "OPENCODE_API_KEY";
pub const DEEPSEEK_VARIABLE: &str = "DEEPSEEK_API_KEY";

/// The login environment lasts for this launch. A store read serves one pass of the window loop.
#[derive(Default)]
pub struct AgentKey {
    /// Remember presence after the secret is wiped at the end of the frame.
    pub saved: bool,
    /// Whether the store answered, so a missing key is not read again for every run.
    pub checked: bool,
    pub environment: Vec<u8>,
    pub stored: Vec<u8>,
    pub ready: bool,
    pub wanted: bool,
}

use super::process::{Output, Process, Wake};
use std::{io, process::Command};

pub(super) fn wipe(bytes: &mut [u8]) {
    bytes.fill(0);
    std::hint::black_box(bytes);
}

#[derive(Default)]
pub(crate) struct Secret(pub Vec<u8>);

impl Drop for Secret {
    fn drop(&mut self) {
        wipe(&mut self.0)
    }
}

impl crate::Usage {
    pub fn key_ready(&mut self, agent: crate::Agent, wake: &Wake) -> bool {
        let key = match agent {
            crate::Agent::DeepSeek => &mut self.deepseek,
            crate::Agent::OpenCode => &mut self.go_key,
            _ => return true,
        };
        if valid_token(&key.stored) || (key.checked && !key.saved) {
            return true;
        }
        let wanted = key.wanted;
        let ready = key.available();
        if !ready && !wanted {
            wake.request();
        }
        ready
    }

    pub fn show_usage(&self, agent: crate::Agent) -> bool {
        match agent {
            crate::Agent::DeepSeek => self.deepseek.configured(),
            crate::Agent::OpenCode => self.go_key.configured(),
            _ => true,
        }
    }
}

impl AgentKey {
    pub fn configured(&self) -> bool {
        self.saved || valid_token(self.value())
    }

    /// Records whether the store has a key without reading it, so a missing key is never read.
    pub fn probe(&mut self, saved: bool) {
        self.saved = saved;
        self.checked = true;
    }

    pub fn received(&mut self, bytes: &mut Vec<u8>) {
        self.finish();
        self.saved = !bytes.is_empty();
        self.checked = true;
        self.stored = std::mem::take(bytes);
        self.wanted = false;
        self.ready = true;
    }

    pub fn finish(&mut self) {
        wipe(&mut self.stored);
        self.stored.clear();
        self.ready = false;
    }

    pub fn available(&mut self) -> bool {
        if !self.ready {
            self.wanted = true
        }
        self.ready
    }

    pub fn value(&self) -> &[u8] {
        if self.stored.is_empty() {
            &self.environment
        } else {
            &self.stored
        }
    }
}

impl Drop for AgentKey {
    fn drop(&mut self) {
        self.finish();
        wipe(&mut self.environment);
    }
}

pub fn valid_token(token: &[u8]) -> bool {
    !token.is_empty()
        && token.len() <= 4096
        && token
            .iter()
            .all(|b| b.is_ascii_graphic() && !matches!(b, b'"' | b'\\'))
}

pub(super) fn start_with_key(
    mut cmd: Command,
    variable: &'static str,
    token: &[u8],
    wake: &Wake,
) -> io::Result<Process> {
    if !std::path::Path::new(cmd.get_program()).is_absolute() || !valid_token(token) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    cmd.env(
        variable,
        std::str::from_utf8(token).map_err(|_| io::ErrorKind::InvalidInput)?,
    );
    Process::spawn(
        cmd,
        true,
        Output::Lines(super::process::CAPTURE_BYTES),
        true,
        token,
        wake,
    )
}

pub(super) fn redact_key(bytes: &mut [u8], token: &[u8], from: usize) {
    if token.is_empty() || from >= bytes.len() {
        return;
    }
    let mut start = from.saturating_sub(token.len() - 1);
    while let Some(offset) = bytes[start..].windows(token.len()).position(|w| w == token) {
        start += offset;
        bytes[start..start + token.len()].fill(b'*');
        start += token.len();
    }
}
