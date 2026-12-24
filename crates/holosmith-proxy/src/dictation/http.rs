//! The controller-facing HTTP/1.1 contract of the dictation service.
//!
//! The listener is plaintext on the container's loopback-published port: one request per connection,
//! `Content-Length` required, no chunked bodies, `Connection: close`, bounded bodies and timeouts. `GET /status`
//! answers the exact [`DictationStatus`] object and never blocks behind an inference. `POST /infer` accepts one
//! canonical 44-byte RIFF/WAVE header plus raw s16le mono 16 kHz PCM and answers `{"text":"..."}`; every refusal is
//! `{"code":"...","message":"..."}` with a fixed sentence. Request bodies, PCM and transcript text are never logged.

use std::sync::Arc;
use std::time::Instant;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use super::{
    BODY_TIMEOUT, BYTES_PER_SAMPLE, CHANNELS, CODE_BAD_AUDIO, CODE_BUSY, CODE_INFERENCE_FAILED,
    CODE_METHOD_NOT_ALLOWED, CODE_NOT_FOUND, CODE_TOO_LARGE, CODE_UNAVAILABLE, Dictation,
    ErrorBody, INFER_PATH, MAX_PCM_BYTES, MAX_WAV_BYTES, MESSAGE_BAD_AUDIO, MESSAGE_BUSY,
    MESSAGE_INFERENCE_FAILED, MESSAGE_METHOD_NOT_ALLOWED, MESSAGE_NOT_FOUND, MESSAGE_TOO_LARGE,
    MESSAGE_UNAVAILABLE, SAMPLE_BITS, SAMPLE_RATE_HZ, STATUS_PATH, TranscribeError, Transcript,
    WAV_HEADER_BYTES,
};
use crate::relay;

/// The two served routes plus the two refusals for anything else.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Route {
    Status,
    Infer,
    NotFound,
    MethodNotAllowed,
}

impl Route {
    fn word(self) -> &'static str {
        match self {
            Self::Status => "status",
            Self::Infer => "infer",
            Self::NotFound => "not-found",
            Self::MethodNotAllowed => "method-not-allowed",
        }
    }
}

/// Exact path matching: no query string, no trailing slash, known paths with another method are 405.
pub(crate) fn route(method: &str, target: &str) -> Route {
    match (method, target) {
        ("GET", STATUS_PATH) => Route::Status,
        ("POST", INFER_PATH) => Route::Infer,
        (_, STATUS_PATH) | (_, INFER_PATH) => Route::MethodNotAllowed,
        _ => Route::NotFound,
    }
}

fn u16_at(bytes: &[u8], offset: usize) -> Option<u16> {
    let slice = bytes.get(offset..offset.checked_add(2)?)?;
    let array: [u8; 2] = slice.try_into().ok()?;
    Some(u16::from_le_bytes(array))
}

fn u32_at(bytes: &[u8], offset: usize) -> Option<u32> {
    let slice = bytes.get(offset..offset.checked_add(4)?)?;
    let array: [u8; 4] = slice.try_into().ok()?;
    Some(u32::from_le_bytes(array))
}

/// Validate the one canonical WAV shape and return the PCM payload.
///
/// Accepts only the exact 44-byte header described by the controller contract: RIFF/WAVE, one `fmt ` chunk of size
/// 16, PCM format 1, mono, 16 kHz, byte rate 32000, block align 2, 16 bits per sample, one `data` chunk, even
/// non-empty PCM no longer than 15 s, and no trailing bytes or extra chunks.
pub(crate) fn parse_wav(body: &[u8]) -> Option<&[u8]> {
    if body.len() < WAV_HEADER_BYTES || body.len() > MAX_WAV_BYTES {
        return None;
    }
    if !body.starts_with(b"RIFF") || body.get(8..12) != Some(&b"WAVE"[..]) {
        return None;
    }
    if body.get(12..16) != Some(&b"fmt "[..]) || body.get(36..40) != Some(&b"data"[..]) {
        return None;
    }
    let riff_size = u32_at(body, 4)?;
    let fmt_size = u32_at(body, 16)?;
    let format = u16_at(body, 20)?;
    let channels = u16_at(body, 22)?;
    let sample_rate = u32_at(body, 24)?;
    let byte_rate = u32_at(body, 28)?;
    let block_align = u16_at(body, 32)?;
    let bits = u16_at(body, 34)?;
    let data_len = u32_at(body, 40)? as usize;
    if fmt_size != 16
        || format != 1
        || channels != CHANNELS as u16
        || sample_rate != SAMPLE_RATE_HZ
        || byte_rate != SAMPLE_RATE_HZ * CHANNELS as u32 * BYTES_PER_SAMPLE as u32
        || block_align != (CHANNELS as u32 * BYTES_PER_SAMPLE as u32) as u16
        || bits != SAMPLE_BITS as u16
    {
        return None;
    }
    if data_len == 0
        || !data_len.is_multiple_of(BYTES_PER_SAMPLE)
        || data_len > MAX_PCM_BYTES
        || body.len() != WAV_HEADER_BYTES + data_len
        || riff_size != 36 + data_len as u32
    {
        return None;
    }
    body.get(WAV_HEADER_BYTES..)
}

fn error_json(code: &str, message: &str) -> String {
    serde_json::to_string(&ErrorBody {
        code: code.to_string(),
        message: message.to_string(),
    })
    .expect("a fixed error body serializes")
}

fn error(status: u16, code: &str, message: &str) -> (u16, String) {
    (status, error_json(code, message))
}

/// The pure contract layer: maps a route and body to a status and JSON body, with no socket.
pub(crate) async fn dispatch(route: Route, body: Vec<u8>, state: &Dictation) -> (u16, String) {
    match route {
        Route::Status => {
            let status = state.status();
            (
                200,
                serde_json::to_string(&status).expect("a dictation status serializes"),
            )
        }
        Route::Infer => {
            if body.len() > MAX_WAV_BYTES {
                return error(413, CODE_TOO_LARGE, MESSAGE_TOO_LARGE);
            }
            let Some(pcm) = parse_wav(&body) else {
                return error(400, CODE_BAD_AUDIO, MESSAGE_BAD_AUDIO);
            };
            match state.transcribe(pcm).await {
                Ok(text) => (
                    200,
                    serde_json::to_string(&Transcript { text }).expect("a transcript serializes"),
                ),
                Err(TranscribeError::Unavailable) => {
                    error(503, CODE_UNAVAILABLE, MESSAGE_UNAVAILABLE)
                }
                Err(TranscribeError::Busy) => error(503, CODE_BUSY, MESSAGE_BUSY),
                Err(TranscribeError::WorkerFailed) => {
                    error(500, CODE_INFERENCE_FAILED, MESSAGE_INFERENCE_FAILED)
                }
            }
        }
        Route::NotFound => error(404, CODE_NOT_FOUND, MESSAGE_NOT_FOUND),
        Route::MethodNotAllowed => error(405, CODE_METHOD_NOT_ALLOWED, MESSAGE_METHOD_NOT_ALLOWED),
    }
}

enum BodyError {
    TooLarge,
    BadRequest,
}

async fn read_body(
    stream: &mut TcpStream,
    head: &relay::Head,
    leftover: Vec<u8>,
) -> Result<Vec<u8>, BodyError> {
    if head.chunked {
        return Err(BodyError::BadRequest);
    }
    let length = head.content_length.ok_or(BodyError::BadRequest)?;
    if length > MAX_WAV_BYTES {
        return Err(BodyError::TooLarge);
    }
    if leftover.len() > length {
        return Err(BodyError::BadRequest);
    }
    let mut body = leftover;
    if body.len() < length {
        let mut rest = vec![0u8; length - body.len()];
        match tokio::time::timeout(BODY_TIMEOUT, stream.read_exact(&mut rest)).await {
            Ok(Ok(_)) => {}
            _ => return Err(BodyError::BadRequest),
        }
        body.extend_from_slice(&rest);
    }
    Ok(body)
}

async fn write_response(stream: &mut TcpStream, status: u16, body: &str) {
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        404 => "Not Found",
        405 => "Method Not Allowed",
        413 => "Payload Too Large",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        _ => "Error",
    };
    let response = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let write = async {
        stream.write_all(response.as_bytes()).await?;
        stream.shutdown().await
    };
    let _ = tokio::time::timeout(BODY_TIMEOUT, write).await;
}

/// Handle one accepted connection: bounded head read, route, bounded body read, dispatch, JSON response, close.
pub(crate) async fn handle(mut stream: TcpStream, state: Arc<Dictation>) {
    let started = Instant::now();
    let mut method = String::from("-");
    let mut logged_route = Route::NotFound;
    let mut bytes = 0usize;
    let (status, response_body) = match relay::read_head(&mut stream).await {
        None => error(400, CODE_BAD_AUDIO, MESSAGE_BAD_AUDIO),
        Some((head, leftover)) => match relay::parse(&head) {
            None => error(400, CODE_BAD_AUDIO, MESSAGE_BAD_AUDIO),
            Some(parsed) => {
                method = parsed.method.clone();
                logged_route = route(&parsed.method, &parsed.target);
                match logged_route {
                    Route::Infer => match read_body(&mut stream, &parsed, leftover).await {
                        Ok(body) => {
                            bytes = body.len();
                            dispatch(Route::Infer, body, &state).await
                        }
                        Err(BodyError::TooLarge) => error(413, CODE_TOO_LARGE, MESSAGE_TOO_LARGE),
                        Err(BodyError::BadRequest) => error(400, CODE_BAD_AUDIO, MESSAGE_BAD_AUDIO),
                    },
                    other => dispatch(other, Vec::new(), &state).await,
                }
            }
        },
    };
    write_response(&mut stream, status, &response_body).await;
    let elapsed_ms = started.elapsed().as_millis() as u64;
    tracing::info!(
        target: "holosmith::dictation",
        method = %method,
        route = logged_route.word(),
        status,
        bytes,
        duration_ms = elapsed_ms,
        latency_ms = elapsed_ms,
        "a dictation request was handled"
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dictation::worker::fake::FakeWorker;
    use crate::dictation::{DictationBackend, DictationStatus, StartupOutcome};
    use std::net::SocketAddr;
    use std::time::Duration;
    use tokio::net::TcpListener;
    use tokio::sync::Notify;

    fn wav(pcm: &[u8]) -> Vec<u8> {
        let data_len = pcm.len() as u32;
        let mut out = Vec::with_capacity(WAV_HEADER_BYTES + pcm.len());
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(36 + data_len).to_le_bytes());
        out.extend_from_slice(b"WAVE");
        out.extend_from_slice(b"fmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&16_000u32.to_le_bytes());
        out.extend_from_slice(&32_000u32.to_le_bytes());
        out.extend_from_slice(&2u16.to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&data_len.to_le_bytes());
        out.extend_from_slice(pcm);
        out
    }

    fn ready_state(backend: DictationBackend, fake: FakeWorker) -> Dictation {
        Dictation::from_startup(StartupOutcome::Ready {
            backend,
            worker: Box::new(fake),
        })
    }

    fn unavailable_state(backend: DictationBackend) -> Dictation {
        Dictation::from_startup(StartupOutcome::Disabled { backend })
    }

    fn parse_response(bytes: &[u8]) -> (u16, String) {
        let text = String::from_utf8(bytes.to_vec()).expect("the response is UTF-8");
        let (head, body) = text
            .split_once("\r\n\r\n")
            .expect("the response has a head and body");
        let mut lines = head.lines();
        let status_line = lines.next().expect("a status line");
        let mut fields = status_line.split(' ');
        assert_eq!(fields.next(), Some("HTTP/1.1"));
        let status = fields
            .next()
            .expect("a status code")
            .parse::<u16>()
            .expect("a numeric status");
        let mut content_length = None;
        let mut content_type = None;
        let mut connection = None;
        for line in lines {
            if let Some((name, value)) = line.split_once(':') {
                let value = value.trim();
                match name.to_ascii_lowercase().as_str() {
                    "content-length" => {
                        content_length =
                            Some(value.parse::<usize>().expect("numeric content length"));
                    }
                    "content-type" => content_type = Some(value.to_string()),
                    "connection" => connection = Some(value.to_ascii_lowercase()),
                    _ => {}
                }
            }
        }
        assert_eq!(
            content_length,
            Some(body.len()),
            "Content-Length matches the body"
        );
        assert_eq!(content_type.as_deref(), Some("application/json"));
        assert_eq!(connection.as_deref(), Some("close"));
        (status, body.to_string())
    }

    async fn spawn_server(state: Arc<Dictation>) -> (SocketAddr, tokio::task::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("a loopback listener");
        let addr = listener.local_addr().expect("a listener address");
        let server = tokio::spawn(async move {
            relay::serve(listener, "dictation-test", move |stream| {
                let state = Arc::clone(&state);
                async move { handle(stream, state).await }
            })
            .await;
        });
        (addr, server)
    }

    async fn send_request(addr: SocketAddr, request: &[u8]) -> (u16, String) {
        let mut stream = TcpStream::connect(addr).await.expect("a connection");
        stream.write_all(request).await.expect("the request writes");
        let mut response = Vec::new();
        stream
            .read_to_end(&mut response)
            .await
            .expect("the response reads");
        parse_response(&response)
    }

    fn error_body(body: &str) -> ErrorBody {
        serde_json::from_str(body).expect("an error body parses")
    }

    #[test]
    fn route_matches_exact_paths_and_refuses_other_methods_and_targets() {
        assert_eq!(route("GET", "/status"), Route::Status);
        assert_eq!(route("POST", "/infer"), Route::Infer);
        for (method, target) in [
            ("POST", "/status"),
            ("GET", "/infer"),
            ("PUT", "/status"),
            ("DELETE", "/infer"),
            ("HEAD", "/status"),
        ] {
            assert_eq!(
                route(method, target),
                Route::MethodNotAllowed,
                "{method} {target}"
            );
        }
        for target in [
            "/",
            "/status/",
            "/status?x=1",
            "/infer?x=1",
            "/infer/",
            "/transcribe",
            "/healthz",
        ] {
            assert_eq!(route("GET", target), Route::NotFound, "{target}");
            assert_eq!(route("POST", target), Route::NotFound, "{target}");
        }
    }

    #[test]
    fn parse_wav_accepts_only_the_canonical_header_and_even_non_empty_pcm() {
        let pcm = [1u8, 0, 2, 0, 3, 0];
        let body = wav(&pcm);
        assert_eq!(body.len(), 44 + pcm.len());
        assert_eq!(parse_wav(&body), Some(&pcm[..]));

        let max_pcm = vec![0u8; MAX_PCM_BYTES];
        let max_wav = wav(&max_pcm);
        assert_eq!(max_wav.len(), MAX_WAV_BYTES);
        assert_eq!(
            parse_wav(&max_wav).map(|pcm| pcm.len()),
            Some(MAX_PCM_BYTES)
        );
    }

    #[test]
    fn parse_wav_rejects_every_header_or_length_variation() {
        let good = wav(&[1, 0, 2, 0]);
        for (label, mutated) in [
            ("short", good[..43].to_vec()),
            ("zero-data", wav(&[])),
            ("odd-pcm", {
                let mut bad = wav(&[1, 0, 2, 0]);
                bad[40] = 3;
                bad[4] = (36u32 + 3) as u8;
                bad.push(9);
                bad
            }),
            ("trailing-byte", {
                let mut bad = good.clone();
                bad.push(0);
                bad
            }),
            ("wrong-riff", {
                let mut bad = good.clone();
                bad[0] = b'R';
                bad[1] = b'I';
                bad[2] = b'F';
                bad[3] = b'F';
                bad[0] = b'X';
                bad
            }),
            ("wrong-wave", {
                let mut bad = good.clone();
                bad[8] = b'X';
                bad
            }),
            ("wrong-fmt-magic", {
                let mut bad = good.clone();
                bad[12] = b'X';
                bad
            }),
            ("wrong-data-magic", {
                let mut bad = good.clone();
                bad[36] = b'X';
                bad
            }),
            ("wrong-fmt-size", {
                let mut bad = good.clone();
                bad[16] = 15;
                bad
            }),
            ("non-pcm", {
                let mut bad = good.clone();
                bad[20] = 3;
                bad
            }),
            ("stereo", {
                let mut bad = good.clone();
                bad[22] = 2;
                bad
            }),
            ("wrong-rate", {
                let mut bad = good.clone();
                bad[24..28].copy_from_slice(&8_000u32.to_le_bytes());
                bad
            }),
            ("wrong-byte-rate", {
                let mut bad = good.clone();
                bad[28..32].copy_from_slice(&16_000u32.to_le_bytes());
                bad
            }),
            ("wrong-align", {
                let mut bad = good.clone();
                bad[32] = 4;
                bad
            }),
            ("wrong-bits", {
                let mut bad = good.clone();
                bad[34] = 8;
                bad
            }),
            ("wrong-data-len", {
                let mut bad = good.clone();
                bad[40] = 8;
                bad
            }),
            ("wrong-riff-len", {
                let mut bad = good.clone();
                bad[4] = 0;
                bad
            }),
            ("over-max-pcm", {
                let mut bad = vec![0u8; MAX_WAV_BYTES + 1];
                bad[..44].copy_from_slice(&good[..44]);
                bad
            }),
        ] {
            assert!(parse_wav(&mutated).is_none(), "{label} was accepted");
        }
    }

    #[tokio::test]
    async fn dispatch_status_is_the_exact_two_field_json_for_available_and_unavailable() {
        for backend in DictationBackend::ALL {
            let available = ready_state(backend, FakeWorker::ready(backend));
            let (status, body) = dispatch(Route::Status, Vec::new(), &available).await;
            assert_eq!(status, 200);
            assert_eq!(
                body,
                format!(
                    "{{\"available\":true,\"backend\":\"{}\"}}",
                    backend.as_str()
                )
            );
            let parsed: DictationStatus =
                serde_json::from_str(&body).expect("the status body parses");
            assert!(parsed.available);
            assert_eq!(parsed.backend, backend);

            let unavailable = unavailable_state(backend);
            let (status, body) = dispatch(Route::Status, Vec::new(), &unavailable).await;
            assert_eq!(status, 200);
            assert_eq!(
                body,
                format!(
                    "{{\"available\":false,\"backend\":\"{}\"}}",
                    backend.as_str()
                )
            );
        }
    }

    #[tokio::test]
    async fn dispatch_infer_returns_escaped_raw_text_and_passes_exact_pcm() {
        let fake = FakeWorker::ready(DictationBackend::Cpu).with_text("hello \"world\"\nline café");
        let state = ready_state(DictationBackend::Cpu, fake.clone());
        let pcm = [1u8, 0, 2, 0, 3, 0];
        let (status, body) = dispatch(Route::Infer, wav(&pcm), &state).await;
        assert_eq!(status, 200);
        assert_eq!(body, r#"{"text":"hello \"world\"\nline café"}"#);
        let transcript: Transcript =
            serde_json::from_str(&body).expect("the transcript body parses");
        assert_eq!(transcript.text, "hello \"world\"\nline café");
        assert_eq!(fake.received(), vec![pcm.to_vec()]);
        assert_eq!(fake.transcribe_count(), 1);
    }

    #[tokio::test]
    async fn dispatch_infer_refuses_bad_audio_too_large_and_unavailable_with_exact_codes() {
        for (label, body, wanted_status, wanted_code, wanted_message) in [
            (
                "empty-body",
                Vec::new(),
                400,
                CODE_BAD_AUDIO,
                MESSAGE_BAD_AUDIO,
            ),
            ("zero-pcm", wav(&[]), 400, CODE_BAD_AUDIO, MESSAGE_BAD_AUDIO),
            (
                "short-header",
                wav(&[1, 0])[..20].to_vec(),
                400,
                CODE_BAD_AUDIO,
                MESSAGE_BAD_AUDIO,
            ),
            (
                "odd-pcm",
                wav(&[1, 0, 2]),
                400,
                CODE_BAD_AUDIO,
                MESSAGE_BAD_AUDIO,
            ),
            (
                "oversize",
                vec![0u8; MAX_WAV_BYTES + 1],
                413,
                CODE_TOO_LARGE,
                MESSAGE_TOO_LARGE,
            ),
        ] {
            let fake = FakeWorker::ready(DictationBackend::Cpu);
            let state = ready_state(DictationBackend::Cpu, fake.clone());
            let (status, response) = dispatch(Route::Infer, body, &state).await;
            assert_eq!(status, wanted_status, "{label}");
            let error = error_body(&response);
            assert_eq!(error.code, wanted_code, "{label}");
            assert_eq!(error.message, wanted_message, "{label}");
            assert_eq!(fake.transcribe_count(), 0, "{label}");
        }

        let state = unavailable_state(DictationBackend::Rocm);
        let (status, response) = dispatch(Route::Infer, wav(&[1, 0]), &state).await;
        assert_eq!(status, 503);
        let error = error_body(&response);
        assert_eq!(error.code, CODE_UNAVAILABLE);
        assert_eq!(error.message, MESSAGE_UNAVAILABLE);
    }

    #[tokio::test]
    async fn dispatch_infer_answers_busy_while_one_inference_holds_the_worker() {
        let enter = Arc::new(Notify::new());
        let release = Arc::new(Notify::new());
        let fake = FakeWorker::ready(DictationBackend::Cpu)
            .gated(Arc::clone(&enter), Arc::clone(&release));
        let state = Arc::new(ready_state(DictationBackend::Cpu, fake.clone()));
        let first_state = Arc::clone(&state);
        let first =
            tokio::spawn(async move { dispatch(Route::Infer, wav(&[1, 0]), &first_state).await });
        tokio::time::timeout(Duration::from_secs(1), enter.notified())
            .await
            .expect("the first inference entered the worker");
        let (status, body) = dispatch(Route::Infer, wav(&[1, 0]), &state).await;
        assert_eq!(status, 503);
        let error = error_body(&body);
        assert_eq!(error.code, CODE_BUSY);
        assert_eq!(error.message, MESSAGE_BUSY);
        let (status, body) = dispatch(Route::Status, Vec::new(), &state).await;
        assert_eq!(status, 200);
        assert_eq!(body, r#"{"available":true,"backend":"cpu"}"#);
        release.notify_one();
        let (status, body) = first.await.expect("the first request task joins");
        assert_eq!(status, 200);
        assert_eq!(body, r#"{"text":"hello dictation"}"#);
        assert_eq!(fake.transcribe_count(), 1);
    }

    #[tokio::test]
    async fn dispatch_infer_maps_worker_failure_to_500_and_fails_closed() {
        let fake = FakeWorker::ready(DictationBackend::Vulkan).failing();
        let state = ready_state(DictationBackend::Vulkan, fake.clone());
        let pcm = [9u8, 8, 7, 6];
        let (status, body) = dispatch(Route::Infer, wav(&pcm), &state).await;
        assert_eq!(status, 500);
        let error = error_body(&body);
        assert_eq!(error.code, CODE_INFERENCE_FAILED);
        assert_eq!(error.message, MESSAGE_INFERENCE_FAILED);
        assert!(!body.contains("999"), "the error never carries audio");
        assert_eq!(fake.transcribe_count(), 1);

        let (status, body) = dispatch(Route::Status, Vec::new(), &state).await;
        assert_eq!(status, 200);
        assert_eq!(body, r#"{"available":false,"backend":"vulkan"}"#);
        let (status, body) = dispatch(Route::Infer, wav(&pcm), &state).await;
        assert_eq!(status, 503);
        assert_eq!(error_body(&body).code, CODE_UNAVAILABLE);
        assert_eq!(fake.transcribe_count(), 1);
    }

    #[tokio::test]
    async fn dispatch_unknown_routes_and_methods_have_exact_json_errors() {
        let state = unavailable_state(DictationBackend::Cpu);
        let (status, body) = dispatch(Route::NotFound, Vec::new(), &state).await;
        assert_eq!(status, 404);
        assert_eq!(error_body(&body).code, CODE_NOT_FOUND);
        let (status, body) = dispatch(Route::MethodNotAllowed, Vec::new(), &state).await;
        assert_eq!(status, 405);
        assert_eq!(error_body(&body).code, CODE_METHOD_NOT_ALLOWED);
    }

    #[tokio::test]
    async fn socket_serves_status_and_coalesced_or_split_infer_requests() {
        let fake = FakeWorker::ready(DictationBackend::Cpu).with_text("socket text");
        let state = Arc::new(ready_state(DictationBackend::Cpu, fake.clone()));
        let (addr, server) = spawn_server(Arc::clone(&state)).await;

        let (status, body) = send_request(
            addr,
            b"GET /status HTTP/1.1\r\nHost: 127.0.0.1:8091\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert_eq!(status, 200);
        assert_eq!(body, r#"{"available":true,"backend":"cpu"}"#);

        let pcm = [5u8, 0, 6, 0];
        let good = wav(&pcm);
        let mut coalesced = format!(
            "POST /infer HTTP/1.1\r\nHost: 127.0.0.1:8091\r\nContent-Type: audio/wav\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            good.len()
        )
        .into_bytes();
        coalesced.extend_from_slice(&good);
        let (status, body) = send_request(addr, &coalesced).await;
        assert_eq!(status, 200);
        assert_eq!(body, r#"{"text":"socket text"}"#);

        let mut stream = TcpStream::connect(addr).await.expect("a connection");
        let head = format!(
            "POST /infer HTTP/1.1\r\nHost: 127.0.0.1:8091\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            good.len()
        );
        stream
            .write_all(head.as_bytes())
            .await
            .expect("head writes");
        stream
            .write_all(&good[..10])
            .await
            .expect("first body half writes");
        tokio::task::yield_now().await;
        stream
            .write_all(&good[10..])
            .await
            .expect("second body half writes");
        let mut response = Vec::new();
        stream
            .read_to_end(&mut response)
            .await
            .expect("response reads");
        let (status, body) = parse_response(&response);
        assert_eq!(status, 200);
        assert_eq!(body, r#"{"text":"socket text"}"#);
        assert_eq!(fake.received(), vec![pcm.to_vec(), pcm.to_vec()]);

        server.abort();
    }

    #[tokio::test]
    async fn socket_refuses_missing_length_chunked_oversize_truncated_and_bad_routes() {
        let state = Arc::new(ready_state(
            DictationBackend::Cpu,
            FakeWorker::ready(DictationBackend::Cpu),
        ));
        let (addr, server) = spawn_server(state).await;

        let missing = b"POST /infer HTTP/1.1\r\nHost: 127.0.0.1:8091\r\nConnection: close\r\n\r\n";
        let (status, body) = send_request(addr, missing).await;
        assert_eq!(status, 400);
        assert_eq!(error_body(&body).code, CODE_BAD_AUDIO);

        let chunked = b"POST /infer HTTP/1.1\r\nHost: 127.0.0.1:8091\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n0\r\n\r\n";
        let (status, body) = send_request(addr, chunked).await;
        assert_eq!(status, 400);
        assert_eq!(error_body(&body).code, CODE_BAD_AUDIO);

        let oversized = format!(
            "POST /infer HTTP/1.1\r\nHost: 127.0.0.1:8091\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            MAX_WAV_BYTES + 1
        );
        let (status, body) = send_request(addr, oversized.as_bytes()).await;
        assert_eq!(status, 413);
        assert_eq!(error_body(&body).code, CODE_TOO_LARGE);

        let mut stream = TcpStream::connect(addr).await.expect("a connection");
        let truncated = "POST /infer HTTP/1.1\r\nHost: 127.0.0.1:8091\r\nContent-Length: 100\r\nConnection: close\r\n\r\n";
        stream
            .write_all(truncated.as_bytes())
            .await
            .expect("head writes");
        stream
            .write_all(&[0u8; 10])
            .await
            .expect("partial body writes");
        stream.shutdown().await.expect("the write half closes");
        let mut response = Vec::new();
        stream
            .read_to_end(&mut response)
            .await
            .expect("response reads");
        let (status, body) = parse_response(&response);
        assert_eq!(status, 400);
        assert_eq!(error_body(&body).code, CODE_BAD_AUDIO);

        let (status, body) = send_request(
            addr,
            b"GET /unknown HTTP/1.1\r\nHost: 127.0.0.1:8091\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert_eq!(status, 404);
        assert_eq!(error_body(&body).code, CODE_NOT_FOUND);

        let (status, body) = send_request(
            addr,
            b"GET /infer HTTP/1.1\r\nHost: 127.0.0.1:8091\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert_eq!(status, 405);
        assert_eq!(error_body(&body).code, CODE_METHOD_NOT_ALLOWED);

        server.abort();
    }

    #[tokio::test]
    async fn socket_answers_status_while_an_inference_is_in_flight() {
        let enter = Arc::new(Notify::new());
        let release = Arc::new(Notify::new());
        let fake = FakeWorker::ready(DictationBackend::Vulkan)
            .gated(Arc::clone(&enter), Arc::clone(&release));
        let state = Arc::new(ready_state(DictationBackend::Vulkan, fake));
        let (addr, server) = spawn_server(state).await;

        let good = wav(&[1, 0]);
        let mut infer_stream = TcpStream::connect(addr).await.expect("a connection");
        let request = format!(
            "POST /infer HTTP/1.1\r\nHost: 127.0.0.1:8091\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            good.len()
        );
        infer_stream
            .write_all(request.as_bytes())
            .await
            .expect("head writes");
        infer_stream.write_all(&good).await.expect("body writes");
        tokio::time::timeout(Duration::from_secs(1), enter.notified())
            .await
            .expect("the inference reached the worker");

        let (status, body) = send_request(
            addr,
            b"GET /status HTTP/1.1\r\nHost: 127.0.0.1:8091\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert_eq!(status, 200);
        assert_eq!(body, r#"{"available":true,"backend":"vulkan"}"#);

        release.notify_one();
        let mut response = Vec::new();
        infer_stream
            .read_to_end(&mut response)
            .await
            .expect("the inference response reads");
        let (status, body) = parse_response(&response);
        assert_eq!(status, 200);
        assert_eq!(body, r#"{"text":"hello dictation"}"#);

        server.abort();
    }
}
