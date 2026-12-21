#[cfg(windows)]
mod smtc;

#[cfg(windows)]
pub use smtc::{SmtcArtworkSource, SmtcSource};

#[cfg(windows)]
pub trait PlaybackSource {
    type Error;

    fn current(&self) -> Result<Option<crate::domain::Playback>, Self::Error>;
}
