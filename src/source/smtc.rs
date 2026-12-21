use std::time::Duration;

use windows::{
    core::HSTRING,
    Media::Control::{
        GlobalSystemMediaTransportControlsSession,
        GlobalSystemMediaTransportControlsSessionManager,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus,
    },
    Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED},
};

use crate::domain::{Playback, PlaybackState, Track};

#[derive(Debug, thiserror::Error)]
pub enum SmtcError {
    #[error("Windows SMTC request failed: {0}")]
    Windows(#[from] windows::core::Error),
}

#[derive(Clone, Copy, Debug, Default)]
pub struct SmtcSource;

struct MtaGuard;

impl MtaGuard {
    fn initialize() -> Result<Self, windows::core::Error> {
        unsafe {
            RoInitialize(RO_INIT_MULTITHREADED)?;
        }
        Ok(Self)
    }
}

impl Drop for MtaGuard {
    fn drop(&mut self) {
        unsafe {
            RoUninitialize();
        }
    }
}

impl crate::source::PlaybackSource for SmtcSource {
    type Error = SmtcError;

    fn current(&self, source_match: &str) -> Result<Option<Playback>, Self::Error> {
        let _apartment = MtaGuard::initialize()?;
        let manager = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()?.get()?;
        let sessions = manager.GetSessions()?;
        if sessions.Size()? == 0 {
            return Ok(None);
        }
        let mut fallback = None;
        if let Ok(session) = manager.GetCurrentSession() {
            let source_id = session.SourceAppUserModelId()?.to_string_lossy();
            if source_matches(&source_id, source_match) {
                if let Some(playback) = read_session(&session, source_id)? {
                    if playback.state == PlaybackState::Playing {
                        return Ok(Some(playback));
                    }
                    fallback = Some(playback);
                }
            }
        }

        for index in 0..sessions.Size()? {
            let session = sessions.GetAt(index)?;
            let source_id = session.SourceAppUserModelId()?.to_string_lossy();
            if !source_matches(&source_id, source_match) {
                continue;
            }
            if let Some(playback) = read_session(&session, source_id)? {
                if playback.state == PlaybackState::Playing {
                    return Ok(Some(playback));
                }
                if fallback.is_none() {
                    fallback = Some(playback);
                }
            }
        }

        Ok(fallback)
    }
}

fn read_session(
    session: &GlobalSystemMediaTransportControlsSession,
    source_id: String,
) -> Result<Option<Playback>, SmtcError> {
    let properties = session.TryGetMediaPropertiesAsync()?.get()?;
    let title = nonempty(properties.Title()?);
    let artist = nonempty(properties.Artist()?);
    let (Some(title), Some(artist)) = (title, artist) else {
        return Ok(None);
    };

    let state = playback_state(session.GetPlaybackInfo()?.PlaybackStatus()?);
    if state == PlaybackState::Stopped {
        return Ok(None);
    }
    let timeline = session.GetTimelineProperties()?;
    let duration = ticks_to_duration(timeline.EndTime()?.Duration);
    let duration = (duration > Duration::ZERO).then_some(duration);

    Ok(Some(Playback {
        track: Track {
            title,
            artist,
            cover_url: None,
        },
        state,
        position: ticks_to_duration(timeline.Position()?.Duration),
        duration,
        source_id,
    }))
}

fn source_matches(source_id: &str, filter: &str) -> bool {
    let source_id = source_id.to_lowercase();
    let filter = filter.to_lowercase();
    source_id.contains(&filter) || (filter == "yandex" && source_id.contains("яндекс"))
}

fn nonempty(value: HSTRING) -> Option<String> {
    let value = value.to_string_lossy();
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_owned())
}

fn ticks_to_duration(ticks: i64) -> Duration {
    Duration::from_nanos((ticks.max(0) as u64).saturating_mul(100))
}

fn playback_state(
    status: GlobalSystemMediaTransportControlsSessionPlaybackStatus,
) -> PlaybackState {
    use GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status;

    match status {
        Status::Playing => PlaybackState::Playing,
        Status::Paused => PlaybackState::Paused,
        Status::Stopped => PlaybackState::Stopped,
        _ => PlaybackState::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_yandex_filter_matches_localized_windows_app_id() {
        assert!(source_matches("Яндекс Музыка.exe", "yandex"));
        assert!(source_matches("YandexMusic.exe", "yandex"));
        assert!(!source_matches("chrome.exe", "yandex"));
    }
}
