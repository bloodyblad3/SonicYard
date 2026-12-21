use std::{
    fs::{File, OpenOptions},
    io::{self, Read, Write},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use serde_json::{json, Value};

use crate::domain::{Playback, PlaybackState};

const MAX_RPC_FRAME_BYTES: u32 = 1_048_576;
const MAX_TEXT_CHARS: usize = 128;
const MAX_BUTTON_LABEL_CHARS: usize = 32;
const MAX_ENCODED_QUERY_BYTES: usize = 400;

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
    share_button: bool,
    pipe: Option<File>,
}

impl DiscordIpc {
    pub fn new(application_id: String, share_button: bool) -> Self {
        Self {
            application_id,
            share_button,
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
                    if opcode != 1 || response.get("evt").and_then(Value::as_str) != Some("READY") {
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

    fn set_activity(
        &mut self,
        playback: Option<&Playback>,
        share_button: bool,
        include_cover: bool,
    ) -> Result<(), PresenceError> {
        if self.pipe.is_none() {
            self.pipe = Some(self.connect()?);
        }
        let activity = playback.map(|item| activity_payload(item, share_button, include_cover));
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
        let Some(pipe) = self.pipe.as_mut() else {
            return Err(PresenceError::Protocol(
                "Discord IPC pipe was not connected".to_owned(),
            ));
        };
        let result = (|| {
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
                if !matches_rpc_response(&response, &nonce) {
                    tracing::debug!(
                        expected_nonce = %nonce,
                        response_nonce = ?response.get("nonce"),
                        response_command = ?response.get("cmd"),
                        response_event = ?response.get("evt"),
                        "ignoring unrelated Discord RPC frame"
                    );
                    continue;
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
        let mut share_button = self.share_button;
        let mut include_cover = playback.is_some_and(|item| item.track.cover_url.is_some());

        loop {
            match self.set_activity(playback, share_button, include_cover) {
                Ok(()) => return Ok(()),
                Err(error) if share_button => {
                    tracing::warn!(
                        %error,
                        "Discord rejected activity with the optional share button; retrying without it"
                    );
                    share_button = false;
                }
                Err(error) if include_cover => {
                    tracing::warn!(
                        %error,
                        "Discord rejected activity with optional cover art; retrying without it"
                    );
                    include_cover = false;
                }
                Err(error) => return Err(error),
            }
        }
    }
}

fn matches_rpc_response(response: &Value, nonce: &str) -> bool {
    response.get("nonce").and_then(Value::as_str) == Some(nonce)
}

fn activity_payload(playback: &Playback, share_button: bool, include_cover: bool) -> Value {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or(Duration::ZERO)
        .as_millis();
    activity_payload_at(playback, share_button, include_cover, now)
}

fn activity_payload_at(
    playback: &Playback,
    share_button: bool,
    include_cover: bool,
    now_ms: u128,
) -> Value {
    let mut activity = json!({
        "type": 2,
        "name": truncate(
            &format!("{} — {}", playback.track.artist, playback.track.title),
            MAX_TEXT_CHARS
        ),
        "details": truncate(&playback.track.title, MAX_TEXT_CHARS),
        "state": truncate(&playback.track.artist, MAX_TEXT_CHARS)
    });

    if let Some(cover_url) = playback.track.cover_url.as_ref().filter(|_| include_cover) {
        activity["assets"] = json!({ "large_image": cover_url });
    }

    if matches!(
        playback.state,
        PlaybackState::Playing | PlaybackState::Paused
    ) {
        let position_ms = playback.position.as_millis();
        let start = now_ms.saturating_sub(position_ms);
        let mut timestamps = json!({ "start": start });
        if let Some(duration) = playback.duration {
            timestamps["end"] = json!(start.saturating_add(duration.as_millis()));
        }
        activity["timestamps"] = timestamps;
    }

    if share_button {
        let query = format!("{} {}", playback.track.artist, playback.track.title);
        activity["buttons"] = json!([{
            "label": truncate("Слушать вместе", MAX_BUTTON_LABEL_CHARS),
            "url": yandex_search_url(&query)
        }]);
    }

    activity
}

fn write_frame<W: Write>(writer: &mut W, opcode: u32, payload: &[u8]) -> io::Result<()> {
    let length = u32::try_from(payload.len())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "RPC frame exceeds u32 length"))?;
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
    let opcode = u32::from_le_bytes([header[0], header[1], header[2], header[3]]);
    let length = u32::from_le_bytes([header[4], header[5], header[6], header[7]]);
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

fn yandex_search_url(query: &str) -> String {
    let mut encoded = String::with_capacity(query.len().min(MAX_ENCODED_QUERY_BYTES));
    for character in query.chars() {
        let mut character_bytes = [0; 4];
        let bytes = character.encode_utf8(&mut character_bytes).as_bytes();
        let encoded_length = bytes
            .iter()
            .map(|byte| match byte {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => 1,
                _ => 3,
            })
            .sum::<usize>();
        if encoded.len().saturating_add(encoded_length) > MAX_ENCODED_QUERY_BYTES {
            break;
        }
        for byte in bytes {
            match byte {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                    encoded.push(*byte as char);
                }
                _ => {
                    const HEX: &[u8; 16] = b"0123456789ABCDEF";
                    encoded.push('%');
                    encoded.push(HEX[(byte >> 4) as usize] as char);
                    encoded.push(HEX[(byte & 0x0f) as usize] as char);
                }
            }
        }
    }
    format!("https://music.yandex.ru/search?text={encoded}")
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
        assert!(payload["ok"].as_bool().expect("boolean field"));
    }

    #[test]
    fn text_is_truncated_by_characters_not_utf8_bytes() {
        assert_eq!(truncate("Ё".repeat(130).as_str(), 128).chars().count(), 128);
    }

    #[test]
    fn optional_button_uses_a_bounded_https_search_link() {
        let playback = Playback {
            track: crate::domain::Track {
                title: "Название".to_owned(),
                artist: "Исполнитель".to_owned(),
                cover_url: None,
            },
            state: PlaybackState::Playing,
            position: Duration::from_secs(5),
            duration: Some(Duration::from_secs(60)),
            source_id: "YandexMusic".to_owned(),
        };

        let without_button = activity_payload(&playback, false, true);
        let with_button = activity_payload(&playback, true, true);

        assert!(without_button.get("buttons").is_none());
        assert_eq!(with_button["name"], "Исполнитель — Название");
        assert_eq!(
            with_button["buttons"][0]["url"],
            "https://music.yandex.ru/search?text=%D0%98%D1%81%D0%BF%D0%BE%D0%BB%D0%BD%D0%B8%D1%82%D0%B5%D0%BB%D1%8C%20%D0%9D%D0%B0%D0%B7%D0%B2%D0%B0%D0%BD%D0%B8%D0%B5"
        );
        assert!(
            with_button["buttons"][0]["label"]
                .as_str()
                .expect("button label")
                .chars()
                .count()
                <= MAX_BUTTON_LABEL_CHARS
        );
    }

    #[test]
    fn search_url_bounds_long_encoded_queries() {
        let url = yandex_search_url(&"Ё".repeat(500));

        assert!(
            url.len() <= "https://music.yandex.ru/search?text=".len() + MAX_ENCODED_QUERY_BYTES
        );
    }

    #[test]
    fn publishes_an_available_cover_url_as_the_large_image() {
        let mut playback = Playback {
            track: crate::domain::Track {
                title: "Название".to_owned(),
                artist: "Исполнитель".to_owned(),
                cover_url: Some("https://imgdb.io/abc.jpg".to_owned()),
            },
            state: PlaybackState::Playing,
            position: Duration::from_secs(5),
            duration: Some(Duration::from_secs(60)),
            source_id: "YandexMusic".to_owned(),
        };

        assert_eq!(
            activity_payload(&playback, false, true)["assets"]["large_image"],
            "https://imgdb.io/abc.jpg"
        );
        playback.track.cover_url = None;
        assert!(activity_payload(&playback, false, true)
            .get("assets")
            .is_none());
    }

    #[test]
    fn activity_can_fall_back_without_cover_while_preserving_the_track() {
        let playback = Playback {
            track: crate::domain::Track {
                title: "Название".to_owned(),
                artist: "Исполнитель".to_owned(),
                cover_url: Some("https://imgdb.io/abc.jpg".to_owned()),
            },
            state: PlaybackState::Playing,
            position: Duration::from_secs(5),
            duration: Some(Duration::from_secs(60)),
            source_id: "YandexMusic".to_owned(),
        };
        let activity = activity_payload(&playback, true, false);

        assert_eq!(activity["name"], "Исполнитель — Название");
        assert!(activity.get("assets").is_none());
        assert!(activity.get("buttons").is_some());
    }

    #[test]
    fn paused_activity_keeps_track_text_and_cover() {
        let playback = Playback {
            track: crate::domain::Track {
                title: "Название".to_owned(),
                artist: "Исполнитель".to_owned(),
                cover_url: Some("https://imgdb.io/abc.jpg".to_owned()),
            },
            state: PlaybackState::Paused,
            position: Duration::from_secs(83),
            duration: Some(Duration::from_secs(3_665)),
            source_id: "YandexMusic".to_owned(),
        };
        let activity = activity_payload(&playback, false, true);

        assert_eq!(
            activity["assets"]["large_image"],
            "https://imgdb.io/abc.jpg"
        );
        assert_eq!(activity["name"], "Исполнитель — Название");
        assert_eq!(activity["details"], "Название");
        assert_eq!(activity["state"], "Исполнитель");
    }

    #[test]
    fn paused_activity_keeps_progress_timestamps_at_the_last_position() {
        let playback = Playback {
            track: crate::domain::Track {
                title: "Название".to_owned(),
                artist: "Исполнитель".to_owned(),
                cover_url: None,
            },
            state: PlaybackState::Paused,
            position: Duration::from_secs(83),
            duration: Some(Duration::from_secs(3_665)),
            source_id: "YandexMusic".to_owned(),
        };
        let paused = activity_payload_at(&playback, false, false, 10_000_000);
        let mut playing_playback = playback.clone();
        playing_playback.state = PlaybackState::Playing;
        let playing = activity_payload_at(&playing_playback, false, false, 10_000_000);
        let refreshed = activity_payload_at(&playback, false, false, 10_004_000);

        assert_eq!(paused["name"], "Исполнитель — Название");
        assert_eq!(paused["details"], "Название");
        assert_eq!(paused["state"], "Исполнитель");
        assert_eq!(paused["name"], playing["name"]);
        assert_eq!(paused["details"], playing["details"]);
        assert_eq!(paused["state"], playing["state"]);
        assert_eq!(paused["timestamps"]["start"], 9_917_000);
        assert_eq!(paused["timestamps"]["end"], 13_582_000);
        assert_eq!(refreshed["timestamps"]["start"], 9_921_000);
        assert_eq!(refreshed["timestamps"]["end"], 13_586_000);
    }

    #[test]
    fn playing_activity_keeps_progress_timestamps() {
        let playback = Playback {
            track: crate::domain::Track {
                title: "Название".to_owned(),
                artist: "Исполнитель".to_owned(),
                cover_url: None,
            },
            state: PlaybackState::Playing,
            position: Duration::from_secs(83),
            duration: Some(Duration::from_secs(3_665)),
            source_id: "YandexMusic".to_owned(),
        };
        let timestamps =
            activity_payload_at(&playback, false, false, 10_000_000)["timestamps"].clone();
        let start = timestamps["start"].as_u64().expect("start timestamp");
        let end = timestamps["end"].as_u64().expect("end timestamp");

        assert_eq!(start, 9_917_000);
        assert_eq!(end - start, 3_665_000);
    }

    #[test]
    fn rpc_response_must_match_the_request_nonce() {
        assert!(matches_rpc_response(
            &json!({"cmd": "SET_ACTIVITY", "nonce": "123"}),
            "123"
        ));
        assert!(!matches_rpc_response(
            &json!({"cmd": "SET_ACTIVITY", "nonce": "123"}),
            "456"
        ));
        assert!(!matches_rpc_response(
            &json!({"cmd": "DISPATCH", "evt": "READY"}),
            "123"
        ));
    }

    #[test]
    fn paused_artist_truncation_does_not_change_track_title() {
        let playback = Playback {
            track: crate::domain::Track {
                title: "Название".to_owned(),
                artist: "И".repeat(MAX_TEXT_CHARS + 10),
                cover_url: None,
            },
            state: PlaybackState::Paused,
            position: Duration::from_secs(83),
            duration: Some(Duration::from_secs(3_665)),
            source_id: "YandexMusic".to_owned(),
        };

        let paused = activity_payload_at(&playback, false, false, 10_000_000);
        assert_eq!(
            paused["state"].as_str().expect("state").chars().count(),
            MAX_TEXT_CHARS
        );
        assert_eq!(paused["details"], "Название");
    }
}
