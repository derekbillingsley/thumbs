use crate::{model::Entry, persistence};
use eframe::egui::{ColorImage, Context};
use std::{
    collections::{HashSet, VecDeque},
    path::PathBuf,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    thread,
};

pub struct Scan {
    pub generation: u64,
    pub directory: PathBuf,
    pub result: Result<Vec<Entry>, String>,
    pub picks: Result<HashSet<String>, String>,
}

pub fn scan(
    directory: PathBuf,
    generation: u64,
    current: Arc<AtomicU64>,
    tx: mpsc::Sender<Scan>,
    ctx: Context,
) {
    thread::spawn(move || {
        let directory = std::fs::canonicalize(&directory).unwrap_or(directory);
        let result = (|| {
            let mut entries = Vec::new();
            for item in std::fs::read_dir(&directory)
                .map_err(|e| format!("Cannot open {}: {e}", directory.display()))?
            {
                if current.load(Ordering::Relaxed) != generation {
                    return Err("Cancelled".into());
                }
                let item = item.map_err(|e| e.to_string())?;
                let path = item.path();
                let extension = path
                    .extension()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if !matches!(extension.as_str(), "png" | "jpg" | "jpeg" | "webp") || !path.is_file()
                {
                    continue;
                }
                let (dimensions, error) = match image::image_dimensions(&path) {
                    Ok((w, h)) if w > 0 && h > 0 => (Some([w, h]), None),
                    Ok(_) => (None, Some("Image has zero dimensions".into())),
                    Err(e) => (None, Some(format!("Cannot read image: {e}"))),
                };
                entries.push(Entry {
                    name: item.file_name().to_string_lossy().into_owned(),
                    modified: item.metadata().ok().and_then(|m| m.modified().ok()),
                    path,
                    dimensions,
                    error,
                });
            }
            Ok(entries)
        })();
        if current.load(Ordering::Relaxed) == generation {
            let picks = persistence::read_picks(&directory);
            let _ = tx.send(Scan {
                generation,
                directory,
                result,
                picks,
            });
            ctx.request_repaint();
        }
    });
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Key {
    pub generation: u64,
    pub id: usize,
    pub width: u32,
    pub height: u32,
    pub preview: bool,
}

#[derive(Clone)]
pub struct Job {
    pub key: Key,
    pub path: PathBuf,
}

pub struct Loaded {
    pub key: Key,
    pub image: Result<ColorImage, String>,
}

#[derive(Default)]
struct Queue {
    jobs: VecDeque<Job>,
    active: HashSet<Key>,
    stop: bool,
}

pub struct Loader {
    queue: Arc<(Mutex<Queue>, Condvar)>,
    pub generation: Arc<AtomicU64>,
    pub results: mpsc::Receiver<Loaded>,
}

impl Loader {
    pub fn new(ctx: Context) -> Self {
        let queue = Arc::new((Mutex::new(Queue::default()), Condvar::new()));
        let generation = Arc::new(AtomicU64::new(0));
        // Backpressure bounds decoded CPU images waiting for upload.
        let (tx, results) = mpsc::sync_channel(3);
        let workers = thread::available_parallelism().map_or(2, |n| n.get().clamp(1, 3));
        for _ in 0..workers {
            let queue = queue.clone();
            let current = generation.clone();
            let tx = tx.clone();
            let ctx = ctx.clone();
            thread::spawn(move || {
                loop {
                    let job = {
                        let (lock, wake) = &*queue;
                        let mut q = lock.lock().unwrap();
                        while q.jobs.is_empty() && !q.stop {
                            q = wake.wait(q).unwrap();
                        }
                        if q.stop {
                            return;
                        }
                        let job = q.jobs.pop_front().unwrap();
                        q.active.insert(job.key);
                        job
                    };
                    if current.load(Ordering::Relaxed) != job.key.generation {
                        queue.0.lock().unwrap().active.remove(&job.key);
                        continue;
                    }
                    let image = decode(&job);
                    if current.load(Ordering::Relaxed) != job.key.generation {
                        queue.0.lock().unwrap().active.remove(&job.key);
                        continue;
                    }
                    if tx
                        .send(Loaded {
                            key: job.key,
                            image,
                        })
                        .is_err()
                    {
                        return;
                    }
                    ctx.request_repaint();
                }
            });
        }
        Self {
            queue,
            generation,
            results,
        }
    }

    pub fn set_generation(&self, generation: u64) {
        self.generation.store(generation, Ordering::Relaxed);
        self.queue.0.lock().unwrap().jobs.clear();
    }

    /// Replace obsolete queued requests, preserving the new visible-first priority.
    pub fn request(&self, jobs: Vec<Job>) {
        let mut queue = self.queue.0.lock().unwrap();
        let mut seen = HashSet::new();
        queue.jobs = jobs
            .into_iter()
            .filter(|j| !queue.active.contains(&j.key) && seen.insert(j.key))
            .take(256)
            .collect();
        self.queue.1.notify_all();
    }

    pub fn completed(&self, key: Key) {
        self.queue.0.lock().unwrap().active.remove(&key);
    }
}

impl Drop for Loader {
    fn drop(&mut self) {
        self.generation.fetch_add(1, Ordering::Relaxed);
        self.queue.0.lock().unwrap().stop = true;
        self.queue.1.notify_all();
    }
}

fn decode(job: &Job) -> Result<ColorImage, String> {
    let mut reader = image::ImageReader::open(&job.path).map_err(|e| e.to_string())?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(256 * 1024 * 1024);
    limits.max_image_width = Some(32768);
    limits.max_image_height = Some(32768);
    reader.limits(limits);
    let source = reader
        .decode()
        .map_err(|e| format!("Cannot decode image: {e}"))?;
    let resized = source
        .resize(
            job.key.width,
            job.key.height,
            image::imageops::FilterType::Lanczos3,
        )
        .into_rgba8();
    Ok(ColorImage::from_rgba_unmultiplied(
        [resized.width() as usize, resized.height() as usize],
        resized.as_raw(),
    ))
}
