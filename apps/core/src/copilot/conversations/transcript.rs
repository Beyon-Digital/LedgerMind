//! The history a model re-reads, shaped for every provider and kept inside a
//! budget.
//!
//! Two jobs, both pure functions over the provider-neutral chat:
//!
//! * [`group_tool_rounds`] — a provider requires that one assistant turn's tool
//!   calls come together and are answered together, in the very next turn. The
//!   durable messages are one row per call and one per result, written at
//!   different times (a call that waits for a person or a computer is answered
//!   long after the calls the model made beside it were set aside), so replay
//!   regroups them. A call without a result, and a result without a call, are
//!   dropped: a provider refuses both.
//! * [`compact`] — within one long task the transcript only grows. Past a
//!   budget the oldest tool output is replaced by a short note, then the
//!   oldest whole steps are dropped, and the question that started the task,
//!   what the person said and the newest steps are never touched.

use dsir::{ContentBlock, Message, Role};
use rig::completion::message::{ToolResult, ToolResultContent};
use rig::message::ToolCall;
use serde_json::Value;

/// Characters of replayed history past which compaction starts (about 60k
/// tokens). Tool schemas and the system prompt are on top of this.
pub const HISTORY_BUDGET_CHARS: usize = 240_000;
/// The newest messages compaction never touches: the step in flight and the
/// ones just before it.
const KEEP_TAIL: usize = 6;
/// A tool result at or under this size is kept even when it is old.
const SMALL_RESULT_CHARS: usize = 400;
/// Said where dropped steps were; room for it is kept in the budget.
const STEPS_NOTE: &str = "[Earlier steps of this task were removed to save room. Anything you \
still need from them, read or run again.]";
/// An old call's text argument over this is cut (a file the model wrote).
const OLD_ARGUMENT_CHARS: usize = 600;

fn call_key(call: &ToolCall) -> String {
    call.call_id.clone().unwrap_or_else(|| call.id.clone())
}

fn result_key(result: &ToolResult) -> String {
    result.call_id.clone().unwrap_or_else(|| result.id.clone())
}

enum Kind {
    Calls,
    Results,
    Other,
}

fn kind(message: &Message) -> Kind {
    if message.content.is_empty() {
        return Kind::Other;
    }
    let results = message.role == Role::User
        && message
            .content
            .iter()
            .all(|b| matches!(b, ContentBlock::ToolResult { .. }));
    if message.role == Role::Assistant && message.has_tool_calls() {
        Kind::Calls
    } else if results {
        Kind::Results
    } else {
        Kind::Other
    }
}

/// Regroup tool calls and results into the turns a provider accepts: one
/// assistant message with the calls of a round, then one user message with
/// their results in the same order.
pub fn group_tool_rounds(messages: Vec<Message>) -> Vec<Message> {
    let mut out = Vec::with_capacity(messages.len());
    let mut calls: Vec<ToolCall> = Vec::new();
    // What the model said or thought in the turns that made these calls.
    let mut lead: Vec<ContentBlock> = Vec::new();
    let mut results: Vec<ToolResult> = Vec::new();

    fn flush(
        out: &mut Vec<Message>,
        lead: &mut Vec<ContentBlock>,
        calls: &mut Vec<ToolCall>,
        results: &mut Vec<ToolResult>,
    ) {
        let mut answered = Vec::new();
        let mut answers = Vec::new();
        for call in calls.drain(..) {
            let key = call_key(&call);
            if let Some(at) = results.iter().position(|r| result_key(r) == key) {
                answers.push(results.remove(at));
                answered.push(call);
            }
        }
        results.clear();
        let mut turn: Vec<ContentBlock> = std::mem::take(lead);
        if answered.is_empty() {
            // Nothing was answered: only the words survive.
            turn.retain(|b| matches!(b, ContentBlock::Text { .. }));
            if !turn.is_empty() {
                out.push(Message::with_content(Role::Assistant, turn));
            }
            return;
        }
        turn.extend(answered.into_iter().map(ContentBlock::tool_call));
        out.push(Message::with_content(Role::Assistant, turn));
        out.push(Message::with_content(
            Role::User,
            answers.into_iter().map(ContentBlock::tool_result).collect(),
        ));
    }

    for message in messages {
        match kind(&message) {
            Kind::Calls => {
                // A call after results starts the next round; results that
                // arrive late still belong to the round they answer.
                if !results.is_empty() {
                    flush(&mut out, &mut lead, &mut calls, &mut results);
                }
                for block in message.content {
                    match block {
                        ContentBlock::ToolCall { tool_call } => calls.push(tool_call),
                        other => lead.push(other),
                    }
                }
            }
            Kind::Results => {
                results.extend(message.content.into_iter().filter_map(|b| match b {
                    ContentBlock::ToolResult { tool_result } => Some(tool_result),
                    _ => None,
                }));
            }
            Kind::Other => {
                flush(&mut out, &mut lead, &mut calls, &mut results);
                out.push(message);
            }
        }
    }
    flush(&mut out, &mut lead, &mut calls, &mut results);
    out
}

fn text_len(content: &rig::OneOrMany<ToolResultContent>) -> usize {
    content
        .iter()
        .map(|c| match c {
            ToolResultContent::Text(t) => t.text.len(),
            ToolResultContent::Image(_) => 0,
        })
        .sum()
}

fn block_len(block: &ContentBlock) -> usize {
    match block {
        ContentBlock::Text { text } => text.len(),
        ContentBlock::ToolCall { tool_call } => tool_call.function.arguments.to_string().len(),
        ContentBlock::ToolResult { tool_result } => text_len(&tool_result.content),
        // A file rides in its own budget; reasoning is the provider's.
        ContentBlock::File { .. } | ContentBlock::Reasoning { .. } => 0,
    }
}

/// What the replayed history weighs, in characters.
pub fn size(messages: &[Message]) -> usize {
    messages
        .iter()
        .flat_map(|m| m.content.iter())
        .map(block_len)
        .sum()
}

/// What compaction did, for the log.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Compaction {
    pub results_replaced: usize,
    pub arguments_cut: usize,
    pub steps_dropped: usize,
}

impl Compaction {
    pub fn changed(&self) -> bool {
        self.results_replaced + self.arguments_cut + self.steps_dropped > 0
    }
}

fn cut_strings(value: &mut Value) -> bool {
    match value {
        Value::String(s) if s.len() > OLD_ARGUMENT_CHARS => {
            let mut end = OLD_ARGUMENT_CHARS;
            while !s.is_char_boundary(end) {
                end -= 1;
            }
            let total = s.len();
            s.truncate(end);
            s.push_str(&format!("… [{total} characters, cut to save room]"));
            true
        }
        Value::Array(items) => {
            let mut any = false;
            for v in items.iter_mut() {
                any |= cut_strings(v);
            }
            any
        }
        Value::Object(map) => {
            let mut any = false;
            for v in map.values_mut() {
                any |= cut_strings(v);
            }
            any
        }
        _ => false,
    }
}

/// Keep `messages` within `budget` characters. Newer is kept over older and a
/// person's own words over tool output; a tool step is dropped whole or not at
/// all, so what remains is still a valid transcript. Run it after
/// [`group_tool_rounds`].
pub fn compact(mut messages: Vec<Message>, budget: usize) -> (Vec<Message>, Compaction) {
    let mut done = Compaction::default();
    if size(&messages) <= budget {
        return (messages, done);
    }
    let tail_from = messages.len().saturating_sub(KEEP_TAIL);

    // 1. Old tool output becomes a note, oldest first.
    for i in 0..tail_from {
        for block in messages[i].content.iter_mut() {
            if let ContentBlock::ToolResult { tool_result } = block {
                let length = text_len(&tool_result.content);
                if length > SMALL_RESULT_CHARS {
                    tool_result.content = rig::OneOrMany::one(ToolResultContent::text(format!(
                        "[An earlier tool result of {length} characters was left out to save \
                         room. Run the tool again if it is still needed.]"
                    )));
                    done.results_replaced += 1;
                }
            }
        }
        if size(&messages) <= budget {
            return (messages, done);
        }
    }

    // 2. Old arguments that carried a whole file are cut.
    for i in 0..tail_from {
        for block in messages[i].content.iter_mut() {
            if let ContentBlock::ToolCall { tool_call } = block {
                if cut_strings(&mut tool_call.function.arguments) {
                    done.arguments_cut += 1;
                }
            }
        }
        if size(&messages) <= budget {
            return (messages, done);
        }
    }

    // 3. Whole old steps go, oldest first; the person's words stay. A step is
    // the assistant turn that made calls and every result message after it.
    let mut at = 0;
    let mut removed_any = false;
    while size(&messages) + STEPS_NOTE.len() > budget && at + KEEP_TAIL < messages.len() {
        if matches!(kind(&messages[at]), Kind::Calls) {
            let mut end = at + 1;
            while end < messages.len() && matches!(kind(&messages[end]), Kind::Results) {
                end += 1;
            }
            // Never into the newest messages.
            if end + KEEP_TAIL > messages.len() {
                break;
            }
            messages.drain(at..end);
            done.steps_dropped += 1;
            removed_any = true;
        } else {
            at += 1;
        }
    }
    if removed_any {
        // The note sits where the dropped steps were.
        messages.insert(at, Message::user(STEPS_NOTE));
    }
    (messages, done)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rig::message::ToolFunction;
    use serde_json::json;

    fn size_of(message: &Message) -> usize {
        message.content.iter().map(block_len).sum()
    }

    fn call(id: &str, name: &str, args: Value) -> Message {
        Message::tool_call(ToolCall {
            id: id.into(),
            call_id: Some(id.into()),
            function: ToolFunction {
                name: name.into(),
                arguments: args,
            },
            signature: None,
            additional_params: None,
        })
    }

    fn result(id: &str, text: &str) -> Message {
        Message::tool_result(ToolResult {
            id: id.into(),
            call_id: Some(id.into()),
            content: rig::OneOrMany::one(ToolResultContent::text(text)),
        })
    }

    fn ids(message: &Message, results: bool) -> Vec<String> {
        message
            .content
            .iter()
            .filter_map(|b| match (b, results) {
                (ContentBlock::ToolCall { tool_call }, false) => Some(call_key(tool_call)),
                (ContentBlock::ToolResult { tool_result }, true) => Some(result_key(tool_result)),
                _ => None,
            })
            .collect()
    }

    /// What every provider enforces: the calls of an assistant turn are all
    /// answered, together, by the very next turn, and nothing else is answered.
    fn assert_valid(messages: &[Message]) {
        let mut i = 0;
        while i < messages.len() {
            let m = &messages[i];
            if m.has_tool_results() {
                panic!("tool result with no call right before it at {i}");
            }
            if m.has_tool_calls() {
                let wanted = ids(m, false);
                let next = messages
                    .get(i + 1)
                    .unwrap_or_else(|| panic!("calls unanswered"));
                assert!(next.role == Role::User && next.has_tool_results(), "at {i}");
                let mut got = ids(next, true);
                let mut want = wanted.clone();
                got.sort();
                want.sort();
                assert_eq!(got, want, "at {i}");
                i += 2;
            } else {
                i += 1;
            }
        }
    }

    #[test]
    fn a_call_answered_late_beside_calls_that_were_set_aside_is_one_valid_round() {
        // The stored order of the failed chat: the model asked for four calls at
        // once; the first waited for the computer, the rest were set aside.
        let stored = vec![
            Message::user("migrate these files"),
            call("a", "machine_read_file", json!({"path": "/x/MCS.INI"})),
            call("b", "machine_read_file", json!({"path": "/x/ErrorLog.htm"})),
            call("c", "list_accounts", json!({})),
            call("d", "machine_list_files", json!({"path": "/x/MCS"})),
            result("b", "skipped"),
            result("c", "skipped"),
            result("d", "skipped"),
            result("a", "[Install]\nlanguage=en"),
        ];
        let grouped = group_tool_rounds(stored);
        assert_valid(&grouped);
        assert_eq!(grouped.len(), 3);
        assert_eq!(ids(&grouped[1], false), ["a", "b", "c", "d"]);
        assert_eq!(ids(&grouped[2], true), ["a", "b", "c", "d"]);
    }

    #[test]
    fn rows_written_in_one_instant_in_any_order_still_replay_validly() {
        // Whatever order a database hands back rows written together, only
        // answered calls survive and the shape is valid.
        let stored = vec![
            Message::user("go"),
            result("b", "skipped"),
            call("a", "t", json!({})),
            call("b", "t", json!({})),
            result("a", "done"),
        ];
        assert_valid(&group_tool_rounds(stored));
    }

    #[test]
    fn steps_taken_one_after_another_stay_separate_rounds() {
        let stored = vec![
            Message::user("go"),
            call("a", "t", json!({})),
            result("a", "1"),
            call("b", "t", json!({})),
            result("b", "2"),
            Message::assistant("done"),
        ];
        let grouped = group_tool_rounds(stored);
        assert_valid(&grouped);
        assert_eq!(grouped.len(), 6);
    }

    #[test]
    fn a_call_nobody_answered_and_an_answer_to_nothing_are_dropped() {
        let stored = vec![
            Message::user("go"),
            call("a", "t", json!({})),
            call("lonely", "t", json!({})),
            result("a", "1"),
            result("ghost", "x"),
            Message::assistant("ok"),
        ];
        let grouped = group_tool_rounds(stored);
        assert_valid(&grouped);
        assert_eq!(ids(&grouped[1], false), ["a"]);
    }

    #[test]
    fn text_between_steps_is_kept_in_place() {
        let stored = vec![
            Message::user("go"),
            Message::assistant("I'll read it."),
            call("a", "t", json!({})),
            result("a", "1"),
            Message::user("and the next one"),
        ];
        let grouped = group_tool_rounds(stored);
        assert_valid(&grouped);
        assert_eq!(grouped.len(), 5);
        assert_eq!(grouped[1].text_content(), "I'll read it.");
    }

    fn long_task(rounds: usize, result_chars: usize) -> Vec<Message> {
        let mut m = vec![
            Message::system("be helpful"),
            Message::user("migrate everything"),
        ];
        for i in 0..rounds {
            let id = format!("c{i}");
            m.push(call(
                &id,
                "machine_read_file",
                json!({"path": format!("/x/{i}")}),
            ));
            m.push(result(&id, &"x".repeat(result_chars)));
        }
        group_tool_rounds(m)
    }

    #[test]
    fn a_task_inside_the_budget_is_left_alone() {
        let task = long_task(3, 1_000);
        let before = size(&task);
        let (kept, done) = compact(task, 100_000);
        assert!(!done.changed());
        assert_eq!(size(&kept), before);
    }

    #[test]
    fn old_tool_output_becomes_a_note_and_the_newest_steps_stay_whole() {
        let task = long_task(30, 20_000);
        assert!(size(&task) > 500_000);
        let (kept, done) = compact(task, HISTORY_BUDGET_CHARS);
        assert!(done.results_replaced > 0);
        assert!(size(&kept) <= HISTORY_BUDGET_CHARS);
        assert_valid(&kept);
        // The question and the system prompt are untouched.
        assert_eq!(kept[0].text_content(), "be helpful");
        assert_eq!(kept[1].text_content(), "migrate everything");
        // The step in flight keeps its full result.
        let last = kept.last().unwrap();
        assert_eq!(size_of(last), 20_000);
    }

    #[test]
    fn when_notes_are_not_enough_the_oldest_steps_go_and_one_note_says_so() {
        let task = long_task(400, 380);
        assert!(size(&task) > 100_000);
        let (kept, done) = compact(task, 60_000);
        assert!(done.steps_dropped > 0);
        assert!(size(&kept) <= 60_000);
        assert_valid(&kept);
        assert_eq!(kept[1].text_content(), "migrate everything");
        let notes = kept
            .iter()
            .filter(|m| m.text_content().starts_with("[Earlier steps"))
            .count();
        assert_eq!(notes, 1);
    }

    #[test]
    fn an_old_file_the_model_wrote_is_cut_in_the_call_not_dropped_from_history() {
        let mut m = vec![Message::user("write it")];
        m.push(call(
            "w",
            "machine_write_file",
            json!({"path": "/x/a.csv", "content": "y".repeat(50_000)}),
        ));
        m.push(result("w", "ok"));
        for i in 0..4 {
            let id = format!("r{i}");
            m.push(call(&id, "machine_read_file", json!({"path": "/x"})));
            m.push(result(&id, "fine"));
        }
        let (kept, done) = compact(group_tool_rounds(m), 20_000);
        assert_eq!(done.arguments_cut, 1);
        assert_valid(&kept);
        let first_call = kept[1].tool_calls()[0];
        assert!(first_call.function.arguments["content"]
            .as_str()
            .unwrap()
            .contains("cut to save room"));
        assert_eq!(first_call.function.arguments["path"], "/x/a.csv");
    }

    #[test]
    fn multibyte_text_is_cut_on_a_character_boundary() {
        let mut v = json!({"content": "é".repeat(2_000)});
        assert!(cut_strings(&mut v));
        assert!(v["content"].as_str().unwrap().contains("cut to save room"));
    }

    #[test]
    fn an_assistant_turn_with_words_and_calls_keeps_its_words() {
        let mut mixed = Message::assistant("I'll read both.");
        for id in ["a", "b"] {
            mixed.content.push(ContentBlock::tool_call(ToolCall {
                id: id.into(),
                call_id: Some(id.into()),
                function: ToolFunction {
                    name: "t".into(),
                    arguments: json!({}),
                },
                signature: None,
                additional_params: None,
            }));
        }
        // The live loop answers each call in its own message.
        let live = vec![
            Message::user("go"),
            mixed,
            result("a", "1"),
            result("b", "2"),
        ];
        let grouped = group_tool_rounds(live);
        assert_valid(&grouped);
        assert_eq!(grouped[1].text_content(), "I'll read both.");
        assert_eq!(ids(&grouped[1], false), ["a", "b"]);
    }

    #[test]
    fn dropping_old_steps_from_a_live_transcript_never_orphans_a_result() {
        let mut live = vec![Message::user("go")];
        for i in 0..30 {
            let mut turn = Message::assistant("step");
            for j in 0..2 {
                turn.content.push(ContentBlock::tool_call(ToolCall {
                    id: format!("c{i}-{j}"),
                    call_id: Some(format!("c{i}-{j}")),
                    function: ToolFunction {
                        name: "t".into(),
                        arguments: json!({}),
                    },
                    signature: None,
                    additional_params: None,
                }));
            }
            live.push(turn);
            live.push(result(&format!("c{i}-0"), &"x".repeat(300)));
            live.push(result(&format!("c{i}-1"), &"x".repeat(300)));
        }
        let (kept, done) = compact(live, 3_000);
        assert!(done.steps_dropped > 0);
        assert_valid(&group_tool_rounds(kept));
    }
}
