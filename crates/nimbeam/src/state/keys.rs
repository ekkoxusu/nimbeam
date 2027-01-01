use crate::*;
use nimbeam_core::{Agent, Member, prepare_codex_account, valid_token};
use nimbeam_locale::t;
pub enum KeyMsg {
    Open,
    Type(Vec<u8>),
    Paste,
    Backspace,
    Save,
    Edit,
    Ask,
    Delete,
    Cancel,
}
#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub enum KeyStatus {
    #[default]
    Unknown,
    Missing,
    Stored,
    Unavailable,
}
#[derive(Default)]
pub struct Keys {
    pub(crate) input: Vec<u8>,
    pub paste: bool,
    pub status: KeyStatus,
    pub editing: bool,
    pub confirming: bool,
    pub busy: bool,
    pub action: Option<KeyAction>,
    pub fresh: Option<u64>,
}
impl Drop for Keys {
    fn drop(&mut self) {
        wipe(&mut self.input)
    }
}
impl State {
    pub fn key_popup(&self) -> bool {
        self.in_settings
            && self.page.section == Section::Agents
            && self.popup == Some(Agent::DeepSeek)
    }
}
impl Keys {
    pub fn dismiss(&mut self) {
        if self.action != Some(KeyAction::Save) {
            wipe(&mut self.input)
        }
        self.editing = false;
        self.confirming = false;
        self.paste = false;
        self.status = KeyStatus::Unknown
    }
    pub fn input_len(&self) -> usize {
        self.input.len()
    }
    pub fn target(&self, environment: &[u8]) -> &'static str {
        match self.status {
            KeyStatus::Unavailable => "sign",
            _ if self.confirming => "cancel",
            KeyStatus::Stored => "remove",
            _ if !self.editing && !environment.is_empty() => "edit",
            _ => "field",
        }
    }
}
pub fn key_text(s: &mut State, text: &[u8]) {
    if !s.key_popup()
        || s.keys.busy
        || s.keys.status != KeyStatus::Missing
        || s.keys.action.is_some()
    {
        return;
    }
    if !valid_token(text) || s.keys.input.len() + text.len() > 4096 {
        wipe(&mut s.keys.input);
        s.notice = t!("Invalid API key.").into();
        return;
    }
    if s.keys.input.is_empty() {
        s.keys.input.reserve_exact(4096)
    }
    s.keys.input.extend_from_slice(text)
}
pub fn update_keys(s: &mut State, msg: KeyMsg) {
    match msg {
        KeyMsg::Open => {
            s.meters.open = None;
            s.show_section(Section::Agents);
            s.popup = Some(Agent::DeepSeek);
            s.focus = Some(Focus::Menu(Agent::DeepSeek.program()))
        }
        KeyMsg::Type(mut text) => {
            key_text(s, &text);
            wipe(&mut text)
        }
        KeyMsg::Paste => s.keys.paste = true,
        KeyMsg::Backspace => {
            if let Some(last) = s.keys.input.last_mut() {
                *last = 0;
                std::hint::black_box(last);
                s.keys.input.pop();
            }
        }
        KeyMsg::Edit => {
            s.keys.editing = true;
            s.focus = Some(Focus::Menu("field"))
        }
        KeyMsg::Ask => {
            s.keys.confirming = true;
            s.focus = Some(Focus::Menu("cancel"))
        }
        KeyMsg::Cancel => {
            s.keys.confirming = false;
            s.focus = Some(Focus::Menu("remove"))
        }
        KeyMsg::Save => {
            if !s.key_popup() || s.keys.busy || s.keys.status != KeyStatus::Missing {
                return;
            }
            if s.keys.input.is_empty() {
                s.notice = t!("Enter an API key.").into();
                return;
            }
            s.keys.action = Some(KeyAction::Save)
        }
        KeyMsg::Delete => {
            if !s.key_popup()
                || !s.keys.confirming
                || s.keys.status != KeyStatus::Stored
                || s.keys.busy
            {
                return;
            }
            s.keys.confirming = false;
            s.keys.action = Some(KeyAction::Delete)
        }
    }
}
pub fn finish_key(s: &mut State, mut work: KeyWork) {
    s.keys.busy = false;
    s.stage.usage.deepseek.wanted = false;
    s.stage.usage.deepseek.ready = true;
    if let Some(err) = work.error {
        wipe(&mut s.keys.input);
        if work.action == KeyAction::Read && s.key_popup() {
            s.keys.status = KeyStatus::Unavailable
        }
        s.notice = credential_notice(err).into();
        return;
    }
    if s.key_popup() {
        s.keys.status = if work.bytes.is_empty() {
            KeyStatus::Missing
        } else {
            KeyStatus::Stored
        };
        if s.keys.status == KeyStatus::Stored {
            wipe(&mut s.keys.input)
        }
    }
    s.stage.usage.deepseek.received(&mut work.bytes);
    if work.action != KeyAction::Read {
        s.keys.editing = false;
        let m = Member {
            agent: Agent::DeepSeek,
            account: 0,
        };
        s.stage.usage.accounts.remove(&m.key());
        if s.stage.usage.deepseek.configured() {
            s.stage.usage.request(m)
        }
    }
}
pub fn prepare_account(s: &mut State) {
    if let Some(id) = s.keys.fresh.take()
        && prepare_codex_account(id).is_err()
    {
        s.settings.accounts.retain(|a| a.id != id);
        s.naming = None;
        s.offer();
        s.notice = t!("Could not prepare secure sign-in for Codex.").into()
    }
}

impl State {
    pub fn go_key_popup(&self) -> bool {
        self.in_settings
            && self.page.section == Section::Agents
            && self.popup == Some(Agent::OpenCode)
    }
}
pub fn update_oc_key(s: &mut State, msg: KeyMsg) {
    if !s.go_key_popup() {
        return;
    }
    let k = &mut s.meters.go_key;
    if k.busy || k.action.is_some() {
        return;
    }
    match msg {
        KeyMsg::Edit => {
            k.editing = true;
            s.focus = Some(Focus::Menu("field"));
        }
        KeyMsg::Ask if k.status == KeyStatus::Stored => {
            k.confirming = true;
            s.focus = Some(Focus::Menu("cancel"));
        }
        KeyMsg::Cancel => {
            k.confirming = false;
            s.focus = Some(Focus::Menu("remove"));
        }
        KeyMsg::Delete if k.confirming && k.status == KeyStatus::Stored => {
            k.confirming = false;
            k.action = Some(KeyAction::Delete);
        }
        KeyMsg::Type(mut text) => {
            if k.status == KeyStatus::Missing {
                let value = text.trim_ascii();
                if valid_token(value) && k.input.len() + value.len() <= 4096 {
                    if k.input.is_empty() {
                        k.input.reserve_exact(4096);
                    }
                    k.input.extend_from_slice(value);
                } else {
                    wipe(&mut k.input);
                    s.notice = t!("Invalid API key.").into();
                }
            }
            wipe(&mut text);
        }
        KeyMsg::Backspace => {
            if let Some(last) = k.input.last_mut() {
                *last = 0;
                k.input.pop();
            }
        }
        KeyMsg::Paste => k.paste = true,
        KeyMsg::Save if k.status == KeyStatus::Missing => {
            if k.input.is_empty() {
                s.notice = t!("Enter an API key.").into();
            } else {
                k.action = Some(KeyAction::Save);
            }
        }
        _ => {}
    }
}

pub fn finish_oc_key(s: &mut State, mut work: KeyWork) {
    let open = s.go_key_popup();
    let key = &mut s.meters.go_key;
    key.busy = false;
    s.stage.usage.go_key.wanted = false;
    s.stage.usage.go_key.ready = true;
    if let Some(err) = work.error {
        wipe(&mut key.input);
        if work.action == KeyAction::Read && open {
            key.status = KeyStatus::Unavailable;
        }
        s.notice = credential_notice(err).into();
        return;
    }
    if open {
        key.status = if work.bytes.is_empty() {
            KeyStatus::Missing
        } else {
            KeyStatus::Stored
        };
        if key.status == KeyStatus::Stored {
            wipe(&mut key.input);
        }
    }
    s.stage.usage.go_key.received(&mut work.bytes);
    if work.action != KeyAction::Read {
        key.editing = false;
        s.meters.checked_keys = false;
        let usage = &mut s.stage.usage;
        usage.accounts.remove(&nimbeam_core::OPENCODE_USAGE.key());
        usage.opencode_stats = None;
        if usage.go_key.configured() {
            usage.request(nimbeam_core::OPENCODE_USAGE);
        }
    }
}

fn credential_notice(err: CredentialError) -> &'static str {
    match err {
        CredentialError::InvalidSecret => t!("Invalid API key."),
        CredentialError::AccessDenied => t!("Credential store locked or access denied."),
        CredentialError::Unsupported => {
            if cfg!(target_os = "linux") {
                t!("libsecret is unavailable.")
            } else {
                t!("Credential store unavailable.")
            }
        }
        _ => {
            if cfg!(target_os = "linux") {
                t!("Secret Service unavailable or locked.")
            } else {
                t!("Could not access the credential store.")
            }
        }
    }
}
