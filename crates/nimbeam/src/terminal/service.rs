//! Tabs that run one command line, started by an agent or the user. They stay after the program has ended.

use std::path::PathBuf;
use std::sync::mpsc::TryRecvError;
use std::time::Duration;

use winc_pty::protocol::{Line, ToHelper};

use super::tab::TabEnd;
use super::{PendingSpawn, Request, Terminals};
use crate::runtime::Worker;

const OUTPUT_LINES: usize = 200;
const OUTPUT_BYTES: usize = 16 << 10;

/// The program a tab was opened for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Service {
    pub id: u32,
    pub command: String,
    /// The name of a command the user started. Services of agents have none.
    pub title: Option<String>,
}

/// A service as the rest of the window sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceRow {
    pub thread: u64,
    pub id: u32,
    pub command: String,
    pub title: Option<String>,
    pub end: Option<TabEnd>,
}

impl ServiceRow {
    /// Whether this is a run of a command the user started in a conversation.
    pub fn runs(&self, thread: u64, command: &str) -> bool {
        self.thread == thread && self.title.is_some() && self.command == command
    }
}

/// The program and arguments that run a command line in the shell of the user.
pub(super) fn service_shell(command: &str) -> (Option<Vec<u8>>, Vec<Vec<u8>>) {
    #[cfg(windows)]
    return (
        Some(b"cmd.exe".to_vec()),
        vec![
            b"/d".to_vec(),
            b"/s".to_vec(),
            b"/c".to_vec(),
            winc_pty::protocol::RAW_CMD_TAIL.to_vec(),
            format!("\"{command}\"").into_bytes(),
        ],
    );
    #[cfg(not(windows))]
    (
        None,
        vec![b"-i".to_vec(), b"-c".to_vec(), command.as_bytes().to_vec()],
    )
}

impl Terminals {
    /// Runs a command in a new tab, in place of an ended run of the same command.
    pub fn start_service(&mut self, conversation: u64, folder: PathBuf, service: Service) {
        let ended = self.services().into_iter().find(|s| {
            s.thread == conversation
                && s.end.is_some()
                && s.command == service.command
                && s.title.is_some() == service.title.is_some()
        });
        self.want.push(PendingSpawn {
            conversation,
            folder,
            replaces: None,
            service: Some(service),
        });
        self.ensure_helper();
        self.flush_spawns();
        if let Some(old) = ended {
            self.stop_service(old.id);
        }
        self.bump();
    }

    /// Asks the hosts whether the programs in the shells there have ended.
    fn watch_shells(&mut self) {
        let Self { groups, notify, .. } = self;
        for group in groups.values_mut() {
            for tab in &mut group.tabs {
                let (Some(name), Some(entered)) = (&tab.shell, tab.entered) else {
                    continue;
                };
                let mut wait = Duration::ZERO;
                if let Some((worker, again)) = &tab.watch {
                    let found = match worker.result() {
                        Err(TryRecvError::Empty) => continue,
                        found => found.ok().flatten(),
                    };
                    match found {
                        Some(runs) => tab.busy = runs || *again,
                        None => wait = Duration::from_secs(5),
                    }
                    tab.watch = None
                }
                if tab.busy && tab.ended.is_none() {
                    let (folder, name) =
                        (group.folder.to_string_lossy().into_owned(), name.clone());
                    let task = move || {
                        std::thread::sleep(wait);
                        // The host counts from the moment the question arrives.
                        let within = entered.elapsed() + Duration::from_millis(500);
                        nimbeam_core::watch_shell(&folder, &name, within).ok()
                    };
                    tab.watch = Worker::start(notify, task)
                        .ok()
                        .map(|worker| (worker, false))
                }
            }
        }
    }

    /// The thread of each open shell of the user, and whether a program runs in it. A used shell on
    /// a host that cannot tell counts as running.
    pub fn shells(&mut self) -> Vec<(u64, bool)> {
        self.watch_shells();
        let tabs = (self.groups.iter()).flat_map(|(&id, g)| g.tabs.iter().map(move |t| (id, g, t)));
        tabs.filter(|(_, _, tab)| tab.service.is_none() && tab.ended.is_none())
            .map(|(id, group, tab)| {
                let far = nimbeam_core::is_remote(&group.folder.to_string_lossy());
                (id, tab.busy || tab.typed && far && tab.shell.is_none())
            })
            .collect()
    }

    pub fn services(&self) -> Vec<ServiceRow> {
        let row = |thread: u64, service: &Service, end| ServiceRow {
            thread,
            id: service.id,
            command: service.command.clone(),
            title: service.title.clone(),
            end,
        };
        let mut rows: Vec<_> = self
            .groups
            .iter()
            .flat_map(|(&thread, group)| group.tabs.iter().map(move |tab| (thread, tab)))
            .filter_map(|(thread, tab)| Some(row(thread, tab.service.as_ref()?, tab.ended)))
            .collect();
        rows.extend(
            self.want
                .iter()
                .filter_map(|w| Some(row(w.conversation, w.service.as_ref()?, None))),
        );
        rows.sort_by_key(|s| s.id);
        rows
    }

    fn service_tab(&self, id: u32) -> Option<(u64, usize)> {
        self.groups.iter().find_map(|(&thread, group)| {
            let is = |tab: &super::TermTab| tab.service.as_ref().is_some_and(|s| s.id == id);
            Some((thread, group.tabs.iter().position(is)?))
        })
    }

    /// Ends the program of a service and closes its tab.
    pub fn stop_service(&mut self, id: u32) {
        self.want
            .retain(|w| w.service.as_ref().is_none_or(|s| s.id != id));
        if let Some((thread, index)) = self.service_tab(id) {
            self.close_tab(thread, index)
        }
    }

    pub fn select_service(&mut self, id: u32) {
        if let Some((thread, index)) = self.service_tab(id) {
            self.select_tab(thread, index)
        }
    }

    /// The end of the output, or nothing until the helper has sent it.
    pub fn service_output(&mut self, id: u32) -> Option<String> {
        let (thread, index) = self.service_tab(id)?;
        let tab = self.groups[&thread].tabs[index].id;
        if let Some(at) = self
            .outputs
            .iter()
            .position(|(t, _, done)| *t == tab && *done)
        {
            return Some(tail(&self.outputs.remove(at).1));
        }
        if self.outputs.iter().all(|(t, ..)| *t != tab)
            && let Some(client) = &self.client
        {
            self.outputs.push((tab, Vec::new(), false));
            self.next_request = self.next_request.wrapping_add(1);
            self.requests
                .push((self.next_request, tab, Request::Service));
            client.send(&ToHelper::Output {
                tab,
                id: self.next_request,
                start: 0,
                end: u64::MAX,
            });
        }
        None
    }

    pub(super) fn take_output(&mut self, tab: u16, lines: Vec<Line>, done: bool) {
        if let Some(output) = self.outputs.iter_mut().find(|(t, ..)| *t == tab) {
            output.1.extend(lines);
            output.2 = done
        }
    }
}

/// The last lines as text, with wrapped lines joined.
fn tail(lines: &[Line]) -> String {
    let mut text = String::new();
    for line in lines {
        if line.wrapped {
            text.push_str(&line.text)
        } else {
            text.push_str(line.text.trim_end());
            text.push('\n')
        }
    }
    let text = text.trim_end();
    let mut from = text
        .rmatch_indices('\n')
        .nth(OUTPUT_LINES - 1)
        .map_or(0, |(at, _)| at + 1);
    from = from.max(text.len().saturating_sub(OUTPUT_BYTES));
    text[text.ceil_char_boundary(from)..].into()
}

#[cfg(test)]
#[test]
fn a_restart_after_a_crash_never_runs_a_command_again() {
    let missing = PathBuf::from("/nimbeam-no-such-helper");
    let mut terminals = Terminals::with_helper(missing, std::sync::Arc::new(|| ()));
    let size = terminals.last_size;
    let tab = |id: u16, service: bool, ended| {
        let mut tab = super::TermTab::new(id, size);
        tab.ended = ended;
        tab.service = service.then(|| Service {
            id: id.into(),
            command: "deploy".into(),
            title: None,
        });
        tab
    };
    let exited = Some(TabEnd::Exited(0));
    let group = |tabs| super::ConversationGroup {
        folder: "/a".into(),
        tabs,
        active: 0,
    };
    let first = vec![
        tab(1, false, None),
        tab(2, true, None),
        tab(3, true, exited),
    ];
    terminals.groups.insert(5, group(first));
    terminals.groups.insert(6, group(vec![tab(4, false, None)]));
    terminals.handle_helper_closed();
    let ends: Vec<_> = terminals.services().iter().map(|s| s.end).collect();
    assert_eq!(ends, [Some(TabEnd::Disconnected), exited]);
    for index in [0, 1, 2, 0] {
        terminals.select_tab(5, index);
        terminals.restart_active(5);
    }
    let wanted = terminals.want.iter().map(|w| (w.replaces, &w.service));
    assert_eq!(wanted.collect::<Vec<_>>(), [(Some(1), &None)]);
}
