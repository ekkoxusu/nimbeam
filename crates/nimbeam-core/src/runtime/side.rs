use super::{process::Wake, title::Aside};
use crate::*;
use nimbeam_locale::t;
use std::collections::HashMap;

const SIDE_NS: u64 = 300_000_000_000;

/// A question beside a thread. Neither it nor its answer enters the conversation.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SideNote {
    pub question: String,
    pub answer: String,
    pub state: SideState,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SideState {
    #[default]
    Waiting,
    Running,
    Done,
    Failed,
}

/// A run that answers a question beside a thread.
pub struct Siding {
    thread: u64,
    run: Aside,
}

/// The questions beside each thread.
pub type SideNotes = HashMap<u64, Vec<SideNote>>;

fn request(t: &Thread, notes: &[SideNote], question: &str) -> String {
    let mut text = "Answer this question beside the work, briefly and from the conversation above. Use no tools and change nothing.".to_owned();
    for note in notes.iter().filter(|n| n.state == SideState::Done) {
        text += &format!("\n\nUser: {}\n\nYou: {}", note.question, note.answer)
    }
    t.recap(0, &format!("{text}\n\nUser: {question}"))
}

/// Lets the agents of threads answer the questions beside them. Returns the next deadline.
pub fn answer_sides(
    g: &mut Stage,
    notes: &mut SideNotes,
    running: &mut Vec<Siding>,
    now_ns: u64,
    wake: &Wake,
) -> Option<u64> {
    let mut rest = Vec::new();
    for mut r in std::mem::take(running) {
        let over = r.run.over(now_ns, wake);
        let mut list = notes.get_mut(&r.thread).into_iter().flatten();
        let Some(note) = list.rfind(|n| n.state == SideState::Running) else {
            r.run.end(g, now_ns, wake);
            continue;
        };
        if note.answer != r.run.text() {
            note.answer = r.run.text().into();
            wake.request()
        }
        if !over {
            rest.push(r);
            continue;
        }
        note.state = SideState::Done;
        let fault = r.run.fault().map(String::from);
        if r.run.end(g, now_ns, wake).is_none() {
            note.state = SideState::Failed;
            note.answer = fault.unwrap_or_else(|| t!("No answer came.").into())
        }
        wake.request()
    }
    *running = rest;

    notes.retain(|&id, list| {
        let Some(i) = g.find(id) else { return false };
        if running.iter().any(|r| r.thread == id) {
            return true;
        }
        let Some(k) = list.iter().position(|n| n.state == SideState::Waiting) else {
            return true;
        };
        if !remote::is_remote(&g.threads[i].folder)
            && !g.usage.key_ready(g.threads[i].conductor, wake)
        {
            return true;
        }
        let prompt = request(&g.threads[i], &list[..k], &list[k].question);
        let effort = g.threads[i].effort.clone();
        let until = now_ns.saturating_add(SIDE_NS);
        list[k].state = SideState::Running;
        let run = if g.available.contains(&g.threads[i].lead()) {
            Aside::begin(g, i, prompt, effort, until, wake)
        } else {
            None
        };
        match run {
            Some(run) => running.push(Siding { thread: id, run }),
            None => {
                list[k].state = SideState::Failed;
                list[k].answer = t!("The agent is unavailable.").into();
                wake.request()
            }
        }
        true
    });

    running.iter().map(|r| r.run.until).min()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_side_question_knows_the_conversation_and_the_answers_before_it() {
        let mut t = Thread::new(1, "Fix", Setup::default());
        t.push(EntryKind::Prompt, Agent::Codex, "Fix the parser");
        let note = SideNote {
            question: "Which file?".into(),
            answer: "parser.rs".into(),
            state: SideState::Done,
        };
        let text = request(&t, &[note], "Why?");
        let at = |part: &str| text.find(part).expect(part);
        assert!(at("Fix the parser") < at("Which file?"));
        assert!(at("parser.rs") < at("User: Why?"));
    }
}
