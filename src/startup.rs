use std::{io, path::Path};

use winreg::{
    enums::{HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE},
    RegKey,
};

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const VALUE_NAME: &str = "SonicYard";

pub fn is_enabled() -> io::Result<bool> {
    let root = RegKey::predef(HKEY_CURRENT_USER);
    let run_key = match root.open_subkey_with_flags(RUN_KEY, KEY_READ) {
        Ok(key) => key,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    };

    match run_key.get_value::<String, _>(VALUE_NAME) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

pub fn enable(command_line: &str) -> io::Result<()> {
    let root = RegKey::predef(HKEY_CURRENT_USER);
    let (run_key, _) = root.create_subkey(RUN_KEY)?;
    run_key.set_value(VALUE_NAME, &command_line)
}

pub fn disable() -> io::Result<()> {
    let root = RegKey::predef(HKEY_CURRENT_USER);
    let run_key = match root.open_subkey_with_flags(RUN_KEY, KEY_SET_VALUE) {
        Ok(key) => key,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };

    match run_key.delete_value(VALUE_NAME) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

pub fn command_line(
    executable: &Path,
    application_id: &str,
    share_button: bool,
    share_cover: bool,
) -> String {
    let mut command = quote_windows_argument(&executable.to_string_lossy());
    command.push_str(" --discord-app-id ");
    command.push_str(&quote_windows_argument(application_id));
    if !share_button {
        command.push_str(" --no-share-button");
    }
    if share_cover {
        command.push_str(" --share-cover");
    } else {
        command.push_str(" --no-share-cover");
    }
    command
}

fn quote_windows_argument(argument: &str) -> String {
    let mut quoted = String::with_capacity(argument.len() + 2);
    let mut backslashes = 0usize;
    quoted.push('"');

    for character in argument.chars() {
        if character == '\\' {
            backslashes += 1;
            continue;
        }

        if character == '"' {
            for _ in 0..backslashes.saturating_mul(2).saturating_add(1) {
                quoted.push('\\');
            }
        } else {
            for _ in 0..backslashes {
                quoted.push('\\');
            }
        }
        quoted.push(character);
        backslashes = 0;
    }

    for _ in 0..backslashes.saturating_mul(2) {
        quoted.push('\\');
    }
    quoted.push('"');
    quoted
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_command_quotes_executable_and_preserves_runtime_options() {
        assert_eq!(
            command_line(
                Path::new(r"C:\Program Files\SonicYard\sonicyard.exe"),
                "1574187356003635310",
                false,
                true
            ),
            r#""C:\Program Files\SonicYard\sonicyard.exe" --discord-app-id "1574187356003635310" --no-share-button --share-cover"#
        );
    }

    #[test]
    fn startup_command_preserves_disabled_cover_option() {
        assert_eq!(
            command_line(Path::new(r"C:\SonicYard\sonicyard.exe"), "123", true, false),
            r#""C:\SonicYard\sonicyard.exe" --discord-app-id "123" --no-share-cover"#
        );
    }

    #[test]
    fn quoted_argument_escapes_quotes_and_trailing_backslashes() {
        assert_eq!(
            quote_windows_argument("C:\\Program Files\\Sonic\\"),
            r#""C:\Program Files\Sonic\\""#,
        );
        assert_eq!(quote_windows_argument("a\"b"), r#""a\"b""#);
    }
}
