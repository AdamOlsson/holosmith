//! Raw HTTP/1.1 client for the fixed dictation service, and the canonical WAV request encoder.
//!
//! One connection per request, `Connection: close`, no TLS, no auth, no body logging. Status and infer responses
//! are parsed strictly with bounded bodies; service error text is dropped and never forwarded or logged.

use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::time::Duration;

use holosmith_core::dictation::{CHANNELS, DictationStatus, PORT, SAMPLE_BITS, SAMPLE_RATE_HZ};
use serde::Deserialize;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use super::DictationError;

/// The canonical RIFF WAVE header length.
pub const WAV_HEADER_BYTES: usize = 44;

/// Maximum body accepted for a status response.
pub const MAX_STATUS_BODY: usize = 1024;

/// Maximum body accepted for an inference response.
pub const MAX_INFER_BODY: usize = 64 * 1024;

/// Maximum header bytes accepted from the service.
pub const MAX_HEADER_BYTES: usize = 8 * 1024;

/// The dictation service calls the controller makes.
pub trait DictationService: Send + Sync {
    fn status<'a>(
        &'a self,
    ) -> Pin<Box<dyn Future<Output = Result<DictationStatus, DictationError>> + Send + 'a>>;

    fn infer<'a>(
        &'a self,
        wav: Vec<u8>,
    ) -> Pin<Box<dyn Future<Output = Result<String, DictationError>> + Send + 'a>>;
}

/// The raw HTTP client for the fixed dictation service.
#[derive(Debug, Clone, Copy)]
pub struct HttpDictation {
    addr: SocketAddr,
    status_timeout: Duration,
    infer_timeout: Duration,
}

impl HttpDictation {
    pub fn new(addr: SocketAddr, status_timeout: Duration, infer_timeout: Duration) -> Self {
        Self {
            addr,
            status_timeout,
            infer_timeout,
        }
    }

    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    async fn status_request(&self) -> Result<DictationStatus, DictationError> {
        let host = format!("Host: 127.0.0.1:{PORT}\r\n");
        let request = format!("GET /status HTTP/1.1\r\n{host}Connection: close\r\n\r\n");
        let response = self
            .exchange(
                request.as_bytes(),
                &[],
                self.status_timeout,
                MAX_STATUS_BODY,
            )
            .await
            .map_err(|_| DictationError::Unavailable)?;
        if response.status != 200 {
            return Err(DictationError::Unavailable);
        }
        serde_json::from_slice(&response.body).map_err(|_| DictationError::Unavailable)
    }

    async fn infer_request(&self, wav: Vec<u8>) -> Result<String, DictationError> {
        let head = format!(
            "POST /infer HTTP/1.1\r\nHost: 127.0.0.1:{PORT}\r\nContent-Type: audio/wav\r\n\
             Content-Length: {}\r\nConnection: close\r\n\r\n",
            wav.len()
        );
        let response = self
            .exchange(head.as_bytes(), &wav, self.infer_timeout, MAX_INFER_BODY)
            .await?;
        if response.status != 200 {
            return Err(if response.status == 503 {
                DictationError::Unavailable
            } else {
                DictationError::Failed
            });
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct InferReply {
            text: String,
        }
        let reply: InferReply =
            serde_json::from_slice(&response.body).map_err(|_| DictationError::Failed)?;
        Ok(reply.text)
    }

    async fn exchange(
        &self,
        request_head: &[u8],
        body: &[u8],
        timeout: Duration,
        max_body: usize,
    ) -> Result<RawResponse, RequestFailure> {
        let work = async {
            let mut stream = TcpStream::connect(self.addr)
                .await
                .map_err(|_| RequestFailure::Unavailable)?;
            stream
                .write_all(request_head)
                .await
                .map_err(|_| RequestFailure::Unavailable)?;
            if !body.is_empty() {
                stream
                    .write_all(body)
                    .await
                    .map_err(|_| RequestFailure::Unavailable)?;
            }
            stream
                .flush()
                .await
                .map_err(|_| RequestFailure::Unavailable)?;

            let mut raw = Vec::new();
            let limit = MAX_HEADER_BYTES + max_body;
            let mut parsed: Option<(usize, Head)> = None;
            let mut chunk = [0u8; 4096];
            loop {
                let read = stream
                    .read(&mut chunk)
                    .await
                    .map_err(|_| RequestFailure::Unavailable)?;
                if read == 0 {
                    let Some((split, head)) = parsed else {
                        return Err(RequestFailure::Failed);
                    };
                    let body = &raw[split..];
                    if body.len() > max_body {
                        return Err(RequestFailure::Failed);
                    }
                    if let Some(length) = head.content_length
                        && body.len() != length
                    {
                        return Err(RequestFailure::Failed);
                    }
                    return Ok(RawResponse {
                        status: head.status,
                        body: body.to_vec(),
                    });
                }
                raw.extend_from_slice(&chunk[..read]);
                if raw.len() > limit {
                    return Err(RequestFailure::Failed);
                }
                if parsed.is_none() {
                    if let Some(end) = raw.windows(4).position(|window| window == b"\r\n\r\n") {
                        if end > MAX_HEADER_BYTES {
                            return Err(RequestFailure::Failed);
                        }
                        let head = parse_head(&raw[..end])?;
                        let split = end + 4;
                        parsed = Some((split, head));
                    } else if raw.len() > MAX_HEADER_BYTES {
                        return Err(RequestFailure::Failed);
                    }
                }
                if let Some((split, head)) = parsed.as_ref() {
                    let body = &raw[*split..];
                    if let Some(length) = head.content_length {
                        if length > max_body {
                            return Err(RequestFailure::Failed);
                        }
                        if body.len() > length {
                            return Err(RequestFailure::Failed);
                        }
                        if body.len() == length {
                            return Ok(RawResponse {
                                status: head.status,
                                body: body.to_vec(),
                            });
                        }
                    } else if body.len() > max_body {
                        return Err(RequestFailure::Failed);
                    }
                }
            }
        };
        match tokio::time::timeout(timeout, work).await {
            Ok(result) => result,
            Err(_) => Err(RequestFailure::Unavailable),
        }
    }
}

impl DictationService for HttpDictation {
    fn status<'a>(
        &'a self,
    ) -> Pin<Box<dyn Future<Output = Result<DictationStatus, DictationError>> + Send + 'a>> {
        Box::pin(async move { self.status_request().await })
    }

    fn infer<'a>(
        &'a self,
        wav: Vec<u8>,
    ) -> Pin<Box<dyn Future<Output = Result<String, DictationError>> + Send + 'a>> {
        Box::pin(async move { self.infer_request(wav).await })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RequestFailure {
    Unavailable,
    Failed,
}

impl From<RequestFailure> for DictationError {
    fn from(value: RequestFailure) -> Self {
        match value {
            RequestFailure::Unavailable => Self::Unavailable,
            RequestFailure::Failed => Self::Failed,
        }
    }
}

struct RawResponse {
    status: u16,
    body: Vec<u8>,
}

struct Head {
    status: u16,
    content_length: Option<usize>,
}

fn parse_head(raw: &[u8]) -> Result<Head, RequestFailure> {
    let head = std::str::from_utf8(raw).map_err(|_| RequestFailure::Failed)?;
    let mut lines = head.split("\r\n");
    let status_line = lines.next().ok_or(RequestFailure::Failed)?;
    let mut parts = status_line.split_whitespace();
    let version = parts.next().ok_or(RequestFailure::Failed)?;
    if !version.starts_with("HTTP/") {
        return Err(RequestFailure::Failed);
    }
    let status = parts
        .next()
        .ok_or(RequestFailure::Failed)?
        .parse::<u16>()
        .map_err(|_| RequestFailure::Failed)?;
    let mut content_length: Option<usize> = None;
    for line in lines {
        let (name, value) = line.split_once(':').ok_or(RequestFailure::Failed)?;
        if name.trim().eq_ignore_ascii_case("content-length") {
            if content_length.is_some() {
                return Err(RequestFailure::Failed);
            }
            let length = value
                .trim()
                .parse::<usize>()
                .map_err(|_| RequestFailure::Failed)?;
            content_length = Some(length);
        } else if name.trim().eq_ignore_ascii_case("transfer-encoding") {
            return Err(RequestFailure::Failed);
        }
    }
    Ok(Head {
        status,
        content_length,
    })
}

/// Encode PCM samples as the canonical 44-byte RIFF WAVE header plus s16le payload.
///
/// The input is a byte stream of complete samples; a trailing odd byte is dropped so the WAV stays canonical.
pub fn encode_wav(pcm: &[u8]) -> Vec<u8> {
    let data_len = pcm.len() & !1;
    let pcm = &pcm[..data_len];
    let channels = u32::from(CHANNELS);
    let bytes_per_sample = u32::from(SAMPLE_BITS / 8);
    let byte_rate = SAMPLE_RATE_HZ * channels * bytes_per_sample;
    let block_align = u16::from(CHANNELS) * u16::from(SAMPLE_BITS / 8);
    let mut wav = Vec::with_capacity(WAV_HEADER_BYTES + data_len);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36u32 + data_len as u32).to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&u16::from(CHANNELS).to_le_bytes());
    wav.extend_from_slice(&SAMPLE_RATE_HZ.to_le_bytes());
    wav.extend_from_slice(&byte_rate.to_le_bytes());
    wav.extend_from_slice(&block_align.to_le_bytes());
    wav.extend_from_slice(&u16::from(SAMPLE_BITS).to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&(data_len as u32).to_le_bytes());
    wav.extend_from_slice(pcm);
    wav
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    fn address() -> SocketAddr {
        "127.0.0.1:1".parse().expect("a literal address parses")
    }

    async fn serve_once(reply: Vec<u8>, seen: tokio::sync::oneshot::Sender<Vec<u8>>) -> SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("an ephemeral listener binds");
        let addr = listener.local_addr().expect("a bound address");
        tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.expect("one connection arrives");
            let mut request = Vec::new();
            let mut chunk = [0u8; 4096];
            loop {
                let read = socket
                    .read(&mut chunk)
                    .await
                    .expect("the request is readable");
                if read == 0 {
                    break;
                }
                request.extend_from_slice(&chunk[..read]);
                if let Some(end) = request.windows(4).position(|window| window == b"\r\n\r\n") {
                    let head = String::from_utf8_lossy(&request[..end]).to_string();
                    let content_length = head
                        .lines()
                        .find_map(|line| {
                            let (name, value) = line.split_once(':')?;
                            name.eq_ignore_ascii_case("content-length")
                                .then(|| value.trim().parse::<usize>().ok())
                                .flatten()
                        })
                        .unwrap_or(0);
                    if request.len() >= end + 4 + content_length {
                        break;
                    }
                }
            }
            let _ = seen.send(request);
            let _ = socket.write_all(&reply).await;
            let _ = socket.shutdown().await;
        });
        addr
    }

    fn reply(status: u16, body: &str) -> Vec<u8> {
        format!(
            "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
             Connection: close\r\n\r\n{body}",
            body.len()
        )
        .into_bytes()
    }

    fn client(addr: SocketAddr, timeout: Duration) -> HttpDictation {
        HttpDictation::new(addr, timeout, timeout)
    }

    #[test]
    fn encode_wav_has_the_exact_canonical_header_and_truncates_odd_tail() {
        let pcm = [1u8, 2, 3, 4, 5];
        let wav = encode_wav(&pcm);
        assert_eq!(wav.len(), WAV_HEADER_BYTES + 4);
        assert_eq!(&wav[..4], b"RIFF");
        assert_eq!(
            u32::from_le_bytes(wav[4..8].try_into().expect("riff size")),
            40
        );
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(&wav[12..16], b"fmt ");
        assert_eq!(
            u32::from_le_bytes(wav[16..20].try_into().expect("fmt size")),
            16
        );
        assert_eq!(
            u16::from_le_bytes(wav[20..22].try_into().expect("format")),
            1
        );
        assert_eq!(
            u16::from_le_bytes(wav[22..24].try_into().expect("channels")),
            1
        );
        assert_eq!(
            u32::from_le_bytes(wav[24..28].try_into().expect("rate")),
            16_000
        );
        assert_eq!(
            u32::from_le_bytes(wav[28..32].try_into().expect("byte rate")),
            32_000
        );
        assert_eq!(
            u16::from_le_bytes(wav[32..34].try_into().expect("align")),
            2
        );
        assert_eq!(
            u16::from_le_bytes(wav[34..36].try_into().expect("bits")),
            16
        );
        assert_eq!(&wav[36..40], b"data");
        assert_eq!(
            u32::from_le_bytes(wav[40..44].try_into().expect("data size")),
            4
        );
        assert_eq!(&wav[44..], &[1, 2, 3, 4]);
        assert_eq!(encode_wav(&[]).len(), WAV_HEADER_BYTES);
    }

    async fn serve_raw(reply: Vec<u8>) -> SocketAddr {
        let (tx, _rx) = tokio::sync::oneshot::channel();
        serve_once(reply, tx).await
    }

    #[tokio::test]
    async fn malformed_truncated_mismatched_and_chunked_responses_are_rejected() {
        // EOF framing is accepted without Content-Length.
        let body = r#"{"available":true,"backend":"cpu"}"#;
        let addr = serve_raw(format!("HTTP/1.1 200 OK\r\n\r\n{body}").into_bytes()).await;
        let status = client(addr, Duration::from_secs(2))
            .status()
            .await
            .expect("eof framing is accepted");
        assert!(status.available);

        for raw in [
            b"".to_vec(),
            b"garbage".to_vec(),
            b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\n{}".to_vec(),
            b"HTTP/1.1 200 OK\r\nContent-Length: 1\r\n\r\n{}".to_vec(),
            b"HTTP/1.1 200 OK\r\nContent-Length: 99\r\n\r\n{}".to_vec(),
            b"RTSP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}".to_vec(),
            b"HTTP/1.1 xx\r\n\r\n{}".to_vec(),
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\n{}\r\n0\r\n\r\n".to_vec(),
        ] {
            let addr = serve_raw(raw.clone()).await;
            let result = client(addr, Duration::from_secs(2))
                .infer(encode_wav(&[0, 0]))
                .await;
            assert_eq!(
                result,
                Err(DictationError::Failed),
                "{:?}",
                String::from_utf8_lossy(&raw)
            );
        }
    }

    #[tokio::test]
    async fn oversize_status_and_infer_bodies_are_rejected() {
        let mut big_status = b"HTTP/1.1 200 OK\r\n\r\n".to_vec();
        big_status.resize(big_status.len() + MAX_STATUS_BODY + 1, b' ');
        let addr = serve_raw(big_status).await;
        assert_eq!(
            client(addr, Duration::from_secs(2)).status().await,
            Err(DictationError::Unavailable)
        );

        let mut big_infer = b"HTTP/1.1 200 OK\r\n\r\n".to_vec();
        big_infer.resize(big_infer.len() + MAX_INFER_BODY + 1, b' ');
        let addr = serve_raw(big_infer).await;
        assert_eq!(
            client(addr, Duration::from_secs(2))
                .infer(encode_wav(&[0, 0]))
                .await,
            Err(DictationError::Failed)
        );
    }

    #[tokio::test]
    async fn status_parses_exact_shape_and_rejects_extras_and_wrong_backend() {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let addr = serve_once(reply(200, r#"{"available":true,"backend":"cpu"}"#), tx).await;
        let status = client(addr, Duration::from_secs(2))
            .status()
            .await
            .expect("valid status");
        assert!(status.available);
        assert_eq!(status.backend, super::super::DictationBackend::Cpu);
        let request = rx.await.expect("the request was recorded");
        let text = String::from_utf8_lossy(&request);
        assert!(text.starts_with("GET /status HTTP/1.1\r\nHost: 127.0.0.1:8091\r\n"));
        assert!(text.contains("Connection: close\r\n"));

        for body in [
            r#"{"available":true,"backend":"cpu","extra":1}"#,
            r#"{"available":true,"backend":"metal"}"#,
            r#"{"available":true}"#,
            r#"not json"#,
        ] {
            let (tx, _rx) = tokio::sync::oneshot::channel();
            let addr = serve_once(reply(200, body), tx).await;
            assert!(
                client(addr, Duration::from_secs(2)).status().await.is_err(),
                "{body}"
            );
        }
        let (tx, _rx) = tokio::sync::oneshot::channel();
        let addr = serve_once(reply(503, "{}"), tx).await;
        assert!(client(addr, Duration::from_secs(2)).status().await.is_err());
    }

    #[tokio::test]
    async fn infer_sends_wav_and_parses_only_one_text_key() {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let addr = serve_once(reply(200, r#"{"text":" hello \n"}"#), tx).await;
        let wav = encode_wav(&[1, 0, 2, 0]);
        let text = client(addr, Duration::from_secs(2))
            .infer(wav.clone())
            .await
            .expect("valid inference");
        assert_eq!(text, " hello \n");
        let request = rx.await.expect("the request was recorded");
        let split = request
            .windows(4)
            .position(|window| window == b"\r\n\r\n")
            .expect("head ends");
        let head = String::from_utf8_lossy(&request[..split]);
        assert!(head.starts_with("POST /infer HTTP/1.1\r\n"));
        assert!(head.contains("Content-Type: audio/wav\r\n"));
        assert!(head.contains(&format!("Content-Length: {}\r\n", wav.len())));
        assert_eq!(&request[split + 4..], wav.as_slice());

        for (status, body, expected) in [
            (
                503,
                r#"{"code":"dictation_unavailable","message":"x"}"#,
                DictationError::Unavailable,
            ),
            (
                500,
                r#"{"code":"dictation_inference_failed","message":"x"}"#,
                DictationError::Failed,
            ),
            (
                400,
                r#"{"code":"dictation_bad_audio","message":"x"}"#,
                DictationError::Failed,
            ),
            (200, r#"{"text":"x","extra":1}"#, DictationError::Failed),
            (200, r#"{"text":1}"#, DictationError::Failed),
            (200, r#"[]"#, DictationError::Failed),
        ] {
            let (tx, _rx) = tokio::sync::oneshot::channel();
            let addr = serve_once(reply(status, body), tx).await;
            assert_eq!(
                client(addr, Duration::from_secs(2))
                    .infer(encode_wav(&[0, 0]))
                    .await,
                Err(expected),
                "status {status} body {body}"
            );
        }
    }

    #[tokio::test]
    async fn slow_service_times_out_for_both_calls() {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("an ephemeral listener binds");
        let addr = listener.local_addr().expect("a bound address");
        tokio::spawn(async move {
            let (_socket, _) = listener.accept().await.expect("accept");
            tokio::time::sleep(Duration::from_secs(5)).await;
        });
        let result = client(addr, Duration::from_millis(30)).status().await;
        assert_eq!(result, Err(DictationError::Unavailable));

        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("an ephemeral listener binds");
        let addr = listener.local_addr().expect("a bound address");
        tokio::spawn(async move {
            let (_socket, _) = listener.accept().await.expect("accept");
            tokio::time::sleep(Duration::from_secs(5)).await;
        });
        let result = client(addr, Duration::from_millis(30))
            .infer(encode_wav(&[0, 0]))
            .await;
        assert_eq!(result, Err(DictationError::Unavailable));
    }

    #[test]
    fn address_fixture_parses() {
        assert_eq!(address().port(), 1);
    }
}
