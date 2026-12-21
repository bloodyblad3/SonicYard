use std::{
    fs::{File, OpenOptions},
    io::{self, Read, Write},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use serde_json::{Value, json};

use crate::domain::{Playback, PlaybackState};

const MAX_RPC_FRAME_BYTES: u32 = 1_048_576;
const MAX_TEXT_CHARS: usize = 128;

#[derive(Debug, thiserror::Error)]
pub enum PresenceError {
    #[error("Discord IPC is unavailable: {0}")]
    Io(#[from] io::Error),
    #[error("Discord sent an invalid RPC frame: {0}")]
    Json(#[from] serde_json::Error),
    #[error("Discord IPC protocol error: {0}")]
    Protocol(String),
}

pub trait PresencePublisher {
    fn publish(&mut self, playback: Option<&Playback>) -> Result<(), PresenceError>;
}

pub struct DiscordIpc {
    application_id: String,
    pipe: Option<File>,
}

impl DiscordIpc {
    pub fn new(application_id: String) -> Self {
        Self {
            application_id,
            pipe: None,
        }
    }

    fn connect(&self) -> Result<File, PresenceError> {
        let mut last_error = None;
        for index in 0..10 {
            let path = format!(r"\\?\pipe\discord-ipc-{index}");
            match OpenOptions::new().read(true).write(true).open(path) {
                Ok(mut pipe) => {
                    let handshake = json!({
                        "v": 1,
                        "client_id": self.application_id
                    });
                    write_frame(&mut pipe, 0, &serde_json::to_vec(&handshake)?)?;
                    let (opcode, response) = read_frame(&mut pipe)?;
                    if opcode != 1 || response.get("evt").and_then(Value::as_str) != Some("READY")
                    {
                        return Err(PresenceError::Protocol(
                            "expected READY after handshake".to_owned(),
                        ));
                    }
                    return Ok(pipe);
                }
                Err(error) => last_error = Some(error),
            }
        }

        Err(PresenceError::Io(last_error.unwrap_or_else(|| {
            io::Error::new(io::ErrorKind::NotFound, "Discord IPC pipe was not found")
        })))
    }

    fn set_activity(&mut self, playback: Option<&Playback>) -> Result<(), PresenceError> {
        if self.pipe.is_none() {
            self.pipe = Some(self.connect()?);
        }
        let activity = playback.map(activity_payload);
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or(Duration::ZERO)
            .as_millis()
            .to_string();
        let request = json!({
            "cmd": "SET_ACTIVITY",
            "args": {
                "pid": std::process::id(),
                "activity": activity
            },
            "nonce": nonce
        });
        let result = (|| {
            let pipe = self.pipe.as_mut().expect("connected above");
            write_frame(pipe, 1, &serde_json::to_vec(&request)?)?;
            loop {
                let (opcode, response) = read_frame(pipe)?;
                if opcode == 3 {
                    write_frame(pipe, 4, &serde_json::to_vec(&response)?)?;
                    continue;
                }
                if opcode != 1 {
                    return Err(PresenceError::Protocol(
                        "expected an RPC response frame".to_owned(),
                    ));
                }
                if response.get("evt").and_then(Value::as_str) == Some("ERROR") {
                    let message = response
                        .pointer("/data/message")
                        .and_then(Value::as_str)
                        .unwrap_or("Discord rejected SET_ACTIVITY");
                    return Err(PresenceError::Protocol(message.to_owned()));
                }
                return Ok(());
            }
        })();
        if result.is_err() {
            self.pipe = None;
        }
        result
    }
}

impl PresencePublisher for DiscordIpc {
    fn publish(&mut self, playback: Option<&Playback>) -> Result<(), PresenceError> {
        self.set_activity(playback)
    }
}

fn activity_payload(playback: &Playback) -> Value {
    let mut activity = json!({
        "type": 2,
        "details": truncate(&playback.track.title, MAX_TEXT_CHARS),
        "state": truncate(&playback.track.artist, MAX_TEXT_CHARS)
    });

    if playback.state == PlaybackState::Playing {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or(Duration::ZERO)
            .as_millis();
        let position_ms = playback.position.as_millis();
        let start = now.saturating_sub(position_ms);
        let mut timestamps = json!({ "start": start });
        if let Some(duration) = playback.duration {
            timestamps["end"] = json!(start.saturating_add(duration.as_millis()));
        }
        activity["timestamps"] = timestamps;
    }

    activity
}

fn write_frame<W: Write>(writer: &mut W, opcode: u32, payload: &[u8]) -> io::Result<()> {
    let length = u32::try_from(payload.len()).map_err(|_| {
        io::Error::new(io::ErrorKind::InvalidInput, "RPC frame exceeds u32 length")
    })?;
    if length > MAX_RPC_FRAME_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "RPC frame exceeds the configured size limit",
        ));
    }

    writer.write_all(&opcode.to_le_bytes())?;
    writer.write_all(&length.to_le_bytes())?;
    writer.write_all(payload)
}

fn read_frame<R: Read>(reader: &mut R) -> Result<(u32, Value), PresenceError> {
    let mut header = [0; 8];
    reader.read_exact(&mut header)?;
    let opcode = u32::from_le_bytes(header[..4].try_into().expect("fixed-size header"));
    let length = u32::from_le_bytes(header[4..].try_into().expect("fixed-size header"));
    if length > MAX_RPC_FRAME_BYTES {
        return Err(PresenceError::Protocol(
            "RPC frame exceeds the configured size limit".to_owned(),
        ));
    }

    let mut payload = vec![0; length as usize];
    reader.read_exact(&mut payload)?;
    Ok((opcode, serde_json::from_slice(&payload)?))
}

fn truncate(value: &str, max_chars: usize) -> String {
    value.chars().take(max_chars).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_rpc_header_in_little_endian() {
        let mut frame = Vec::new();

        write_frame(&mut frame, 1, b"{}").expect("frame should be written");

        assert_eq!(&frame[..8], &[1, 0, 0, 0, 2, 0, 0, 0]);
        assert_eq!(&frame[8..], b"{}");
    }

    #[test]
    fn reads_rpc_frame_and_json_payload() {
        let frame = [
            1, 0, 0, 0, 11, 0, 0, 0, b'{', b'"', b'o', b'k', b'"', b':', b't', b'r', b'u', b'e',
            b'}',
        ];

        let (opcode, payload) = read_frame(&mut frame.as_slice()).expect("valid frame");

        assert_eq!(opcode, 1);
        assert_eq!(payload["ok"], true);
    }

    #[test]
    fn text_is_truncated_by_characters_not_utf8_bytes() {
        assert_eq!(truncate("Ё".repeat(130).as_str(), 128).chars().count(), 128);
    }
}
