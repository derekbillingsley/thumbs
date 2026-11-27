#[cfg(not(target_os = "macos"))]
use std::path::Path;
use std::path::PathBuf;

pub struct DeleteResult {
    pub directory: PathBuf,
    pub files: Vec<(PathBuf, Result<(), String>)>,
}

/// Rust canonical paths use a verbatim prefix, which Shell parsing does not accept.
/// Preserve UTF-16 filenames and UNC shares when converting to Shell syntax.
#[cfg(windows)]
pub(crate) fn shell_path(path: &Path) -> PathBuf {
    use std::path::{Component, Prefix};
    let mut components = path.components();
    let Some(Component::Prefix(prefix)) = components.next() else {
        return path.to_owned();
    };
    let mut result = match prefix.kind() {
        Prefix::VerbatimDisk(drive) => PathBuf::from(format!("{}:\\", drive as char)),
        Prefix::VerbatimUNC(server, share) => {
            let mut root = PathBuf::from(r"\\");
            root.push(server);
            root.push(share);
            root
        }
        _ => return path.to_owned(),
    };
    for component in components {
        if !matches!(component, Component::RootDir) {
            result.push(component.as_os_str());
        }
    }
    result
}

/// Called on a dedicated worker so Windows Shell operations never block rendering.
#[cfg(windows)]
pub fn recycle_file(path: &Path) -> Result<(), String> {
    use windows::{
        Win32::{
            System::Com::{
                CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
                CoUninitialize,
            },
            UI::Shell::{
                FOF_NO_CONNECTED_ELEMENTS, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT,
                FOF_WANTNUKEWARNING, FOFX_EARLYFAILURE, FOFX_RECYCLEONDELETE, FileOperation,
                IFileOperation, IShellItem, SHCreateItemFromParsingName,
            },
        },
        core::HSTRING,
    };

    // Restrict this action to individual files, including file symlinks, never folders.
    let metadata = std::fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if metadata.is_dir() {
        return Err("Delete is only available for individual images".into());
    }

    // SAFETY: This worker owns its COM apartment. All interfaces are dropped before
    // CoUninitialize, and the HSTRING stays alive for the Shell call.
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).map_err(|e| e.to_string())?;
        struct Apartment;
        impl Drop for Apartment {
            fn drop(&mut self) {
                unsafe {
                    CoUninitialize();
                }
            }
        }
        let _apartment = Apartment;
        let operation: IFileOperation =
            CoCreateInstance(&FileOperation, None, CLSCTX_INPROC_SERVER)
                .map_err(|e| e.to_string())?;
        operation
            .SetOperationFlags(
                FOFX_RECYCLEONDELETE
                    | FOFX_EARLYFAILURE
                    | FOF_NOERRORUI
                    | FOF_NOCONFIRMATION
                    | FOF_SILENT
                    | FOF_NO_CONNECTED_ELEMENTS
                    | FOF_WANTNUKEWARNING,
            )
            .map_err(|e| e.to_string())?;
        let path_string = HSTRING::from(shell_path(path).as_os_str());
        let item: IShellItem = SHCreateItemFromParsingName(&path_string, None)
            .map_err(|e| format!("Opening file in Windows Shell: {e}"))?;
        operation
            .DeleteItem(&item, None)
            .map_err(|e| format!("Queuing recycle operation: {e}"))?;
        operation
            .PerformOperations()
            .map_err(|e| format!("Recycling file: {e}"))?;
        if operation
            .GetAnyOperationsAborted()
            .map_err(|e| e.to_string())?
            .as_bool()
        {
            return Err("Delete was cancelled or Windows could not recycle this file".into());
        }
    }
    Ok(())
}

#[cfg(target_os = "macos")]
pub use crate::macos::recycle_file;

#[cfg(not(any(windows, target_os = "macos")))]
pub fn recycle_file(_path: &Path) -> Result<(), String> {
    Err("Recycle Bin deletion is currently supported on Windows only".into())
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn refuses_to_delete_a_directory() {
        assert!(
            recycle_file(Path::new(env!("CARGO_MANIFEST_DIR")))
                .unwrap_err()
                .contains("individual images")
        );
    }

    #[test]
    #[ignore = "Moves a newly created disposable fixture to the Windows Recycle Bin"]
    fn recycles_disposable_fixture() {
        use std::{
            fs::OpenOptions,
            io::Write,
            time::{SystemTime, UNIX_EPOCH},
        };
        let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("artifacts");
        std::fs::create_dir_all(&directory).unwrap();
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = directory.join(format!(
            "thumbs-recycle-test-{}-{unique}.png",
            std::process::id()
        ));
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        file.write_all(b"Disposable thumbnail viewer recycle test fixture")
            .unwrap();
        drop(file);
        let path = path.canonicalize().unwrap();
        recycle_file(&path).expect("Windows must recycle the disposable test file");
        assert!(!path.exists());
    }
}
