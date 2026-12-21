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
type PresenceKey = Option<(String, String, String, PlaybackState, Option<String>)>;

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
         [--share-button] [--share-cover]\n\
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
        let mut share_button = false;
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
    let mut cover_key = None;
    let mut cover_url = None;
    let mut cover_requested = false;

    while !stopping.load(Ordering::Acquire) {
        let result = source.current(&config.source_match);
        match result {
            Ok(mut playback) => {
                if let Some(worker) = &cover_worker {
                    let current_key = playback.as_ref().map(|item| {
                        CoverKey::new(&item.source_id, &item.track.artist, &item.track.title)
                    });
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
            }
            Err(error) => warn!(%error, "could not read Windows media session"),
        }
        thread::sleep(SAMPLE_INTERVAL);
    }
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
}
