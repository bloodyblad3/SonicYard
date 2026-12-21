#[cfg(windows)]
mod smtc;

#[cfg(windows)]
pub use smtc::SmtcSource;
