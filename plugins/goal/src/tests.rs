//! Drives [`handle`] with the events a host sends, turn by turn.

use super::*;
use serde_json::Value;

const MET: &str = r#"{"message":{"role":"assistant","content":"```json\n{\"met\":true,\"reason\":\"ok\"}\n```"},"usage":null}"#;
const NOT_MET: &str = r#"{"message":{"role":"assistant","content":"{\"met\":false,\"reason\":\"Two tests still fail.\"}"},"usage":null}"#;

fn user(text: &str) -> Value {
    json!({ "role": "user", "content": text })
}

fn cmd(text: &str) -> Value {
    json!({ "role": "user", "content": text, "is_cmd": true })
}

/// A session as the plugin sees it.
#[derive(Default)]
struct Session {
    goal: Option<Goal>,
    parameters: Parameters,
    subagent: bool,
    compactions: u64,
    now_ms: u64,
    history: Vec<Value>,
    reply: &'static str,
    /// What the reviewer was sent.
    asked: Option<String>,
}

impl Session {
    fn send(&mut self, turn: &str, point: &str, mut payload: Value) -> Vec<Value> {
        self.now_ms += 10;
        payload["point"] = json!(point.replace('.', "_"));
        let event = serde_json::from_value(json!({
            "plugin_api": "sakanacode.middleware.v0",
            "invocation_id": "inv-1",
            "session_id": "s",
            "turn_id": turn,
            "point": point,
            "module_id": "@zaalipro/goal",
            "timestamp_ms": self.now_ms,
            "payload": payload,
            "state": null,
            "runtime": {
                "cwd": "/w",
                "is_subagent": self.subagent,
                "compaction_count": self.compactions,
            },
            "limits": { "timeout_ms": 1000, "max_output_bytes": 65536 },
        }))
        .unwrap();
        // State goes through JSON between events, as it does in the host.
        let saved = serde_json::to_string(&self.goal).unwrap();
        self.goal = serde_json::from_str(&saved).unwrap();
        let (reply, asked) = (self.reply, &mut self.asked);
        handle(&event, &mut self.goal, &self.parameters, |_, request| {
            *asked = Some(request.to_owned());
            reply.to_owned()
        })
        .into_iter()
        .map(|action| serde_json::to_value(action).unwrap())
        .collect()
    }

    /// Add `messages` to the history and call the model. Returns the answer
    /// that replaced its reply, if any.
    fn model(&mut self, turn: &str, messages: &[Value]) -> Option<String> {
        self.history.extend_from_slice(messages);
        let mut all = vec![json!({ "role": "system", "content": "BASE" })];
        all.extend(self.history.clone());
        let payload = json!({ "messages": all, "tools": [] });
        let actions = self.send(turn, "model.before_call", payload);
        let answer = actions
            .first()
            .and_then(|action| action["message"]["content"].as_str())
            .map(str::to_owned);
        if answer.is_none() {
            // The goal's prompt and tool are there exactly while it is worked on.
            let working = self.goal.as_ref().is_some_and(Goal::is_working) && !self.subagent;
            assert_eq!(actions.len(), if working { 2 } else { 0 });
        }
        answer
    }

    fn replied(&mut self) {
        self.history
            .push(json!({ "role": "assistant", "content": "ok" }));
    }

    fn start(&mut self, turn: &str, input: &str) {
        let payload = json!({ "input": input, "history_message_count": 0 });
        assert!(self.send(turn, "turn.start", payload).is_empty());
    }

    /// Start a turn from one message and let the model answer it once.
    fn turn(&mut self, turn: &str, message: Value) -> Option<String> {
        self.start(turn, message["content"].as_str().unwrap());
        let answer = self.model(turn, &[message]);
        self.replied();
        answer
    }

    fn end(&mut self, turn: &str) -> Option<String> {
        let payload =
            json!({ "final_reply": null, "history_message_count": 0, "context_tokens": 0 });
        let actions = self.send(turn, "turn.end", payload);
        assert!(actions.len() <= 1);
        actions.first().map(|action| {
            assert_eq!(action["type"], "session.continue");
            action["content"].as_str().unwrap().to_owned()
        })
    }

    fn cancel(&mut self, turn: &str) {
        let payload =
            json!({ "last_reply": null, "history_message_count": 0, "context_tokens": 0 });
        self.send(turn, "turn.cancel", payload);
    }

    fn report(&mut self, turn: &str, status: &str, details: &str) -> (String, i64) {
        let input = json!({ "status": status, "details": details }).to_string();
        let payload = json!({ "tool_name": TOOL, "tool_input": input });
        let actions = self.send(turn, "tool.before_execute", payload);
        assert_eq!(actions[0]["type"], "tool.short_circuit");
        (
            actions[0]["result"].as_str().unwrap().to_owned(),
            actions[0]["exit_code"].as_i64().unwrap(),
        )
    }

    fn ran(&mut self, turn: &str, input: &str, success: bool, result: &str) {
        let payload = json!({
            "tool_name": "bash", "tool_input": input, "success": success, "tool_result": result,
        });
        assert!(self.send(turn, "tool.after_execute", payload).is_empty());
    }

    fn status(&self) -> Status {
        self.goal.as_ref().unwrap().status
    }

    /// The first turn of a goal, not ended yet.
    fn working() -> Self {
        let mut session = Self::default();
        assert_eq!(session.turn("sub-0", cmd("/goal make tests pass")), None);
        session
    }
}

#[test]
fn a_new_goal_reaches_the_model_and_keeps_turns_coming() {
    let mut s = Session::working();
    let payload = json!({ "messages": [{ "role": "system", "content": "BASE" }], "tools": [] });
    let actions = s.send("sub-0", "model.before_call", payload);
    let prompt = actions[0]["content"].as_str().unwrap();
    assert!(prompt.starts_with("BASE\n\n") && prompt.contains("make tests pass"));
    assert_eq!(actions[1]["name"], TOOL);

    // Several model calls are one turn.
    s.model("sub-0", &[]);
    let next = s.end("sub-0").unwrap();
    assert!(next.starts_with("Goal turn 2 of 25"));
    s.now_ms += 60_000;
    s.turn("sub-1", user(&next));
    assert!(s.end("sub-1").unwrap().starts_with("Goal turn 3 of 25"));
}

#[test]
fn only_a_marked_command_sets_a_goal() {
    let mut s = Session::default();
    s.turn("sub-0", user("/goal make tests pass"));
    s.turn("sub-1", cmd("/goals"));
    assert_eq!((s.end("sub-1"), s.goal), (None, None));
}

#[test]
fn done_stops_only_once_the_reviewer_agrees() {
    let mut s = Session::working();
    s.reply = NOT_MET;
    assert_eq!(s.report("sub-0", "done", "all pass").1, 0);
    // A call made alongside the report finishes after it.
    s.ran(
        "sub-0",
        "cargo test",
        false,
        &format!("{}2 failed", "x".repeat(5_000)),
    );
    let next = s.end("sub-0").unwrap();
    assert!(next.contains("Two tests still fail."), "{next}");
    let asked = s.asked.take().unwrap();
    assert!(asked.contains("cargo test") && asked.contains("2 failed"));
    assert!(asked.contains("make tests pass") && asked.len() < 2_000);

    s.turn("sub-1", user(&next));
    assert!(s.end("sub-1").is_some());
    assert_eq!(s.asked, None, "a claim is reviewed once");

    s.reply = MET;
    s.report("sub-2", "done", "12 passed");
    assert_eq!((s.end("sub-2"), s.status()), (None, Status::Done));
    assert!(s.turn("sub-3", cmd("/goal")).unwrap().contains("12 passed"));
    let again = s.turn("sub-4", cmd("/goal resume")).unwrap();
    assert!(again.contains("already done"));
}

#[test]
fn a_failed_review_pauses_instead_of_guessing() {
    for reply in [
        r#"{"type":"error","reason":"rate limited"}"#,
        r#"{"message":{"role":"assistant","content":"Looks good"}}"#,
        "",
    ] {
        let mut s = Session::working();
        s.reply = reply;
        s.report("sub-0", "done", "12 passed");
        assert_eq!(
            (s.end("sub-0"), s.status()),
            (None, Status::Paused),
            "{reply}"
        );
        assert!(s.goal.unwrap().note.contains("12 passed"));
    }
}

#[test]
fn the_review_can_be_turned_off() {
    let mut s = Session::working();
    s.parameters.review = false;
    s.report("sub-0", "done", "12 passed");
    assert_eq!((s.end("sub-0"), s.status()), (None, Status::Done));
    assert_eq!(s.asked, None);
}

#[test]
fn blocked_stops_and_bad_reports_change_nothing() {
    let mut s = Session::working();
    assert_eq!(s.report("sub-0", "done", "  ").1, 1);
    assert_eq!(s.report("sub-0", "finished", "x").1, 1);
    assert_eq!(s.status(), Status::Working);

    assert_eq!(s.report("sub-0", "blocked", "need a key").1, 0);
    assert_eq!(s.end("sub-0"), None);
    assert!(s
        .turn("sub-1", cmd("/goal"))
        .unwrap()
        .contains("need a key"));
    assert_eq!(s.report("sub-1", "done", "x").1, 1);
}

#[test]
fn pause_resume_and_clear() {
    let mut s = Session::default();
    for line in ["/goal", "/goal pause", "/goal resume", "/goal clear"] {
        assert!(s
            .turn("sub-0", cmd(line))
            .unwrap()
            .contains("No goal is set"));
    }
    s.turn("sub-1", cmd("/goal make tests pass"));
    s.end("sub-1");

    s.turn("sub-2", cmd("/goal pause")).unwrap();
    assert_eq!(s.end("sub-2"), None);
    s.turn("sub-3", user("hello"));
    assert_eq!(s.end("sub-3"), None);

    s.turn("sub-4", cmd("/goal RESUME")).unwrap();
    assert!(s.end("sub-4").unwrap().starts_with("Goal turn 1 of 25"));

    s.turn("sub-5", cmd("/goal clear")).unwrap();
    assert_eq!((s.end("sub-5"), s.goal), (None, None));
}

#[test]
fn a_command_read_together_with_other_messages_still_runs() {
    let mut s = Session::working();
    let sent = [cmd("/goal pause"), user("and tell me what is left")];
    assert_eq!(s.model("sub-0", &sent), None, "the model answers the text");
    assert_eq!((s.end("sub-0"), s.status()), (None, Status::Paused));
}

#[test]
fn an_old_command_without_a_reply_does_not_run_again() {
    let mut s = Session::default();
    s.start("sub-0", "/goal make tests pass");
    s.model("sub-0", &[cmd("/goal make tests pass")]);
    s.cancel("sub-0");
    s.turn("sub-1", user("hello"));
    assert_eq!((s.end("sub-1"), s.status()), (None, Status::Paused));

    // Typing the same goal again does run, even under a repeated turn id.
    s.turn("sub-0", cmd("/goal make tests pass"));
    assert_eq!(s.status(), Status::Working);
}

#[test]
fn commands_survive_a_compaction_before_the_model_call() {
    // The host rebuilds user messages without marks and appends a summary.
    let compact = |s: &mut Session, last: &str| {
        s.compactions += 1;
        s.history = vec![user("hi"), user(last), user("SUMMARY")];
    };
    let mut s = Session::default();
    s.start("sub-0", "/goal make tests pass");
    compact(&mut s, "/goal make tests pass");
    assert_eq!(s.model("sub-0", &[]), None);
    assert_eq!(s.status(), Status::Working);

    // The goal's own command, compacted later on, does not restart it.
    s.report("sub-0", "blocked", "need a key");
    compact(&mut s, "/goal make tests pass");
    s.model("sub-0", &[]);
    assert_eq!(s.status(), Status::Blocked);

    let mut s = Session::working();
    compact(&mut s, "/goal pause");
    assert!(s.model("sub-0", &[]).unwrap().contains("paused"));
    assert_eq!(s.end("sub-0"), None);
}

#[test]
fn asking_for_the_status_costs_no_turn() {
    let mut s = Session::working();
    s.end("sub-0");
    let shown = s.turn("sub-1", cmd("/goal")).unwrap();
    assert!(shown.contains("working, 1 of 25"), "{shown}");
    let next = s.end("sub-1").unwrap();
    assert!(next.starts_with("Goal turn 2 of 25"));

    // Asked in the middle of a turn, the answer ends that turn.
    s.turn("sub-2", user(&next));
    s.model("sub-2", &[cmd("/goal")]).unwrap();
    assert!(s.end("sub-2").unwrap().starts_with("Goal turn 2 of 25"));
}

#[test]
fn the_turn_limit_stops_and_resuming_starts_it_over() {
    let mut s = Session::default();
    s.parameters.max_turns = 2;
    s.turn("sub-0", cmd("/goal make tests pass"));
    let next = s.end("sub-0").unwrap();
    assert!(next.starts_with("Goal turn 2 of 2") && next.contains("last turn"));
    s.turn("sub-1", user(&next));
    assert_eq!((s.end("sub-1"), s.status()), (None, Status::OutOfTurns));

    s.turn("sub-2", cmd("/goal resume"));
    assert!(s.end("sub-2").unwrap().starts_with("Goal turn 1 of 2"));
}

#[test]
fn a_goal_that_stopped_silently_waits_for_resume() {
    // A message queued during a turn starts at once: the goal goes on.
    let mut s = Session::working();
    s.end("sub-0");
    s.turn("sub-1", user("also update the docs"));
    assert!(s.end("sub-1").is_some());

    // Reopened, failed, or interrupted between turns: whatever the turn id.
    for id in ["sub-0", "sub-9", "resumed-0"] {
        let mut s = Session::working();
        s.end("sub-0");
        s.now_ms += 60_000;
        s.turn(id, user("hello"));
        assert_eq!((s.end(id), s.status()), (None, Status::Paused), "{id}");
        s.turn("sub-1", cmd("/goal resume"));
        assert!(s.end("sub-1").is_some());
    }

    let mut s = Session::working();
    s.report("sub-0", "done", "x");
    s.cancel("sub-0");
    assert_eq!((s.end("sub-0"), s.asked), (None, None));
}

#[test]
fn sub_agents_do_not_touch_the_goal() {
    let mut s = Session::working();
    s.subagent = true;
    let before = s.goal.clone();
    s.turn("sub-7", user("explore"));
    assert_eq!(s.end("sub-7"), None);
    assert_eq!(s.goal, before);
}

#[test]
fn long_text_is_refused_or_cut() {
    let mut s = Session::default();
    let long = format!("/goal {}", "é".repeat(MAX_OBJECTIVE_CHARS + 1));
    assert!(s.turn("sub-0", cmd(&long)).unwrap().contains("too long"));
    assert!(s.goal.is_none());

    let mut s = Session::working();
    let text = "é".repeat(20_000);
    s.report("sub-0", "done", &text);
    for _ in 0..50 {
        s.ran("sub-0", &text, true, &text);
    }
    let size = serde_json::to_string(&s.goal).unwrap().len();
    assert!(
        size < 64 * 1024,
        "state stays under the host's limit: {size}"
    );
}
