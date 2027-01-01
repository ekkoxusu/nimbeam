use super::{
    process::Wake,
    title::{Aside, lowest},
};
use crate::*;

const SUGGEST_NS: u64 = 60_000_000_000;

/// The most of a prompt and of a reply that the agent reads.
const READ_BYTES: usize = 2000;

/// What the user may want to say next in a thread.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Suggestion {
    pub text: String,
    /// How many entries the thread had.
    pub entries: usize,
}

/// A run that writes a suggestion.
pub struct Suggesting {
    thread: u64,
    entries: usize,
    run: Aside,
}

impl Stage {
    /// The suggested next prompt, as long as nothing has happened since the turn it follows.
    pub fn suggestion(&self, thread: u64) -> Option<&str> {
        let found = self.suggestions.get(&thread)?;
        self.awaits_prompt(thread, found.entries)
            .then_some(&found.text)
    }

    fn awaits_prompt(&self, thread: u64, entries: usize) -> bool {
        self.find(thread).is_some_and(|i| {
            let t = &self.threads[i];
            t.entries.len() == entries
                && t.phase == Phase::Idle
                && t.queue.is_empty()
                && !self.busy(thread)
        })
    }
}

fn request(t: &Thread) -> Option<String> {
    let start = t
        .entries
        .iter()
        .rposition(|e| e.kind == EntryKind::Prompt)?;
    let turn = &t.entries[start + 1..];
    let reply = turn.iter().rfind(|e| e.kind == EntryKind::Reply)?;
    let (asked, reply) = (&t.entries[start].text, &reply.text);
    let from = reply.len().saturating_sub(READ_BYTES);
    Some(format!(
        "Write the message the user will most likely send next in this chat, in the language of the user, in at most 10 words. Use no tools. Reply with the message only, or with - if nothing is left to do.\n\nUser: {}\n\nAssistant: {}",
        &asked[..asked.floor_char_boundary(READ_BYTES)],
        &reply[reply.ceil_char_boundary(from)..]
    ))
}

fn clean(reply: &str) -> Option<String> {
    let line = reply.trim().lines().next()?;
    let line = line.trim_matches(|c: char| c.is_whitespace() || "\"“”「」".contains(c));
    let fits = line.chars().any(char::is_alphanumeric) && line.chars().count() <= 120;
    fits.then(|| line.into())
}

/// Lets the agents of the open threads suggest the next prompt once a turn has ended. Returns the
/// next deadline.
pub fn suggest(
    g: &mut Stage,
    running: &mut Option<Suggesting>,
    open: &[u64],
    offers: &[Models],
    now_ns: u64,
    wake: &Wake,
) -> Option<u64> {
    let ended =
        |r: &mut Suggesting| r.run.over(now_ns, wake) || !g.awaits_prompt(r.thread, r.entries);
    if let Some(r) = running.take_if(ended)
        && let Some(text) = r.run.end(g, now_ns, wake).and_then(|reply| clean(&reply))
    {
        let entries = r.entries;
        g.suggestions.insert(r.thread, Suggestion { text, entries });
        wake.request()
    }
    if running.is_none()
        && let Some(&id) = open
            .iter()
            .find(|&&id| g.unsuggested.contains(&id) && !g.busy(id))
        && let Some(i) = g.find(id)
    {
        if !remote::is_remote(&g.threads[i].folder)
            && !g.usage.key_ready(g.threads[i].conductor, wake)
        {
            return None;
        }
        g.unsuggested.remove(&id);
        let entries = g.threads[i].entries.len();
        if g.awaits_prompt(id, entries)
            && let Some(prompt) = request(&g.threads[i])
        {
            let until = now_ns.saturating_add(SUGGEST_NS);
            let effort = lowest(offers, &g.threads[i]);
            *running = Aside::begin(g, i, prompt, effort, until, wake).map(|run| Suggesting {
                thread: id,
                entries,
                run,
            })
        }
    }
    running.as_ref().map(|r| r.run.until)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_suggestion_goes_when_the_thread_goes_on() {
        let mut g = Stage::default();
        let mut t = Thread::new(1, "Fix", Setup::default());
        t.push(EntryKind::Prompt, Agent::Codex, "Fix it");
        assert!(request(&t).is_none());
        let long = format!("{}Shall I run the tests?", "é".repeat(READ_BYTES));
        t.push(EntryKind::Reply, Agent::Codex, &long);
        assert!(request(&t).is_some_and(|r| r.ends_with("Shall I run the tests?")));
        g.restore(t);
        let seat = Seat {
            thread: 1,
            part: None,
            agent: Agent::Codex,
            account: 0,
        };
        g.live.push(seat);
        g.ended(seat, Outcome::Done);
        assert!(g.unsuggested.contains(&1));
        let text = clean("\n\"Yes, run `make test`\"\nMore").unwrap_or_default();
        assert_eq!(text, "Yes, run `make test`");
        assert!(clean("-").is_none() && clean("").is_none());
        g.suggestions.insert(1, Suggestion { text, entries: 2 });
        assert_eq!(g.suggestion(1), Some("Yes, run `make test`"));
        g.threads[0].push(EntryKind::Prompt, Agent::Codex, "Something else");
        assert_eq!(g.suggestion(1), None);
    }
}
