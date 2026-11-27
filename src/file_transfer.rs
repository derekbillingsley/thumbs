#[cfg(not(target_os = "macos"))]
use std::path::PathBuf;

#[cfg(windows)]
mod native {
    use super::*;
    use crate::file_actions::shell_path;
    use windows::{
        Win32::{
            Foundation::{GlobalFree, HWND},
            System::{
                Com::{
                    DVASPECT_CONTENT, FORMATETC, IDataObject, STGMEDIUM, STGMEDIUM_0, TYMED_HGLOBAL,
                },
                DataExchange::RegisterClipboardFormatW,
                Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock},
                Ole::{
                    DROPEFFECT_COPY, OleFlushClipboard, OleInitialize, OleSetClipboard,
                    OleUninitialize, ReleaseStgMedium,
                },
            },
            UI::Shell::{
                BHID_DataObject, Common::ITEMIDLIST, ILCreateFromPathW, ILFree,
                SHCreateShellItemArrayFromIDLists, SHDoDragDrop,
            },
        },
        core::{HSTRING, w},
    };

    pub(super) struct Apartment;
    impl Apartment {
        pub(super) fn new() -> Result<Self, String> {
            // Balances initialization even when winit already initialized this STA.
            unsafe {
                OleInitialize(None).map_err(|e| e.to_string())?;
            }
            Ok(Self)
        }
    }
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe {
                OleUninitialize();
            }
        }
    }

    struct Pidl(*mut ITEMIDLIST);
    impl Drop for Pidl {
        fn drop(&mut self) {
            unsafe {
                ILFree(Some(self.0));
            }
        }
    }

    /// Windows Shell supplies the real CF_HDROP file list and other Explorer formats.
    pub(super) fn data_object(paths: &[PathBuf]) -> Result<IDataObject, String> {
        if paths.is_empty() {
            return Err("Select at least one image".into());
        }
        let mut pidls = Vec::with_capacity(paths.len());
        for path in paths {
            if !path.is_file() {
                return Err(format!("File is no longer available: {}", path.display()));
            }
            let name = HSTRING::from(shell_path(path).as_os_str());
            // The returned allocation is owned by Pidl until the array has copied it.
            let pointer = unsafe { ILCreateFromPathW(&name) };
            if pointer.is_null() {
                return Err(format!("Windows could not open {}", path.display()));
            }
            pidls.push(Pidl(pointer));
        }
        let pointers: Vec<_> = pidls.iter().map(|p| p.0 as *const ITEMIDLIST).collect();
        // All pointers are valid for the call and the Shell retains its own item IDs.
        let object: IDataObject = unsafe {
            let items = SHCreateShellItemArrayFromIDLists(&pointers).map_err(|e| e.to_string())?;
            items
                .BindToHandler(None, &BHID_DataObject)
                .map_err(|e| e.to_string())?
        };
        prefer_copy(&object)?;
        Ok(object)
    }

    fn prefer_copy(object: &IDataObject) -> Result<(), String> {
        // Ownership transfers to IDataObject only when SetData succeeds.
        unsafe {
            let format_id = RegisterClipboardFormatW(w!("Preferred DropEffect"));
            if format_id == 0 {
                return Err("Windows could not register the file clipboard format".into());
            }
            let memory = GlobalAlloc(GMEM_MOVEABLE, std::mem::size_of::<u32>())
                .map_err(|e| e.to_string())?;
            let pointer = GlobalLock(memory) as *mut u32;
            if pointer.is_null() {
                let _ = GlobalFree(memory);
                return Err("Windows could not allocate clipboard memory".into());
            }
            pointer.write(DROPEFFECT_COPY.0);
            let _ = GlobalUnlock(memory);
            let format = FORMATETC {
                cfFormat: format_id as u16,
                dwAspect: DVASPECT_CONTENT.0,
                lindex: -1,
                tymed: TYMED_HGLOBAL.0 as u32,
                ..Default::default()
            };
            let mut medium = STGMEDIUM {
                tymed: TYMED_HGLOBAL.0 as u32,
                u: STGMEDIUM_0 { hGlobal: memory },
                ..Default::default()
            };
            if let Err(error) = object.SetData(&format, &medium, true) {
                ReleaseStgMedium(&mut medium);
                return Err(error.to_string());
            }
        }
        Ok(())
    }

    pub fn copy_files(paths: &[PathBuf]) -> Result<(), String> {
        let _apartment = Apartment::new()?;
        let object = data_object(paths)?;
        unsafe {
            OleSetClipboard(&object).map_err(|e| format!("Could not copy files: {e}"))?;
            // Materialize the formats so pasting also works after this app exits.
            OleFlushClipboard().map_err(|e| format!("Could not retain copied files: {e}"))?;
        }
        Ok(())
    }

    /// Run on the window thread while the initiating mouse button is still down.
    /// Windows owns the drag loop and creates a native drop source for us.
    pub fn drag_files(paths: &[PathBuf]) -> Result<bool, String> {
        let _apartment = Apartment::new()?;
        let object = data_object(paths)?;
        let effect = unsafe { SHDoDragDrop(HWND(0), &object, None, DROPEFFECT_COPY) }
            .map_err(|e| format!("Could not drag files: {e}"))?;
        Ok(effect == DROPEFFECT_COPY)
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};

        #[test]
        fn shell_file_list_contains_every_selected_path() {
            let _apartment = Apartment::new().unwrap();
            let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
            let paths = [root.join("Cargo.toml"), root.join("README.md")]
                .map(|path| path.canonicalize().unwrap());
            let object = data_object(&paths).unwrap();
            let format = FORMATETC {
                cfFormat: 15, // CF_HDROP
                dwAspect: DVASPECT_CONTENT.0,
                lindex: -1,
                tymed: TYMED_HGLOBAL.0 as u32,
                ..Default::default()
            };
            let mut medium = unsafe { object.GetData(&format).unwrap() };
            let files = unsafe {
                let drop = HDROP(medium.u.hGlobal.0 as isize);
                let count = DragQueryFileW(drop, u32::MAX, None);
                let files: Vec<_> = (0..count)
                    .map(|index| {
                        let len = DragQueryFileW(drop, index, None) as usize;
                        let mut buffer = vec![0u16; len + 1];
                        DragQueryFileW(drop, index, Some(&mut buffer));
                        use std::os::windows::ffi::OsStringExt;
                        PathBuf::from(std::ffi::OsString::from_wide(&buffer[..len]))
                    })
                    .collect();
                ReleaseStgMedium(&mut medium);
                files
            };
            assert_eq!(files, paths.each_ref().map(|path| shell_path(path)));
        }
    }
}

#[cfg(windows)]
pub use native::{copy_files, drag_files};

#[cfg(target_os = "macos")]
pub use crate::macos::{copy_files, drag_files};

#[cfg(not(any(windows, target_os = "macos")))]
pub fn copy_files(_paths: &[PathBuf]) -> Result<(), String> {
    Err("File clipboard copying currently requires Windows".into())
}
#[cfg(not(any(windows, target_os = "macos")))]
pub fn drag_files(_paths: &[PathBuf]) -> Result<bool, String> {
    Err("Native file dragging currently requires Windows".into())
}
