use super::*;

/// A version of Nimbeam after this one.
#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    /// The size of its package and what it replaces, when it can be installed here.
    pub place: Option<(u64, Install)>,
}

#[derive(Debug, Default)]
pub enum UpdateStep {
    #[default]
    Idle,
    Looking,
    /// How much of the download is here, from 0 to 1.
    Loading(f32),
    /// The new version takes its place when Nimbeam quits.
    Ready(Staged),
}

#[derive(Default)]
pub struct Updates {
    pub found: Option<Release>,
    pub step: UpdateStep,
    /// Whether GitHub has answered since the start.
    pub looked: bool,
    pub problem: String,
    /// The user asks for a look now.
    pub wanted: bool,
    /// The user wants to have the new version.
    pub load: bool,
    /// Nimbeam opens the new version as soon as nothing runs.
    pub later: bool,
    /// Since when nothing runs.
    pub idle_ms: Option<u64>,
    pub next_ms: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateMsg {
    Look,
    /// Takes the next step to the new version.
    Go,
    /// Takes it when nothing runs any more.
    Later,
    /// Opens the page of the new version.
    Page,
}

impl State {
    /// Whether nothing is interrupted when Nimbeam quits and opens again.
    pub fn is_idle(&self) -> bool {
        !self.is_working()
            && self.cue.limited.is_empty()
            && !self.file.open()
            && self.composer.text().is_empty()
    }
}

pub fn update_release(s: &mut State, msg: UpdateMsg) {
    match msg {
        UpdateMsg::Look => {
            s.updates.problem.clear();
            s.updates.wanted = true
        }
        UpdateMsg::Page => {
            let Some(new) = &s.updates.found else { return };
            let url = format!(
                "https://github.com/Niox1337/nimbeam/releases/tag/v{}",
                new.version
            );
            s.reading.open = Some(Destination::Link(url))
        }
        UpdateMsg::Go if matches!(s.updates.step, UpdateStep::Ready(_)) => {
            s.updates.later = false;
            if s.is_working() {
                preference(s, Preference::Ask(Confirmation::Update))
            } else {
                restart(s)
            }
        }
        UpdateMsg::Later => {
            s.dismiss_settings();
            s.updates.later = true
        }
        UpdateMsg::Go => match &s.updates.found {
            Some(Release { place: None, .. }) => update_release(s, UpdateMsg::Page),
            _ => s.updates.load = true,
        },
    }
}

/// Quits and opens again once the file of the editor is saved or given up.
pub fn restart(s: &mut State) {
    s.restart = true;
    if s.file.open() {
        s.send(Msg::File(FileMsg::Quit))
    } else {
        s.quit = true
    }
}
