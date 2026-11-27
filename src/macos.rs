use std::{
    ffi::{CStr, CString, OsStr, c_char, c_int},
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    sync::{
        OnceLock,
        atomic::{AtomicBool, Ordering},
        mpsc::Sender,
    },
};

unsafe extern "C" {
    fn thumbs_trash(path: *const c_char) -> *mut c_char;
    fn thumbs_transfer(paths: *const *const c_char, count: usize, drag: c_int) -> *mut c_char;
    fn thumbs_free_error(error: *mut c_char);
    fn thumbs_install(open_folder: extern "C" fn(*const c_char), end_drag: extern "C" fn());
}

static VIEWER: OnceLock<(Sender<Option<PathBuf>>, eframe::egui::Context)> = OnceLock::new();
static DRAG_ENDED: AtomicBool = AtomicBool::new(false);

pub fn install(sender: Sender<Option<PathBuf>>, ctx: eframe::egui::Context) {
    if VIEWER.set((sender, ctx)).is_ok() {
        unsafe {
            thumbs_install(open_folder, end_drag);
        }
    }
}

extern "C" fn open_folder(path: *const c_char) {
    if let Some((sender, ctx)) = VIEWER.get()
        && !path.is_null()
    {
        let path = OsStr::from_bytes(unsafe { CStr::from_ptr(path) }.to_bytes());
        let _ = sender.send(Some(path.into()));
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::Focus);
        ctx.request_repaint();
    }
}

extern "C" fn end_drag() {
    DRAG_ENDED.store(true, Ordering::Release);
    if let Some((_, ctx)) = VIEWER.get() {
        ctx.request_repaint();
    }
}

pub fn take_drag_end() -> bool {
    DRAG_ENDED.swap(false, Ordering::AcqRel)
}

fn path_string(path: &Path) -> Result<CString, String> {
    CString::new(path.as_os_str().as_bytes()).map_err(|_| "Invalid file path".into())
}

fn result(error: *mut c_char) -> Result<(), String> {
    if error.is_null() {
        return Ok(());
    }
    // AppKit returns an owned C string only on failure.
    let message = unsafe { CStr::from_ptr(error) }
        .to_string_lossy()
        .into_owned();
    unsafe {
        thumbs_free_error(error);
    }
    Err(message)
}

pub fn recycle_file(path: &Path) -> Result<(), String> {
    if std::fs::symlink_metadata(path)
        .map_err(|e| e.to_string())?
        .is_dir()
    {
        return Err("Only individual images can be moved to Trash".into());
    }
    let path = path_string(path)?;
    result(unsafe { thumbs_trash(path.as_ptr()) })
}

fn transfer(paths: &[PathBuf], drag: bool) -> Result<(), String> {
    let strings = paths
        .iter()
        .map(|p| path_string(p))
        .collect::<Result<Vec<_>, _>>()?;
    let pointers: Vec<_> = strings.iter().map(|s| s.as_ptr()).collect();
    result(unsafe { thumbs_transfer(pointers.as_ptr(), pointers.len(), i32::from(drag)) })
}

pub fn copy_files(paths: &[PathBuf]) -> Result<(), String> {
    transfer(paths, false)
}
pub fn drag_files(paths: &[PathBuf]) -> Result<bool, String> {
    transfer(paths, true).map(|()| true)
}
