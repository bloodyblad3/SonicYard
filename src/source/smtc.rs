use std::{
    io::Read,
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use serde_json::Value;

use windows::{
    core::{Interface, HSTRING},
    Media::Control::{
        GlobalSystemMediaTransportControlsSession,
        GlobalSystemMediaTransportControlsSessionManager,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus,
    },
    Storage::Streams::DataReader,
    Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED},
};

use crate::{
    cover::{CoverKey, ThumbnailSource},
    domain::{Playback, PlaybackState, Track},
};

const MAX_THUMBNAIL_BYTES: u64 = 8 * 1024 * 1024;
const WINDOWS_EPOCH_OFFSET_TICKS: i64 = 116_444_736_000_000_000;
const MAX_TIMELINE_AGE_TICKS: i64 = 86_400 * 10_000_000;

#[derive(Debug, thiserror::Error)]
pub enum SmtcError {
    #[error("Windows SMTC request failed: {0}")]
    Windows(#[from] windows::core::Error),
    #[error("Windows thumbnail exceeds the 8 MiB limit")]
    ThumbnailTooLarge,
    #[error("Windows returned an incomplete thumbnail")]
    IncompleteThumbnail,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct SmtcSource;

pub struct SmtcArtworkSource {
    agent: ureq::Agent,
}

impl SmtcArtworkSource {
    pub fn new() -> Result<Self, native_tls::Error> {
        let tls_connector = native_tls::TlsConnector::new()?;
        Ok(Self {
            agent: ureq::AgentBuilder::new()
                .https_only(true)
                .timeout(Duration::from_secs(4))
                .max_idle_connections(1)
                .tls_connector(Arc::new(tls_connector))
                .build(),
        })
    }
}

impl ThumbnailSource for SmtcArtworkSource {
    fn resolve_cover_url(&self, key: &CoverKey) -> Result<Option<String>, String> {
        for service in ["Yandex", "Deezer", "iTunes"] {
            let result = match service {
                "Yandex" => yandex_cover_url(&self.agent, key),
                "Deezer" => deezer_cover_url(&self.agent, key),
                _ => itunes_cover_url(&self.agent, key),
            };
            match result {
                Ok(Some(url)) => {
                    tracing::debug!(service, "resolved track artwork from music catalog");
                    return Ok(Some(url));
                }
                Ok(None) => {}
                Err(error) => {
                    tracing::debug!(service, %error, "music catalog artwork lookup failed")
                }
            }
        }
        Ok(None)
    }

    fn read_thumbnail(&self, key: &CoverKey) -> Result<Option<Vec<u8>>, String> {
        read_thumbnail_for(key).map_err(|error| error.to_string())
    }
}

fn yandex_cover_url(agent: &ureq::Agent, key: &CoverKey) -> Result<Option<String>, String> {
    let query = format!("{} {}", key.artist, key.title);
    let payload = request_json(
        agent,
        "https://api.music.yandex.net/search",
        &[("text", &query), ("type", "track"), ("page", "0")],
    )?;
    Ok(parse_yandex_cover_url(&payload, key))
}

fn parse_yandex_cover_url(payload: &Value, key: &CoverKey) -> Option<String> {
    let rows = payload
        .pointer("/result/tracks/results")
        .and_then(Value::as_array)?;

    best_catalog_cover(
        key,
        rows.iter().filter_map(|row| {
            let title = row.get("title")?.as_str()?;
            let artists = row
                .get("artists")?
                .as_array()?
                .iter()
                .filter_map(|artist| artist.get("name")?.as_str())
                .collect::<Vec<_>>()
                .join(" feat ");
            let duration_ms = row.get("durationMs").and_then(Value::as_u64);
            let cover = row
                .get("ogImage")
                .and_then(Value::as_str)
                .or_else(|| row.get("coverUri").and_then(Value::as_str))?;
            let url = normalize_yandex_cover_url(cover)?;
            Some(CatalogCandidate {
                title: title.to_owned(),
                artist: artists,
                duration_ms,
                url,
            })
        }),
    )
}

fn itunes_cover_url(agent: &ureq::Agent, key: &CoverKey) -> Result<Option<String>, String> {
    let query = format!("{} {}", key.artist, key.title);
    let payload = request_json(
        agent,
        "https://itunes.apple.com/search",
        &[
            ("term", &query),
            ("media", "music"),
            ("entity", "song"),
            ("country", "us"),
            ("limit", "25"),
        ],
    )?;
    Ok(parse_itunes_cover_url(&payload, key))
}

fn deezer_cover_url(agent: &ureq::Agent, key: &CoverKey) -> Result<Option<String>, String> {
    let query = format!("{} {}", key.artist, key.title);
    let payload = request_json(
        agent,
        "https://api.deezer.com/search",
        &[("q", &query), ("limit", "25")],
    )?;
    Ok(parse_deezer_cover_url(&payload, key))
}

fn parse_deezer_cover_url(payload: &Value, key: &CoverKey) -> Option<String> {
    let rows = payload.get("data").and_then(Value::as_array)?;
    best_catalog_cover(
        key,
        rows.iter().filter_map(|row| {
            let title = row.get("title")?.as_str()?;
            let artist = row.get("artist")?.get("name")?.as_str()?;
            let duration_ms = row
                .get("duration")
                .and_then(Value::as_u64)
                .map(|seconds| seconds.saturating_mul(1_000));
            let url = row.get("album")?.get("cover_xl")?.as_str()?.to_owned();
            valid_deezer_cover_url(&url).then_some(CatalogCandidate {
                title: title.to_owned(),
                artist: artist.to_owned(),
                duration_ms,
                url,
            })
        }),
    )
}

fn parse_itunes_cover_url(payload: &Value, key: &CoverKey) -> Option<String> {
    let rows = payload.get("results").and_then(Value::as_array)?;

    best_catalog_cover(
        key,
        rows.iter().filter_map(|row| {
            let title = row.get("trackName")?.as_str()?;
            let artist = row.get("artistName")?.as_str()?;
            let duration_ms = row.get("trackTimeMillis").and_then(Value::as_u64);
            let url = row
                .get("artworkUrl100")?
                .as_str()?
                .replace("100x100bb", "600x600bb");
            valid_itunes_cover_url(&url).then_some(CatalogCandidate {
                title: title.to_owned(),
                artist: artist.to_owned(),
                duration_ms,
                url,
            })
        }),
    )
}

fn request_json(
    agent: &ureq::Agent,
    endpoint: &str,
    parameters: &[(&str, &str)],
) -> Result<Value, String> {
    const MAX_CATALOG_RESPONSE_BYTES: u64 = 2 * 1024 * 1024;

    let mut request = agent
        .get(endpoint)
        .set(
            "User-Agent",
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 SonicYard",
        )
        .set("Accept", "application/json, text/plain, */*");
    for (name, value) in parameters {
        request = request.query(name, value);
    }
    let response = request.call().map_err(|error| error.to_string())?;
    let mut body = Vec::new();
    response
        .into_reader()
        .take(MAX_CATALOG_RESPONSE_BYTES + 1)
        .read_to_end(&mut body)
        .map_err(|error| error.to_string())?;
    if body.len() as u64 > MAX_CATALOG_RESPONSE_BYTES {
        return Err("music catalog response exceeded 2 MiB".to_owned());
    }
    serde_json::from_slice(&body).map_err(|error| error.to_string())
}

fn best_catalog_cover(
    key: &CoverKey,
    candidates: impl Iterator<Item = CatalogCandidate>,
) -> Option<String> {
    let wanted_title = normalize_catalog_text(&key.title);
    let wanted_base_title = base_catalog_title(&key.title);
    let wanted_artist = normalize_catalog_text(&key.artist);
    candidates
        .filter_map(|candidate| {
            let candidate_title = normalize_catalog_text(&candidate.title);
            let exact_title = candidate_title == wanted_title;
            let same_base_title = base_catalog_title(&candidate.title) == wanted_base_title;
            if (!exact_title && !same_base_title)
                || !artist_matches(&wanted_artist, &normalize_catalog_text(&candidate.artist))
            {
                return None;
            }
            let distance = match (key.duration, candidate.duration_ms) {
                (Some(duration), Some(candidate_ms)) => {
                    let difference = duration.as_millis().abs_diff(u128::from(candidate_ms));
                    let tolerance = 8_000u128.max(duration.as_millis() / 25);
                    if difference > tolerance {
                        return None;
                    }
                    difference
                }
                _ if exact_title => u128::MAX,
                _ => return None,
            };
            Some((distance, candidate.url))
        })
        .min_by_key(|(distance, _)| *distance)
        .map(|(_, url)| url)
}

fn base_catalog_title(title: &str) -> String {
    let title = title.trim();
    let title = if title.ends_with(')') || title.ends_with(']') {
        let opening = if title.ends_with(')') { '(' } else { '[' };
        title
            .rfind(opening)
            .filter(|index| *index > 0)
            .map_or(title, |index| title[..index].trim())
    } else {
        title
    };
    let title = title
        .split_once(" - ")
        .or_else(|| title.split_once(" – "))
        .or_else(|| title.split_once(" — "))
        .map_or(title, |(base, _)| base);
    normalize_catalog_text(title)
}

struct CatalogCandidate {
    title: String,
    artist: String,
    duration_ms: Option<u64>,
    url: String,
}

fn normalize_catalog_text(value: &str) -> String {
    let mut normalized = String::with_capacity(value.len());
    let mut pending_space = false;
    for character in value.chars().flat_map(char::to_lowercase) {
        let character = if character == 'ё' { 'е' } else { character };
        if character.is_alphanumeric() {
            if pending_space && !normalized.is_empty() {
                normalized.push(' ');
            }
            normalized.push(character);
            pending_space = false;
        } else {
            pending_space = true;
        }
    }
    normalized
}

fn artist_matches(wanted: &str, actual: &str) -> bool {
    wanted == actual
        || actual
            .strip_prefix(wanted)
            .is_some_and(|suffix| suffix.starts_with(' '))
        || actual.split(" feat ").any(|artist| artist.trim() == wanted)
        || actual
            .split([';', ',', '&'])
            .map(normalize_catalog_text)
            .any(|artist| artist == wanted)
}

fn normalize_yandex_cover_url(cover: &str) -> Option<String> {
    let replaced = cover.replace("%%", "400x400");
    let cover = replaced
        .trim_start_matches("https://")
        .trim_start_matches("http://");
    let url = format!("https://{cover}");
    let host = url.strip_prefix("https://")?.split('/').next()?;
    if (host.ends_with(".yandex.net") || host == "yandex.net")
        && !host.contains('@')
        && !host.contains(':')
    {
        Some(url)
    } else {
        None
    }
}

fn valid_itunes_cover_url(url: &str) -> bool {
    let Some(host) = url
        .strip_prefix("https://")
        .and_then(|value| value.split('/').next())
    else {
        return false;
    };
    host.ends_with(".mzstatic.com") && !host.contains('@') && !host.contains(':')
}

fn valid_deezer_cover_url(url: &str) -> bool {
    let Some(host) = url
        .strip_prefix("https://")
        .and_then(|value| value.split('/').next())
    else {
        return false;
    };
    host.ends_with(".dzcdn.net") && !host.contains('@') && !host.contains(':')
}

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
        let sessions = manager.GetSessions()?;
        if sessions.Size()? == 0 {
            return Ok(None);
        }
        let mut preferred = None;
        if let Ok(session) = manager.GetCurrentSession() {
            let source_id = session.SourceAppUserModelId()?.to_string_lossy();
            if is_yandex_music_source(&source_id) {
                if let Some(playback) = read_session(&session, source_id)? {
                    if prefer_playback(&mut preferred, playback) {
                        return Ok(preferred);
                    }
                }
            }
        }

        for index in 0..sessions.Size()? {
            let session = sessions.GetAt(index)?;
            let source_id = session.SourceAppUserModelId()?.to_string_lossy();
            if !is_yandex_music_source(&source_id) {
                continue;
            }
            if let Some(playback) = read_session(&session, source_id)? {
                if prefer_playback(&mut preferred, playback) {
                    return Ok(preferred);
                }
            }
        }

        Ok(preferred)
    }
}

fn read_thumbnail_for(key: &CoverKey) -> Result<Option<Vec<u8>>, SmtcError> {
    let _apartment = MtaGuard::initialize()?;
    let manager = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()?.get()?;
    let sessions = manager.GetSessions()?;

    for index in 0..sessions.Size()? {
        let session = sessions.GetAt(index)?;
        let source_id = session.SourceAppUserModelId()?.to_string_lossy();
        if source_id != key.source_id {
            continue;
        }

        let properties = session.TryGetMediaPropertiesAsync()?.get()?;
        if nonempty(properties.Title()?).as_deref() != Some(key.title.as_str())
            || nonempty(properties.Artist()?).as_deref() != Some(key.artist.as_str())
        {
            continue;
        }
        let thumbnail = properties.Thumbnail()?;
        if thumbnail.as_raw().is_null() {
            return Ok(None);
        }
        let stream = thumbnail.OpenReadAsync()?.get()?;
        let size = stream.Size()?;
        if size == 0 {
            return Ok(None);
        }
        if size > MAX_THUMBNAIL_BYTES {
            return Err(SmtcError::ThumbnailTooLarge);
        }

        let reader = DataReader::CreateDataReader(&stream)?;
        let loaded = reader.LoadAsync(size as u32)?.get()?;
        if u64::from(loaded) != size {
            return Err(SmtcError::IncompleteThumbnail);
        }
        let mut bytes = vec![0; loaded as usize];
        reader.ReadBytes(&mut bytes)?;
        return Ok(Some(bytes));
    }

    Ok(None)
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
    let timeline = session.GetTimelineProperties()?;
    let start = timeline.StartTime()?.Duration;
    let end = timeline.EndTime()?.Duration;
    let duration = ticks_to_duration(end.saturating_sub(start));
    let duration = (duration > Duration::ZERO).then_some(duration);
    let position = ticks_to_duration(timeline.Position()?.Duration.saturating_sub(start));
    let position = extrapolate_position(
        position,
        timeline.LastUpdatedTime()?.UniversalTime,
        windows_time_ticks(),
        state,
    );
    let position = duration.map_or(position, |duration| position.min(duration));

    Ok(Some(Playback {
        track: Track {
            title,
            artist,
            cover_url: None,
        },
        state,
        position,
        duration,
        source_id,
    }))
}

fn is_yandex_music_source(source_id: &str) -> bool {
    let source_id = source_id.to_lowercase();
    let is_yandex = source_id.contains("yandex") || source_id.contains("яндекс");
    let is_music = source_id.contains("music") || source_id.contains("музык");
    is_yandex && is_music
}

fn prefer_playback(preferred: &mut Option<Playback>, candidate: Playback) -> bool {
    if candidate.state == PlaybackState::Playing {
        *preferred = Some(candidate);
        return true;
    }

    let candidate_priority = state_priority(candidate.state);
    let preferred_priority = preferred
        .as_ref()
        .map(|playback| state_priority(playback.state))
        .unwrap_or(0);
    if candidate_priority > preferred_priority {
        *preferred = Some(candidate);
    }
    false
}

fn state_priority(state: PlaybackState) -> u8 {
    match state {
        PlaybackState::Playing => 4,
        PlaybackState::Paused => 3,
        PlaybackState::Unknown => 2,
        PlaybackState::Stopped => 1,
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

fn windows_time_ticks() -> i64 {
    let unix_ticks = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos()
        .checked_div(100)
        .unwrap_or_default()
        .min(i64::MAX as u128) as i64;
    WINDOWS_EPOCH_OFFSET_TICKS.saturating_add(unix_ticks)
}

fn extrapolate_position(
    position: Duration,
    last_updated_ticks: i64,
    now_ticks: i64,
    state: PlaybackState,
) -> Duration {
    if state != PlaybackState::Playing {
        return position;
    }

    let elapsed_ticks = now_ticks.saturating_sub(last_updated_ticks);
    if !(0..=MAX_TIMELINE_AGE_TICKS).contains(&elapsed_ticks) {
        return position;
    }

    position.saturating_add(Duration::from_nanos(
        (elapsed_ticks as u64).saturating_mul(100),
    ))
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
    fn accepts_only_yandex_music_app_identities() {
        assert!(is_yandex_music_source("Яндекс Музыка.exe"));
        assert!(is_yandex_music_source("YandexMusic.exe"));
        assert!(!is_yandex_music_source("YandexBrowser.exe"));
        assert!(!is_yandex_music_source("chrome.exe"));
        assert!(!is_yandex_music_source("YouTube.exe"));
    }

    #[test]
    fn playback_selection_prefers_playing_then_paused_over_stopped() {
        let mut preferred = None;

        assert!(!prefer_playback(
            &mut preferred,
            playback(PlaybackState::Stopped)
        ));
        assert!(!prefer_playback(
            &mut preferred,
            playback(PlaybackState::Paused)
        ));
        assert_eq!(
            preferred.as_ref().map(|item| item.state),
            Some(PlaybackState::Paused)
        );
        assert!(prefer_playback(
            &mut preferred,
            playback(PlaybackState::Playing)
        ));
        assert_eq!(
            preferred.as_ref().map(|item| item.state),
            Some(PlaybackState::Playing)
        );
    }

    #[test]
    fn yandex_catalog_cover_requires_matching_title_and_artist() {
        let key = CoverKey::new(
            "YandexMusic",
            "Daft Punk",
            "One More Time",
            Some(Duration::from_secs(320)),
        );
        let payload = serde_json::json!({
            "result": {"tracks": {"results": [
                {
                    "title": "One More Time",
                    "artists": [{"name": "Someone Else"}],
                    "durationMs": 320_000,
                    "coverUri": "avatars.yandex.net/get-wrong/%%"
                },
                {
                    "title": "One More Time",
                    "artists": [{"name": "Daft Punk"}],
                    "durationMs": 320_000,
                    "ogImage": "avatars.yandex.net/get-correct/%%"
                }
            ]}}
        });

        assert_eq!(
            parse_yandex_cover_url(&payload, &key).as_deref(),
            Some("https://avatars.yandex.net/get-correct/400x400")
        );
    }

    #[test]
    fn itunes_catalog_cover_requires_a_trusted_artwork_host() {
        let key = CoverKey::new("YandexMusic", "Artist", "Track", None);
        let payload = serde_json::json!({
            "results": [
                {
                    "trackName": "Track",
                    "artistName": "Artist",
                    "artworkUrl100": "https://bad.example/100x100bb.jpg"
                },
                {
                    "trackName": "Track",
                    "artistName": "Artist",
                    "artworkUrl100": "https://is1-ssl.mzstatic.com/image/100x100bb.jpg"
                }
            ]
        });

        assert_eq!(
            parse_itunes_cover_url(&payload, &key).as_deref(),
            Some("https://is1-ssl.mzstatic.com/image/600x600bb.jpg")
        );
    }

    #[test]
    fn deezer_catalog_cover_uses_a_matching_album_artwork() {
        let key = CoverKey::new(
            "YandexMusic",
            "Daft Punk",
            "One More Time",
            Some(Duration::from_secs(320)),
        );
        let payload = serde_json::json!({
            "data": [{
                "title": "One More Time",
                "artist": {"name": "Daft Punk"},
                "duration": 320,
                "album": {
                    "cover_xl": "https://cdn-images.dzcdn.net/images/cover/test/1000x1000.jpg"
                }
            }]
        });

        assert_eq!(
            parse_deezer_cover_url(&payload, &key).as_deref(),
            Some("https://cdn-images.dzcdn.net/images/cover/test/1000x1000.jpg")
        );
    }

    #[test]
    fn catalog_title_variants_require_a_close_duration_match() {
        let key = CoverKey::new(
            "YandexMusic",
            "Artist",
            "Track",
            Some(Duration::from_secs(200)),
        );
        let matching = CatalogCandidate {
            title: "Track (Remastered)".to_owned(),
            artist: "Artist".to_owned(),
            duration_ms: Some(201_000),
            url: "https://is1-ssl.mzstatic.com/matching.jpg".to_owned(),
        };
        assert_eq!(
            best_catalog_cover(&key, std::iter::once(matching)).as_deref(),
            Some("https://is1-ssl.mzstatic.com/matching.jpg")
        );

        let mismatch = CatalogCandidate {
            title: "Track (Remastered)".to_owned(),
            artist: "Artist".to_owned(),
            duration_ms: Some(220_000),
            url: "https://is1-ssl.mzstatic.com/mismatching.jpg".to_owned(),
        };
        assert!(best_catalog_cover(&key, std::iter::once(mismatch)).is_none());
    }

    #[test]
    fn playing_position_advances_from_the_last_smtc_timeline_update() {
        let updated = 1_000_000_000;
        let now = updated + 30 * 10_000_000;
        let position = extrapolate_position(
            Duration::from_secs(12),
            updated,
            now,
            PlaybackState::Playing,
        );
        assert_eq!(position, Duration::from_secs(42));
    }

    #[test]
    fn paused_position_does_not_extrapolate_and_stale_timelines_are_ignored() {
        let original = Duration::from_secs(12);
        assert_eq!(
            extrapolate_position(
                original,
                1_000_000_000,
                2_000_000_000,
                PlaybackState::Paused
            ),
            original
        );
        assert_eq!(
            extrapolate_position(
                original,
                1_000_000_000,
                1_000_000_000 + MAX_TIMELINE_AGE_TICKS + 1,
                PlaybackState::Playing
            ),
            original
        );
    }

    fn playback(state: PlaybackState) -> Playback {
        Playback {
            track: Track {
                title: "Track".to_owned(),
                artist: "Artist".to_owned(),
                cover_url: None,
            },
            state,
            position: Duration::from_secs(30),
            duration: Some(Duration::from_secs(90)),
            source_id: "YandexMusic".to_owned(),
        }
    }
}
