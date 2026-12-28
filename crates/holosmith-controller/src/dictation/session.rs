//! Pure dictation stream policy: VAD segment intake, partial scheduling, serialized inference and final assembly.
//!
//! The session owns no sockets, clocks, database or logging. Every input returns an ordered list of effects for the
//! thin driver to execute. Every transcript string crosses the core sanitizer before it can enter a server frame.

use std::collections::VecDeque;
use std::fmt;

use holosmith_core::dictation::sanitize;

use super::vad::{FIRST_PARTIAL_SPEECH_FRAMES, PARTIAL_INTERVAL_FRAMES, Segment, Vad};
use super::{
    CLOSE_CODE_ERROR, CLOSE_CODE_NORMAL, CLOSE_REASON_FAILED, CLOSE_REASON_IDLE_TIMEOUT,
    CLOSE_REASON_MAX_HOLD, CLOSE_REASON_STOPPED, CLOSE_REASON_UNAVAILABLE, DictationError,
    DictationServerFrame, ERROR_FAILED, ERROR_IDLE_TIMEOUT, ERROR_UNAVAILABLE,
};

/// What an in-flight inference request is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InferKind {
    Partial,
    Final,
}

/// One effect the driver executes in order.
#[derive(Clone, PartialEq, Eq)]
pub enum Effect {
    Frame(DictationServerFrame),
    Infer {
        id: u64,
        segment_id: u64,
        kind: InferKind,
        pcm: Vec<u8>,
    },
    Close {
        code: u16,
        reason: &'static str,
    },
}

impl fmt::Debug for Effect {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Frame(frame) => {
                let (kind, len) = match frame {
                    DictationServerFrame::Partial(text) => ("Partial", text.len()),
                    DictationServerFrame::Final(text) => ("Final", text.len()),
                    DictationServerFrame::Error(text) => ("Error", text.len()),
                };
                write!(formatter, "Frame({kind}, {len} bytes)")
            }
            Self::Infer {
                id,
                segment_id,
                kind,
                pcm,
            } => formatter
                .debug_struct("Infer")
                .field("id", id)
                .field("segment_id", segment_id)
                .field("kind", kind)
                .field("pcm_bytes", &pcm.len())
                .finish(),
            Self::Close { code, reason } => formatter
                .debug_struct("Close")
                .field("code", code)
                .field("reason", reason)
                .finish(),
        }
    }
}

/// Why a hold stopped normally.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopReason {
    ClientStop,
    MaxHold,
}

impl StopReason {
    pub fn close_reason(self) -> &'static str {
        match self {
            Self::ClientStop => CLOSE_REASON_STOPPED,
            Self::MaxHold => CLOSE_REASON_MAX_HOLD,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Listening,
    Stopping(StopReason),
    Closed,
}

#[derive(Clone, Copy)]
struct InFlight {
    id: u64,
    segment_id: u64,
    kind: InferKind,
}

/// One hold's pure streaming state machine.
pub struct Session {
    vad: Vad,
    next_infer_id: u64,
    queue: VecDeque<Segment>,
    in_flight: Option<InFlight>,
    committed: Vec<String>,
    current_partial: Option<String>,
    last_sent_draft: String,
    last_partial_frames: Option<u32>,
    partial_segment: Option<u64>,
    tracked_active: Option<u64>,
    phase: Phase,
}

impl Session {
    pub fn new() -> Self {
        Self {
            vad: Vad::new(),
            next_infer_id: 0,
            queue: VecDeque::new(),
            in_flight: None,
            committed: Vec::new(),
            current_partial: None,
            last_sent_draft: String::new(),
            last_partial_frames: None,
            partial_segment: None,
            tracked_active: None,
            phase: Phase::Listening,
        }
    }

    pub fn listening(&self) -> bool {
        self.phase == Phase::Listening
    }

    pub fn on_bytes(&mut self, bytes: &[u8]) -> Vec<Effect> {
        let mut effects = Vec::new();
        if self.phase != Phase::Listening {
            return effects;
        }
        let closed = self.vad.push(bytes);
        for segment in closed {
            self.queue.push_back(segment);
        }
        if let Some(active) = self.vad.active()
            && self.tracked_active != Some(active.id)
        {
            self.tracked_active = Some(active.id);
            self.partial_segment = Some(active.id);
            self.last_partial_frames = None;
            self.current_partial = None;
        }
        self.advance(&mut effects);
        effects
    }

    pub fn on_stop(&mut self) -> Vec<Effect> {
        self.stop(StopReason::ClientStop)
    }

    pub fn on_max_hold(&mut self) -> Vec<Effect> {
        self.stop(StopReason::MaxHold)
    }

    fn stop(&mut self, reason: StopReason) -> Vec<Effect> {
        let mut effects = Vec::new();
        if self.phase != Phase::Listening {
            return effects;
        }
        self.phase = Phase::Stopping(reason);
        if let Some(segment) = self.vad.finish() {
            self.queue.push_back(segment);
        }
        self.advance(&mut effects);
        effects
    }

    pub fn on_inference(&mut self, id: u64, result: Result<String, DictationError>) -> Vec<Effect> {
        let mut effects = Vec::new();
        if self.phase == Phase::Closed {
            return effects;
        }
        let Some(in_flight) = self.in_flight else {
            return effects;
        };
        if in_flight.id != id {
            return effects;
        }
        self.in_flight = None;
        match result {
            Err(error) => {
                let (token, reason) = match error {
                    DictationError::Unavailable => (ERROR_UNAVAILABLE, CLOSE_REASON_UNAVAILABLE),
                    DictationError::Failed => (ERROR_FAILED, CLOSE_REASON_FAILED),
                };
                effects.push(Effect::Frame(DictationServerFrame::Error(
                    token.to_string(),
                )));
                effects.push(Effect::Close {
                    code: CLOSE_CODE_ERROR,
                    reason,
                });
                self.phase = Phase::Closed;
                self.clear();
                return effects;
            }
            Ok(raw) => {
                let text = sanitize(&raw);
                match in_flight.kind {
                    InferKind::Partial => {
                        let still_same_active = self.phase == Phase::Listening
                            && self
                                .vad
                                .active()
                                .is_some_and(|active| active.id == in_flight.segment_id);
                        if still_same_active {
                            self.current_partial = Some(text);
                            self.partial_segment = Some(in_flight.segment_id);
                            self.emit_draft_if_changed(&mut effects);
                        }
                    }
                    InferKind::Final => {
                        if !text.is_empty() {
                            self.committed.push(text);
                        }
                        if self.partial_segment == Some(in_flight.segment_id) {
                            self.current_partial = None;
                            self.partial_segment = None;
                        }
                        if self.phase == Phase::Listening {
                            self.emit_draft_if_changed(&mut effects);
                        }
                    }
                }
            }
        }
        self.advance(&mut effects);
        effects
    }

    pub fn on_cancel(&mut self) -> Vec<Effect> {
        self.phase = Phase::Closed;
        self.clear();
        Vec::new()
    }

    pub fn on_idle_timeout(&mut self) -> Vec<Effect> {
        let mut effects = Vec::new();
        if self.phase != Phase::Listening {
            return effects;
        }
        self.phase = Phase::Closed;
        effects.push(Effect::Frame(DictationServerFrame::Error(
            ERROR_IDLE_TIMEOUT.to_string(),
        )));
        effects.push(Effect::Close {
            code: CLOSE_CODE_ERROR,
            reason: CLOSE_REASON_IDLE_TIMEOUT,
        });
        self.clear();
        effects
    }

    fn advance(&mut self, effects: &mut Vec<Effect>) {
        match self.phase {
            Phase::Closed => {}
            Phase::Stopping(reason) => {
                if self.in_flight.is_some() {
                    return;
                }
                if let Some(segment) = self.queue.pop_front() {
                    self.emit_final_infer(segment, effects);
                    return;
                }
                let final_text = self.assemble_final();
                effects.push(Effect::Frame(DictationServerFrame::Final(final_text)));
                effects.push(Effect::Close {
                    code: CLOSE_CODE_NORMAL,
                    reason: reason.close_reason(),
                });
                self.phase = Phase::Closed;
                self.clear();
            }
            Phase::Listening => {
                if self.in_flight.is_some() {
                    return;
                }
                if let Some(segment) = self.queue.pop_front() {
                    self.emit_final_infer(segment, effects);
                    return;
                }
                let Some(active) = self.vad.active() else {
                    return;
                };
                let due = match self.last_partial_frames {
                    None => active.speech_frames >= FIRST_PARTIAL_SPEECH_FRAMES,
                    Some(last) => {
                        active.frames >= last.saturating_add(PARTIAL_INTERVAL_FRAMES)
                            && active.frames > last
                    }
                };
                if !due {
                    return;
                }
                let id = self.next_infer_id;
                self.next_infer_id += 1;
                let segment_id = active.id;
                let pcm = active.pcm.to_vec();
                let frames = active.frames;
                self.last_partial_frames = Some(frames);
                self.partial_segment = Some(segment_id);
                self.in_flight = Some(InFlight {
                    id,
                    segment_id,
                    kind: InferKind::Partial,
                });
                effects.push(Effect::Infer {
                    id,
                    segment_id,
                    kind: InferKind::Partial,
                    pcm,
                });
            }
        }
    }

    fn emit_final_infer(&mut self, segment: Segment, effects: &mut Vec<Effect>) {
        let id = self.next_infer_id;
        self.next_infer_id += 1;
        let segment_id = segment.id;
        self.in_flight = Some(InFlight {
            id,
            segment_id,
            kind: InferKind::Final,
        });
        effects.push(Effect::Infer {
            id,
            segment_id,
            kind: InferKind::Final,
            pcm: segment.pcm,
        });
    }

    fn emit_draft_if_changed(&mut self, effects: &mut Vec<Effect>) {
        let draft = self.draft();
        if !draft.is_empty() && draft != self.last_sent_draft {
            self.last_sent_draft = draft.clone();
            effects.push(Effect::Frame(DictationServerFrame::Partial(draft)));
        }
    }

    fn draft(&self) -> String {
        let mut joined = self.committed.join(" ");
        if let Some(partial) = &self.current_partial
            && !partial.is_empty()
        {
            if !joined.is_empty() {
                joined.push(' ');
            }
            joined.push_str(partial);
        }
        sanitize(&joined)
    }

    fn assemble_final(&self) -> String {
        sanitize(&self.committed.join(" "))
    }

    fn clear(&mut self) {
        self.vad = Vad::new();
        self.queue.clear();
        self.in_flight = None;
        self.committed.clear();
        self.current_partial = None;
        self.last_sent_draft.clear();
        self.last_partial_frames = None;
        self.partial_segment = None;
        self.tracked_active = None;
    }
}

impl Default for Session {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for Session {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Session")
            .field("phase", &self.phase)
            .field("queued_segments", &self.queue.len())
            .field("in_flight", &self.in_flight.is_some())
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dictation::vad::{FRAME_BYTES, HARD_CUT_FRAMES, SILENCE_GAP_FRAMES};
    use holosmith_core::dictation::SAMPLE_RATE_HZ;

    fn tone(amplitude: i16, count: usize) -> Vec<u8> {
        let mut frame = [0u8; FRAME_BYTES];
        for sample in frame.as_chunks_mut::<2>().0 {
            sample.copy_from_slice(&amplitude.to_le_bytes());
        }
        let mut out = Vec::with_capacity(count * FRAME_BYTES);
        for _ in 0..count {
            out.extend_from_slice(&frame);
        }
        out
    }

    fn speech(count: usize) -> Vec<u8> {
        tone(1000, count)
    }

    fn silence(count: usize) -> Vec<u8> {
        vec![0u8; count * FRAME_BYTES]
    }

    fn infer_parts(effects: &[Effect]) -> Vec<(u64, u64, InferKind, usize)> {
        effects
            .iter()
            .filter_map(|effect| match effect {
                Effect::Infer {
                    id,
                    segment_id,
                    kind,
                    pcm,
                } => Some((*id, *segment_id, *kind, pcm.len())),
                _ => None,
            })
            .collect()
    }

    fn infer_ids(effects: &[Effect]) -> Vec<u64> {
        effect_infers(effects)
            .into_iter()
            .map(|infer| infer.0)
            .collect()
    }

    fn effect_infers(effects: &[Effect]) -> Vec<(u64, InferKind)> {
        effects
            .iter()
            .filter_map(|effect| match effect {
                Effect::Infer { id, kind, .. } => Some((*id, *kind)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn quiet_speech_reaches_first_partial_and_final() {
        let mut session = Session::new();
        assert!(session.on_bytes(&tone(200, 59)).is_empty());
        let effects = session.on_bytes(&tone(200, 1));
        assert_eq!(
            infer_parts(&effects),
            vec![(0, 0, InferKind::Partial, 60 * FRAME_BYTES)]
        );
        let effects = session.on_inference(0, Ok("quiet".to_string()));
        assert_eq!(
            effects,
            vec![Effect::Frame(DictationServerFrame::Partial(
                "quiet".to_string()
            ))]
        );
        let effects = session.on_stop();
        assert_eq!(
            infer_parts(&effects),
            vec![(1, 0, InferKind::Final, 60 * FRAME_BYTES)]
        );
        let effects = session.on_inference(1, Ok("quiet".to_string()));
        assert_eq!(
            effects,
            vec![
                Effect::Frame(DictationServerFrame::Final("quiet".to_string())),
                Effect::Close {
                    code: CLOSE_CODE_NORMAL,
                    reason: CLOSE_REASON_STOPPED,
                },
            ]
        );
    }

    #[test]
    fn idle_timeout_closes_listening_with_error_frame_and_reason() {
        let mut session = Session::new();
        assert_eq!(infer_ids(&session.on_bytes(&speech(60))), vec![0]);
        let effects = session.on_idle_timeout();
        assert_eq!(
            effects,
            vec![
                Effect::Frame(DictationServerFrame::Error(ERROR_IDLE_TIMEOUT.to_string())),
                Effect::Close {
                    code: CLOSE_CODE_ERROR,
                    reason: CLOSE_REASON_IDLE_TIMEOUT,
                },
            ]
        );
        assert!(!session.listening());
        assert!(session.on_idle_timeout().is_empty());
        assert!(session.on_bytes(&speech(60)).is_empty());
        assert!(session.on_inference(0, Ok("late".to_string())).is_empty());
        assert!(session.on_inference(1, Ok("late".to_string())).is_empty());
        assert!(session.on_stop().is_empty());
        assert!(session.on_max_hold().is_empty());
    }

    #[test]
    fn idle_timeout_is_ignored_outside_listening() {
        let mut stopping = Session::new();
        assert_eq!(infer_ids(&stopping.on_bytes(&speech(60))), vec![0]);
        assert!(
            !stopping
                .on_stop()
                .iter()
                .any(|effect| matches!(effect, Effect::Close { .. }))
        );
        assert!(stopping.on_idle_timeout().is_empty());
        let mut closed = Session::new();
        closed.on_cancel();
        assert!(closed.on_idle_timeout().is_empty());
    }

    #[test]
    fn first_partial_waits_for_six_hundred_ms_of_speech() {
        let mut session = Session::new();
        assert!(session.on_bytes(&speech(59)).is_empty());
        let effects = session.on_bytes(&speech(1));
        assert_eq!(
            infer_parts(&effects),
            vec![(0, 0, InferKind::Partial, 60 * FRAME_BYTES)]
        );
        assert_eq!(effects.len(), 1);
        assert!(session.listening());
    }

    #[test]
    fn no_partial_for_silence_only_or_discarded_short_burst() {
        let mut session = Session::new();
        assert!(session.on_bytes(&silence(50)).is_empty());
        let mut input = speech(10);
        input.extend_from_slice(&silence(40));
        assert!(session.on_bytes(&input).is_empty());
        assert!(session.on_inference(0, Ok("".to_string())).is_empty());
    }

    #[test]
    fn subsequent_partial_needs_one_second_of_new_audio_and_no_catchup_burst() {
        let mut session = Session::new();
        let effects = session.on_bytes(&speech(60));
        assert_eq!(infer_ids(&effects), vec![0]);
        // While 0 is in flight, crossing the next threshold emits no second infer.
        let more = session.on_bytes(&speech(300));
        assert!(infer_ids(&more).is_empty());
        // Completion emits the partial draft, then at most one new partial with latest PCM.
        let effects = session.on_inference(0, Ok("first".to_string()));
        assert_eq!(
            effects[0],
            Effect::Frame(DictationServerFrame::Partial("first".to_string()))
        );
        assert_eq!(
            infer_parts(&effects[1..]),
            vec![(1, 0, InferKind::Partial, 360 * FRAME_BYTES)]
        );
    }

    #[test]
    fn partial_completion_with_no_new_audio_emits_no_extra_infer() {
        let mut session = Session::new();
        assert_eq!(infer_ids(&session.on_bytes(&speech(60))), vec![0]);
        let effects = session.on_inference(0, Ok("draft".to_string()));
        assert_eq!(
            effects,
            vec![Effect::Frame(DictationServerFrame::Partial(
                "draft".to_string()
            ))]
        );
        assert!(infer_ids(&effects).is_empty());
        assert!(session.on_bytes(&[]).is_empty());
    }

    #[test]
    fn segment_close_stale_partial_is_discarded_and_final_runs_after_partial() {
        let mut session = Session::new();
        let effects = session.on_bytes(&speech(60));
        assert_eq!(infer_ids(&effects), vec![0]);
        // Close the segment on silence while partial 0 is still in flight.
        let mut input = speech(10);
        input.extend_from_slice(&silence(SILENCE_GAP_FRAMES as usize));
        let effects = session.on_bytes(&input);
        assert!(infer_ids(&effects).is_empty());
        // Stale partial result is dropped and the queued final starts.
        let effects = session.on_inference(0, Ok("stale".to_string()));
        assert_eq!(
            infer_parts(&effects),
            vec![(
                1,
                0,
                InferKind::Final,
                (60 + 10 + SILENCE_GAP_FRAMES as usize) * FRAME_BYTES
            )]
        );
        assert!(
            !effects
                .iter()
                .any(|effect| matches!(effect, Effect::Frame(DictationServerFrame::Partial(_))))
        );
        // Final commits and becomes the draft while listening.
        let effects = session.on_inference(1, Ok("whole".to_string()));
        assert_eq!(
            effects,
            vec![Effect::Frame(DictationServerFrame::Partial(
                "whole".to_string()
            ))]
        );
    }

    #[test]
    fn stop_with_no_speech_sends_empty_final_once_and_normal_close() {
        let mut session = Session::new();
        let effects = session.on_stop();
        assert_eq!(
            effects,
            vec![
                Effect::Frame(DictationServerFrame::Final(String::new())),
                Effect::Close {
                    code: CLOSE_CODE_NORMAL,
                    reason: CLOSE_REASON_STOPPED,
                },
            ]
        );
        assert!(!session.listening());
        // Stop repeated, max hold and late audio are ignored.
        assert!(session.on_stop().is_empty());
        assert!(session.on_max_hold().is_empty());
        assert!(session.on_bytes(&speech(60)).is_empty());
    }

    #[test]
    fn stop_finalizes_trailing_short_speech_and_joins_multiple_segments_in_order() {
        let mut session = Session::new();
        // First segment auto-closes at 200 ms speech + 350 ms silence.
        let mut input = speech(20);
        input.extend_from_slice(&silence(SILENCE_GAP_FRAMES as usize));
        let effects = session.on_bytes(&input);
        assert_eq!(infer_ids(&effects), vec![0]);
        let effects = session.on_inference(0, Ok("first\npart".to_string()));
        assert_eq!(
            effects,
            vec![Effect::Frame(DictationServerFrame::Partial(
                "first part".to_string()
            ))]
        );
        // Second short segment (100 ms) and stop.
        assert!(session.on_bytes(&speech(10)).is_empty());
        let effects = session.on_stop();
        assert_eq!(infer_ids(&effects), vec![1]);
        assert!(matches!(
            effects[0],
            Effect::Infer {
                kind: InferKind::Final,
                ..
            }
        ));
        let effects = session.on_inference(1, Ok("second\u{200B}part".to_string()));
        assert_eq!(
            effects,
            vec![
                Effect::Frame(DictationServerFrame::Final(
                    "first part secondpart".to_string()
                )),
                Effect::Close {
                    code: CLOSE_CODE_NORMAL,
                    reason: CLOSE_REASON_STOPPED,
                },
            ]
        );
    }

    #[test]
    fn max_hold_uses_the_max_close_reason() {
        let mut session = Session::new();
        assert!(session.on_bytes(&speech(5)).is_empty());
        let effects = session.on_max_hold();
        assert_eq!(infer_ids(&effects), vec![0]);
        let effects = session.on_inference(0, Ok("late".to_string()));
        assert_eq!(
            effects,
            vec![
                Effect::Frame(DictationServerFrame::Final("late".to_string())),
                Effect::Close {
                    code: CLOSE_CODE_NORMAL,
                    reason: CLOSE_REASON_MAX_HOLD,
                },
            ]
        );
    }

    #[test]
    fn hard_cut_segments_run_in_order() {
        let mut session = Session::new();
        let effects = session.on_bytes(&speech(HARD_CUT_FRAMES as usize));
        assert_eq!(
            infer_parts(&effects),
            vec![(
                0,
                0,
                InferKind::Final,
                HARD_CUT_FRAMES as usize * FRAME_BYTES
            )]
        );
        // Second segment opens while final 0 in flight.
        let effects = session.on_bytes(&speech(10));
        assert!(infer_ids(&effects).is_empty());
        let effects = session.on_inference(0, Ok("one".to_string()));
        assert_eq!(
            effects[0],
            Effect::Frame(DictationServerFrame::Partial("one".to_string()))
        );
        assert!(effects.len() == 1);
        let effects = session.on_stop();
        assert_eq!(
            infer_parts(&effects),
            vec![(1, 1, InferKind::Final, 10 * FRAME_BYTES)]
        );
        let effects = session.on_inference(1, Ok("two".to_string()));
        assert_eq!(
            effects,
            vec![
                Effect::Frame(DictationServerFrame::Final("one two".to_string())),
                Effect::Close {
                    code: CLOSE_CODE_NORMAL,
                    reason: CLOSE_REASON_STOPPED,
                },
            ]
        );
    }

    #[test]
    fn hard_cut_second_segment_partial_waits_behind_queued_final() {
        let mut session = Session::new();
        // Partial for segment 0 is in flight at 60 speech frames.
        let effects = session.on_bytes(&speech(60));
        assert_eq!(
            infer_parts(&effects),
            vec![(0, 0, InferKind::Partial, 60 * FRAME_BYTES)]
        );
        // The remaining audio hard-cuts segment 0 while partial 0 is still in flight, queueing its final.
        let effects = session.on_bytes(&speech(HARD_CUT_FRAMES as usize - 60));
        assert!(infer_ids(&effects).is_empty());
        // Segment 1 opens with >=60 speech frames; its partial must wait behind the queued final.
        let effects = session.on_bytes(&speech(60));
        assert!(infer_ids(&effects).is_empty());
        // The stale partial completes and the queued final for segment 0 runs first.
        let effects = session.on_inference(0, Ok("stale".to_string()));
        assert_eq!(
            infer_parts(&effects),
            vec![(
                1,
                0,
                InferKind::Final,
                HARD_CUT_FRAMES as usize * FRAME_BYTES
            )]
        );
        assert!(
            !effects
                .iter()
                .any(|effect| matches!(effect, Effect::Frame(_)))
        );
        // Final 0 commits and emits the draft, then segment 1's partial runs with its 60 speech frames.
        let effects = session.on_inference(1, Ok("one".to_string()));
        assert_eq!(
            effects[0],
            Effect::Frame(DictationServerFrame::Partial("one".to_string()))
        );
        assert_eq!(
            infer_parts(&effects[1..]),
            vec![(2, 1, InferKind::Partial, 60 * FRAME_BYTES)]
        );
        // The segment 1 partial result updates the accumulated draft.
        let effects = session.on_inference(2, Ok("two".to_string()));
        assert_eq!(
            effects,
            vec![Effect::Frame(DictationServerFrame::Partial(
                "one two".to_string()
            ))]
        );
        // Stop finalizes segment 1 once and joins both segments in order.
        let effects = session.on_stop();
        assert_eq!(
            infer_parts(&effects),
            vec![(3, 1, InferKind::Final, 60 * FRAME_BYTES)]
        );
        let effects = session.on_inference(3, Ok("two".to_string()));
        assert_eq!(
            effects,
            vec![
                Effect::Frame(DictationServerFrame::Final("one two".to_string())),
                Effect::Close {
                    code: CLOSE_CODE_NORMAL,
                    reason: CLOSE_REASON_STOPPED,
                },
            ]
        );
    }

    #[test]
    fn service_error_emits_one_error_frame_close_and_no_final() {
        for (error, token, reason) in [
            (
                DictationError::Unavailable,
                ERROR_UNAVAILABLE,
                CLOSE_REASON_UNAVAILABLE,
            ),
            (DictationError::Failed, ERROR_FAILED, CLOSE_REASON_FAILED),
        ] {
            let mut session = Session::new();
            let effects = session.on_bytes(&speech(60));
            assert_eq!(infer_ids(&effects), vec![0]);
            let effects = session.on_inference(0, Err(error));
            assert_eq!(
                effects,
                vec![
                    Effect::Frame(DictationServerFrame::Error(token.to_string())),
                    Effect::Close {
                        code: CLOSE_CODE_ERROR,
                        reason,
                    },
                ]
            );
            assert!(!session.listening());
        }
    }

    #[test]
    fn cancel_discards_everything_and_returns_no_effects() {
        let mut session = Session::new();
        assert_eq!(infer_ids(&session.on_bytes(&speech(60))), vec![0]);
        assert!(session.on_cancel().is_empty());
        assert!(!session.listening());
        assert!(session.on_bytes(&speech(60)).is_empty());
        assert!(session.on_stop().is_empty());
        assert!(session.on_inference(0, Ok("late".to_string())).is_empty());
    }

    #[test]
    fn partial_sanitization_and_duplicate_draft_suppression() {
        let mut session = Session::new();
        assert_eq!(infer_ids(&session.on_bytes(&speech(60))), vec![0]);
        let effects = session.on_inference(0, Ok("  a\nb\u{0007}  ".to_string()));
        assert_eq!(
            effects,
            vec![Effect::Frame(DictationServerFrame::Partial(
                "a b".to_string()
            ))]
        );
        // Empty sanitized result emits no frame.
        let mut empty = Session::new();
        let _ = empty.on_bytes(&speech(60));
        assert!(
            empty
                .on_inference(0, Ok(" \n\u{200B} ".to_string()))
                .is_empty()
        );
        let _ = empty.on_bytes(&speech(100));
        let effects = empty.on_inference(1, Ok(" \t ".to_string()));
        assert!(
            effects
                .iter()
                .all(|effect| !matches!(effect, Effect::Frame(_)))
        );
    }

    #[test]
    fn stop_while_partial_in_flight_discards_partial_then_runs_final() {
        let mut session = Session::new();
        assert_eq!(infer_ids(&session.on_bytes(&speech(60))), vec![0]);
        let effects = session.on_stop();
        // In-flight partial is waited for; no extra infer emitted yet.
        assert!(infer_ids(&effects).is_empty());
        let effects = session.on_inference(0, Ok("ignored".to_string()));
        assert_eq!(
            infer_parts(&effects),
            vec![(1, 0, InferKind::Final, 60 * FRAME_BYTES)]
        );
        assert!(
            effects
                .iter()
                .all(|effect| !matches!(effect, Effect::Frame(_)))
        );
        let effects = session.on_inference(1, Ok("final".to_string()));
        assert_eq!(
            effects,
            vec![
                Effect::Frame(DictationServerFrame::Final("final".to_string())),
                Effect::Close {
                    code: CLOSE_CODE_NORMAL,
                    reason: CLOSE_REASON_STOPPED,
                },
            ]
        );
    }

    #[test]
    fn sample_rate_constant_is_used_for_the_ten_ms_frame() {
        assert_eq!(FRAME_BYTES, (SAMPLE_RATE_HZ as usize / 100) * 2);
    }
}
