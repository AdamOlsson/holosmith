//! The broker's Compose healthcheck: one bounded Ping on its configured Unix socket.

use std::io::Write;
use std::path::Path;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use holosmith_core::broker_protocol::{
    Operation, Outcome, Reply, Request, read_frame, write_frame,
};

/// How long the healthcheck waits for the broker's answer.
pub const HEALTHCHECK_TIMEOUT: Duration = Duration::from_secs(3);

/// Connect to `socket` and ask `Ping`, requiring a matching `Pong` before `timeout` elapses.
pub fn check(socket: &Path, timeout: Duration) -> Result<(), String> {
    let deadline = Instant::now() + timeout;
    let (connected, connection) = mpsc::channel();
    let path = socket.to_path_buf();
    std::thread::spawn(move || {
        let result = std::os::unix::net::UnixStream::connect(&path);
        let _ = connected.send(result);
    });
    let remaining = deadline.saturating_duration_since(Instant::now());
    let mut stream = connection
        .recv_timeout(remaining)
        .map_err(|_| {
            format!(
                "the broker at {} did not accept a connection in time",
                socket.display()
            )
        })?
        .map_err(|error| {
            format!(
                "the broker at {} could not be reached ({error})",
                socket.display()
            )
        })?;
    let remaining = deadline.saturating_duration_since(Instant::now());
    stream.set_read_timeout(Some(remaining)).map_err(|error| {
        format!(
            "the broker at {} could not be timed ({error})",
            socket.display()
        )
    })?;
    stream.set_write_timeout(Some(remaining)).map_err(|error| {
        format!(
            "the broker at {} could not be timed ({error})",
            socket.display()
        )
    })?;
    let request = Request {
        id: 1,
        operation: Operation::Ping,
    };
    write_frame(&mut stream, &request).map_err(|error| {
        format!(
            "the broker at {} could not be asked ({error})",
            socket.display()
        )
    })?;
    let _ = stream.flush();
    let reply: Option<Reply> = read_frame(&mut stream).map_err(|error| {
        format!(
            "the broker at {} did not answer a reply ({error})",
            socket.display()
        )
    })?;
    match reply {
        Some(Reply {
            id,
            outcome: Outcome::Pong,
        }) if id == request.id => Ok(()),
        Some(other) => Err(format!(
            "the broker at {} answered {other:?} instead of a matching Pong",
            socket.display()
        )),
        None => Err(format!(
            "the broker at {} closed the connection without an answer",
            socket.display()
        )),
    }
}
