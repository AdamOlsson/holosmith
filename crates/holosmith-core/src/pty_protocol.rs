//! The pty helper's frame protocol: constants and the stdin/stdout codec.
//!
//! The helper's stdout carries raw terminal bytes and no framing. Its stdin carries frames because a resize is not
//! bytes: [`TAG_DATA`] is bytes to write to the terminal master, and [`TAG_RESIZE`] is `rows` then `cols` as two
//! big-endian `u16`.

use std::io::{self, Read, Write};

/// The frame protocol's version: what `--protocol` must name.
pub const PROTOCOL: u32 = 1;

/// A data frame: the payload is bytes to write to the master.
pub const TAG_DATA: u8 = 1;

/// A resize frame: the payload is a row count and a column count, each a big-endian `u16`.
pub const TAG_RESIZE: u8 = 2;

/// A frame's header: one tag byte and a big-endian `u32` length.
pub const HEADER: usize = 5;

/// A resize frame's payload: `rows` then `cols`, two bytes each.
pub const RESIZE_BYTES: u32 = 4;

/// The rows a terminal starts with, before the server's first resize frame says otherwise.
pub const DEFAULT_ROWS: u16 = 24;

/// The columns a terminal starts with, before the server's first resize frame says otherwise.
pub const DEFAULT_COLS: u16 = 80;

/// One frame off the server's side of the helper's stdin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Frame {
    /// [`TAG_DATA`]: bytes for the program's stdin.
    Data(Vec<u8>),
    /// [`TAG_RESIZE`]: the grid the program should draw for.
    Resize { rows: u16, cols: u16 },
}

/// Why a frame could not be read, as one sentence.
#[derive(Debug)]
pub enum FrameError {
    /// The stream ended inside a frame: a header that stopped after its tag, or a payload shorter than its length.
    Truncated(&'static str),
    /// A tag byte this protocol has no frame for.
    UnknownTag(u8),
    /// A resize frame whose length is not [`RESIZE_BYTES`].
    ResizeLength(u32),
    /// The stream itself failed to read.
    Io(io::Error),
}

impl std::fmt::Display for FrameError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Truncated(part) => write!(
                f,
                "the frame stream ended in the middle of a frame's {part}, so the rest of it is lost"
            ),
            Self::UnknownTag(tag) => write!(
                f,
                "frame tag {tag} is not one this protocol has: 1 is data and 2 is a resize"
            ),
            Self::ResizeLength(length) => write!(
                f,
                "a resize frame carries rows and columns as two `u16`, so its length is {RESIZE_BYTES} and \
                 this one says {length}"
            ),
            Self::Io(error) => write!(f, "the frame stream could not be read: {error}"),
        }
    }
}

impl std::error::Error for FrameError {}

impl From<io::Error> for FrameError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// Read one frame, or `None` at a frame boundary's EOF.
pub fn read_frame(input: &mut impl Read) -> Result<Option<Frame>, FrameError> {
    let mut header = [0u8; HEADER];
    if !first_byte(input, &mut header[..1])? {
        return Ok(None);
    }
    let tag = header[0];
    if tag != TAG_DATA && tag != TAG_RESIZE {
        return Err(FrameError::UnknownTag(tag));
    }
    read_exact(input, &mut header[1..], "length")?;
    let length = u32::from_be_bytes([header[1], header[2], header[3], header[4]]);
    if tag == TAG_RESIZE && length != RESIZE_BYTES {
        return Err(FrameError::ResizeLength(length));
    }
    let mut payload = Vec::new();
    input
        .by_ref()
        .take(u64::from(length))
        .read_to_end(&mut payload)?;
    if payload.len() != length as usize {
        return Err(FrameError::Truncated("payload"));
    }
    if tag == TAG_DATA {
        return Ok(Some(Frame::Data(payload)));
    }
    Ok(Some(Frame::Resize {
        rows: u16::from_be_bytes([payload[0], payload[1]]),
        cols: u16::from_be_bytes([payload[2], payload[3]]),
    }))
}

/// Encode one frame — its tag, big-endian `u32` length and body — in the shape [`read_frame`] reads.
pub fn encode_frame(tag: u8, body: &[u8]) -> Vec<u8> {
    let mut frame = Vec::with_capacity(HEADER + body.len());
    frame.push(tag);
    frame.extend_from_slice(&(body.len() as u32).to_be_bytes());
    frame.extend_from_slice(body);
    frame
}

/// Write one frame in the same tag, big-endian length, payload shape [`read_frame`] reads.
pub fn write_frame(output: &mut impl Write, frame: &Frame) -> io::Result<()> {
    match frame {
        Frame::Data(bytes) => output.write_all(&encode_frame(TAG_DATA, bytes)),
        Frame::Resize { rows, cols } => {
            let mut body = Vec::with_capacity(RESIZE_BYTES as usize);
            body.extend_from_slice(&rows.to_be_bytes());
            body.extend_from_slice(&cols.to_be_bytes());
            output.write_all(&encode_frame(TAG_RESIZE, &body))
        }
    }
}

fn first_byte(input: &mut impl Read, byte: &mut [u8]) -> Result<bool, FrameError> {
    loop {
        match input.read(byte) {
            Ok(0) => return Ok(false),
            Ok(_) => return Ok(true),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(FrameError::Io(error)),
        }
    }
}

fn read_exact(
    input: &mut impl Read,
    buffer: &mut [u8],
    part: &'static str,
) -> Result<(), FrameError> {
    match input.read_exact(buffer) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => {
            Err(FrameError::Truncated(part))
        }
        Err(error) => Err(FrameError::Io(error)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A frame as the server writes it: the tag, a big-endian length, the payload.
    fn frame(tag: u8, payload: &[u8]) -> Vec<u8> {
        let mut bytes = vec![tag];
        bytes.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        bytes.extend_from_slice(payload);
        bytes
    }

    #[test]
    fn a_data_frame_is_the_bytes_it_carries() {
        let bytes = frame(TAG_DATA, b"ls\r");
        let mut input = bytes.as_slice();
        assert_eq!(
            read_frame(&mut input).expect("a well-formed frame"),
            Some(Frame::Data(b"ls\r".to_vec()))
        );
        let bytes = frame(TAG_DATA, b"");
        let mut empty = bytes.as_slice();
        assert_eq!(
            read_frame(&mut empty).expect("an empty frame"),
            Some(Frame::Data(Vec::new()))
        );
        assert_eq!(read_frame(&mut empty).expect("the end"), None);
    }

    #[test]
    fn a_resize_frame_is_rows_then_columns_as_two_u16() {
        let mut payload = Vec::new();
        payload.extend_from_slice(&40u16.to_be_bytes());
        payload.extend_from_slice(&100u16.to_be_bytes());
        let bytes = frame(TAG_RESIZE, &payload);
        let mut input = bytes.as_slice();
        assert_eq!(
            read_frame(&mut input).expect("a well-formed resize"),
            Some(Frame::Resize {
                rows: 40,
                cols: 100
            })
        );
    }

    #[test]
    fn write_frame_round_trips_through_read_frame() {
        for frame in [
            Frame::Data(b"hello\n".to_vec()),
            Frame::Data(Vec::new()),
            Frame::Resize { rows: 24, cols: 80 },
        ] {
            let mut bytes = Vec::new();
            write_frame(&mut bytes, &frame).expect("writing to a vector succeeds");
            let mut input = bytes.as_slice();
            assert_eq!(
                read_frame(&mut input).expect("a written frame reads"),
                Some(frame)
            );
            assert_eq!(read_frame(&mut input).expect("the end"), None);
        }
        let mut bytes = Vec::new();
        write_frame(&mut bytes, &Frame::Data(b"ok".to_vec())).expect("writes");
        assert_eq!(bytes, vec![TAG_DATA, 0, 0, 0, 2, b'o', b'k']);
    }

    #[test]
    fn an_eof_at_a_frame_boundary_ends_the_stream() {
        let mut input = [].as_slice();
        assert_eq!(read_frame(&mut input).expect("an ending"), None);
    }

    #[test]
    fn a_tag_this_protocol_does_not_have_is_refused_at_its_first_byte() {
        let mut input = [9u8, 0, 0, 0, 4].as_slice();
        let error = read_frame(&mut input).expect_err("an unknown tag");
        assert!(matches!(error, FrameError::UnknownTag(9)), "{error}");
        assert!(error.to_string().contains("1 is data and 2 is a resize"));
    }

    #[test]
    fn a_frame_that_stops_inside_its_header_or_payload_is_truncated() {
        let mut input = [TAG_DATA].as_slice();
        let error = read_frame(&mut input).expect_err("a header that stopped");
        assert!(matches!(error, FrameError::Truncated("length")), "{error}");

        let mut input = [TAG_DATA, 0, 0, 0, 4, b'o', b'k'].as_slice();
        let error = read_frame(&mut input).expect_err("a payload that stopped");
        assert!(matches!(error, FrameError::Truncated("payload")), "{error}");
    }

    #[test]
    fn a_resize_frame_whose_length_is_not_four_is_refused() {
        let bytes = frame(TAG_RESIZE, &[0, 40, 0, 100, 0, 0]);
        let mut input = bytes.as_slice();
        let error = read_frame(&mut input).expect_err("a resize of six bytes");
        assert!(matches!(error, FrameError::ResizeLength(6)), "{error}");
        assert!(error.to_string().contains("two `u16`"));
    }
}
