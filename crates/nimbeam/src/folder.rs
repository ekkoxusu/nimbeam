use crate::*;
use nimbeam_core::{
    EntryKind, existing_links, file_names, is_remote, media, media_file, read_branch,
};
use nimbeam_locale::t;
#[cfg(any(target_os = "macos", windows))]
use std::process::Command;
use std::{collections::HashSet, fs, path::Path};

pub fn web(link: &str) -> bool {
    web_host(link).is_some()
}
pub fn web_host(link: &str) -> Option<&str> {
    let (scheme, rest) = link.split_once("://")?;
    if link.len() > 65536
        || !(scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"))
        || link
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
    {
        return None;
    }
    let authority = rest.split(['/', '?', '#']).next()?;
    let host_port = authority.rsplit('@').next()?;
    let (host, suffix) = if host_port.starts_with('[') {
        let at = host_port.find(']')?;
        host_port.get(1..at)?.parse::<std::net::Ipv6Addr>().ok()?;
        host_port.split_at(at + 1)
    } else {
        host_port.split_at(host_port.find(':').unwrap_or(host_port.len()))
    };
    if !suffix.is_empty() {
        let port = suffix.strip_prefix(':')?;
        if !port.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        port.parse::<u16>().ok()?;
    }
    (!host.is_empty()).then_some(host)
}
pub fn viewable(path: &str) -> bool {
    Path::new(path)
        .extension()
        .and_then(|s| s.to_str())
        .is_some_and(|s| s.eq_ignore_ascii_case("pdf"))
        || media(path).is_some()
}
fn open_default(path: &str) -> bool {
    #[cfg(target_os = "linux")]
    return gio_open(path);
    #[cfg(windows)]
    return open_document(path);
    #[cfg(target_os = "macos")]
    return open_with(path, "", false);
}
/// The resolved file of a media link, and whether that file is media too.
pub fn media_target(folder: &str, link: &str) -> Option<(String, bool)> {
    let path = media_file(folder, link)?;
    let real = fs::canonicalize(&path).ok()?;
    let real = plain(real.to_str()?);
    let safe = media(&real).is_some();
    Some((real.into_owned(), safe))
}
fn launch(folder: &str, editor: &str, dest: Destination) -> bool {
    if let Destination::Link(url) = &dest
        && web(url)
    {
        #[cfg(target_os = "linux")]
        return gio_open(url);
        #[cfg(target_os = "macos")]
        return start_task(Command::new("/usr/bin/open").arg(url));
        #[cfg(windows)]
        return start_task(Command::new("rundll32.exe").args(["url.dll,FileProtocolHandler", url]));
    }
    let Some(mut path) = fs::canonicalize(folder)
        .ok()
        .and_then(|p| p.to_str().map(|p| plain(p).into_owned()))
    else {
        return false;
    };
    if matches!(dest, Destination::Editor) && editor.is_empty() && bundle(&path) {
        return reveal(&path);
    }
    let mut text = false;
    match &dest {
        Destination::Link(link) | Destination::DefaultApp(link) => {
            let Some(file) = local_file(&path, link) else {
                return false;
            };
            path = file;
            if reveal_only(&path) {
                return reveal(&path);
            }
            if matches!(dest, Destination::DefaultApp(_)) || viewable(&path) {
                return open_default(&path);
            }
            text = true
        }
        Destination::Finder => return reveal(&path),
        Destination::Terminal => return open_terminal(&path),
        Destination::Editor | Destination::Copy(_) => {}
    }
    open_with(&path, editor, text)
}
#[derive(Default)]
pub struct Files {
    pub names: HashSet<String>,
    pub checked: HashSet<String>,
    pub links: HashSet<String>,
    pub entries: usize,
    pub rev: u64,
    pub generation: u64,
}
enum ResultItem {
    Branch(String),
    Notice(&'static str),
    Opened(Box<FilePanel>),
    Indexed(Files),
    Done,
}
pub struct Task {
    worker: Worker<ResultItem>,
    branch: Option<u64>,
    /// The user has left the thread.
    obsolete: bool,
    /// The folder has been read again since.
    outdated: bool,
}
fn enqueue(
    next: &mut Vec<Task>,
    notify: &Notify,
    branch: Option<u64>,
    task: impl FnOnce() -> ResultItem + Send + 'static,
) -> bool {
    if let Ok(worker) = Worker::start(notify, task) {
        next.push(Task {
            worker,
            branch,
            obsolete: false,
            outdated: false,
        });
        true
    } else {
        false
    }
}
pub fn folder_tasks(s: &mut State, running: &mut Vec<Task>, notify: &Notify) {
    use ResultItem::*;
    running.retain_mut(|t| {
        if t.branch.is_some() {
            t.obsolete |= t.branch != s.current;
            t.outdated |= s.reading.refresh
        }
        let result = match t.worker.result() {
            Ok(r) => r,
            Err(std::sync::mpsc::TryRecvError::Empty) => return true,
            Err(_) => Notice(t!("Could not finish the folder action.")),
        };
        if t.obsolete {
            return false;
        }
        match result {
            Branch(_) | Indexed(_) if t.outdated => {}
            Branch(name) => s.reading.branch = name,
            Notice(message) => s.notice = message.into(),
            Opened(file) => {
                if !s.file.open() {
                    s.file = *file
                }
            }
            Indexed(files) => {
                let f = &mut s.reading.files;
                f.names.extend(files.names);
                f.generation += files.links.len() as u64;
                f.links.extend(files.links);
                f.checked.extend(files.checked)
            }
            Done => {}
        }
        false
    });
    if std::mem::take(&mut s.page.config.open) {
        let data = s.page.data.clone();
        let app = s.settings.prefs.editor.clone();
        if !enqueue(running, notify, None, move || {
            let file = nimbeam_core::config_path(&data);
            let file = Path::new(&file);
            let folder = file.parent().and_then(|p| p.to_str());
            let name = file.file_name().and_then(|n| n.to_str());
            if let (Some(folder), Some(name)) = (folder, name)
                && launch(folder, &app, Destination::Link(name.into()))
            {
                Done
            } else {
                Notice(t!("Could not open config.json."))
            }
        }) {
            s.notice = t!("Could not open config.json.").into()
        }
    }
    let page = |dest: &mut Destination| matches!(dest, Destination::Link(link) if web(link));
    if let Some(dest) = s.reading.open.take_if(page)
        && !enqueue(running, notify, None, move || {
            if launch("", "", dest) {
                Done
            } else {
                Notice(t!("Could not open the item."))
            }
        })
    {
        s.notice = t!("Could not open the item.").into()
    }
    if let Some(i) = s.at() {
        if s.reading.refresh && !is_cut_off(&s.stage.threads[i].folder) {
            let folder = s.stage.threads[i].folder.clone();
            if !enqueue(running, notify, s.current, move || {
                read_branch(&folder).map_or(Notice(t!("Could not read the Git branch.")), Branch)
            }) {
                s.notice = t!("Could not read the Git branch.").into()
            }
        }
        if let Some(dest) = s.file.external.take()
            && (!matches!(dest, Destination::DefaultApp(_)) || saved_document(s))
        {
            let (folder, link, path, app) = (
                s.file.folder.clone(),
                s.file.link.clone(),
                s.file.path.clone(),
                s.settings.prefs.editor.clone(),
            );
            if !enqueue(running, notify, None, move || {
                if local_file(&folder, &link) == Some(path) && launch(&folder, &app, dest) {
                    Done
                } else {
                    Notice(t!("Could not open the item."))
                }
            }) {
                s.notice = t!("Could not open the item.").into()
            }
        }
        if let Some(dest) = s.reading.open.take() {
            let t = &s.stage.threads[i];
            let folder = match dest {
                Destination::Copy(p) => t.part_folder(p).to_owned(),
                _ => t.folder.clone(),
            };
            // Windows opens the files of its distributions itself.
            let shared = match dest {
                Destination::Finder | Destination::Editor | Destination::DefaultApp(_) => {
                    nimbeam_core::wsl_share(&folder)
                }
                _ => None,
            };
            #[cfg(windows)]
            if matches!(dest, Destination::Terminal)
                && let Some(command) = nimbeam_core::wsl_share(&folder)
                    .and_then(|_| nimbeam_core::terminal_command(&folder, None, None))
            {
                if !open_console(command) {
                    s.notice = t!("Could not open the item.").into()
                }
                return;
            }
            let folder = shared.unwrap_or(folder);
            let remote = is_remote(&folder);
            let app = s.settings.prefs.editor.clone();
            if !enqueue(running, notify, s.current, move || {
                if let Destination::Link(link) = &dest
                    && media(link).is_some()
                {
                    let open = |(path, safe): (String, bool)| {
                        if safe {
                            open_default(&path)
                        } else {
                            reveal(&path)
                        }
                    };
                    if media_target(&folder, link).is_some_and(open) {
                        Done
                    } else {
                        Notice(t!("Could not open the item."))
                    }
                } else if let Destination::Link(link) = &dest
                    && (remote
                        || local_file(&folder, link)
                            .is_some_and(|path| !viewable(&path) && !bundle(&path)))
                {
                    let mut f = Box::<FilePanel>::default();
                    if open_file(&mut f, &folder, link) {
                        Opened(f)
                    } else {
                        Notice(t!("Could not read the file."))
                    }
                } else if remote {
                    Notice(t!("This folder is on another computer."))
                } else if launch(&folder, &app, dest) {
                    Done
                } else {
                    Notice(t!("Could not open the item."))
                }
            }) {
                s.notice = t!("Could not open the item.").into()
            }
        }
    }
    index_files(s, running, notify);
    s.reading.refresh = false;
    s.reading.pending = !running.is_empty()
}
pub fn index_files(s: &mut State, running: &mut Vec<Task>, notify: &Notify) {
    let Some(i) = s.at() else { return };
    let t = &s.stage.threads[i];
    index_pages(&mut s.reading.pages, t, &s.stage.tools);
    let f = &mut s.reading.files;
    let refresh = s.reading.refresh;
    if refresh {
        *f = Files {
            generation: f.generation + 1,
            ..Files::default()
        }
    }
    let n = t.entries.len();
    let rev = t.entries.last().map_or(0, |e| e.rev);
    if !refresh && (n == 0 || f.entries == n && rev == f.rev) {
        return;
    }
    let candidate = |name: &str, files: &Files| {
        name.contains(['/', ':'])
            || files.names.contains(name)
            || nimbeam_core::line_fragment(name).is_some()
    };
    let mut names = HashSet::new();
    for e in t.entries.iter().skip(f.entries.saturating_sub(1)) {
        let text = e.text.replace("**", "").replace('\u{60}', "");
        for a in addresses(&text, e.kind == EntryKind::Reply) {
            let name = address_name(&text, a);
            if !name.contains("://")
                && !f.checked.contains(name.as_ref())
                && (refresh || candidate(&name, f))
            {
                names.insert(name.into_owned());
            }
        }
    }
    f.entries = n;
    f.rev = rev;
    if names.is_empty() && !refresh {
        return;
    }
    let folder = t.folder.clone();
    if is_cut_off(&folder) {
        return;
    }
    let _ = enqueue(running, notify, s.current, move || {
        let mut files = Files::default();
        if refresh {
            files.names = file_names(&folder)
        }
        let checked = names
            .into_iter()
            .filter(|n| !refresh || candidate(n, &files));
        files.checked = checked.collect();
        let names = files.checked.iter().cloned().collect();
        files.links = existing_links(&folder, names).into_iter().collect();
        ResultItem::Indexed(files)
    });
}
