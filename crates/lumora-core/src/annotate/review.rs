//! Review pins live in uncropped document points and never enter the paint
//! stack. Threads are append-only, so their displayed number survives saves.
use crate::geometry::{Point, Rect};
use crate::i18n::{format_args_into, Language, Msg};
use serde::{Deserialize, Serialize};
use std::fmt::Write;
use std::path::Path;

const MAX_THREADS: usize = 999;
const MAX_MESSAGES: usize = 2048;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Message {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub author: String,
    pub text: String,
}

impl Message {
    pub fn new(author: &str, text: &str) -> Result<Self, Msg> {
        // Pasted text can mix CR, CRLF and LF. Collapse pairs first so
        // each original line break becomes exactly one Markdown break.
        let text = text.trim().replace("\r\n", "\n").replace('\r', "\n");
        let message = Self { author: author.trim().into(), text };
        message.valid().then_some(message).ok_or(Msg::ReviewInvalid)
    }

    fn valid(&self) -> bool {
        self.author.trim() == self.author
            && self.author.chars().count() <= 80
            && !self.author.chars().any(char::is_control)
            && !self.text.trim().is_empty()
            && self.text.chars().count() <= 4096
            && !self.text.chars().any(|c| c.is_control() && c != '\n' && c != '\t')
    }

    pub fn by(&self, language: Language) -> &str {
        if self.author.is_empty() {
            Msg::ReviewAnonymous.text(language)
        } else {
            &self.author
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Thread {
    at: [f64; 2],
    pub comment: Message,
    #[serde(default)]
    pub resolved: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub replies: Vec<Message>,
}

impl Thread {
    pub fn point(&self) -> Point {
        Point::new(self.at[0], self.at[1])
    }

    pub fn status(&self) -> Msg {
        if self.resolved {
            Msg::ReviewResolved
        } else {
            Msg::ReviewOpen
        }
    }

    pub fn position(&self, language: Language) -> String {
        format_args_into(Msg::ReviewPosition.text(language), &[&self.at[0], &self.at[1]])
    }
}

#[derive(Default, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Review(Vec<Thread>);

pub enum Edit {
    Pin(Point, Message),
    Reply(usize, Message),
    Resolve(usize, bool),
}

/// Each history entry owns only the detached message or thread on redo.
#[derive(Clone, Debug)]
pub(super) enum Change {
    Pin(Option<Thread>),
    Reply(usize, Option<Message>),
    Toggle(usize),
}

impl Review {
    pub fn threads(&self) -> &[Thread] {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    fn count(&self) -> usize {
        self.0.iter().map(|t| 1 + t.replies.len()).sum()
    }

    pub(crate) fn valid(&self, canvas: Rect) -> bool {
        self.0.len() <= MAX_THREADS
            && self.count() <= MAX_MESSAGES
            && self
                .0
                .iter()
                .all(|t| canvas.contains(t.point()) && t.comment.valid() && t.replies.iter().all(Message::valid))
    }

    pub(super) fn apply(&mut self, edit: Edit, canvas: Rect) -> Result<(usize, Change), Msg> {
        let (index, mut change) = match edit {
            Edit::Pin(at, comment) => {
                if !canvas.contains(at) || !comment.valid() {
                    return Err(Msg::ReviewInvalid);
                }
                if self.0.len() >= MAX_THREADS || self.count() >= MAX_MESSAGES {
                    return Err(Msg::ReviewFull);
                }
                (
                    self.0.len(),
                    Change::Pin(Some(Thread { at: [at.x, at.y], comment, resolved: false, replies: vec![] })),
                )
            }
            Edit::Reply(index, message) => {
                if !message.valid() {
                    return Err(Msg::ReviewInvalid);
                }
                if self.count() >= MAX_MESSAGES {
                    return Err(Msg::ReviewFull);
                }
                (index, Change::Reply(index, Some(message)))
            }
            Edit::Resolve(index, resolved) => {
                if !self.0.get(index).is_some_and(|t| t.resolved != resolved) {
                    return Err(Msg::ReviewChanged);
                }
                (index, Change::Toggle(index))
            }
        };
        if !self.swap(&mut change) {
            return Err(Msg::ReviewChanged);
        }
        Ok((index, change))
    }

    pub(super) fn swap(&mut self, change: &mut Change) -> bool {
        fn tail<T>(items: &mut Vec<T>, other: &mut Option<T>) -> bool {
            if let Some(value) = other.take() {
                items.push(value);
                true
            } else {
                *other = items.pop();
                other.is_some()
            }
        }
        match change {
            Change::Pin(other) => tail(&mut self.0, other),
            Change::Reply(i, other) => self.0.get_mut(*i).is_some_and(|t| tail(&mut t.replies, other)),
            Change::Toggle(i) => {
                let Some(thread) = self.0.get_mut(*i) else { return false };
                thread.resolved = !thread.resolved;
                true
            }
        }
    }

    pub fn markdown(&self, language: Language) -> String {
        let mut result = format!("# {}\n\n{}\n", Msg::ReviewTitle.text(language), Msg::ReviewOrigin.text(language));
        for (i, thread) in self.0.iter().enumerate() {
            let mark = if thread.resolved { "x" } else { " " };
            let _ = writeln!(
                result,
                "\n- [{mark}] **#{} · {}** · {}",
                i + 1,
                thread.status().text(language),
                thread.position(language)
            );
            let mut line = |indent: &str, msg: &Message| {
                let _ = writeln!(result, "{indent}- **{}** · {}", escape(msg.by(language)), escape(&msg.text));
            };
            line("  ", &thread.comment);
            for reply in &thread.replies {
                line("    ", reply);
            }
        }
        result
    }

    pub fn export(&self, file: &Path, language: Language) -> std::io::Result<()> {
        if self.is_empty() || !file.extension().and_then(|s| s.to_str()).is_some_and(|s| s.eq_ignore_ascii_case("md")) {
            return Err(std::io::ErrorKind::InvalidInput.into());
        }
        crate::lumora_doc::write_atomic(file, self.markdown(language).as_bytes())
    }
}

// Keep pasted markup, HTML and task-list syntax inside a single message.
fn escape(input: &str) -> String {
    let mut out = String::new();
    for c in input.chars() {
        match c {
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '&' => out.push_str("&amp;"),
            '\n' => out.push_str("<br>"),
            '\\' | '*' | '_' | '[' | ']' | '`' | '~' | '|' => {
                out.push('\\');
                out.push(c);
            }
            _ => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests;
