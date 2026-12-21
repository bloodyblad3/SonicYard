use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

use tracing::{info, warn};
use windows::{
    core::w,
    Win32::{
        Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE},
        System::Threading::{CreateMutexW, ReleaseMutex},
    },
};

use crate::{
    cover::{CoverKey, CoverWorker, ImgDbUploader},
    domain::{Playback, PlaybackState},
    presence::{DiscordIpc, PresencePublisher},
    source::{PlaybackSource, SmtcArtworkSource, SmtcSource},
};

const SAMPLE_INTERVAL: Duration = Duration::from_millis(1_500);
const RETRY_INTERVAL: Duration = Duration::from_secs(5);
const STOPPED_GRACE_PERIOD: Duration = Duration::from_secs(60);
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
    #[error("--source-match needs a value")]
    MissingSourceMatchValue,
    #[error("unknown argument: {0}")]
    UnknownArgument(String),
    #[error(
        "usage: sonicyard --discord-app-id ID [--source-match TEXT] \
         [--no-share-button] [--share-cover]\n\
         Alternatively set SONICYARD_DISCORD_APP_ID. \
         Browser sessions can be selected with --source-match."
    )]
    Help,
    #[error("set SONICYARD_DISCORD_APP_ID or pass --discord-app-id from Discord Developer Portal")]
    MissingApplicationId,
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
    Tray(windows::core::Error),
}

#[derive(Clone, Debug)]
pub struct Config {
    pub application_id: String,
    pub source_match: String,
    pub share_button: bool,
    pub share_cover: bool,
}

impl Config {
    pub fn from_args(args: impl IntoIterator<Item = String>) -> Result<Self, ConfigError> {
        let mut application_id = std::env::var("SONICYARD_DISCORD_APP_ID").ok();
        let mut source_match = "yandex".to_owned();
        let mut share_button = true;
        let mut share_cover = false;
        let mut args = args.into_iter();

        while let Some(argument) = args.next() {
            match argument.as_str() {
                "--discord-app-id" => {
                    application_id =
                        Some(args.next().ok_or(ConfigError::MissingApplicationIdValue)?);
                }
                "--source-match" => {
                    source_match = args.next().ok_or(ConfigError::MissingSourceMatchValue)?;
                }
                "--share-button" => share_button = true,
                "--no-share-button" => share_button = false,
                "--share-cover" => share_cover = true,
                "--help" | "-h" => return Err(ConfigError::Help),
                other => return Err(ConfigError::UnknownArgument(other.to_owned())),
            }
        }

        let application_id = application_id
            .filter(|value| !value.trim().is_empty())
            .ok_or(ConfigError::MissingApplicationId)?;

        Ok(Self {
            application_id,
            source_match,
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
    let cover_worker = if config.share_cover {
        match ImgDbUploader::new() {
            Ok(uploader) => match CoverWorker::new(SmtcArtworkSource, uploader) {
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
        }
    } else {
        None
    };
    let worker = thread::Builder::new()
        .name("sonicyard-playback".to_owned())
        .spawn(move || monitor_loop(config, monitor_stopping, cover_worker))?;

    let tray_result = crate::tray::run(Arc::clone(&stopping)).map_err(AppError::Tray);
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
    let mut retention = PlaybackRetention::default();
    let mut cover_key = None;
    let mut cover_url = None;
    let mut cover_requested = false;

    while !stopping.load(Ordering::Acquire) {
        let observed = match source.current(&config.source_match) {
            Ok(playback) => playback,
            Err(error) => {
                warn!(%error, "could not read Windows media session");
                None
            }
        };
        let mut playback = retention.update(observed, Instant::now()).cloned();

        if let Some(worker) = &cover_worker {
            let current_key = playback
                .as_ref()
                .map(|item| CoverKey::new(&item.source_id, &item.track.artist, &item.track.title));
            if current_key != cover_key {
                cover_key = current_key;
                cover_url = None;
                cover_requested = false;
            }

            if let Some(result) = worker.try_result() {
                if cover_key.as_ref() == Some(&result.key) {
                    cover_requested = true;
                    match result.url {
                        Ok(url) => {
                            if url.is_some() {
                                info!("uploaded current track artwork to imgdb.io");
                            }
                            cover_url = url;
                        }
                        Err(error) => warn!(%error, "track artwork is unavailable"),
                    }
                }
            }

            if let Some(key) = &cover_key {
                if !cover_requested {
                    cover_requested = worker.request(key.clone());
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
        );
        thread::sleep(SAMPLE_INTERVAL);
    }
}

#[derive(Default)]
struct PlaybackRetention {
    playback: Option<Playback>,
    stopped_at: Option<Instant>,
    expired_track: Option<(String, String, String)>,
}

impl PlaybackRetention {
    fn update(&mut self, current: Option<Playback>, now: Instant) -> Option<&Playback> {
        match current {
            Some(playback) if playback.state == PlaybackState::Stopped => {
                let already_expired =
                    self.expired_track
                        .as_ref()
                        .is_some_and(|(source_id, artist, title)| {
                            source_id == &playback.source_id
                                && artist == &playback.track.artist
                                && title == &playback.track.title
                        });
                if !already_expired {
                    let track_changed = self
                        .playback
                        .as_ref()
                        .is_none_or(|previous| !same_track(previous, &playback));
                    if self.stopped_at.is_none() || track_changed {
                        self.playback = Some(playback);
                        self.stopped_at = Some(now);
                    }
                }
            }
            Some(playback) => {
                self.playback = Some(playback);
                self.stopped_at = None;
                self.expired_track = None;
            }
            None => {
                if let Some(playback) = self.playback.as_mut() {
                    playback.state = PlaybackState::Stopped;
                    self.stopped_at.get_or_insert(now);
                }
            }
        }

        if self
            .stopped_at
            .is_some_and(|stopped_at| now.duration_since(stopped_at) >= STOPPED_GRACE_PERIOD)
        {
            self.expired_track = self.playback.as_ref().map(playback_identity);
            self.playback = None;
            self.stopped_at = None;
        }

        self.playback.as_ref()
    }
}

fn same_track(left: &Playback, right: &Playback) -> bool {
    left.source_id == right.source_id
        && left.track.artist == right.track.artist
        && left.track.title == right.track.title
}

fn playback_identity(playback: &Playback) -> (String, String, String) {
    (
        playback.source_id.clone(),
        playback.track.artist.clone(),
        playback.track.title.clone(),
    )
}

fn publish_if_changed(
    publisher: &mut impl PresencePublisher,
    playback: Option<&Playback>,
    last_key: &mut Option<PresenceKey>,
    last_attempt: &mut Option<Instant>,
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
    if last_key.as_ref() == Some(&key) {
        return;
    }
    if last_attempt.is_some_and(|attempt| attempt.elapsed() < RETRY_INTERVAL) {
        return;
    }

    match publisher.publish(playback) {
        Ok(()) => {
            if key.is_some() {
                info!("published current playback to Discord");
            } else {
                info!("cleared Discord activity");
            }
            *last_key = Some(key);
            *last_attempt = None;
        }
        Err(error) => {
            warn!(%error, "could not publish Discord activity");
            *last_attempt = Some(Instant::now());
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
    fn artwork_upload_requires_the_explicit_flag() {
        let args = ["--discord-app-id", "123"].map(str::to_owned);
        assert!(!Config::from_args(args).expect("configuration").share_cover);

        let args = ["--discord-app-id", "123", "--share-cover"].map(str::to_owned);
        assert!(Config::from_args(args).expect("configuration").share_cover);
    }

    #[test]
    fn share_button_is_enabled_by_default_and_can_be_disabled() {
        let args = ["--discord-app-id", "123"].map(str::to_owned);
        assert!(Config::from_args(args).expect("configuration").share_button);

        let args = ["--discord-app-id", "123", "--no-share-button"].map(str::to_owned);
        assert!(!Config::from_args(args).expect("configuration").share_button);
    }

    #[test]
    fn publishes_first_track_and_play_state_changes_once() {
        let mut publisher = MockPublisher::default();
        let mut last_key = None;
        let mut last_attempt = None;
        let current = playback();

        publish_if_changed(
            &mut publisher,
            Some(&current),
            &mut last_key,
            &mut last_attempt,
        );
        publish_if_changed(
            &mut publisher,
            Some(&current),
            &mut last_key,
            &mut last_attempt,
        );

        assert_eq!(publisher.updates.len(), 1);
    }

    #[test]
    fn clears_discord_once_when_no_playback_is_present_at_startup() {
        let mut publisher = MockPublisher::default();
        let mut last_key = None;
        let mut last_attempt = None;

        publish_if_changed(&mut publisher, None, &mut last_key, &mut last_attempt);
        publish_if_changed(&mut publisher, None, &mut last_key, &mut last_attempt);

        assert_eq!(publisher.updates, vec![None]);
    }

    #[test]
    fn retains_the_last_timecode_for_one_minute_after_stop() {
        let start = Instant::now();
        let mut retention = PlaybackRetention::default();
        let current = playback();

        assert_eq!(
            retention
                .update(Some(current.clone()), start)
                .map(|p| p.state),
            Some(PlaybackState::Playing)
        );
        assert_eq!(
            retention
                .update(None, start + Duration::from_secs(10))
                .map(|p| (p.state, p.position)),
            Some((PlaybackState::Stopped, Duration::from_secs(5)))
        );
        assert!(retention
            .update(None, start + Duration::from_secs(69))
            .is_some());
        assert!(retention
            .update(None, start + Duration::from_secs(70))
            .is_none());
    }

    #[test]
    fn stopped_session_keeps_final_position_and_does_not_reappear_after_expiry() {
        let start = Instant::now();
        let mut retention = PlaybackRetention::default();
        let mut stopped = playback();
        stopped.state = PlaybackState::Stopped;
        stopped.position = Duration::from_secs(30);

        assert_eq!(
            retention
                .update(Some(stopped.clone()), start)
                .map(|p| p.position),
            Some(Duration::from_secs(30))
        );
        stopped.position = Duration::from_secs(35);
        assert_eq!(
            retention
                .update(Some(stopped.clone()), start + Duration::from_secs(10))
                .map(|p| p.position),
            Some(Duration::from_secs(30))
        );
        assert!(retention
            .update(Some(stopped.clone()), start + Duration::from_secs(60))
            .is_none());
        assert!(retention
            .update(Some(stopped), start + Duration::from_secs(61))
            .is_none());
    }

    #[test]
    fn resuming_before_the_stop_timeout_restores_live_playback() {
        let start = Instant::now();
        let mut retention = PlaybackRetention::default();
        retention.update(Some(playback()), start);
        retention.update(None, start + Duration::from_secs(10));

        let mut resumed = playback();
        resumed.position = Duration::from_secs(20);
        assert_eq!(
            retention
                .update(Some(resumed), start + Duration::from_secs(30))
                .map(|p| (p.state, p.position)),
            Some((PlaybackState::Playing, Duration::from_secs(20)))
        );
        assert_eq!(
            retention
                .update(None, start + Duration::from_secs(89))
                .map(|p| p.state),
            Some(PlaybackState::Stopped)
        );
    }

    #[test]
    fn paused_playback_is_not_cleared_by_the_stop_timeout() {
        let start = Instant::now();
        let mut retention = PlaybackRetention::default();
        let mut paused = playback();
        paused.state = PlaybackState::Paused;

        assert_eq!(
            retention
                .update(Some(paused.clone()), start)
                .map(|p| p.state),
            Some(PlaybackState::Paused)
        );
        assert_eq!(
            retention
                .update(Some(paused), start + Duration::from_secs(120))
                .map(|p| p.state),
            Some(PlaybackState::Paused)
        );
    }
}
