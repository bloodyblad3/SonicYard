use std::time::Duration;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Track {
    pub title: String,
    pub artist: String,
    pub cover_url: Option<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PlaybackState {
    Playing,
    Paused,
    Stopped,
    Unknown,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Playback {
    pub track: Track,
    pub state: PlaybackState,
    pub position: Duration,
    pub duration: Option<Duration>,
    pub source_id: String,
}

impl Playback {
    pub fn identity(&self) -> (&str, &str, &str) {
        (&self.source_id, &self.track.artist, &self.track.title)
    }

    pub fn remaining(&self) -> Option<Duration> {
        let duration = self.duration?;
        Some(duration.saturating_sub(self.position))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_uses_source_artist_and_title() {
        let playback = Playback {
            track: Track {
                title: "Track".to_owned(),
                artist: "Artist".to_owned(),
                cover_url: None,
            },
            state: PlaybackState::Playing,
            position: Duration::from_secs(30),
            duration: Some(Duration::from_secs(90)),
            source_id: "YandexMusic".to_owned(),
        };

        assert_eq!(playback.identity(), ("YandexMusic", "Artist", "Track"));
    }

    #[test]
    fn remaining_never_underflows_when_position_exceeds_duration() {
        let playback = Playback {
            track: Track {
                title: "Track".to_owned(),
                artist: "Artist".to_owned(),
                cover_url: None,
            },
            state: PlaybackState::Playing,
            position: Duration::from_secs(100),
            duration: Some(Duration::from_secs(90)),
            source_id: "YandexMusic".to_owned(),
        };

        assert_eq!(playback.remaining(), Some(Duration::ZERO));
    }

    #[test]
    fn remaining_is_unknown_without_duration() {
        let playback = Playback {
            track: Track {
                title: "Track".to_owned(),
                artist: "Artist".to_owned(),
                cover_url: None,
            },
            state: PlaybackState::Paused,
            position: Duration::from_secs(30),
            duration: None,
            source_id: "YandexMusic".to_owned(),
        };

        assert_eq!(playback.remaining(), None);
    }
}
