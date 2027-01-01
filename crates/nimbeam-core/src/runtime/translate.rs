use super::{
    process::Wake,
    title::{Aside, lowest},
};
use crate::*;

/// How many runs of the agent translate at the same time.
const RUNS: usize = 6;
const PART_NS: u64 = 300_000_000_000;

/// The translation of a language, split among short runs of the agent of a thread.
pub struct Translating {
    pub id: String,
    name: String,
    words: String,
    thread: u64,
    /// The texts that no run has yet.
    waiting: Vec<String>,
    runs: Vec<(Vec<String>, Aside)>,
    /// The texts with their translations that are not saved yet.
    pub done: Vec<(String, String)>,
}

fn request(name: &str, words: &str, texts: &[String]) -> String {
    let mut out = format!(
        "Translate these interface texts of Nimbeam, a desktop app that runs coding agents, into {name}. Use no tools. Reply with one line for each text, its number and the translation, and nothing else. \
        Be as short as the text. Keep names in braces, commands and names of products and agents. \" @\" and the word after it only tell the meaning, leave them out.\n\
        A thread is a conversation with an agent. To settle a thread is to mark it as done. A copy is a second working folder of a repository. In an orchestra a conductor writes a score, a plan with parts for several agents. A cue is a prompt sent at a set time.\n"
    );
    if !words.is_empty() {
        out.push_str(&format!("Use these words: {}\n", headline(words, 2000)))
    }
    for (at, text) in texts.iter().enumerate() {
        out.push_str(&format!("\n{} {text}", at + 1))
    }
    out
}

/// The texts with their translations in a reply.
fn lines(texts: &[String], reply: &str) -> Vec<(String, String)> {
    let line = |line: &str| {
        let line = line.trim();
        let end = line.find(|c: char| !c.is_ascii_digit())?;
        let key = texts.get(line[..end].parse::<usize>().ok()?.checked_sub(1)?)?;
        let mut text = line[end..].trim_start_matches(['.', ':', ')']).trim();
        if let Some(at) = key.find(" @") {
            text = text.strip_suffix(&key[at..]).unwrap_or(text)
        }
        let gap = if key.ends_with(' ') { " " } else { "" };
        (!text.is_empty()).then(|| (key.clone(), format!("{text}{gap}")))
    };
    reply.lines().filter_map(line).collect()
}

impl Translating {
    pub fn new(work: &Translation, thread: u64, texts: Vec<String>) -> Self {
        Self {
            id: work.id.clone(),
            name: work.language.name.clone(),
            words: work.words.clone(),
            thread,
            waiting: texts,
            runs: Vec::new(),
            done: Vec::new(),
        }
    }

    /// Whether all runs have ended.
    pub fn over(&self) -> bool {
        self.waiting.is_empty() && self.runs.is_empty()
    }

    /// The next deadline.
    pub fn until(&self) -> Option<u64> {
        self.runs.iter().map(|(_, run)| run.until).min()
    }

    /// Starts the runs and takes their translations. Returns whether a run has ended.
    pub fn poll(&mut self, g: &mut Stage, offers: &[Models], now_ns: u64, wake: &Wake) -> bool {
        let at = g.find(self.thread);

        if !self.waiting.is_empty()
            && at.is_some_and(|i| {
                !remote::is_remote(&g.threads[i].folder)
                    && !g.usage.key_ready(g.threads[i].conductor, wake)
            })
        {
            return false;
        }
        let all = std::mem::take(&mut self.waiting);
        for texts in all.chunks(all.len().div_ceil(RUNS).max(1)) {
            let prompt = request(&self.name, &self.words, texts);
            let until = now_ns.saturating_add(PART_NS);
            let run = at.and_then(|i| {
                let effort = lowest(offers, &g.threads[i]);
                Aside::begin(g, i, prompt, effort, until, wake)
            });
            self.runs.extend(run.map(|run| (texts.to_vec(), run)))
        }
        let over = self
            .runs
            .extract_if(.., |(_, run)| run.over(now_ns, wake))
            .collect::<Vec<_>>();
        let ended = !over.is_empty();
        for (texts, run) in over {
            if let Some(reply) = run.end(g, now_ns, wake) {
                self.done.extend(lines(&texts, &reply))
            }
        }
        ended
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reply_gives_each_text_its_own_translation() {
        let texts = ["Cancel", "Open @state", "Into "].map(String::from);
        let reply = "Here:\n1. Annuler\n2 Ouvert @state\n3 En\n4 Rien\n0 Rien\n1";
        let pair = |a: &str, b: &str| (a.to_owned(), b.to_owned());
        assert_eq!(
            lines(&texts, reply),
            [
                pair("Cancel", "Annuler"),
                pair("Open @state", "Ouvert"),
                pair("Into ", "En ")
            ]
        );
    }
}
