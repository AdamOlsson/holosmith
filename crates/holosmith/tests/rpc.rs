//! pi's records become the transcript's frames — the mapping, replayed from committed recordings.
//!
//! The **fixtures** are real turns: the agent image (`pi-agent:local`, whose pi is `pins/pi.txt`) was run with the
//! operator's own provider credentials and one prompt, and every record it printed was committed verbatim. Replaying
//! them through `rpc::Mapping` shows the contract the transcript wrote for records no test wrote by hand — including
//! the ones the mapping must *decline* (the system prompt, the user's own message, pi's bookkeeping).
//!
//! **The mapping has no caller in this build.** A session's agent is pi on a terminal (ADR-0135, ADR-0137), so there
//! are no records to map and no turn to pump; what survives is the pure half — one record in, at most one frame out —
//! and the recordings that measure it. It is kept because it is the record of what the frames *were*, and because the
//! day a decision needs those frames again this is the code that produced them, measured, rather than a rewrite.
//!
//! Nothing here needs a daemon: the fixtures are committed.

use serde_json::{Value, json};

use holosmith::events::{MESSAGE_DELTA, MESSAGE_END, TOOL_END, TOOL_START, TURN_ERROR};
use holosmith::rpc::{Mapped, Mapping, ToolEnd};

/// The turn that answered with text and nothing else.
const TEXT: &str = include_str!("fixtures/pi-turn-text.jsonl");

/// The turn that thought before it answered.
const THINKING: &str = include_str!("fixtures/pi-turn-thinking.jsonl");

/// The turn that called a tool: pi's `toolcall_*` (the provider's streaming of the call) and
/// `tool_execution_*` (the call's run and its result), which is what maps and files.
const TOOL: &str = include_str!("fixtures/pi-turn-tool.jsonl");

/// The turn whose tool result carried an **image**: `read` on a four-pixel PNG, whose
/// `tool_execution_end.result.content` holds a text block and an `image` block with the picture in base64.
const IMAGE: &str = include_str!("fixtures/pi-turn-image.jsonl");

/// The turn a project-local extension asked a question in: one `select` dialog, which pi blocks on
/// until the client answers, and one `notify` afterwards whose text records what the dialog returned.
const EXTENSION_UI: &str = include_str!("fixtures/pi-turn-extension-ui.jsonl");

/// One frame, as the mapping produced it.
#[derive(Debug, Clone)]
struct Frame {
    kind: String,
    payload: Value,
}

/// The fixture's records, parsed the way the reader hands them over.
fn records(fixture: &str) -> Vec<Value> {
    fixture
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).expect("every fixture line is JSON"))
        .collect()
}

/// Every frame `fixture` maps to, and what the mapping declined.
fn mapped(fixture: &str) -> (Vec<Frame>, Vec<bool>, u64, u64) {
    let mut mapping = Mapping::new("0123456789abcdef");
    let mut frames = Vec::new();
    let mut settled = Vec::new();
    for record in records(fixture) {
        match mapping.map(&record) {
            Mapped::Frame { kind, payload } => frames.push(Frame {
                kind: kind.to_string(),
                payload: serde_json::from_str(&payload).expect("a frame's payload is JSON"),
            }),
            Mapped::Settled { aborted } => settled.push(aborted),
            // A tool's result is a frame whose whole output belongs in a file. With no data root there is
            // none, so the frame is the previewed shape — the served path stores first (see the pump tests).
            mapped => {
                if let Some((kind, payload)) = mapped.into_frame() {
                    frames.push(Frame {
                        kind: kind.to_string(),
                        payload: serde_json::from_str(&payload).expect("a frame's payload is JSON"),
                    });
                }
            }
        }
    }
    (frames, settled, mapping.skipped(), mapping.unknown())
}

/// Print the frames a fixture maps to, one line each.
///
/// Written to stderr, so a normal `cargo test` captures it and `-- --nocapture` shows it: the demo's "a real
/// turn, in order, with no duplication" is this output, produced by the assertions' own code path.
fn print_frames(label: &str, frames: &[Frame]) {
    eprintln!("frame {label}: {} frames", frames.len());
    for frame in frames {
        match frame.payload.get("text") {
            Some(text) => eprintln!(
                "frame {} kind={} text={:?}",
                frame.kind, frame.payload["kind"], text
            ),
            None => eprintln!("frame {} {}", frame.kind, frame.payload),
        }
    }
}

/// The frames of one kind, in order.
fn of_kind<'a>(frames: &'a [Frame], kind: &str) -> Vec<&'a Frame> {
    frames.iter().filter(|frame| frame.kind == kind).collect()
}

/// The text of one delta kind, concatenated in order: what the transcript's block will hold.
fn text_of(frames: &[Frame], kind: &str) -> String {
    of_kind(frames, MESSAGE_DELTA)
        .into_iter()
        .filter(|frame| frame.payload["kind"] == kind)
        .map(|frame| {
            frame.payload["text"]
                .as_str()
                .expect("a delta's text")
                .to_string()
        })
        .collect()
}

#[test]
fn the_recorded_text_turn_becomes_the_contracts_frames_in_order() {
    let (frames, settled, skipped, unknown) = mapped(TEXT);
    print_frames("text", &frames);
    let kinds: Vec<&str> = frames.iter().map(|frame| frame.kind.as_str()).collect();
    assert_eq!(
        kinds,
        [MESSAGE_DELTA, MESSAGE_END],
        "one text block and its end: the turn's boundary pair is `pump`'s, because the contract's turn is the \
         prompt and pi's `turn_start`/`turn_end` are per assistant response: {kinds:?}"
    );
    assert_eq!(settled, vec![false], "the agent settled, and did not abort");
    assert_eq!(
        (skipped, unknown),
        (7, 0),
        "pi's system prompt, its user message, its boundaries, its prompt's `response` and its bookkeeping: \
         seven documented records this contract has no frame for, and no record type this build has never seen"
    );

    assert_eq!(text_of(&frames, "text"), "hello world");
    assert_eq!(text_of(&frames, "thinking"), "");

    let end = of_kind(&frames, MESSAGE_END)[0];
    assert_eq!(
        end.payload["message_id"], frames[0].payload["message_id"],
        "the message's deltas and its end share the id the mapping minted"
    );
    assert_eq!(
        end.payload["usage"],
        json!({"in": 1631, "out": 4}),
        "991 prompt tokens plus 640 the provider served from its cache: what the message cost, which \
         is what the budget counts (ADR-0042)"
    );
    assert_eq!(end.payload["stop_reason"], "stop");
    assert_eq!(
        end.payload["tool_calls"],
        json!([]),
        "this turn called no tool"
    );
}

#[test]
fn the_recorded_thinking_turn_streams_thinking_before_text() {
    let (frames, settled, _, unknown) = mapped(THINKING);
    print_frames("thinking", &frames);
    assert_eq!(settled, vec![false]);
    assert_eq!(unknown, 0, "pi's thinking records are documented ones");

    let delta_kinds: Vec<&str> = of_kind(&frames, MESSAGE_DELTA)
        .into_iter()
        .map(|frame| frame.payload["kind"].as_str().expect("a delta's kind"))
        .collect();
    assert_eq!(
        delta_kinds,
        ["thinking", "thinking", "text"],
        "pi thought twice and then answered: {delta_kinds:?}"
    );
    assert!(
        !text_of(&frames, "thinking").is_empty(),
        "the thinking block has the text pi streamed"
    );
    assert!(!text_of(&frames, "text").is_empty());

    let end = of_kind(&frames, MESSAGE_END)[0];
    assert_eq!(end.payload["usage"], json!({"in": 1492, "out": 10}));
    let ids: Vec<&Value> = of_kind(&frames, MESSAGE_DELTA)
        .into_iter()
        .map(|frame| &frame.payload["message_id"])
        .collect();
    assert!(
        ids.iter().all(|id| **id == end.payload["message_id"]),
        "one message, one id: {ids:?}"
    );
}

#[test]
fn every_usage_the_fixtures_report_adds_up_to_pis_own_total() {
    // The arithmetic in `usage()` — a prompt's cached part is part of what it cost — is asserted by pi's own
    // `totalTokens` on every record of every committed turn, rather than by a constant this test could get
    // wrong in the same way the code did. A provider that starts reporting `reasoning` outside `output`, or a
    // cache counter that moves into `input`, fails here and says so.
    let mut checked = 0;
    for (name, fixture) in [("text", TEXT), ("thinking", THINKING), ("tool", TOOL)] {
        for record in records(fixture) {
            if record.get("type").and_then(Value::as_str) != Some("message_end") {
                continue;
            }
            let message = &record["message"];
            let Some(counts) = message.get("usage") else {
                continue;
            };
            let Some(total) = counts.get("totalTokens").and_then(Value::as_u64) else {
                continue;
            };
            let (frames, _, _, _) = mapped(&json!(record).to_string());
            let end = frames
                .iter()
                .find(|frame| frame.kind == MESSAGE_END)
                .unwrap_or_else(|| panic!("{name}: a usage record mapped to no message.end"));
            let counts = &end.payload["usage"];
            let sum = counts["in"].as_u64().expect("in") + counts["out"].as_u64().expect("out");
            assert_eq!(
                sum, total,
                "{name}: the frame's two counts do not add up to pi's totalTokens: {counts} vs {total}"
            );
            checked += 1;
        }
    }
    assert_eq!(
        checked, 4,
        "the fixtures hold four reported usages to check"
    );
}

#[test]
fn a_fixture_whose_records_drifted_fails_this_guard() {
    // The guard that makes the two replays above meaningful, and the one thing they cannot assert: *which*
    // records the fixtures hold. A refresh that dropped pi's system prompt — or that stopped recording the
    // thinking blocks — would leave every mapping assertion above green, because a frame cannot be missing for a
    // record that is not there. So the record types are counted per fixture.
    let multiset = |fixture: &str| {
        let mut counts: Vec<(String, usize)> = Vec::new();
        for record in records(fixture) {
            let kind = record
                .get("type")
                .and_then(Value::as_str)
                .expect("every fixture record names its type");
            match counts.iter_mut().find(|(seen, _)| seen == kind) {
                Some((_, count)) => *count += 1,
                None => counts.push((kind.to_string(), 1)),
            }
        }
        counts
    };
    let expect = |pairs: &[(&str, usize)]| -> Vec<(String, usize)> {
        pairs
            .iter()
            .map(|(kind, count)| (kind.to_string(), *count))
            .collect()
    };
    assert_eq!(
        multiset(TEXT),
        expect(&[
            ("response", 1),
            ("agent_start", 1),
            ("turn_start", 1),
            ("message_start", 3),
            ("message_end", 3),
            ("message_update", 3),
            ("turn_end", 1),
            ("agent_end", 1),
            ("agent_settled", 1),
        ]),
        "the text fixture is a real turn's records, verbatim"
    );
    assert_eq!(
        multiset(THINKING),
        expect(&[
            ("response", 1),
            ("agent_start", 1),
            ("turn_start", 1),
            ("message_start", 3),
            ("message_end", 3),
            ("message_update", 7),
            ("turn_end", 1),
            ("agent_end", 1),
            ("agent_settled", 1),
        ]),
        "the thinking fixture is the same turn shape with a thinking block, and it is the only fixture that \
         exercises that arm"
    );
    assert_eq!(
        multiset(TOOL),
        expect(&[
            ("response", 1),
            ("agent_start", 1),
            // Two assistant responses around one tool call: pi's own boundaries are per response, and this is
            // the fixture that proves the contract's turn is not theirs.
            ("turn_start", 2),
            ("message_start", 5),
            ("message_end", 5),
            ("message_update", 47),
            ("tool_execution_start", 1),
            ("tool_execution_update", 2),
            ("tool_execution_end", 1),
            // The second response's boundary ends after its text, which is why it appears here.
            ("turn_end", 2),
            ("agent_end", 1),
            ("agent_settled", 1),
        ]),
        "the tool fixture is a real turn's records, verbatim: a call's streamed arguments, its run, its result \
         and the answer that repeated what it printed"
    );
    assert_eq!(
        multiset(IMAGE),
        expect(&[
            ("response", 1),
            ("agent_start", 1),
            // Two assistant responses around the call, as in the tool fixture.
            ("turn_start", 2),
            ("message_start", 5),
            ("message_end", 5),
            ("message_update", 23),
            ("tool_execution_start", 1),
            ("tool_execution_end", 1),
            ("turn_end", 2),
            ("agent_end", 1),
            ("agent_settled", 1),
        ]),
        "the image fixture is a real turn's records, verbatim: a call whose result held a text block and an \
         image block, and the answer that described the picture"
    );
    assert_eq!(
        multiset(EXTENSION_UI),
        expect(&[
            ("response", 1),
            ("agent_start", 1),
            // The two requests are the point of the fixture: one dialog (which blocks) and one notify (which
            // does not), so a refresh that dropped either would leave one of the two arms unexercised.
            ("extension_ui_request", 2),
            ("turn_start", 1),
            ("message_start", 3),
            ("message_end", 3),
            ("message_update", 3),
            ("turn_end", 1),
            ("agent_end", 1),
            ("agent_settled", 1),
        ]),
        "the extension fixture is a real turn's records, verbatim: a project-local extension's `select` dialog \
         before the turn, the `notify` that recorded the cancel, and the answer it did not wait for"
    );
}

#[test]
fn the_recorded_tool_turn_becomes_a_start_a_delta_run_an_end_and_one_tool_pair() {
    // The third arm adds, and the shape it must have: **one** `tool.start`/`tool.end` pair for one
    // call, even though pi printed both the provider's `toolcall_*` stream and the execution's records. The
    // call's id is the same in both, so mapping both would open two blocks for one call (ADR-0041).
    let (frames, settled, skipped, unknown) = mapped(TOOL);
    print_frames("tool", &frames);
    assert_eq!(settled, vec![false]);
    assert_eq!(unknown, 0, "every record in this turn is one pi documents");

    let kinds: Vec<&str> = frames.iter().map(|frame| frame.kind.as_str()).collect();
    assert_eq!(
        kinds,
        [
            MESSAGE_END,
            TOOL_START,
            TOOL_END,
            MESSAGE_DELTA,
            MESSAGE_DELTA,
            MESSAGE_DELTA,
            MESSAGE_DELTA,
            MESSAGE_END
        ],
        "the first answer asked for a tool, the call ran, then the answer repeated what it printed: {kinds:?}"
    );

    // The call itself: the name and a summary of the arguments, from the execution's own record.
    let start = of_kind(&frames, TOOL_START)[0];
    assert_eq!(start.payload["tool_id"], "call_00_9hlt8we6459oa420spsp3mju");
    assert_eq!(start.payload["name"], "bash");
    let arguments = start.payload["arguments"].as_str().expect("arguments");
    assert!(
        arguments.contains("hello from the tool"),
        "the arguments summary carries the command: {arguments}"
    );

    // Its result: the output, the tool's own verdict and pi's duration.
    let end = of_kind(&frames, TOOL_END)[0];
    assert_eq!(end.payload["tool_id"], start.payload["tool_id"]);
    assert_eq!(end.payload["name"], "bash");
    assert_eq!(end.payload["output"], "hello from the tool\n");
    assert_eq!(end.payload["status"], "ok");
    assert!(
        end.payload["duration_ms"].as_u64().is_some(),
        "pi measured the tool: {}",
        end.payload["duration_ms"]
    );
    assert!(
        end.payload.get("output_ref").is_none(),
        "a replay with no data root stores nothing, so it names no reference: {}",
        end.payload
    );
    // A turn with a tool call declines more records than a plain one — pi's streamed call arguments and the
    // tool's partial results — and the count is the drift guard's business, not this test's.
    assert!(skipped > 0);
}

/// Every tool call `fixture` finishes, as the mapping hands them over — the whole record, which is what the
/// pump stores. The frames a direct replay can build are `mapped`'s; the images are the part that only the
/// store-less half sees, because a frame with no store names no file.
fn tool_ends(fixture: &str) -> Vec<ToolEnd> {
    let mut mapping = Mapping::new("0123456789abcdef");
    records(fixture)
        .into_iter()
        .filter_map(|record| match mapping.map(&record) {
            Mapped::Tool(result) => Some(result),
            _ => None,
        })
        .collect()
}

#[test]
fn the_recorded_image_turn_names_the_picture_and_the_text_still_says_what_it_was() {
    // V8's first case, from a real turn: `read` on a four-pixel PNG, whose result is a text block and an
    // `image` block. The mapping must see the image (the pump is what stores it, below) and the text must keep
    // a trace of it, so a transcript with no store still says something was there.
    let ends = tool_ends(IMAGE);
    assert_eq!(ends.len(), 1, "one call finished in this turn");
    let end = &ends[0];
    assert_eq!(end.name, "read");
    assert_eq!(
        end.images.len(),
        1,
        "the result carried one image block: {:?}",
        end.images
    );
    let picture = &end.images[0];
    assert_eq!(picture.mime, "image/png");
    assert_eq!(
        picture.index, 1,
        "the block's own index in `result.content`: the text block is 0"
    );
    assert!(
        picture.data.len() > 80,
        "the base64 body is the picture, not a placeholder: {} characters",
        picture.data.len()
    );
    assert_eq!(
        end.output, "Read image file [image/png][image]",
        "the text keeps the tool's own sentence and a bracket for the block it cannot print"
    );

    // And the replay's frame, which has no store to name a file with: no `images` key rather than a reference to
    // nothing. The pump's version of this frame is asserted below.
    let (frames, settled, skipped, unknown) = mapped(IMAGE);
    print_frames("image", &frames);
    assert_eq!(settled, vec![false]);
    assert_eq!(unknown, 0, "every record in this turn is one pi documents");
    let end = of_kind(&frames, TOOL_END)[0];
    assert_eq!(end.payload["name"], "read");
    assert!(
        end.payload.get("images").is_none(),
        "a frame built without a store must not claim a file: {}",
        end.payload
    );
    assert!(
        skipped > 0,
        "the turn declined some of pi's bookkeeping, and that is the design"
    );
}

#[test]
fn the_recorded_extension_turn_cancels_the_dialog_and_says_which_one_asked() {
    // V8's third case, from a real turn: a project-local extension calls `ctx.ui.select`, which in RPC mode
    // emits an `extension_ui_request` and **blocks the run** until the client answers. The mapping's answer is a
    // cancel, and the frame it leaves is what makes an extension's odd behaviour explicable.
    let (frames, settled, skipped, unknown) = mapped(EXTENSION_UI);
    print_frames("extension ui", &frames);
    assert_eq!(settled, vec![false], "the turn settled: nothing hangs");
    assert_eq!(unknown, 0, "both requests are ones pi documents");
    let errors = of_kind(&frames, TURN_ERROR);
    assert_eq!(
        errors.len(),
        1,
        "one dialog, one frame — the notify asks for nothing and answers nothing"
    );
    let frame = errors[0];
    assert_eq!(frame.payload["method"], "select");
    let reason = frame.payload["reason"].as_str().expect("a reason");
    assert!(
        reason.contains("select") && reason.contains("cancelled"),
        "the sentence names the method and what was done: {reason}"
    );
    assert_eq!(
        frame.payload.as_object().expect("an object").len(),
        2,
        "two keys, and no message id: it is not a transcript block of a message"
    );
    // Declined: the fixture's `response`, `agent_start`, the notify, pi's own two boundaries, `agent_end`, and
    // the two ends of the assistant's text block. Nothing of an unknown type — which is the difference between
    // "documented with no frame" and "a release grew something this build has never seen".
    assert_eq!(
        skipped, 8,
        "the documented records with no frame, counted once each"
    );

    // The fixture also carries the proof that the cancel *reached* the extension: pi's `notify`, emitted after
    // the dialog returned, says what the dialog answered. A build that answered nothing would not have this
    // line at all — it would be sitting in `select`.
    let notify = records(EXTENSION_UI)
        .into_iter()
        .find(|record| record.get("method").and_then(Value::as_str) == Some("notify"))
        .expect("the fixture's notify");
    let message = notify["message"].as_str().expect("a message");
    assert!(
        message.contains("cancelled"),
        "the extension's own words about what it got: {message}"
    );
}
