use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
};

#[derive(Default, serde::Serialize, serde::Deserialize)]
struct PicksFile {
    directory: PathBuf,
    names: HashSet<String>,
}

pub fn data_dir() -> Result<PathBuf, String> {
    dirs::data_local_dir()
        .map(|p| p.join("ScreenshotBrowser").join("picks"))
        .ok_or_else(|| "Cannot locate the local application data directory".into())
}

fn picks_path(directory: &Path) -> Result<PathBuf, String> {
    // Stable FNV-1a identifier; source path is also checked on read to guard collisions.
    let mut hash = 0xcbf29ce484222325u64;
    for byte in directory.to_string_lossy().as_bytes() {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    Ok(data_dir()?.join(format!("{hash:016x}.json")))
}

pub fn read_picks(directory: &Path) -> Result<HashSet<String>, String> {
    let path = picks_path(directory)?;
    let data = match std::fs::read(&path) {
        Ok(data) => data,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(HashSet::new()),
        Err(e) => return Err(format!("Cannot read picks: {e}")),
    };
    let file: PicksFile = serde_json::from_slice(&data)
        .map_err(|e| format!("Cannot read picks {}: {e}", path.display()))?;
    if file.directory != directory {
        return Err("Saved picks belong to a different directory".into());
    }
    Ok(file.names)
}

fn write_picks(directory: PathBuf, names: HashSet<String>) -> Result<(), String> {
    let path = picks_path(&directory)?;
    std::fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
    let bytes =
        serde_json::to_vec_pretty(&PicksFile { directory, names }).map_err(|e| e.to_string())?;
    let temporary = path.with_extension(format!("{}.tmp", std::process::id()));
    std::fs::write(&temporary, bytes).map_err(|e| e.to_string())?;
    std::fs::rename(temporary, path).map_err(|e| e.to_string())
}

pub struct PickWriter {
    sender: Option<mpsc::Sender<(PathBuf, HashSet<String>)>>,
    pub errors: mpsc::Receiver<String>,
    thread: Option<thread::JoinHandle<()>>,
}

impl PickWriter {
    pub fn new(ctx: eframe::egui::Context) -> Self {
        let (sender, receiver) = mpsc::channel::<(PathBuf, HashSet<String>)>();
        let (errors_tx, errors) = mpsc::channel();
        let thread = thread::spawn(move || {
            while let Ok((path, names)) = receiver.recv() {
                if let Err(e) = write_picks(path, names) {
                    let _ = errors_tx.send(format!("Picks could not be saved: {e}"));
                    ctx.request_repaint();
                }
            }
        });
        Self {
            sender: Some(sender),
            errors,
            thread: Some(thread),
        }
    }
    pub fn save(&self, directory: &Path, names: &HashSet<String>) {
        if let Some(sender) = &self.sender {
            let _ = sender.send((directory.to_owned(), names.clone()));
        }
    }
}

impl Drop for PickWriter {
    fn drop(&mut self) {
        self.sender.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
