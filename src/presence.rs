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

fn activity_payload(playback: &Playback, share_button: bool, include_cover: bool) -> Value {
    let artist_state = match playback.state {
        PlaybackState::Playing => truncate(&playback.track.artist, MAX_TEXT_CHARS),
        PlaybackState::Paused => state_with_timecode(
            &playback.track.artist,
            Some("⏸"),
            playback_timecode(playback),
        ),
        PlaybackState::Stopped => state_with_timecode(
            &playback.track.artist,
            Some("⏹"),
            playback_timecode(playback),
        ),
        PlaybackState::Unknown => {
            state_with_timecode(&playback.track.artist, None, playback_timecode(playback))
        }
    };
    let mut activity = json!({
        "type": 2,
        "name": truncate(
            &format!("{} — {}", playback.track.artist, playback.track.title),
            MAX_TEXT_CHARS
        ),
        "details": truncate(&playback.track.title, MAX_TEXT_CHARS),
        "state": artist_state
    });

    if let Some(cover_url) = playback.track.cover_url.as_ref().filter(|_| include_cover) {
        activity["assets"] = json!({ "large_image": cover_url });
    }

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
    } else {
        activity["timestamps"] = json!({});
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

fn state_with_timecode(artist: &str, label: Option<&str>, timecode: String) -> String {
    let suffix = match label {
        Some(label) => format!(" · {label} · {timecode}"),
        None => format!(" · {timecode}"),
    };
    let artist_length = MAX_TEXT_CHARS.saturating_sub(suffix.chars().count());
    format!("{}{}", truncate(artist, artist_length), suffix)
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

fn playback_timecode(playback: &Playback) -> String {
    let position = format_duration(playback.position);
    match playback.duration {
        Some(duration) => format!("{position} / {}", format_duration(duration)),
        None => position,
    }
}

fn format_duration(duration: Duration) -> String {
    let total_seconds = duration.as_secs();
    let hours = total_seconds / 3_600;
    let minutes = (total_seconds / 60) % 60;
    let seconds = total_seconds % 60;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

fn yandex_search_url(query: &str) -> String {
    let mut encoded = String::new();
    for character in query.chars() {
        let encoded_character = character
            .to_string()
            .bytes()
            .map(|byte| match byte {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                    (byte as char).to_string()
                }
                _ => format!("%{byte:02X}"),
            })
            .collect::<String>();
        if encoded.len() + encoded_character.len() > MAX_ENCODED_QUERY_BYTES {
            break;
        }
        encoded.push_str(&encoded_character);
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
    fn paused_activity_keeps_the_available_cover() {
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
        assert_eq!(activity["state"], "Исполнитель · ⏸ · 1:23 / 1:01:05");
        assert!(activity["timestamps"]
            .as_object()
            .expect("timestamps object")
            .is_empty());
    }

    #[test]
    fn paused_activity_keeps_a_static_timecode_without_running_timestamps() {
        let mut playback = Playback {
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
        let paused = activity_payload(&playback, false, false);

        assert_eq!(paused["details"], "Название");
        assert_eq!(paused["state"], "Исполнитель · ⏸ · 1:23 / 1:01:05");
        assert!(paused["timestamps"]
            .as_object()
            .expect("timestamps object")
            .is_empty());

        playback.state = PlaybackState::Stopped;
        let stopped = activity_payload(&playback, false, false);
        assert_eq!(stopped["state"], "Исполнитель · ⏹ · 1:23 / 1:01:05");
        assert!(stopped["timestamps"]
            .as_object()
            .expect("timestamps object")
            .is_empty());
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
        let timestamps = activity_payload(&playback, false, false)["timestamps"].clone();
        let start = timestamps["start"].as_u64().expect("start timestamp");
        let end = timestamps["end"].as_u64().expect("end timestamp");

        assert_eq!(end - start, 3_665_000);
    }

    #[test]
    fn static_timecode_is_not_truncated_by_a_long_artist_name() {
        let mut playback = Playback {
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

        let paused = activity_payload(&playback, false, false);
        assert_eq!(
            paused["state"].as_str().expect("state").chars().count(),
            MAX_TEXT_CHARS
        );
        assert!(paused["state"]
            .as_str()
            .expect("state")
            .ends_with("1:23 / 1:01:05"));

        playback.state = PlaybackState::Stopped;
        let stopped = activity_payload(&playback, false, false);
        assert!(stopped["state"]
            .as_str()
            .expect("state")
            .ends_with("1:23 / 1:01:05"));
    }
}
