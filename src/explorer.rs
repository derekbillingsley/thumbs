use std::{ffi::OsString, os::windows::ffi::OsStrExt, path::Path};
use windows::{
    Win32::{
        Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND},
        System::Registry::{
            HKEY, HKEY_CURRENT_USER, KEY_READ, REG_SZ, RRF_RT_REG_SZ, RegCloseKey, RegCreateKeyW,
            RegDeleteTreeW, RegGetValueW, RegOpenKeyExW, RegSetValueExW,
        },
        UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify},
    },
    core::{HSTRING, PCWSTR},
};

const VERBS: [(&str, &str); 2] = [
    (
        r"Software\Classes\Directory\shell\ScreenshotBrowser.OpenInThumbs",
        "%1",
    ),
    (
        r"Software\Classes\Directory\Background\shell\ScreenshotBrowser.OpenInThumbs",
        "%V",
    ),
];

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Registration {
    Disabled,
    Enabled,
    NeedsUpdate,
}

fn command(exe: &Path, placeholder: &str) -> OsString {
    let mut command = OsString::from("\"");
    command.push(exe);
    // A directory may end in a backslash (e.g. C:\). The dot keeps that
    // backslash away from the closing quote in Windows command-line parsing.
    command.push(format!("\" \"{placeholder}\\.\""));
    command
}

pub fn status() -> Result<Registration, String> {
    let exe = executable()?;
    let mut present = 0;
    let mut matching = 0;
    for (key, placeholder) in VERBS {
        if exists(key)? {
            present += 1;
            matching += usize::from(matches_command(key, &command(&exe, placeholder))?);
        }
    }
    Ok(match (present, matching) {
        (0, _) => Registration::Disabled,
        (2, 2) => Registration::Enabled,
        _ => Registration::NeedsUpdate,
    })
}

pub fn enable() -> Result<(), String> {
    let exe = executable()?;
    update(|key, placeholder| {
        set_default(&format!("{key}\\command"), &command(&exe, placeholder))?;
        set_default(key, &OsString::from("Open in Thumbs"))?;
        Ok(())
    })
}

pub fn disable() -> Result<(), String> {
    update(|key, _| delete_verb(key))
}

fn update(
    mut action: impl FnMut(&str, &str) -> Result<(), windows::core::Error>,
) -> Result<(), String> {
    let errors: Vec<_> = VERBS
        .into_iter()
        .filter_map(|(key, placeholder)| action(key, placeholder).err())
        .collect();
    // Notify Explorer even if just one of the entries was updated.
    unsafe {
        SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None);
    }
    errors
        .into_iter()
        .next()
        .map_or(Ok(()), |error| Err(error.to_string()))
}

fn executable() -> Result<std::path::PathBuf, String> {
    std::env::current_exe()
        .map(|path| crate::file_actions::shell_path(&path))
        .map_err(|error| error.to_string())
}

struct RegistryKey(HKEY);

impl Drop for RegistryKey {
    fn drop(&mut self) {
        let _ = unsafe { RegCloseKey(self.0) };
    }
}

fn missing(error: &windows::core::Error) -> bool {
    [ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND]
        .iter()
        .any(|code| error.code() == code.to_hresult())
}

fn exists(key: &str) -> Result<bool, String> {
    let mut handle = HKEY::default();
    let key = HSTRING::from(key);
    // The returned handle is owned by RegistryKey after a successful open.
    match unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, &key, 0, KEY_READ, &mut handle) } {
        Ok(()) => {
            let _handle = RegistryKey(handle);
            Ok(true)
        }
        Err(error) if missing(&error) => Ok(false),
        Err(error) => Err(error.to_string()),
    }
}

fn matches_command(key: &str, command: &std::ffi::OsStr) -> Result<bool, String> {
    let command_key = HSTRING::from(format!("{key}\\command"));
    let expected: Vec<u16> = command.encode_wide().chain([0]).collect();
    let mut actual = vec![0u16; expected.len()];
    let mut bytes = std::mem::size_of_val(actual.as_slice()) as u32;
    // RegGetValueW checks the buffer length and reports an oversized value.
    match unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &command_key,
            PCWSTR::null(),
            RRF_RT_REG_SZ,
            None,
            Some(actual.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    } {
        Ok(()) => Ok(actual == expected),
        Err(error)
            if missing(&error)
                || error.code() == windows::Win32::Foundation::ERROR_MORE_DATA.to_hresult() =>
        {
            Ok(false)
        }
        Err(error) => Err(error.to_string()),
    }
}

fn set_default(key: &str, value: &std::ffi::OsStr) -> windows::core::Result<()> {
    let mut handle = HKEY::default();
    let key = HSTRING::from(key);
    let bytes: Vec<u8> = value
        .encode_wide()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect();
    unsafe {
        RegCreateKeyW(HKEY_CURRENT_USER, &key, &mut handle)?;
        let handle = RegistryKey(handle);
        RegSetValueExW(handle.0, PCWSTR::null(), 0, REG_SZ, Some(&bytes))
    }
}

fn delete_verb(key: &str) -> windows::core::Result<()> {
    let key = HSTRING::from(key);
    match unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &key) } {
        Err(error) if missing(&error) => Ok(()),
        result => result,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_quote_executable_and_directory_for_both_menu_locations() {
        let exe = Path::new(r"C:\My Tools\thumbs.exe");
        assert_eq!(
            command(exe, VERBS[0].1),
            r#""C:\My Tools\thumbs.exe" "%1\.""#
        );
        assert_eq!(
            command(exe, VERBS[1].1),
            r#""C:\My Tools\thumbs.exe" "%V\.""#
        );
    }

    #[test]
    #[ignore = "Requires write access to the current user's Windows registry"]
    fn registry_round_trip_uses_a_disposable_key() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let key = format!(
            r"Software\ScreenshotBrowser.Test.{}.{unique}",
            std::process::id()
        );
        struct Cleanup<'a>(&'a str);
        impl Drop for Cleanup<'_> {
            fn drop(&mut self) {
                let _ = delete_verb(self.0);
            }
        }
        assert!(!exists(&key).unwrap());
        let _cleanup = Cleanup(&key);
        let value = command(Path::new(r"C:\My Tools\thumbs.exe"), "%V");
        set_default(&format!("{key}\\command"), &value).unwrap();
        set_default(&key, std::ffi::OsStr::new("Open in Thumbs")).unwrap();
        assert!(exists(&key).unwrap());
        assert!(matches_command(&key, &value).unwrap());
        assert!(!matches_command(&key, std::ffi::OsStr::new("other.exe")).unwrap());
        delete_verb(&key).unwrap();
        assert!(!exists(&key).unwrap());
    }
}
