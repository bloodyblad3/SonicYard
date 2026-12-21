pub mod domain;
pub mod presence;
pub mod source;

#[cfg(windows)]
pub mod app;
#[cfg(windows)]
pub mod cover;
#[cfg(windows)]
pub mod startup;
#[cfg(windows)]
pub mod tray;
