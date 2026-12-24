//! Shared dictation contract: fixed service facts, config/status words, wire frames and the
//! authoritative sanitizer.
//!
//! One module owns both words the feature speaks: [`DictationGpu`] is what `[dictation] gpu` spells and
//! [`DictationBackend`] is what `GET /api/dictation` reports, with one mapping between them. The
//! sanitizer here is the one rule every consumer applies, so a rendered draft and an inserted final
//! transcript cannot disagree about what text survives.

mod nfc;
mod sanitize;
mod unicode_tables;

use std::fmt;
use std::path::{Path, PathBuf};

use serde::de::{self, MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};

pub use sanitize::sanitize;

/// The fixed Compose service and container name.
pub const SERVICE_NAME: &str = "dictation";

/// The one port the supervisor listens on inside the container; Compose publishes it loopback-only.
pub const PORT: u16 = 8091;

/// The address the supervisor binds inside the container.
pub const LISTEN: &str = "0.0.0.0:8091";

/// The directory under the data root holding the operator-provided model.
pub const MODEL_DIR: &str = "dictation";

/// The one model filename the supervisor loads from [`MODEL_DIR`].
pub const MODEL_FILE: &str = "model.bin";

/// `<data_root>/dictation`: the directory holding the model file.
pub fn model_dir(data_root: &Path) -> PathBuf {
    data_root.join(MODEL_DIR)
}

/// `<data_root>/dictation/model.bin`: the operator-provided model file.
pub fn model_path(data_root: &Path) -> PathBuf {
    model_dir(data_root).join(MODEL_FILE)
}

/// One hold's server-enforced hard cap, in milliseconds.
pub const MAX_HOLD_MS: u64 = 300_000;

/// The audio sample rate, in hertz.
pub const SAMPLE_RATE_HZ: u32 = 16_000;

/// Audio channels: mono.
pub const CHANNELS: u8 = 1;

/// Audio sample width: signed 16-bit PCM.
pub const SAMPLE_BITS: u8 = 16;

/// Largest binary audio chunk the browser sends on the stream, in bytes.
pub const MAX_AUDIO_CHUNK_BYTES: usize = 64 * 1024;

/// Fixed worker CPU limit.
pub const CPUS: u32 = 2;

/// Fixed Whisper worker thread count.
pub const WHISPER_THREADS: u32 = 2;

/// One in-flight inference at a time; there is deliberately no memory-cap constant.
pub const MAX_IN_FLIGHT_INFERENCES: usize = 1;

/// Minimum speech before the voice-activity detector opens a segment, in milliseconds.
pub const VAD_MIN_SPEECH_MS: u64 = 200;

/// Silence after speech that closes a segment, in milliseconds.
pub const VAD_SILENCE_MS: u64 = 350;

/// Hard segment cut, in milliseconds.
pub const HARD_CUT_MS: u64 = 15_000;

/// Delay after speech starts before the first partial transcript, in milliseconds.
pub const FIRST_PARTIAL_MS: u64 = 600;

/// Interval between partial transcripts while new audio exists, in milliseconds.
pub const PARTIAL_INTERVAL_MS: u64 = 1_000;

/// What `GET /api/dictation` reports and the worker runs on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DictationBackend {
    #[default]
    Cpu,
    Vulkan,
    Rocm,
}

impl DictationBackend {
    /// Every backend, so a fourth cannot be added to the enum alone.
    pub const ALL: [Self; 3] = [Self::Cpu, Self::Vulkan, Self::Rocm];

    /// The backend a status JSON or worker selection names, if it names one.
    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|backend| backend.as_str() == text)
    }

    /// The word the status JSON spells this backend with.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Cpu => "cpu",
            Self::Vulkan => "vulkan",
            Self::Rocm => "rocm",
        }
    }

    /// The worker backend a config's `[dictation] gpu` choice runs on: `off` is the CPU worker
    /// and GPU choices name themselves.
    pub fn from_gpu(gpu: DictationGpu) -> Self {
        match gpu {
            DictationGpu::Off => Self::Cpu,
            DictationGpu::Vulkan => Self::Vulkan,
            DictationGpu::Rocm => Self::Rocm,
        }
    }
}

/// `[dictation] gpu`: `off` runs the CPU worker; `vulkan` and `rocm` request the AMD GPU overlays.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DictationGpu {
    #[default]
    Off,
    Vulkan,
    Rocm,
}

impl DictationGpu {
    /// Every GPU choice and the word the config file spells it with, in one table.
    pub const WORDS: [(Self, &'static str); 3] = [
        (Self::Off, "off"),
        (Self::Vulkan, "vulkan"),
        (Self::Rocm, "rocm"),
    ];

    /// The choice a config file names, if it names one.
    pub fn parse(text: &str) -> Option<Self> {
        Self::WORDS
            .iter()
            .find(|(_, word)| *word == text)
            .map(|(gpu, _)| *gpu)
    }

    /// The word the config file spells this choice with.
    pub fn as_str(self) -> &'static str {
        Self::WORDS
            .iter()
            .find(|(gpu, _)| *gpu == self)
            .map(|(_, word)| *word)
            .expect("every GPU choice has a word in WORDS")
    }

    /// The worker backend this GPU choice runs on, delegating to the one mapping.
    pub fn backend(self) -> DictationBackend {
        DictationBackend::from_gpu(self)
    }
}

/// Why `language` is not `"auto"` or a lowercase two-letter Whisper code, or `None` when it is.
///
/// A spelling rule, not a second language catalogue: whisper.cpp refuses a code it does not know and the
/// service fails closed, so no list here can drift from the worker.
pub fn language_problem(language: &str) -> Option<String> {
    if language == "auto"
        || (language.len() == 2 && language.bytes().all(|byte| byte.is_ascii_lowercase()))
    {
        return None;
    }
    Some(format!(
        "must be \"auto\" or a lowercase two-letter language code, not {language:?}"
    ))
}

/// `GET /api/dictation` body, exactly `{"available":bool,"backend":"cpu"|"vulkan"|"rocm"}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DictationStatus {
    pub available: bool,
    pub backend: DictationBackend,
}

/// The only client text frame on `/api/dictation/stream`: `{"kind":"stop"}`.
///
/// Release sends this explicit frame; closing the socket without it cancels rather than finalizes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum DictationClientFrame {
    Stop,
}

impl DictationClientFrame {
    /// Strict parse: exactly one JSON object with one key, `kind == "stop"`.
    ///
    /// Serde's tagged enum derive would ignore an extra key and a repeated key, so the wire shape is
    /// parsed through a strict visitor instead; the same visitor implements [`Deserialize`].
    pub fn parse(text: &str) -> Result<Self, String> {
        serde_json::from_str(text)
            .map_err(|error| format!("expected {{\"kind\":\"stop\"}}, not {text:?}: {error}"))
    }
}

impl<'de> Deserialize<'de> for DictationClientFrame {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let frame = ClientStopFrame::deserialize(deserializer)?;
        if frame.kind != "stop" {
            return Err(de::Error::custom(format!(
                "expected kind \"stop\", not {:?}",
                frame.kind
            )));
        }
        Ok(Self::Stop)
    }
}

/// The strict object shape behind [`DictationClientFrame`]'s serde path: one string key, no others.
struct ClientStopFrame {
    kind: String,
}

impl<'de> Deserialize<'de> for ClientStopFrame {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct StopVisitor;

        impl<'de> Visitor<'de> for StopVisitor {
            type Value = ClientStopFrame;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a JSON object with only the key \"kind\"")
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: MapAccess<'de>,
            {
                let mut kind: Option<String> = None;
                while let Some(key) = map.next_key::<String>()? {
                    if key != "kind" {
                        return Err(de::Error::unknown_field(&key, &["kind"]));
                    }
                    if kind.is_some() {
                        return Err(de::Error::duplicate_field("kind"));
                    }
                    kind = Some(map.next_value()?);
                }
                let kind = kind.ok_or_else(|| de::Error::missing_field("kind"))?;
                Ok(ClientStopFrame { kind })
            }
        }

        deserializer.deserialize_map(StopVisitor)
    }
}

/// One server frame on `/api/dictation/stream`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DictationServerFrame {
    Partial(String),
    Final(String),
    Error(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_problem_accepts_auto_or_two_lowercase_letters() {
        for valid in ["auto", "en", "de", "zz"] {
            assert_eq!(language_problem(valid), None, "{valid:?}");
        }
        for invalid in ["", "EN", "eng", "e", "en-US", "12", " auto", "en "] {
            let problem = language_problem(invalid).expect("refused");
            assert!(problem.contains("\"auto\""), "{problem}");
            assert!(problem.contains("lowercase two-letter"), "{problem}");
            assert!(problem.contains(&format!("{invalid:?}")), "{problem}");
        }
    }

    #[test]
    fn the_dictation_backend_words_and_serde_words_agree() {
        assert_eq!(DictationBackend::ALL.len(), 3);
        for backend in DictationBackend::ALL {
            let word = backend.as_str();
            assert_eq!(DictationBackend::parse(word), Some(backend));
            let json = serde_json::to_value(backend).expect("a backend serializes");
            assert_eq!(json, serde_json::Value::String(word.to_string()));
            let back: DictationBackend =
                serde_json::from_value(json).expect("the word deserializes");
            assert_eq!(back, backend);
        }
        assert_eq!(DictationBackend::Cpu.as_str(), "cpu");
        assert_eq!(DictationBackend::Vulkan.as_str(), "vulkan");
        assert_eq!(DictationBackend::Rocm.as_str(), "rocm");
        for invalid in ["", "CPU", "Metal", "cpu ", "vulkan2"] {
            assert_eq!(DictationBackend::parse(invalid), None, "{invalid:?}");
        }
    }

    #[test]
    fn the_dictation_gpu_words_parse_spell_and_map_to_backends() {
        for (gpu, word, backend) in [
            (DictationGpu::Off, "off", DictationBackend::Cpu),
            (DictationGpu::Vulkan, "vulkan", DictationBackend::Vulkan),
            (DictationGpu::Rocm, "rocm", DictationBackend::Rocm),
        ] {
            assert_eq!(gpu.as_str(), word);
            assert_eq!(DictationGpu::parse(word), Some(gpu));
            assert_eq!(gpu.backend(), backend);
            assert_eq!(DictationBackend::from_gpu(gpu), backend);
            let json = serde_json::to_value(gpu).expect("a GPU choice serializes");
            assert_eq!(json, serde_json::Value::String(word.to_string()));
        }
        assert_eq!(DictationGpu::parse("cuda"), None);
        assert_eq!(DictationGpu::parse("CPU"), None);
    }

    #[test]
    fn dictation_status_json_shape() {
        let status = DictationStatus {
            available: false,
            backend: DictationBackend::Cpu,
        };
        let json = serde_json::to_string(&status).expect("a status serializes");
        assert_eq!(json, r#"{"available":false,"backend":"cpu"}"#);
        let back: DictationStatus = serde_json::from_str(&json).expect("the shape deserializes");
        assert_eq!(back, status);
        assert!(
            serde_json::from_str::<DictationStatus>(r#"{"available":false,"backend":"metal"}"#)
                .is_err()
        );
        assert!(
            serde_json::from_str::<DictationStatus>(
                r#"{"available":false,"backend":"cpu","extra":1}"#
            )
            .is_err()
        );
    }

    #[test]
    fn dictation_server_frame_json_shapes() {
        for (frame, wanted) in [
            (
                DictationServerFrame::Partial("hello".to_string()),
                r#"{"partial":"hello"}"#,
            ),
            (
                DictationServerFrame::Final("hi".to_string()),
                r#"{"final":"hi"}"#,
            ),
            (
                DictationServerFrame::Error("service_failure".to_string()),
                r#"{"error":"service_failure"}"#,
            ),
        ] {
            assert_eq!(
                serde_json::to_string(&frame).expect("a frame serializes"),
                wanted
            );
            let back: DictationServerFrame =
                serde_json::from_str(wanted).expect("the frame deserializes");
            assert_eq!(back, frame);
        }
    }

    #[test]
    fn dictation_client_frame_is_stop_only() {
        assert_eq!(
            serde_json::to_string(&DictationClientFrame::Stop).expect("a frame serializes"),
            r#"{"kind":"stop"}"#
        );
        assert_eq!(
            DictationClientFrame::parse(r#"{"kind":"stop"}"#),
            Ok(DictationClientFrame::Stop)
        );
        assert_eq!(
            serde_json::from_str::<DictationClientFrame>(r#"{"kind":"stop"}"#)
                .expect("the strict serde path accepts stop"),
            DictationClientFrame::Stop
        );
        for bad in [
            r#"{"kind":"start"}"#,
            r#"{"kind":"stop","x":1}"#,
            r#"{"kind":"stop","kind":"stop"}"#,
            r#"["stop"]"#,
            r#""stop""#,
            "{}",
            "",
            "garbage",
        ] {
            assert!(
                DictationClientFrame::parse(bad).is_err(),
                "{bad:?} should be refused by parse"
            );
            assert!(
                serde_json::from_str::<DictationClientFrame>(bad).is_err(),
                "{bad:?} should be refused by serde"
            );
        }
    }

    #[test]
    fn model_paths_are_under_the_data_root() {
        let data_root = Path::new("/var/lib/holosmith/data");
        assert_eq!(
            model_dir(data_root),
            PathBuf::from("/var/lib/holosmith/data/dictation")
        );
        assert_eq!(
            model_path(data_root),
            PathBuf::from("/var/lib/holosmith/data/dictation/model.bin")
        );
    }
}
