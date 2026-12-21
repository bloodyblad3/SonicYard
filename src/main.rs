#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
fn main() -> anyhow::Result<()> {
    use tracing_subscriber::EnvFilter;

    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();

    let config = sonicyard::app::Config::from_args(std::env::args().skip(1))?;
    Ok(sonicyard::app::run(config)?)
}

#[cfg(not(windows))]
fn main() {
    eprintln!("SonicYard currently supports Windows only.");
}
