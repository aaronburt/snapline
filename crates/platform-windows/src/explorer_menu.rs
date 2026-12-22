use std::path::Path;

use thiserror::Error;
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows::Win32::System::Registry::{
    RegDeleteTreeW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ,
};

const KEYS: [&str; 2] = [
    "Software\\Classes\\*\\shell\\Snapline",
    "Software\\Classes\\Directory\\shell\\Snapline",
];
const LABEL: &str = "Upload with Snapline";

#[derive(Debug, Error)]
pub enum ExplorerMenuError {
    #[error("Snapline could not add itself to the Explorer menu.")]
    Write,
    #[error("Snapline could not remove itself from the Explorer menu.")]
    Remove,
}

pub fn command(exe: &Path) -> String {
    format!("\"{}\" \"%1\"", exe.display())
}

pub fn enable(exe: &Path) -> Result<(), ExplorerMenuError> {
    for key in KEYS {
        set(key, "", LABEL)?;
        set(key, "Icon", &exe.display().to_string())?;
        set(key, "MultiSelectModel", "Player")?;
        set(&format!("{key}\\command"), "", &command(exe))?;
    }
    Ok(())
}

pub fn disable() -> Result<(), ExplorerMenuError> {
    for key in KEYS {
        // SAFETY: the key path is a live null-terminated string for the duration of the call.
        let result = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(key)) };
        if result != ERROR_SUCCESS && result != ERROR_FILE_NOT_FOUND {
            return Err(ExplorerMenuError::Remove);
        }
    }
    Ok(())
}

fn set(key: &str, name: &str, value: &str) -> Result<(), ExplorerMenuError> {
    let wide: Vec<u16> = value.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes = u32::try_from(wide.len() * 2).map_err(|_| ExplorerMenuError::Write)?;
    let name = HSTRING::from(name);
    // SAFETY: both strings and the value buffer are live and `bytes` is the buffer's size.
    let result = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(key),
            PCWSTR(name.as_ptr()),
            REG_SZ.0,
            Some(wide.as_ptr().cast()),
            bytes,
        )
    };
    if result == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(ExplorerMenuError::Write)
    }
}

#[cfg(test)]
mod tests {
    use super::command;
    use std::path::Path;

    #[test]
    fn the_command_quotes_the_program_and_the_file() {
        assert_eq!(
            command(Path::new("C:\\Program Files\\Snapline\\snapline.exe")),
            "\"C:\\Program Files\\Snapline\\snapline.exe\" \"%1\""
        );
    }
}
