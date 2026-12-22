use std::{
    io::{Read, Write},
    sync::{
        mpsc::{self, Receiver, SyncSender, TryRecvError, TrySendError},
        Arc,
    },
    thread::{self, JoinHandle},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use serde_json::Value;

const MAX_COVER_BYTES: usize = 8 * 1024 * 1024;
const MAX_RESPONSE_BYTES: u64 = 65_536;
const UPLOAD_ENDPOINT: &str = "https://imgdb.io/api/v1/upload";
const UPLOAD_HOST: &str = "imgdb.io";

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct CoverKey {
    pub source_id: String,
    pub artist: String,
    pub title: String,
    pub duration: Option<Duration>,
}

impl CoverKey {
    pub fn new(source_id: &str, artist: &str, title: &str, duration: Option<Duration>) -> Self {
        Self {
            source_id: source_id.to_owned(),
            artist: artist.to_owned(),
            title: title.to_owned(),
            duration,
        }
    }
}

pub struct CoverResult {
    pub key: CoverKey,
    pub url: Result<Option<String>, String>,
}

pub trait ThumbnailSource: Send + 'static {
    fn resolve_cover_url(&self, _key: &CoverKey) -> Result<Option<String>, String> {
        Ok(None)
    }

    fn read_thumbnail(&self, key: &CoverKey) -> Result<Option<Vec<u8>>, String>;
}

pub trait CoverUploader: Send + 'static {
    fn upload(&self, bytes: &[u8]) -> Result<String, String>;
}

pub struct CoverWorker {
    requests: SyncSender<CoverKey>,
    results: Receiver<CoverResult>,
    _thread: JoinHandle<()>,
}

impl CoverWorker {
    pub fn new(
        source: impl ThumbnailSource,
        uploader: impl CoverUploader,
    ) -> std::io::Result<Self> {
        let (request_tx, request_rx) = mpsc::sync_channel::<CoverKey>(1);
        let (result_tx, result_rx) = mpsc::sync_channel::<CoverResult>(1);
        let worker = thread::Builder::new()
            .name("sonicyard-cover".to_owned())
            .spawn(move || {
                let mut cached: Option<(CoverKey, Result<Option<String>, String>)> = None;
                while let Ok(key) = request_rx.recv() {
                    let result = if let Some((cached_key, cached_result)) = &cached {
                        if cached_key == &key {
                            cached_result.clone()
                        } else {
                            create_cover(&source, &uploader, &key)
                        }
                    } else {
                        create_cover(&source, &uploader, &key)
                    };
                    cached = Some((key.clone(), result.clone()));
                    if result_tx.send(CoverResult { key, url: result }).is_err() {
                        break;
                    }
                }
            })?;

        Ok(Self {
            requests: request_tx,
            results: result_rx,
            _thread: worker,
        })
    }

    pub fn request(&self, key: CoverKey) -> Result<(), TrySendError<CoverKey>> {
        self.requests.try_send(key)
    }

    pub fn try_result(&self) -> Result<Option<CoverResult>, TryRecvError> {
        match self.results.try_recv() {
            Ok(result) => Ok(Some(result)),
            Err(TryRecvError::Empty) => Ok(None),
            Err(error @ TryRecvError::Disconnected) => Err(error),
        }
    }
}

fn create_cover(
    source: &impl ThumbnailSource,
    uploader: &impl CoverUploader,
    key: &CoverKey,
) -> Result<Option<String>, String> {
    if let Some(url) = source.resolve_cover_url(key)? {
        return Ok(Some(url));
    }
    let Some(bytes) = source.read_thumbnail(key)? else {
        return Ok(None);
    };
    uploader.upload(&bytes).map(Some)
}

pub struct ImgDbUploader {
    agent: ureq::Agent,
}

impl ImgDbUploader {
    pub fn new() -> Result<Self, native_tls::Error> {
        let tls_connector = native_tls::TlsConnector::new()?;
        let agent = ureq::AgentBuilder::new()
            .https_only(true)
            .redirects(0)
            .timeout(Duration::from_secs(8))
            .max_idle_connections(0)
            .tls_connector(Arc::new(tls_connector))
            .build();
        Ok(Self { agent })
    }
}

impl CoverUploader for ImgDbUploader {
    fn upload(&self, bytes: &[u8]) -> Result<String, String> {
        let (mime, extension) = image_format(bytes).map_err(|error| error.to_string())?;
        let (boundary, body) = multipart_body(bytes, mime, extension)
            .map_err(|error| format!("could not build imgdb.io upload body: {error}"))?;
        let response = self
            .agent
            .post(UPLOAD_ENDPOINT)
            .set(
                "Content-Type",
                &format!("multipart/form-data; boundary={boundary}"),
            )
            .set("Accept", "application/json")
            .set(
                "User-Agent",
                concat!("SonicYard/", env!("CARGO_PKG_VERSION")),
            )
            .send_bytes(&body)
            .map_err(|error| format!("imgdb.io upload failed: {error}"))?;

        let mut response_body = Vec::new();
        response
            .into_reader()
            .take(MAX_RESPONSE_BYTES + 1)
            .read_to_end(&mut response_body)
            .map_err(|error| format!("could not read imgdb.io response: {error}"))?;
        if response_body.len() as u64 > MAX_RESPONSE_BYTES {
            return Err("imgdb.io response exceeded 64 KiB".to_owned());
        }

        let payload: Value = serde_json::from_slice(&response_body)
            .map_err(|error| format!("invalid imgdb.io response: {error}"))?;
        parse_imgdb_response(&payload, unix_time()).map_err(|error| error.to_string())
    }
}

#[derive(Debug, thiserror::Error)]
enum CoverError {
    #[error("thumbnail is empty or larger than 8 MiB")]
    InvalidSize,
    #[error("thumbnail format is not JPEG, PNG, GIF, or WebP")]
    UnsupportedFormat,
    #[error("imgdb.io response did not contain a valid, unexpired image URL")]
    InvalidResponse,
}

fn image_format(bytes: &[u8]) -> Result<(&'static str, &'static str), CoverError> {
    if bytes.is_empty() || bytes.len() > MAX_COVER_BYTES {
        return Err(CoverError::InvalidSize);
    }
    if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Ok(("image/jpeg", "jpg"))
    } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Ok(("image/png", "png"))
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Ok(("image/gif", "gif"))
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Ok(("image/webp", "webp"))
    } else {
        Err(CoverError::UnsupportedFormat)
    }
}

fn multipart_body(bytes: &[u8], mime: &str, extension: &str) -> std::io::Result<(String, Vec<u8>)> {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let boundary = format!("sonicyard-{}-{nonce}", std::process::id());
    let mut body = Vec::with_capacity(bytes.len() + 256);
    write!(
        body,
        "--{boundary}\r\nContent-Disposition: form-data; name=\"ttl\"\r\n\r\n3600\r\n\
         --{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"cover.{extension}\"\r\n\
         Content-Type: {mime}\r\n\r\n"
    )?;
    body.extend_from_slice(bytes);
    write!(body, "\r\n--{boundary}--\r\n")?;
    Ok((boundary, body))
}

fn parse_imgdb_response(payload: &Value, now: f64) -> Result<String, CoverError> {
    let Some(url) = payload.get("url").and_then(Value::as_str) else {
        return Err(CoverError::InvalidResponse);
    };
    let Some(expires) = payload
        .get("expires")
        .and_then(|value| value.as_f64().or_else(|| value.as_str()?.parse().ok()))
    else {
        return Err(CoverError::InvalidResponse);
    };
    if payload.get("kind").and_then(Value::as_str) != Some("image")
        || expires <= now
        || expires > now + 3_600.0 + 120.0
        || !valid_imgdb_url(url)
    {
        return Err(CoverError::InvalidResponse);
    }
    Ok(url.to_owned())
}

fn valid_imgdb_url(url: &str) -> bool {
    let Some(authority_and_path) = url.strip_prefix("https://") else {
        return false;
    };
    let Some((authority, path)) = authority_and_path.split_once('/') else {
        return false;
    };
    let host = authority.to_ascii_lowercase();
    (host == UPLOAD_HOST || host.ends_with(&format!(".{UPLOAD_HOST}")))
        && !path.is_empty()
        && !authority.contains('@')
        && !authority.contains(':')
}

fn unix_time() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}

#[cfg(test)]
mod tests {
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };

    use super::*;

    struct FakeSource;

    impl ThumbnailSource for FakeSource {
        fn read_thumbnail(&self, _: &CoverKey) -> Result<Option<Vec<u8>>, String> {
            Ok(Some(vec![0xff, 0xd8, 0xff]))
        }
    }

    struct FakeUploader(Arc<AtomicUsize>);

    impl CoverUploader for FakeUploader {
        fn upload(&self, _: &[u8]) -> Result<String, String> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok("https://imgdb.io/abc.jpg".to_owned())
        }
    }

    struct PanickingSource;

    impl ThumbnailSource for PanickingSource {
        fn read_thumbnail(&self, _: &CoverKey) -> Result<Option<Vec<u8>>, String> {
            panic!("thumbnail worker test panic");
        }
    }

    struct CatalogSource;

    impl ThumbnailSource for CatalogSource {
        fn resolve_cover_url(&self, _: &CoverKey) -> Result<Option<String>, String> {
            Ok(Some("https://avatars.yandex.net/cover.jpg".to_owned()))
        }

        fn read_thumbnail(&self, _: &CoverKey) -> Result<Option<Vec<u8>>, String> {
            panic!("a verified catalog URL should avoid the thumbnail upload fallback");
        }
    }

    #[test]
    fn accepts_supported_bounded_image_headers() {
        assert_eq!(
            image_format(&[0xff, 0xd8, 0xff]).expect("JPEG header"),
            ("image/jpeg", "jpg")
        );
        assert_eq!(
            image_format(b"\x89PNG\r\n\x1a\n").expect("PNG header"),
            ("image/png", "png")
        );
        assert_eq!(
            image_format(b"GIF89a").expect("GIF header"),
            ("image/gif", "gif")
        );
        assert_eq!(
            image_format(b"RIFF0000WEBP").expect("WebP header"),
            ("image/webp", "webp")
        );
        assert!(image_format(&[]).is_err());
        assert!(image_format(b"not an image").is_err());
        assert!(image_format(&vec![0; MAX_COVER_BYTES + 1]).is_err());
    }

    #[test]
    fn accepts_only_unexpired_https_urls_from_imgdb() {
        let valid = serde_json::json!({
            "kind": "image",
            "url": "https://cdn.imgdb.io/abc.jpg",
            "expires": 2_000.0
        });
        assert_eq!(
            parse_imgdb_response(&valid, 1_000.0).expect("valid host response"),
            "https://cdn.imgdb.io/abc.jpg"
        );
        let redirected = serde_json::json!({
            "kind": "image",
            "url": "https://other.example/abc.jpg",
            "expires": 2_000.0
        });
        assert!(parse_imgdb_response(&redirected, 1_000.0).is_err());
        let excessive_expiry = serde_json::json!({
            "kind": "image",
            "url": "https://imgdb.io/abc.jpg",
            "expires": 5_000.0
        });
        assert!(parse_imgdb_response(&excessive_expiry, 1_000.0).is_err());
    }

    #[test]
    fn caches_the_same_track_and_reloads_when_track_changes() {
        let uploads = Arc::new(AtomicUsize::new(0));
        let worker = CoverWorker::new(FakeSource, FakeUploader(Arc::clone(&uploads)))
            .expect("worker thread should start");
        let key = CoverKey::new("YandexMusic", "Artist", "Track", None);

        assert!(worker.request(key.clone()).is_ok());
        assert_eq!(
            worker
                .results
                .recv_timeout(Duration::from_secs(2))
                .expect("first result")
                .url,
            Ok(Some("https://imgdb.io/abc.jpg".to_owned()))
        );
        assert!(worker.request(key).is_ok());
        worker
            .results
            .recv_timeout(Duration::from_secs(2))
            .expect("cached result");

        assert_eq!(uploads.load(Ordering::SeqCst), 1);

        assert!(worker
            .request(CoverKey::new("YandexMusic", "Artist", "Next Track", None))
            .is_ok());
        worker
            .results
            .recv_timeout(Duration::from_secs(2))
            .expect("new track result");

        assert_eq!(uploads.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn uses_catalog_cover_before_uploading_a_windows_thumbnail() {
        let uploads = Arc::new(AtomicUsize::new(0));
        let key = CoverKey::new("YandexMusic", "Artist", "Track", None);

        assert_eq!(
            create_cover(&CatalogSource, &FakeUploader(Arc::clone(&uploads)), &key),
            Ok(Some("https://avatars.yandex.net/cover.jpg".to_owned()))
        );
        assert_eq!(uploads.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn reports_a_disconnected_worker_channel() {
        let worker = CoverWorker::new(PanickingSource, FakeUploader(Arc::new(AtomicUsize::new(0))))
            .expect("worker thread should start");
        let key = CoverKey::new("YandexMusic", "Artist", "Track", None);

        assert!(worker.request(key.clone()).is_ok());
        for _ in 0..200 {
            if matches!(worker.try_result(), Err(TryRecvError::Disconnected)) {
                assert!(matches!(
                    worker.request(key),
                    Err(TrySendError::Disconnected(_))
                ));
                return;
            }
            thread::sleep(Duration::from_millis(10));
        }
        panic!("artwork worker did not report disconnection");
    }
}
