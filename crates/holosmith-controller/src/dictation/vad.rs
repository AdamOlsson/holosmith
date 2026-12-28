//! Pure PCM framing and adaptive energy voice-activity segmentation.
//!
//! Audio arrives as an arbitrary byte stream of 16 kHz mono signed 16-bit little-endian PCM. Complete 10 ms frames
//! drive an integer energy gate over a learned noise floor; leading silence is dropped, a segment opens on the first
//! speech frame, closes after the configured silence gap once enough speech was heard, or at the hard cut. Timing
//! comes from the shared core constants; only the controller's energy gate lives here.

use std::fmt;

use holosmith_core::dictation::{
    FIRST_PARTIAL_MS, HARD_CUT_MS, PARTIAL_INTERVAL_MS, SAMPLE_BITS, SAMPLE_RATE_HZ,
    VAD_MIN_SPEECH_MS, VAD_SILENCE_MS,
};

/// One energy-analysis frame, in milliseconds.
pub const FRAME_MS: u32 = 10;

/// Samples in one complete energy frame.
pub const FRAME_SAMPLES: usize = (SAMPLE_RATE_HZ as usize / 1000) * FRAME_MS as usize;

/// Bytes in one complete energy frame.
pub const FRAME_BYTES: usize = FRAME_SAMPLES * (SAMPLE_BITS as usize / 8);

const fn frames_for_ms(ms: u64) -> u32 {
    (ms / FRAME_MS as u64) as u32
}

/// Minimum speech frames before a segment may auto-close on silence.
pub const MIN_SPEECH_FRAMES: u32 = frames_for_ms(VAD_MIN_SPEECH_MS);

/// Silence frames after speech that close a segment.
pub const SILENCE_GAP_FRAMES: u32 = frames_for_ms(VAD_SILENCE_MS);

/// Maximum frames in one segment before a hard cut.
pub const HARD_CUT_FRAMES: u32 = frames_for_ms(HARD_CUT_MS);

/// Speech frames before the first partial request.
pub const FIRST_PARTIAL_SPEECH_FRAMES: u32 = frames_for_ms(FIRST_PARTIAL_MS);

/// Active-segment audio frames between partial requests.
pub const PARTIAL_INTERVAL_FRAMES: u32 = frames_for_ms(PARTIAL_INTERVAL_MS);

/// Minimum RMS for a frame to count as speech, in signed 16-bit sample amplitude.
pub const SPEECH_RMS_MIN_S16: u32 = 128;

/// Margin above the learned noise floor an RMS must reach to count as speech.
pub const NOISE_MARGIN_RMS_S16: u32 = 40;

/// Frames averaged into the learned noise floor while non-speech audio arrives.
pub const NOISE_SMOOTH_FRAMES: u32 = 8;

/// One closed PCM segment.
#[derive(Clone, PartialEq, Eq)]
pub struct Segment {
    pub id: u64,
    pub pcm: Vec<u8>,
    pub speech_frames: u32,
}

impl fmt::Debug for Segment {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Segment")
            .field("id", &self.id)
            .field("pcm_bytes", &self.pcm.len())
            .field("speech_frames", &self.speech_frames)
            .finish()
    }
}

/// A borrowed view of the active segment, without copying its PCM.
pub struct ActiveInfo<'a> {
    pub id: u64,
    pub pcm: &'a [u8],
    pub frames: u32,
    pub speech_frames: u32,
}

impl fmt::Debug for ActiveInfo<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ActiveInfo")
            .field("id", &self.id)
            .field("pcm_bytes", &self.pcm.len())
            .field("frames", &self.frames)
            .field("speech_frames", &self.speech_frames)
            .finish()
    }
}

struct Active {
    id: u64,
    pcm: Vec<u8>,
    frames: u32,
    speech_frames: u32,
    silence_run: u32,
}

impl Active {
    fn into_segment(self) -> Segment {
        Segment {
            id: self.id,
            pcm: self.pcm,
            speech_frames: self.speech_frames,
        }
    }
}

/// The streaming energy VAD and PCM framer.
pub struct Vad {
    pending: Vec<u8>,
    active: Option<Active>,
    next_id: u64,
    noise_rms: u32,
}

impl Vad {
    pub fn new() -> Self {
        Self {
            pending: Vec::with_capacity(FRAME_BYTES * 2),
            active: None,
            next_id: 0,
            noise_rms: 0,
        }
    }

    /// Feed arbitrary PCM bytes and return any segments auto-closed in this call.
    pub fn push(&mut self, bytes: &[u8]) -> Vec<Segment> {
        self.pending.extend_from_slice(bytes);
        let mut closed = Vec::new();
        let usable = self.pending.len() / FRAME_BYTES * FRAME_BYTES;
        let mut offset = 0;
        while offset < usable {
            let mut frame = [0u8; FRAME_BYTES];
            frame.copy_from_slice(&self.pending[offset..offset + FRAME_BYTES]);
            offset += FRAME_BYTES;
            let speech = self.observe_frame(&frame);
            self.advance_frame(&frame, speech, &mut closed);
        }
        if offset > 0 {
            self.pending.drain(..offset);
        }
        closed
    }

    /// Release/finish the hold: close an active segment with any speech frame, including the remaining even bytes.
    pub fn finish(&mut self) -> Option<Segment> {
        let pending = std::mem::take(&mut self.pending);
        let active = self.active.take()?;
        if active.speech_frames == 0 {
            return None;
        }
        let mut active = active;
        let even_len = pending.len() & !1;
        if even_len > 0 {
            active.pcm.extend_from_slice(&pending[..even_len]);
        }
        Some(active.into_segment())
    }

    pub fn active(&self) -> Option<ActiveInfo<'_>> {
        self.active.as_ref().map(|active| ActiveInfo {
            id: active.id,
            pcm: &active.pcm,
            frames: active.frames,
            speech_frames: active.speech_frames,
        })
    }

    pub fn is_active(&self) -> bool {
        self.active.is_some()
    }

    fn observe_frame(&mut self, frame: &[u8; FRAME_BYTES]) -> bool {
        let rms = frame_rms(frame);
        let speech = rms >= speech_threshold_rms(self.noise_rms);
        if !speech && self.active.is_none() {
            self.noise_rms =
                (self.noise_rms * (NOISE_SMOOTH_FRAMES - 1) + rms) / NOISE_SMOOTH_FRAMES;
        }
        speech
    }

    fn advance_frame(
        &mut self,
        frame: &[u8; FRAME_BYTES],
        speech: bool,
        closed: &mut Vec<Segment>,
    ) {
        if let Some(active) = self.active.as_mut() {
            active.pcm.extend_from_slice(frame);
            active.frames += 1;
            if speech {
                active.speech_frames += 1;
                active.silence_run = 0;
            } else {
                active.silence_run += 1;
            }
            let close = if active.frames >= HARD_CUT_FRAMES {
                Some(true)
            } else if active.silence_run >= SILENCE_GAP_FRAMES {
                Some(active.speech_frames >= MIN_SPEECH_FRAMES)
            } else {
                None
            };
            if let Some(emit) = close {
                let finished = self.active.take();
                if emit && let Some(active) = finished {
                    closed.push(active.into_segment());
                }
            }
        } else if speech {
            let id = self.next_id;
            self.next_id += 1;
            let mut pcm = Vec::with_capacity(FRAME_BYTES * 2);
            pcm.extend_from_slice(frame);
            self.active = Some(Active {
                id,
                pcm,
                frames: 1,
                speech_frames: 1,
                silence_run: 0,
            });
        }
    }
}

impl Default for Vad {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for Vad {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Vad")
            .field("pending_bytes", &self.pending.len())
            .field("active_id", &self.active.as_ref().map(|active| active.id))
            .field("frames", &self.active.as_ref().map(|active| active.frames))
            .field("noise_rms", &self.noise_rms)
            .finish()
    }
}

fn frame_rms(frame: &[u8; FRAME_BYTES]) -> u32 {
    let mut sum: u64 = 0;
    for sample in frame.as_chunks::<2>().0 {
        let value = i64::from(i16::from_le_bytes([sample[0], sample[1]]));
        sum += (value * value) as u64;
    }
    let mean = sum / FRAME_SAMPLES as u64;
    mean.isqrt() as u32
}

fn speech_threshold_rms(noise_rms: u32) -> u32 {
    SPEECH_RMS_MIN_S16.max(noise_rms.saturating_add(NOISE_MARGIN_RMS_S16))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn silence_frame() -> [u8; FRAME_BYTES] {
        [0u8; FRAME_BYTES]
    }

    fn constant_frame(amplitude: i16) -> [u8; FRAME_BYTES] {
        let mut frame = [0u8; FRAME_BYTES];
        for sample in frame.as_chunks_mut::<2>().0 {
            sample.copy_from_slice(&amplitude.to_le_bytes());
        }
        frame
    }

    fn speech_frame() -> [u8; FRAME_BYTES] {
        constant_frame(1000)
    }

    fn frames(frame: &[u8; FRAME_BYTES], count: usize) -> Vec<u8> {
        let mut out = Vec::with_capacity(frame.len() * count);
        for _ in 0..count {
            out.extend_from_slice(frame);
        }
        out
    }

    #[test]
    fn adaptive_threshold_boundary_at_zero_floor_and_learned_floor() {
        assert_eq!(speech_threshold_rms(0), SPEECH_RMS_MIN_S16);
        assert_eq!(speech_threshold_rms(88), SPEECH_RMS_MIN_S16);
        assert_eq!(speech_threshold_rms(89), 129);
        assert_eq!(speech_threshold_rms(100), 140);

        for (amp, expected) in [(127i16, false), (128, true), (-127, false), (-128, true)] {
            let mut vad = Vad::new();
            assert!(vad.push(&constant_frame(amp)).is_empty());
            assert_eq!(vad.is_active(), expected, "zero-floor amplitude {amp}");
        }

        for (amp, expected) in [(132i16, false), (133, true)] {
            let mut vad = Vad::new();
            assert!(vad.push(&frames(&constant_frame(100), 100)).is_empty());
            assert!(vad.push(&constant_frame(amp)).is_empty());
            assert_eq!(vad.is_active(), expected, "learned-floor amplitude {amp}");
        }
    }

    #[test]
    fn rms_is_root_mean_square_at_the_threshold_boundary() {
        let alternating = |amplitude: i16| {
            let mut frame = [0u8; FRAME_BYTES];
            for (index, sample) in frame.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                let value = if index % 2 == 0 { amplitude } else { 0 };
                sample.copy_from_slice(&value.to_le_bytes());
            }
            frame
        };

        assert_eq!(frame_rms(&alternating(181)), 127);
        assert_eq!(frame_rms(&alternating(182)), 128);
        assert_eq!(frame_rms(&constant_frame(-1000)), 1000);

        for (amplitude, expected) in [(181i16, false), (182, true), (-181, false), (-182, true)] {
            let mut vad = Vad::new();
            assert!(vad.push(&alternating(amplitude)).is_empty());
            assert_eq!(
                vad.is_active(),
                expected,
                "alternating amplitude {amplitude}"
            );
        }
    }

    #[test]
    fn steady_low_noise_never_opens_a_segment() {
        for amp in [100i16, 120] {
            let mut vad = Vad::new();
            assert!(vad.push(&frames(&constant_frame(amp), 100)).is_empty());
            assert!(!vad.is_active(), "amplitude {amp}");
            assert!(vad.finish().is_none());
        }
    }

    #[test]
    fn quiet_speech_opens_and_closes_a_segment() {
        for amp in [150i16, 250] {
            let mut vad = Vad::new();
            assert!(
                vad.push(&frames(&constant_frame(amp), MIN_SPEECH_FRAMES as usize))
                    .is_empty()
            );
            assert!(vad.is_active(), "amplitude {amp}");
            let closed = vad.push(&frames(&silence_frame(), SILENCE_GAP_FRAMES as usize));
            assert_eq!(closed.len(), 1, "amplitude {amp}");
            assert_eq!(closed[0].speech_frames, MIN_SPEECH_FRAMES);
            assert!(!vad.is_active());
        }
    }

    #[test]
    fn speech_over_learned_noise_opens_and_closes() {
        for amp in [180i16, 200] {
            let mut vad = Vad::new();
            assert!(vad.push(&frames(&constant_frame(100), 100)).is_empty());
            assert!(!vad.is_active());
            assert!(
                vad.push(&frames(&constant_frame(amp), MIN_SPEECH_FRAMES as usize))
                    .is_empty()
            );
            assert!(vad.is_active(), "amplitude {amp}");
            let closed = vad.push(&frames(&constant_frame(100), SILENCE_GAP_FRAMES as usize));
            assert_eq!(closed.len(), 1, "amplitude {amp}");
            assert_eq!(closed[0].speech_frames, MIN_SPEECH_FRAMES);
            assert!(!vad.is_active());
            assert!(vad.push(&frames(&constant_frame(100), 20)).is_empty());
            assert!(!vad.is_active());
        }
    }

    #[test]
    fn learned_noise_floor_survives_trailing_silence_inside_an_active_segment() {
        let mut vad = Vad::new();
        // Learn a floor near 100, which puts the speech threshold at 133.
        assert!(vad.push(&frames(&constant_frame(100), 100)).is_empty());
        assert!(!vad.is_active());
        assert!(
            vad.push(&frames(&constant_frame(200), MIN_SPEECH_FRAMES as usize))
                .is_empty()
        );
        assert!(vad.is_active());
        // Trailing silence inside the active segment must not decay the learned floor.
        assert!(
            vad.push(&frames(&silence_frame(), SILENCE_GAP_FRAMES as usize - 1))
                .is_empty()
        );
        assert!(vad.is_active());
        // Ambient noise above the minimum 128 but below the learned 133 closes the segment and
        // never opens one, rather than sticking as speech until the hard cut.
        let closed = vad.push(&frames(&constant_frame(130), 100));
        assert_eq!(closed.len(), 1);
        assert_eq!(closed[0].speech_frames, MIN_SPEECH_FRAMES);
        assert!(!vad.is_active());
        assert!(vad.push(&frames(&constant_frame(130), 100)).is_empty());
        assert!(!vad.is_active());
    }

    #[test]
    fn short_quiet_burst_is_discarded() {
        let mut vad = Vad::new();
        let mut input = frames(&constant_frame(200), MIN_SPEECH_FRAMES as usize - 1);
        input.extend_from_slice(&frames(&silence_frame(), SILENCE_GAP_FRAMES as usize));
        assert!(vad.push(&input).is_empty());
        assert!(!vad.is_active());
        assert!(vad.finish().is_none());
    }

    #[test]
    fn framing_accepts_arbitrary_boundaries_and_odd_tail_at_finish() {
        let mut vad = Vad::new();
        let pcm = frames(&speech_frame(), 3);
        assert!(vad.push(&pcm[..1]).is_empty());
        assert!(vad.active().is_none());
        assert!(vad.push(&pcm[1..FRAME_BYTES + 7]).is_empty());
        assert_eq!(vad.active().expect("first complete frame opened").frames, 1);
        // Push remaining two frames plus one odd byte.
        let mut rest = pcm[FRAME_BYTES + 7..].to_vec();
        rest.push(0xAA);
        assert!(vad.push(&rest).is_empty());
        assert_eq!(vad.active().expect("active").frames, 3);
        let segment = vad.finish().expect("speech finish emits");
        assert_eq!(segment.pcm.len(), 3 * FRAME_BYTES);
        assert_eq!(segment.speech_frames, 3);
        assert_eq!(segment.id, 0);
        assert!(vad.finish().is_none());
    }

    #[test]
    fn leading_silence_is_never_buffered_and_short_burst_is_discarded() {
        let mut vad = Vad::new();
        let mut input = frames(&silence_frame(), 5);
        input.extend_from_slice(&frames(&speech_frame(), MIN_SPEECH_FRAMES as usize - 1));
        input.extend_from_slice(&frames(&silence_frame(), SILENCE_GAP_FRAMES as usize));
        assert!(vad.push(&input).is_empty());
        assert!(!vad.is_active());
        assert!(vad.finish().is_none());
        // A silence-only finish also produces no segment.
        let mut silent = Vad::new();
        assert!(silent.push(&frames(&silence_frame(), 20)).is_empty());
        assert!(silent.finish().is_none());
    }

    #[test]
    fn silence_gap_closes_after_enough_speech_and_next_speech_gets_a_new_id() {
        let mut vad = Vad::new();
        let mut input = frames(&speech_frame(), MIN_SPEECH_FRAMES as usize);
        // One frame short of the gap stays open.
        input.extend_from_slice(&frames(&silence_frame(), SILENCE_GAP_FRAMES as usize - 1));
        assert!(vad.push(&input).is_empty());
        assert!(vad.is_active());
        let closed = vad.push(&silence_frame());
        assert_eq!(closed.len(), 1);
        assert_eq!(closed[0].id, 0);
        assert_eq!(closed[0].speech_frames, MIN_SPEECH_FRAMES);
        assert_eq!(
            closed[0].pcm.len(),
            (MIN_SPEECH_FRAMES as usize + SILENCE_GAP_FRAMES as usize) * FRAME_BYTES
        );
        assert!(!vad.is_active());
        assert!(vad.push(&frames(&speech_frame(), 1)).is_empty());
        assert_eq!(vad.active().expect("second segment opened").id, 1);
    }

    #[test]
    fn hard_cut_closes_at_exactly_fifteen_seconds() {
        let mut vad = Vad::new();
        let input = frames(&speech_frame(), HARD_CUT_FRAMES as usize - 1);
        assert!(vad.push(&input).is_empty());
        assert!(vad.is_active());
        let closed = vad.push(&speech_frame());
        assert_eq!(closed.len(), 1);
        assert_eq!(closed[0].pcm.len(), HARD_CUT_FRAMES as usize * FRAME_BYTES);
        assert!(!vad.is_active());
        // Next speech opens a new segment rather than extending the cut one.
        assert!(vad.push(&frames(&speech_frame(), 1)).is_empty());
        assert_eq!(vad.active().expect("new segment").id, 1);
    }

    #[test]
    fn finish_includes_trailing_partial_frame_bytes_for_active_segment() {
        let mut vad = Vad::new();
        let mut input = frames(&speech_frame(), 2);
        input.extend_from_slice(&[1, 2, 3, 4, 5]); // 4 even bytes plus one odd byte
        assert!(vad.push(&input).is_empty());
        let segment = vad.finish().expect("active finishes");
        assert_eq!(segment.pcm.len(), 2 * FRAME_BYTES + 4);
        assert_eq!(&segment.pcm[segment.pcm.len() - 4..], &[1, 2, 3, 4]);
    }
}
