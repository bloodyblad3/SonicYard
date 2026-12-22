use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

use crate::{
    cover::{CoverKey, CoverWorker, ImgDbUploader},
    domain::{Playback, PlaybackState},
    presence::{DiscordIpc, PresencePublisher},
    source::{PlaybackSource, SmtcArtworkSource, SmtcSource},
};
use tracing::{debug, info, warn};
use windows::{
    core::w,
    Win32::{
        Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE},
        System::Threading::{CreateMutexW, ReleaseMutex},
    },
};

const DEFAULT_APPLICATION_ID: &str = "1574187356003635310";

const SAMPLE_INTERVAL: Duration = Duration::from_secs(1);
const RETRY_INTERVAL: Duration = Duration::from_secs(5);
const PAUSE_TIMEOUT: Duration = Duration::from_secs(300);
type PresenceKey = Option<(
    String,
    String,
    String,
    PlaybackState,
    Option<String>,
    Option<Duration>,
)>;

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("--discord-app-id needs a value")]
    MissingApplicationIdValue,
    #[error("unknown argument: {0}")]
    UnknownArgument(String),
    #[error(
        "usage: sonicyard [--discord-app-id ID] [--no-share-button] [--no-share-cover]\n\
         Alternatively set SONICYARD_DISCORD_APP_ID. \
         Only Yandex Music SMTC sessions are published."
    )]
    Help,
    #[error("set SONICYARD_DISCORD_APP_ID or pass --discord-app-id from Discord Developer Portal")]
    MissingApplicationId,
    #[error("Discord Application ID must contain only decimal digits")]
    InvalidApplicationId,
}

#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("could not start playback worker: {0}")]
    WorkerSpawn(#[from] std::io::Error),
    #[error("playback worker thread panicked")]
    WorkerPanicked,
    #[error("could not create the single-instance lock: {0}")]
    InstanceMutex(#[from] windows::core::Error),
    #[error(transparent)]
    Tray(#[from] crate::tray::TrayError),
}

#[derive(Clone, Debug)]
pub struct Config {
    pub application_id: String,
    pub share_button: bool,
    pub share_cover: bool,
}

impl Config {
    pub fn from_args(args: impl IntoIterator<Item = String>) -> Result<Self, ConfigError> {
        let mut application_id = Some(
            std::env::var("SONICYARD_DISCORD_APP_ID")
                .unwrap_or_else(|_| DEFAULT_APPLICATION_ID.to_owned()),
        );
        let mut share_button = true;
        let mut share_cover = true;
        let mut args = args.into_iter();

        while let Some(argument) = args.next() {
            match argument.as_str() {
                "--discord-app-id" => {
                    application_id =
                        Some(args.next().ok_or(ConfigError::MissingApplicationIdValue)?);
                }
                "--share-button" => share_button = true,
                "--no-share-button" => share_button = false,
                "--share-cover" => share_cover = true,
                "--no-share-cover" => share_cover = false,
                "--help" | "-h" => return Err(ConfigError::Help),
                other => return Err(ConfigError::UnknownArgument(other.to_owned())),
            }
        }

        let application_id = application_id
            .filter(|value| !value.trim().is_empty())
            .ok_or(ConfigError::MissingApplicationId)?;
        if !application_id
            .chars()
            .all(|character| character.is_ascii_digit())
        {
            return Err(ConfigError::InvalidApplicationId);
        }

        Ok(Self {
            application_id,
            share_button,
            share_cover,
        })
    }
}

pub fn run(config: Config) -> Result<(), AppError> {
    let Some(_instance_guard) = InstanceGuard::acquire()? else {
        info!("another SonicYard instance is already running");
        return Ok(());
    };
    let stopping = Arc::new(AtomicBool::new(false));
    let monitor_stopping = Arc::clone(&stopping);
    let tray_config = config.clone();
    let cover_worker = if config.share_cover {
        match SmtcArtworkSource::new() {
            Ok(artwork_source) => match ImgDbUploader::new() {
                Ok(uploader) => match CoverWorker::new(artwork_source, uploader) {
                    Ok(worker) => Some(worker),
                    Err(error) => {
                        warn!(%error, "could not start artwork worker; continuing without cover art");
                        None
                    }
                },
                Err(error) => {
                    warn!(%error, "could not initialize artwork TLS; continuing without cover art");
                    None
                }
            },
            Err(error) => {
                warn!(%error, "could not initialize artwork TLS; continuing without cover art");
                None
            }
        }
    } else {
        None
    };
    let worker = thread::Builder::new()
        .name("sonicyard-playback".to_owned())
        .spawn(move || monitor_loop(config, monitor_stopping, cover_worker))?;

    let tray_result = crate::tray::run(Arc::clone(&stopping), &tray_config);
    stopping.store(true, Ordering::Release);
    worker.join().map_err(|_| AppError::WorkerPanicked)?;
    tray_result?;
    Ok(())
}

struct InstanceGuard(HANDLE);

impl InstanceGuard {
    fn acquire() -> Result<Option<Self>, windows::core::Error> {
        let handle = unsafe { CreateMutexW(None, true, w!("Local\\SonicYard"))? };
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            unsafe {
                let _ = CloseHandle(handle);
            }
            return Ok(None);
        }
        Ok(Some(Self(handle)))
    }
}

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = ReleaseMutex(self.0);
            let _ = CloseHandle(self.0);
        }
    }
}

fn monitor_loop(config: Config, stopping: Arc<AtomicBool>, cover_worker: Option<CoverWorker>) {
    let source = SmtcSource;
    let mut publisher = DiscordIpc::new(config.application_id, config.share_button);
    let mut last_key = None;
    let mut last_attempt = None;
    let mut last_published = None;
    let mut paused_position = PausedPosition::default();
    let mut cover_key = None;
    let mut cover_url = None;
    let mut cover_requested = false;
    let mut cover_worker_disconnected = false;

    while !stopping.load(Ordering::Acquire) {
        let sample = source.current();
        if let Ok(Some(item)) = &sample {
            debug!(
                state = ?item.state,
                position_ms = item.position.as_millis(),
                "sampled Yandex Music SMTC playback"
            );
        }
        let mut playback = match paused_position.update_result(sample) {
            Ok(playback) => playback,
            Err(error) => {
                warn!(%error, "could not read Windows media session");
                thread::sleep(SAMPLE_INTERVAL);
                continue;
            }
        };
        if let Some(item) = &playback {
            debug!(
                state = ?item.state,
                position_ms = item.position.as_millis(),
                "using playback position for Discord presence"
            );
        }

        if let Some(worker) = &cover_worker {
            let current_key = playback.as_ref().map(|item| {
                CoverKey::new(
                    &item.source_id,
                    &item.track.artist,
                    &item.track.title,
                    item.duration,
                )
            });
            if current_key != cover_key {
                cover_key = current_key;
                cover_url = None;
                cover_requested = false;
            }

            if !cover_worker_disconnected {
                match worker.try_result() {
                    Ok(Some(result)) => {
                        if cover_key.as_ref() == Some(&result.key) {
                            cover_requested = true;
                            match result.url {
                                Ok(url) => {
                                    if url.is_some() {
                                        info!("resolved current track artwork URL");
                                    }
                                    cover_url = url;
                                }
                                Err(error) => warn!(%error, "track artwork is unavailable"),
                            }
                        }
                    }
                    Ok(None) => {}
                    Err(std::sync::mpsc::TryRecvError::Empty) => {}
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        tracing::error!("artwork worker disconnected; disabling further requests");
                        cover_worker_disconnected = true;
                    }
                }
            }

            if let Some(key) = &cover_key {
                if !cover_requested && !cover_worker_disconnected {
                    match worker.request(key.clone()) {
                        Ok(()) => cover_requested = true,
                        Err(std::sync::mpsc::TrySendError::Full(_)) => {}
                        Err(std::sync::mpsc::TrySendError::Disconnected(_)) => {
                            tracing::error!(
                                "artwork worker disconnected; disabling further requests"
                            );
                            cover_worker_disconnected = true;
                        }
                    }
                }
            }
            if let Some(item) = playback.as_mut() {
                item.track.cover_url.clone_from(&cover_url);
            }
        }

        publish_if_changed(
            &mut publisher,
            playback.as_ref(),
            &mut last_key,
            &mut last_attempt,
            &mut last_published,
            Instant::now(),
        );
        thread::sleep(SAMPLE_INTERVAL);
    }
}

#[derive(Default)]
struct PausedPosition {
    track: Option<(String, String, String)>,
    position: Option<Duration>,
    paused_at: Option<Instant>,
}

impl PausedPosition {
    fn update_result<E>(
        &mut self,
        sample: Result<Option<Playback>, E>,
    ) -> Result<Option<Playback>, E> {
        self.update_result_at(sample, Instant::now())
    }

    fn update_result_at<E>(
        &mut self,
        sample: Result<Option<Playback>, E>,
        now: Instant,
    ) -> Result<Option<Playback>, E> {
        sample.map(|playback| self.update_at(playback, now))
    }

    #[cfg(test)]
    fn update(&mut self, playback: Option<Playback>) -> Option<Playback> {
        self.update_at(playback, Instant::now())
    }

    fn update_at(&mut self, playback: Option<Playback>, now: Instant) -> Option<Playback> {
        let Some(mut playback) = playback else {
            self.track = None;
            self.position = None;
            self.paused_at = None;
            return None;
        };
        let identity = (
            playback.source_id.clone(),
            playback.track.artist.clone(),
            playback.track.title.clone(),
        );

        match playback.state {
            PlaybackState::Playing => {
                self.track = Some(identity);
                self.position = None;
                self.paused_at = None;
                Some(playback)
            }
            PlaybackState::Paused => {
                if self.track.as_ref() != Some(&identity) || self.position.is_none() {
                    self.position = Some(playback.position);
                    self.paused_at = Some(now);
                }
                self.track = Some(identity);
                if self
                    .paused_at
                    .is_some_and(|paused_at| now.duration_since(paused_at) >= PAUSE_TIMEOUT)
                {
                    return None;
                }
                playback.position = self.position.unwrap_or(playback.position);
                Some(playback)
            }
            PlaybackState::Stopped | PlaybackState::Unknown => {
                self.track = None;
                self.position = None;
                self.paused_at = None;
                None
            }
        }
    }
}

fn publish_if_changed(
    publisher: &mut impl PresencePublisher,
    playback: Option<&Playback>,
    last_key: &mut Option<PresenceKey>,
    last_attempt: &mut Option<Instant>,
    last_published: &mut Option<Instant>,
    now: Instant,
) {
    let key = playback.map(|item| {
        (
            item.source_id.clone(),
            item.track.artist.clone(),
            item.track.title.clone(),
            item.state,
            item.track.cover_url.clone(),
            (item.state != PlaybackState::Playing).then_some(item.position),
        )
    });
    let changed = last_key.as_ref() != Some(&key);
    let refresh_paused = playback.is_some_and(|item| item.state == PlaybackState::Paused)
        && last_published.is_some_and(|last| now.duration_since(last) >= SAMPLE_INTERVAL);
    if !changed && !refresh_paused {
        return;
    }
    if last_attempt.is_some_and(|attempt| now.duration_since(attempt) < RETRY_INTERVAL) {
        return;
    }

    match publisher.publish(playback) {
        Ok(()) => {
            debug!(
                state = ?playback.map(|item| item.state),
                position_ms = playback.map(|item| item.position.as_millis()),
                changed,
                "sent Discord Rich Presence update"
            );
            if changed {
                if key.is_some() {
                    info!("published current playback to Discord");
                } else {
                    info!("cleared Discord activity");
                }
            }
            *last_key = Some(key);
            *last_attempt = None;
            *last_published = Some(now);
        }
        Err(error) => {
            warn!(%error, "could not publish Discord activity");
            *last_attempt = Some(now);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{domain::Track, presence::PresenceError};

    #[derive(Default)]
    struct MockPublisher {
        updates: Vec<Option<(String, String)>>,
    }

    impl PresencePublisher for MockPublisher {
        fn publish(&mut self, playback: Option<&Playback>) -> Result<(), PresenceError> {
            self.updates
                .push(playback.map(|item| (item.track.artist.clone(), item.track.title.clone())));
            Ok(())
        }
    }

    fn playback() -> Playback {
        Playback {
            track: Track {
                title: "Song".to_owned(),
                artist: "Artist".to_owned(),
                cover_url: None,
            },
            state: PlaybackState::Playing,
            position: Duration::from_secs(5),
            duration: Some(Duration::from_secs(100)),
            source_id: "YandexMusic".to_owned(),
        }
    }

    #[test]
    fn artwork_upload_is_enabled_by_default_and_can_be_disabled() {
        let args = ["--discord-app-id", "123"].map(str::to_owned);
        assert!(Config::from_args(args).expect("configuration").share_cover);

        let args = ["--discord-app-id", "123", "--no-share-cover"].map(str::to_owned);
        assert!(!Config::from_args(args).expect("configuration").share_cover);

        let args = ["--discord-app-id", "123", "--share-cover"].map(str::to_owned);
        assert!(Config::from_args(args).expect("configuration").share_cover);
    }

    #[test]
    fn application_id_must_be_decimal() {
        let args = ["--discord-app-id", "1574187356003635310"].map(str::to_owned);
        assert!(Config::from_args(args).is_ok());

        for invalid in ["12x", "12 3", "١٢٣"] {
            let args = ["--discord-app-id", invalid].map(str::to_owned);
            assert!(matches!(
                Config::from_args(args),
                Err(ConfigError::InvalidApplicationId)
            ));
        }
    }

    #[test]
    fn share_button_is_enabled_by_default_and_can_be_disabled() {
        let args = ["--discord-app-id", "123"].map(str::to_owned);
        assert!(Config::from_args(args).expect("configuration").share_button);

        let args = ["--discord-app-id", "123", "--no-share-button"].map(str::to_owned);
        assert!(!Config::from_args(args).expect("configuration").share_button);
    }

    #[test]
    fn generic_browser_source_override_is_rejected() {
        let args = ["--discord-app-id", "123", "--source-match", "chrome.exe"].map(str::to_owned);

        assert!(matches!(
            Config::from_args(args),
            Err(ConfigError::UnknownArgument(argument)) if argument == "--source-match"
        ));
    }

    #[test]
    fn publishes_first_track_and_play_state_changes_once() {
        let mut publisher = MockPublisher::default();
        let mut last_key = None;
        let mut last_attempt = None;
        let mut last_published = None;
        let current = playback();
        let now = Instant::now();

        publish_if_changed(
            &mut publisher,
            Some(&current),
            &mut last_key,
            &mut last_attempt,
            &mut last_published,
            now,
        );
        publish_if_changed(
            &mut publisher,
            Some(&current),
            &mut last_key,
            &mut last_attempt,
            &mut last_published,
            now + SAMPLE_INTERVAL,
        );

        assert_eq!(publisher.updates.len(), 1);
    }

    #[test]
    fn clears_discord_once_when_no_playback_is_present_at_startup() {
        let mut publisher = MockPublisher::default();
        let mut last_key = None;
        let mut last_attempt = None;
        let mut last_published = None;
        let now = Instant::now();

        publish_if_changed(
            &mut publisher,
            None,
            &mut last_key,
            &mut last_attempt,
            &mut last_published,
            now,
        );
        publish_if_changed(
            &mut publisher,
            None,
            &mut last_key,
            &mut last_attempt,
            &mut last_published,
            now + SAMPLE_INTERVAL,
        );

        assert_eq!(publisher.updates, vec![None]);
    }

    #[test]
    fn pause_position_is_frozen_until_resume_or_track_change() {
        let mut tracker = PausedPosition::default();
        let mut playing = playback();

        assert_eq!(
            tracker
                .update(Some(playing.clone()))
                .map(|item| item.position),
            Some(Duration::from_secs(5))
        );
        playing.state = PlaybackState::Paused;
        playing.position = Duration::from_secs(6);
        assert_eq!(
            tracker
                .update(Some(playing.clone()))
                .map(|item| item.position),
            Some(Duration::from_secs(6))
        );
        playing.position = Duration::from_secs(10);
        assert_eq!(
            tracker
                .update(Some(playing.clone()))
                .map(|item| item.position),
            Some(Duration::from_secs(6))
        );
        playing.state = PlaybackState::Playing;
        playing.position = Duration::from_secs(12);
        assert_eq!(
            tracker
                .update(Some(playing.clone()))
                .map(|item| item.position),
            Some(Duration::from_secs(12))
        );
        playing.state = PlaybackState::Paused;
        playing.position = Duration::from_secs(13);
        assert_eq!(
            tracker
                .update(Some(playing.clone()))
                .map(|item| item.position),
            Some(Duration::from_secs(13))
        );
        playing.track.title = "Next song".to_owned();
        playing.position = Duration::from_secs(2);
        assert_eq!(
            tracker.update(Some(playing)).map(|item| item.position),
            Some(Duration::from_secs(2))
        );
    }

    #[test]
    fn pause_expires_after_five_minutes_and_resume_restores_presence() {
        let mut tracker = PausedPosition::default();
        let started = Instant::now();
        let mut paused = playback();
        paused.state = PlaybackState::Paused;

        assert!(tracker.update_at(Some(paused.clone()), started).is_some());
        assert!(tracker
            .update_at(
                Some(paused.clone()),
                started + PAUSE_TIMEOUT - SAMPLE_INTERVAL
            )
            .is_some());
        assert!(tracker
            .update_at(Some(paused.clone()), started + PAUSE_TIMEOUT)
            .is_none());

        paused.state = PlaybackState::Playing;
        assert!(tracker
            .update_at(Some(paused), started + PAUSE_TIMEOUT + SAMPLE_INTERVAL)
            .is_some());
    }

    #[test]
    fn stopped_unknown_and_missing_sessions_clear_the_pause_snapshot() {
        let mut tracker = PausedPosition::default();
        let mut stopped = playback();
        stopped.state = PlaybackState::Stopped;
        let mut unknown = playback();
        unknown.state = PlaybackState::Unknown;
        let mut paused = playback();
        paused.state = PlaybackState::Paused;

        assert_eq!(
            tracker.update(Some(paused.clone())).map(|item| item.state),
            Some(PlaybackState::Paused)
        );
        assert!(tracker.update(Some(stopped)).is_none());
        assert!(tracker.update(Some(unknown)).is_none());
        assert!(tracker.update(None).is_none());
    }

    #[test]
    fn transient_source_error_preserves_paused_position() {
        let mut tracker = PausedPosition::default();
        let mut paused = playback();
        paused.state = PlaybackState::Paused;
        paused.position = Duration::from_secs(10);

        assert!(tracker
            .update_result::<&str>(Ok(Some(paused.clone())))
            .is_ok());
        assert_eq!(
            tracker.update_result::<&str>(Err("temporary SMTC error")),
            Err("temporary SMTC error")
        );

        paused.position = Duration::from_secs(20);
        assert_eq!(
            tracker
                .update_result::<&str>(Ok(Some(paused)))
                .expect("playback sample")
                .map(|item| item.position),
            Some(Duration::from_secs(10))
        );
    }

    #[test]
    fn losing_the_paused_session_clears_discord_on_the_next_sample() {
        let mut publisher = MockPublisher::default();
        let mut last_key = None;
        let mut last_attempt = None;
        let mut last_published = None;
        let now = Instant::now();
        let mut paused = playback();
        paused.state = PlaybackState::Paused;

        publish_if_changed(
            &mut publisher,
            Some(&paused),
            &mut last_key,
            &mut last_attempt,
            &mut last_published,
            now,
        );
        publish_if_changed(
            &mut publisher,
            None,
            &mut last_key,
            &mut last_attempt,
            &mut last_published,
            now + SAMPLE_INTERVAL,
        );

        assert_eq!(
            publisher.updates,
            vec![Some(("Artist".to_owned(), "Song".to_owned())), None]
        );
    }

    #[test]
    fn paused_activity_refreshes_timestamps_from_the_frozen_position() {
        let mut publisher = MockPublisher::default();
        let mut last_key = None;
        let mut last_attempt = None;
        let mut last_published = None;
        let now = Instant::now();
        let mut paused = playback();
        paused.state = PlaybackState::Paused;

        for offset in [
            Duration::ZERO,
            Duration::from_millis(500),
            Duration::from_secs(1),
        ] {
            publish_if_changed(
                &mut publisher,
                Some(&paused),
                &mut last_key,
                &mut last_attempt,
                &mut last_published,
                now + offset,
            );
        }

        assert_eq!(publisher.updates.len(), 2);
        assert_eq!(
            publisher.updates[0],
            Some(("Artist".to_owned(), "Song".to_owned()))
        );
    }
}
