use super::{
    player::{listen, rest, start},
    process::Wake,
};
use crate::*;

const TITLE_NS: u64 = 60_000_000_000;

/// The system prompt of a run beside a thread.
pub(crate) const PLAIN: &str = "You write only what is asked for.";

/// A short run of the agent of a thread beside its conversation.
pub(crate) struct Aside {
    stage: Stage,
    player: Player,
    pub until: u64,
}

/// A run that writes the title of a thread.
pub struct Titling {
    thread: u64,
    /// The title the thread had when the run began.
    title: String,
    run: Aside,
}

impl Thread {
    /// Whether the title is still the start of the first prompt.
    fn untitled(&self) -> bool {
        let first = self.entries.iter().find(|e| e.kind == EntryKind::Prompt);
        self.cues.is_empty() && first.is_some_and(|e| self.title == headline(&e.text, 60))
    }
}

fn request(t: &Thread) -> Option<String> {
    let start = t.entries.iter().position(|e| e.kind == EntryKind::Prompt)?;
    let turn = t.entries[start + 1..].iter();
    let reply = turn
        .take_while(|e| e.kind != EntryKind::Prompt)
        .filter(|e| e.kind == EntryKind::Reply)
        .last()?;
    let cut = |text: &str| text[..text.floor_char_boundary(2000)].to_owned();
    Some(format!(
        "Title this chat in at most 6 words, in the language of the user. Use no tools. Reply with the title only.\n\nUser: {}\n\nAssistant: {}",
        cut(&t.entries[start].text),
        cut(&reply.text)
    ))
}

fn clean(reply: &str) -> String {
    let line = reply.trim().lines().next().unwrap_or_default();
    let line = line.trim_matches(|c: char| c.is_whitespace() || "\"'`*#“”「」《》.。".contains(c));
    headline(line, 80)
}

const EFFORTS: [&str; 9] = [
    "none", "off", "minimal", "low", "medium", "high", "xhigh", "max", "ultra",
];

/// The lowest effort that the model of the thread offers.
pub(super) fn lowest(offers: &[Models], t: &Thread) -> String {
    let offer = offers.iter().find(|o| o.agent == t.conductor);
    let levels = offer.map(|o| o.levels(&t.model)).unwrap_or_default();
    if levels.is_empty() && matches!(t.conductor, Agent::Claude | Agent::Codex) {
        return "low".into();
    }
    let mut known = EFFORTS.iter();
    let found = known.find(|e| levels.iter().any(|l| l.id == **e));
    found.map(ToString::to_string).unwrap_or_default()
}

impl Aside {
    /// Asks the model of the thread.
    pub fn begin(
        g: &mut Stage,
        i: usize,
        prompt: String,
        effort: String,
        until: u64,
        wake: &Wake,
    ) -> Option<Self> {
        let t = &g.threads[i];
        let job = Job {
            seat: Seat {
                thread: t.id,
                part: None,
                agent: t.conductor,
                account: t.account,
            },
            prompt,
            folder: t.folder.clone(),
            mode: Mode::ReadOnly,
            model: t.model.clone(),
            effort,
            titling: true,
            ..Default::default()
        };
        Self::play(job, t.setup(), g, until, wake).ok()
    }

    /// Starts the agent in an empty folder and only asks for its models.
    pub fn list_models(
        g: &mut Stage,
        agent: Agent,
        until: u64,
        wake: &Wake,
    ) -> std::io::Result<Self> {
        let folder = std::path::absolute(data_dir())?.join("runs/models");
        std::fs::create_dir_all(&folder)?;
        let job = Job {
            seat: Seat {
                agent,
                ..Default::default()
            },
            folder: folder.to_string_lossy().into_owned(),
            mode: Mode::Ask,
            listing: true,
            ..Default::default()
        };
        Self::play(job, Setup::default(), g, until, wake)
    }

    fn play(
        job: Job,
        setup: Setup,
        g: &mut Stage,
        until: u64,
        wake: &Wake,
    ) -> std::io::Result<Self> {
        let mut stage = Stage::default();
        stage.threads.push(Thread::new(job.seat.thread, "", setup));
        let player = start(job, &g.usage, &mut g.resting, wake)?;
        Ok(Self {
            stage,
            player,
            until,
        })
    }

    /// The models that the agent has told about.
    pub fn models(&mut self) -> Option<Models> {
        self.stage.offers.pop()
    }

    pub fn over(&mut self, now_ns: u64, wake: &Wake) -> bool {
        let p = &mut self.player;
        let ended = listen(p, &mut self.stage, now_ns, wake) || p.finished || p.context_until > 0;
        ended || p.failed || !self.stage.questions.is_empty() || now_ns >= self.until
    }

    /// The reply as far as it has come.
    pub fn text(&self) -> &str {
        let entries = &self.stage.threads[0].entries;
        let reply = entries.iter().rfind(|e| e.kind == EntryKind::Reply);
        reply.map_or("", |e| &e.text)
    }

    pub fn fault(&self) -> Option<&str> {
        let entries = &self.stage.threads[0].entries;
        let fault = entries.iter().rfind(|e| e.kind == EntryKind::Fault);
        fault.map(|e| &*e.text)
    }

    /// The last reply, if the run did not fail. Of a run that was cut off, only the whole lines.
    pub fn end(mut self, g: &mut Stage, now_ns: u64, wake: &Wake) -> Option<String> {
        let own = &mut self.stage.threads[0];
        own.close_reply();
        let reply = own.entries.iter().rfind(|e| e.kind == EntryKind::Reply);
        let mut reply = reply.map(|e| e.text.clone()).unwrap_or_default();
        let failed = self.player.failed;
        if !self.player.finished && self.player.context_until == 0 {
            reply.truncate(reply.rfind('\n').unwrap_or(0))
        }
        rest(self.player, &mut g.resting, now_ns, wake);
        (!failed && !reply.is_empty()).then_some(reply)
    }
}

/// Lets agents title the threads whose first turn has ended. Returns the next deadline.
pub fn write_titles(
    g: &mut Stage,
    running: &mut Vec<Titling>,
    offers: &[Models],
    now_ns: u64,
    wake: &Wake,
) -> Option<u64> {
    for id in std::mem::take(&mut g.untitled) {
        let Some(i) = g.find(id).filter(|&i| g.threads[i].untitled()) else {
            continue;
        };
        if !remote::is_remote(&g.threads[i].folder)
            && !g.usage.key_ready(g.threads[i].conductor, wake)
        {
            g.untitled.push(id)
        } else {
            let title = g.threads[i].title.clone();
            let until = now_ns.saturating_add(TITLE_NS);
            let effort = lowest(offers, &g.threads[i]);
            let run = request(&g.threads[i])
                .and_then(|prompt| Aside::begin(g, i, prompt, effort, until, wake));
            running.extend(run.map(|run| Titling {
                thread: id,
                title,
                run,
            }))
        }
    }

    let over = running.extract_if(.., |r| r.run.over(now_ns, wake));
    for r in over.collect::<Vec<_>>() {
        let title = r.run.end(g, now_ns, wake).map(|reply| clean(&reply));
        if let Some(title) = title.filter(|title| !title.is_empty())
            && let Some(i) = g.find(r.thread)
            && g.threads[i].title == r.title
        {
            g.threads[i].title = title;
            g.saves.push(r.thread)
        }
    }
    g.resting.retain_mut(|r| r.stay(now_ns, wake));
    let rests = g.resting.iter().map(|r| r.until);
    running.iter().map(|r| r.run.until).chain(rests).min()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_title_nobody_chose_is_replaced() {
        let mut t = Thread::new(1, headline("Fix the parser", 60), Setup::default());
        t.push(EntryKind::Prompt, Agent::Claude, "Fix the parser");
        assert!(t.untitled() && request(&t).is_none());
        t.push(EntryKind::Reply, Agent::Claude, "Done");
        assert!(request(&t).is_some_and(|r| r.ends_with("Assistant: Done")));
        t.title = "Mine".into();
        assert!(!t.untitled());
        let offer = |ids: &[&str]| Models {
            efforts: ids.iter().map(|id| named(id, "")).collect(),
            ..Default::default()
        };
        assert_eq!(lowest(&[offer(&["high", "minimal", "low"])], &t), "minimal");
        assert_eq!(lowest(&[], &t), "low");
        assert_eq!(clean("\n**\"Parser repair\"**\nMore"), "Parser repair");
    }
}
