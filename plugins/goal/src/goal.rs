//! The goal itself: its states, and the text shown for each.

use serde::Deserialize;
use serde::Serialize;

/// Longest objective accepted, in characters.
pub const MAX_OBJECTIVE_CHARS: usize = 4_000;
/// Tool calls kept for the reviewer; module state is limited to 64 KiB.
const MAX_ACTIVITY: usize = 8;
const MAX_INPUT_CHARS: usize = 300;
const MAX_RESULT_CHARS: usize = 1_000;
const MAX_NOTE_CHARS: usize = 2_000;

/// Where a goal stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// Turns keep starting until the status changes.
    Working,
    Paused,
    /// Only the user can unblock it.
    Blocked,
    /// The turn limit was used up.
    OutOfTurns,
    Done,
}

/// One tool call as the reviewer sees it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Activity {
    pub tool: String,
    pub input: String,
    pub success: bool,
    /// The end of the output, where a command reports how it went.
    pub result: String,
}

/// A session's goal, as kept in module state.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Goal {
    pub objective: String,
    pub status: Status,
    /// Turns worked since the goal was set or last resumed.
    #[serde(default)]
    pub turns: u32,
    /// The running turn, once it is counted in `turns`.
    #[serde(default)]
    pub counted_turn: String,
    /// Input of the turn the goal asked for last.
    #[serde(default)]
    pub next_input: String,
    /// When the goal last saw the session at work, in epoch millis.
    #[serde(default)]
    pub active_ms: u64,
    /// User messages already looked at for commands.
    #[serde(default)]
    pub seen_messages: usize,
    /// Compactions already looked past; one rewrites the message list.
    #[serde(default)]
    pub compactions: u64,
    /// The evidence of a "done" that waits for its review.
    #[serde(default)]
    pub claim: String,
    /// Why the goal is in its status, when there is more to say.
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub activity: Vec<Activity>,
}

impl Goal {
    pub fn new(objective: &str) -> Self {
        Self {
            objective: objective.to_owned(),
            status: Status::Working,
            turns: 0,
            counted_turn: String::new(),
            next_input: String::new(),
            active_ms: 0,
            seen_messages: 0,
            compactions: 0,
            claim: String::new(),
            note: String::new(),
            activity: Vec::new(),
        }
    }

    pub fn is_working(&self) -> bool {
        self.status == Status::Working
    }

    /// Move to `status`, explained by `note`.
    pub fn stop(&mut self, status: Status, note: &str) {
        self.status = status;
        self.note = head(note.trim(), MAX_NOTE_CHARS);
        self.claim.clear();
    }

    /// Record that the model calls the goal met.
    pub fn claim_done(&mut self, evidence: &str) {
        self.claim = head(evidence, MAX_NOTE_CHARS);
    }

    /// Count the turn `id`, once.
    pub fn count_turn(&mut self, id: &str) {
        if self.counted_turn != id {
            self.turns += 1;
            id.clone_into(&mut self.counted_turn);
        }
    }

    /// Take the running turn back out of the count: a command cut it short.
    pub fn uncount_turn(&mut self, id: &str) {
        if self.counted_turn == id {
            self.turns = self.turns.saturating_sub(1);
            self.counted_turn.clear();
        }
    }

    /// Work on the goal again, with a full set of turns.
    pub fn resume(&mut self) {
        self.status = Status::Working;
        self.turns = 0;
        self.counted_turn.clear();
        self.note.clear();
    }

    /// Remember a finished tool call for the reviewer, dropping the oldest.
    pub fn record(&mut self, tool: &str, input: &str, success: bool, result: &str) {
        self.activity.push(Activity {
            tool: tool.to_owned(),
            input: head(input, MAX_INPUT_CHARS),
            success,
            result: tail(result, MAX_RESULT_CHARS),
        });
        let extra = self.activity.len().saturating_sub(MAX_ACTIVITY);
        self.activity.drain(..extra);
    }

    /// What `/goal` answers.
    pub fn describe(&self, max_turns: u32) -> String {
        let status = match self.status {
            Status::Working => "working",
            Status::Paused => "paused",
            Status::Blocked => "blocked",
            Status::OutOfTurns => "out of turns",
            Status::Done => "done",
        };
        let mut out = format!(
            "**Goal:** {}\n\n**Status:** {status}, {} of {max_turns} turns used",
            self.objective, self.turns
        );
        if !self.note.is_empty() {
            out.push_str(&format!("\n\n{}", self.note));
        }
        if !matches!(self.status, Status::Working | Status::Done) {
            out.push_str("\n\n`/goal resume` continues, `/goal clear` drops it.");
        }
        out
    }
}

/// What the user typed after `/goal`.
#[derive(Debug, PartialEq, Eq)]
pub enum Command<'a> {
    Show,
    Pause,
    Resume,
    Clear,
    Set(&'a str),
}

impl<'a> Command<'a> {
    /// Parse a whole command line, or `None` when it is not `/goal`.
    pub fn parse(line: &'a str) -> Option<Self> {
        let rest = line.trim().strip_prefix('/')?;
        let (name, args) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
        if !name.eq_ignore_ascii_case("goal") {
            return None;
        }
        let args = args.trim();
        Some(match args.to_ascii_lowercase().as_str() {
            "" => Self::Show,
            "pause" => Self::Pause,
            "resume" => Self::Resume,
            "clear" => Self::Clear,
            _ => Self::Set(args),
        })
    }
}

/// The first `max` characters of `text`, marked when cut.
fn head(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((at, _)) => format!("{}…", &text[..at]),
        None => text.to_owned(),
    }
}

/// The last `max` characters of `text`, marked when cut.
fn tail(text: &str, max: usize) -> String {
    let skip = text.chars().count().saturating_sub(max);
    match text.char_indices().nth(skip) {
        Some((at, _)) if skip > 0 => format!("…{}", &text[at..]),
        _ => text.to_owned(),
    }
}
