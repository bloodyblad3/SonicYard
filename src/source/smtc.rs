use std::time::Duration;

use windows::{
    core::HSTRING,
    Media::Control::{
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

    fn current(&self) -> Result<Option<Playback>, Self::Error> {
        let _apartment = MtaGuard::initialize()?;
        let manager = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()?.get()?;
        if manager.GetSessions()?.Size()? == 0 {
            return Ok(None);
        }
        let session = manager.GetCurrentSession()?;

        let properties = session.TryGetMediaPropertiesAsync()?.get()?;
        let title = nonempty(properties.Title()?);
        let artist = nonempty(properties.Artist()?);
        let (Some(title), Some(artist)) = (title, artist) else {
            return Ok(None);
        };

        let timeline = session.GetTimelineProperties()?;
        let duration = ticks_to_duration(timeline.EndTime()?.Duration);
        let duration = (duration > Duration::ZERO).then_some(duration);

        Ok(Some(Playback {
            track: Track {
                title,
                artist,
                cover_url: None,
            },
            state: playback_state(session.GetPlaybackInfo()?.PlaybackStatus()?),
            position: ticks_to_duration(timeline.Position()?.Duration),
            duration,
            source_id: session.SourceAppUserModelId()?.to_string_lossy(),
        }))
    }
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
