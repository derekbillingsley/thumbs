use crate::{
    file_actions::{self, DeleteResult},
    file_transfer,
    loader::{self, Job, Key, Loader, Scan},
    model::{self, Entry, Sort, Tile},
    persistence::PickWriter,
};
use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, Sense, Stroke, TextureHandle, Vec2};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::mpsc,
    time::{Duration, Instant},
};

const CACHE_BYTES: usize = 256 * 1024 * 1024;
const TRASH: &str = if cfg!(target_os = "macos") {
    "Trash"
} else {
    "the Recycle Bin"
};
const FILE_MANAGER: &str = if cfg!(target_os = "macos") {
    "Finder"
} else {
    "Explorer"
};
const SHORTCUT: &str = if cfg!(target_os = "macos") {
    "Cmd"
} else {
    "Ctrl"
};
const ROW_GAP: f32 = 12.0;
const LABEL_HEIGHT: f32 = 52.0;

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct Settings {
    directory: Option<PathBuf>,
    height: f32,
    #[serde(with = "sort_storage")]
    sort: Sort,
}

// Keep the browsing model dependency-free so its tests also run directly with rustc.
mod sort_storage {
    use super::Sort;
    pub fn serialize<S: serde::Serializer>(sort: &Sort, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u8(match sort {
            Sort::Name => 0,
            Sort::Newest => 1,
            Sort::Oldest => 2,
        })
    }
    pub fn deserialize<'de, D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Sort, D::Error> {
        Ok(
            match <u8 as serde::Deserialize>::deserialize(deserializer)? {
                1 => Sort::Newest,
                2 => Sort::Oldest,
                _ => Sort::Name,
            },
        )
    }
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            directory: None,
            height: 420.0,
            sort: Sort::Name,
        }
    }
}

struct Cached {
    texture: TextureHandle,
    bytes: usize,
    used: u64,
}

pub struct Viewer {
    settings: Settings,
    entries: Vec<Entry>,
    visible: Vec<usize>,
    selection: model::Selection,
    filter: String,
    picked_only: bool,
    picks: HashSet<String>,
    picked_count: usize,
    session_picks: HashMap<PathBuf, HashSet<String>>,
    writer: PickWriter,
    loader: Loader,
    generation: u64,
    scan_tx: mpsc::Sender<Scan>,
    scan_rx: mpsc::Receiver<Scan>,
    folder_tx: mpsc::Sender<Option<PathBuf>>,
    folder_rx: mpsc::Receiver<Option<PathBuf>>,
    picker_open: bool,
    loading: bool,
    restore_name: Option<String>,
    cache: HashMap<Key, Cached>,
    cache_bytes: usize,
    tick: u64,
    wanted: HashSet<Key>,
    jobs: Vec<Job>,
    rows: Vec<Vec<Tile>>,
    layout_width: f32,
    layout_height: f32,
    layout_dirty: bool,
    scroll_to_selection: bool,
    preview: bool,
    zoom: Option<f32>,
    pan: Vec2,
    message: Option<String>,
    deleting: bool,
    delete_tx: mpsc::Sender<DeleteResult>,
    delete_rx: mpsc::Receiver<DeleteResult>,
    pending_drag: Option<Vec<PathBuf>>,
    release_drag: bool,
    #[cfg(windows)]
    explorer_settings_open: bool,
    #[cfg(windows)]
    explorer_registration: Result<crate::explorer::Registration, String>,
    #[cfg(windows)]
    explorer_error: Option<String>,
}

impl Viewer {
    pub fn new(cc: &eframe::CreationContext<'_>, directory: Option<PathBuf>) -> Self {
        cc.egui_ctx.set_theme(egui::ThemePreference::Dark);
        cc.egui_ctx.set_visuals(egui::Visuals::dark());
        let mut style = (*cc.egui_ctx.style()).clone();
        style.visuals.panel_fill = Color32::from_rgb(25, 27, 30);
        style.visuals.extreme_bg_color = Color32::from_rgb(19, 21, 24);
        style.spacing.slider_width = 250.0;
        cc.egui_ctx.set_style(style);
        let mut settings: Settings = cc
            .storage
            .and_then(|s| eframe::get_value(s, "settings"))
            .unwrap_or_default();
        if !settings.height.is_finite() {
            settings.height = 420.0;
        }
        settings.height = settings.height.clamp(150.0, 1200.0);
        let initial = directory.or_else(|| settings.directory.clone());
        let (scan_tx, scan_rx) = mpsc::channel();
        let (folder_tx, folder_rx) = mpsc::channel();
        #[cfg(target_os = "macos")]
        crate::macos::install(folder_tx.clone(), cc.egui_ctx.clone());
        let (delete_tx, delete_rx) = mpsc::channel();
        let mut viewer = Self {
            settings,
            entries: Vec::new(),
            visible: Vec::new(),
            selection: model::Selection::default(),
            filter: String::new(),
            picked_only: false,
            picks: HashSet::new(),
            picked_count: 0,
            session_picks: HashMap::new(),
            writer: PickWriter::new(cc.egui_ctx.clone()),
            loader: Loader::new(cc.egui_ctx.clone()),
            generation: 0,
            scan_tx,
            scan_rx,
            folder_tx,
            folder_rx,
            picker_open: false,
            loading: false,
            restore_name: None,
            cache: HashMap::new(),
            cache_bytes: 0,
            tick: 0,
            wanted: HashSet::new(),
            jobs: Vec::new(),
            rows: Vec::new(),
            layout_width: 0.0,
            layout_height: 0.0,
            layout_dirty: true,
            scroll_to_selection: false,
            preview: false,
            zoom: None,
            pan: Vec2::ZERO,
            message: None,
            deleting: false,
            delete_tx,
            delete_rx,
            pending_drag: None,
            release_drag: false,
            #[cfg(windows)]
            explorer_settings_open: false,
            #[cfg(windows)]
            explorer_registration: Ok(crate::explorer::Registration::Disabled),
            #[cfg(windows)]
            explorer_error: None,
        };
        if let Some(path) = initial {
            viewer.open(path, &cc.egui_ctx);
        }
        viewer
    }

    fn open(&mut self, path: PathBuf, ctx: &egui::Context) {
        self.restore_name = if self.settings.directory.as_ref() == Some(&path) {
            self.selection
                .focused
                .map(|id| self.entries[id].name.clone())
        } else {
            None
        };
        self.generation += 1;
        self.loader.set_generation(self.generation);
        self.settings.directory = Some(path.clone());
        self.entries.clear();
        self.visible.clear();
        self.selection = model::Selection::default();
        self.pending_drag = None;
        self.picks.clear();
        self.picked_count = 0;
        self.cache.clear();
        self.cache_bytes = 0;
        self.wanted.clear();
        self.rows.clear();
        self.layout_dirty = true;
        self.preview = false;
        self.loading = true;
        self.message = None;
        loader::scan(
            path,
            self.generation,
            self.loader.generation.clone(),
            self.scan_tx.clone(),
            ctx.clone(),
        );
    }

    fn rebuild_visible(&mut self) {
        self.picked_count = self
            .entries
            .iter()
            .filter(|e| self.picks.contains(&e.name))
            .count();
        let new = model::visible_entries(
            &self.entries,
            &self.filter,
            self.picked_only,
            &self.picks,
            self.settings.sort,
        );
        self.selection.reconcile(&self.visible, &new);
        self.visible = new;
        self.layout_dirty = true;
        self.scroll_to_selection = true;
        if self.selection.focused.is_none() {
            self.preview = false;
        }
    }

    fn poll(&mut self, ctx: &egui::Context) {
        while let Ok(result) = self.delete_rx.try_recv() {
            self.finish_delete(result, ctx);
        }
        while let Ok(path) = self.folder_rx.try_recv() {
            self.picker_open = false;
            if let Some(path) = path {
                self.open(path, ctx);
            }
        }
        while let Ok(scan) = self.scan_rx.try_recv() {
            if scan.generation != self.generation {
                continue;
            }
            self.loading = false;
            self.settings.directory = Some(scan.directory.clone());
            match scan.result {
                Ok(entries) => self.entries = entries,
                Err(error) => self.message = Some(error),
            }
            self.picks = if let Some(picks) = self.session_picks.get(&scan.directory) {
                picks.clone()
            } else {
                match scan.picks {
                    Ok(picks) => picks,
                    Err(e) => {
                        self.message = Some(e);
                        HashSet::new()
                    }
                }
            };
            self.rebuild_visible();
            clear_focus(ctx);
            if let Some(name) = self.restore_name.take()
                && let Some(id) = self
                    .visible
                    .iter()
                    .find(|&&id| self.entries[id].name == name)
            {
                self.selection.single(*id);
            }
        }
        while let Ok(error) = self.writer.errors.try_recv() {
            self.message = Some(error);
        }
        let start = Instant::now();
        for _ in 0..2 {
            let Ok(loaded) = self.loader.results.try_recv() else {
                break;
            };
            self.loader.completed(loaded.key);
            if loaded.key.generation != self.generation || !self.wanted.contains(&loaded.key) {
                continue;
            }
            match loaded.image {
                Ok(image) => {
                    let bytes = image.size[0] * image.size[1] * 4;
                    self.make_room(bytes);
                    let texture = ctx.load_texture(
                        format!("image-{:?}", loaded.key),
                        image,
                        egui::TextureOptions::LINEAR,
                    );
                    if let Some(old) = self.cache.insert(
                        loaded.key,
                        Cached {
                            texture,
                            bytes,
                            used: self.tick,
                        },
                    ) {
                        self.cache_bytes -= old.bytes;
                    }
                    self.cache_bytes += bytes;
                }
                Err(error) => {
                    if let Some(entry) = self.entries.get_mut(loaded.key.id) {
                        entry.error = Some(error);
                    }
                }
            }
            if start.elapsed() > Duration::from_millis(8) {
                break;
            }
        }
    }

    fn make_room(&mut self, bytes: usize) {
        while self.cache_bytes + bytes > CACHE_BYTES || self.cache.len() >= 256 {
            let oldest = self
                .cache
                .iter()
                .min_by_key(|(key, value)| (self.wanted.contains(key), value.used))
                .map(|(k, _)| *k);
            let Some(key) = oldest else {
                break;
            };
            self.cache_bytes -= self.cache.remove(&key).unwrap().bytes;
        }
    }

    fn pick(&mut self) {
        let Some(id) = self.selection.focused else {
            return;
        };
        let name = self.entries[id].name.clone();
        if self.picks.remove(&name) {
            self.picked_count = self.picked_count.saturating_sub(1);
        } else {
            self.picks.insert(name);
            self.picked_count += 1;
        }
        if let Some(path) = &self.settings.directory {
            self.session_picks.insert(path.clone(), self.picks.clone());
            self.writer.save(path, &self.picks);
        }
        if self.picked_only {
            self.rebuild_visible();
            self.reset_preview();
        }
    }

    fn reset_preview(&mut self) {
        self.zoom = None;
        self.pan = Vec2::ZERO;
    }

    fn choose(&mut self, id: usize) {
        if self.selection.focused != Some(id) {
            self.reset_preview();
        }
        self.selection.single(id);
        self.scroll_to_selection = true;
    }

    fn selected_paths(&self) -> Vec<PathBuf> {
        self.visible
            .iter()
            .filter(|id| self.selection.ids.contains(id))
            .map(|&id| self.entries[id].path.clone())
            .collect()
    }

    fn copy_selected(&mut self) {
        let paths = self.selected_paths();
        self.message = Some(match file_transfer::copy_files(&paths) {
            Ok(()) => format!(
                "Copied {} file(s). Paste into a folder in {FILE_MANAGER} with {SHORTCUT}+V.",
                paths.len()
            ),
            Err(error) => error,
        });
    }

    fn delete_selected(&mut self, ctx: &egui::Context) {
        if self.deleting {
            return;
        }
        let Some(directory) = self.settings.directory.clone() else {
            return;
        };
        let paths = self.selected_paths();
        if paths.is_empty() {
            return;
        }
        self.session_picks
            .insert(directory.clone(), self.picks.clone());
        self.deleting = true;
        self.message = Some(format!("Moving {} file(s) to {TRASH}…", paths.len()));
        let tx = self.delete_tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let files = paths
                .into_iter()
                .map(|path| {
                    let result = file_actions::recycle_file(&path);
                    (path, result)
                })
                .collect();
            let _ = tx.send(DeleteResult { directory, files });
            ctx.request_repaint();
        });
    }

    fn finish_delete(&mut self, deleted: DeleteResult, ctx: &egui::Context) {
        self.deleting = false;
        let mut succeeded = 0;
        let mut errors = Vec::new();
        let mut entries_changed = false;
        for (path, result) in deleted.files {
            let name = path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            if let Err(error) = result {
                errors.push(format!("{name}: {error}"));
                continue;
            }
            succeeded += 1;
            if let Some(picks) = self.session_picks.get_mut(&deleted.directory) {
                picks.remove(&name);
            }
            if self.settings.directory.as_ref() == Some(&deleted.directory) {
                self.picks.remove(&name);
            }
            if let Some(id) = self.entries.iter().position(|entry| entry.path == path) {
                self.selection.remove(id, &self.visible);
                self.entries.remove(id);
                self.visible = self
                    .visible
                    .iter()
                    .copied()
                    .filter(|&entry| entry != id)
                    .map(|entry| if entry > id { entry - 1 } else { entry })
                    .collect();
                entries_changed = true;
            }
        }
        if succeeded > 0 {
            if let Some(picks) = self.session_picks.get(&deleted.directory) {
                self.writer.save(&deleted.directory, picks);
            }
            if self.loading {
                // Discard scans that could contain files deleted while they were running.
                if let Some(directory) = self.settings.directory.clone() {
                    self.open(directory, ctx);
                }
            } else if entries_changed {
                self.generation += 1;
                self.loader.set_generation(self.generation);
                self.cache.clear();
                self.cache_bytes = 0;
                self.wanted.clear();
                self.rebuild_visible();
                self.reset_preview();
            }
        }
        self.message = Some(if errors.is_empty() {
            format!("Moved {succeeded} file(s) to {TRASH}.")
        } else {
            format!(
                "Recycled {succeeded}; {} failed: {}",
                errors.len(),
                errors.join("; ")
            )
        });
        ctx.request_repaint();
    }

    fn file_context_menu(&mut self, response: &egui::Response, id: usize, ctx: &egui::Context) {
        if response.secondary_clicked() {
            self.selection.target(id);
            self.scroll_to_selection = false;
            clear_focus(ctx);
        }
        response.context_menu(|ui| {
            ui.weak(format!("{} selected", self.selection.ids.len()));
            if ui
                .add_enabled(
                    !self.deleting && !self.selection.ids.is_empty(),
                    egui::Button::new("Copy"),
                )
                .on_hover_text(format!(
                    "Copy files for pasting in {FILE_MANAGER} ({SHORTCUT}+C)"
                ))
                .clicked()
            {
                self.copy_selected();
                ui.close();
                clear_focus(ctx);
            }
            if ui
                .add_enabled(
                    !self.deleting && !self.selection.ids.is_empty(),
                    egui::Button::new(if cfg!(target_os = "macos") {
                        "Move to Trash"
                    } else {
                        "Delete"
                    }),
                )
                .on_hover_text(format!("Move selected images to {TRASH}"))
                .clicked()
            {
                self.delete_selected(ctx);
                ui.close();
                clear_focus(ctx);
            }
        });
    }

    fn status_bar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::bottom("status")
            .exact_height(38.0)
            .frame(
                egui::Frame::new()
                    .fill(ctx.style().visuals.panel_fill)
                    .inner_margin(egui::Margin::symmetric(8, 8)),
            )
            .show(ctx, |ui| {
                let compact = ui.available_width() < 850.0;
                let style = ui.style_mut();
                style.override_text_style = Some(egui::TextStyle::Body);
                style.drag_value_text_style = egui::TextStyle::Body;
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().slider_width = if compact { 115.0 } else { 170.0 };
                    if ui
                        .add(
                            egui::Slider::new(
                                &mut self.settings.height,
                                model::MIN_THUMBNAIL_HEIGHT..=model::MAX_THUMBNAIL_HEIGHT,
                            )
                            .suffix(" px")
                            .text("Size")
                            .step_by(1.0),
                        )
                        .on_hover_text(format!(
                            "Thumbnail height · {SHORTCUT} + mouse wheel in the grid"
                        ))
                        .changed()
                    {
                        self.layout_dirty = true;
                        self.scroll_to_selection = true;
                    }
                    ui.separator();
                    let mut details = format!(
                        "{}/{} images · {} selected · {} picked",
                        self.visible.len(),
                        self.entries.len(),
                        self.selection.ids.len(),
                        self.picked_count
                    );
                    if let Some([w, h]) = self
                        .selection
                        .focused
                        .and_then(|id| self.entries.get(id))
                        .and_then(|entry| entry.dimensions)
                    {
                        details.push_str(&format!(" · {w} × {h}"));
                    }
                    let detail_width = ui
                        .painter()
                        .layout_no_wrap(
                            details.clone(),
                            egui::TextStyle::Body.resolve(ui.style()),
                            Color32::WHITE,
                        )
                        .size()
                        .x
                        .min(ui.available_width() * 0.67);
                    ui.allocate_ui_with_layout(
                        Vec2::new(detail_width, 22.0),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.add(egui::Label::new(&details).truncate())
                                .on_hover_text(&details);
                        },
                    );
                    ui.separator();
                    ui.allocate_ui_with_layout(
                        Vec2::new(ui.available_width().max(1.0), 22.0),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            let name = self
                                .selection
                                .focused
                                .and_then(|id| self.entries.get(id))
                                .map(|entry| entry.name.as_str())
                                .unwrap_or("No image selected");
                            ui.add(egui::Label::new(name).truncate())
                                .on_hover_text(name);
                        },
                    );
                });
            });
    }

    #[cfg(windows)]
    fn explorer_settings(&mut self, ctx: &egui::Context) {
        use crate::explorer::{self, Registration};
        if !self.explorer_settings_open {
            return;
        }
        egui::Window::new("Settings")
            .open(&mut self.explorer_settings_open)
            .collapsible(false)
            .resizable(false)
            .default_width(370.0)
            .show(ctx, |ui| {
                ui.heading("File Explorer");
                ui.label("Add Open in Thumbs when you right-click a folder or its background. On Windows 11, look under Show more options.");
                ui.weak("The menu opens this copy of Thumbs. If you move the executable, update the entry from its new location.");
                ui.add_space(6.0);
                let status = self.explorer_registration.as_ref();
                match status {
                    Ok(Registration::Disabled) => { ui.label("Status: Off"); }
                    Ok(Registration::Enabled) => { ui.label("Status: On"); }
                    Ok(Registration::NeedsUpdate) => { ui.label("Status: The menu entry needs updating"); }
                    Err(error) => { ui.label(format!("Could not read the menu setting: {error}")); }
                }
                let enabled = matches!(status, Ok(Registration::Enabled));
                let disabled = matches!(status, Ok(Registration::Disabled));
                ui.horizontal(|ui| {
                    let label = if disabled { "Enable" } else { "Update" };
                    let enable = ui.add_enabled(!enabled, egui::Button::new(label)).clicked();
                    let disable = ui.add_enabled(!disabled, egui::Button::new("Remove")).clicked();
                    if enable || disable {
                        let result = if enable { explorer::enable() } else { explorer::disable() };
                        self.explorer_error = result.err();
                        self.explorer_registration = explorer::status();
                    }
                });
                if let Some(error) = &self.explorer_error {
                    ui.colored_label(ui.visuals().error_fg_color, format!("Could not update the menu: {error}"));
                }
            });
    }

    fn toolbar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("toolbar").show(ctx, |ui| {
            ui.add_space(5.0);
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(!self.picker_open, egui::Button::new("Open folder…"))
                    .clicked()
                {
                    self.picker_open = true;
                    let tx = self.folder_tx.clone();
                    let ctx = ctx.clone();
                    let initial = self.settings.directory.clone();
                    let pick_folder = move || {
                        let mut dialog =
                            rfd::FileDialog::new().set_title("Open screenshots folder");
                        if let Some(path) = initial {
                            dialog = dialog.set_directory(path);
                        }
                        let _ = tx.send(dialog.pick_folder());
                        ctx.request_repaint();
                    };
                    #[cfg(target_os = "macos")]
                    pick_folder();
                    #[cfg(not(target_os = "macos"))]
                    std::thread::spawn(pick_folder);
                }
                if ui
                    .add_enabled(
                        self.settings.directory.is_some() && !self.loading,
                        egui::Button::new("Refresh"),
                    )
                    .clicked()
                {
                    self.open(self.settings.directory.clone().unwrap(), ctx);
                }
                #[cfg(windows)]
                if ui.button("Settings").clicked() {
                    self.explorer_settings_open = true;
                    self.explorer_registration = crate::explorer::status();
                    self.explorer_error = None;
                }
                #[cfg(target_os = "macos")]
                ui.menu_button("Settings", |ui| {
                    ui.label("Finder → Services → Open in Thumbs");
                    if ui
                        .button("Open Keyboard settings…")
                        .on_hover_text("Manage Finder services under Keyboard Shortcuts → Services")
                        .clicked()
                    {
                        if let Err(error) = std::process::Command::new("/usr/bin/open")
                            .arg("x-apple.systempreferences:com.apple.preference.keyboard")
                            .spawn()
                        {
                            self.message = Some(format!("Could not open System Settings: {error}"));
                        }
                        ui.close();
                    }
                });
                let path = self
                    .settings
                    .directory
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "Open or drop a folder to begin".into());
                ui.add(egui::Label::new(&path).truncate())
                    .on_hover_text(path);
            });
            ui.horizontal_wrapped(|ui| {
                let mut changed = ui
                    .add(
                        egui::TextEdit::singleline(&mut self.filter)
                            .hint_text("Filter filenames…")
                            .desired_width(190.0),
                    )
                    .changed();
                if !self.filter.is_empty() && ui.small_button("Clear").clicked() {
                    self.filter.clear();
                    changed = true;
                }
                let old_sort = self.settings.sort;
                egui::ComboBox::from_id_salt("sort")
                    .selected_text(match self.settings.sort {
                        Sort::Name => "Name",
                        Sort::Newest => "Newest first",
                        Sort::Oldest => "Oldest first",
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.settings.sort, Sort::Name, "Name");
                        ui.selectable_value(&mut self.settings.sort, Sort::Newest, "Newest first");
                        ui.selectable_value(&mut self.settings.sort, Sort::Oldest, "Oldest first");
                    });
                changed |= old_sort != self.settings.sort;
                changed |= ui.checkbox(&mut self.picked_only, "Picked only").changed();
                let count = self.picked_count;
                if ui
                    .add_enabled(
                        count > 0,
                        egui::Button::new(format!("Copy picked names ({count})")),
                    )
                    .clicked()
                {
                    let mut names: Vec<_> = self
                        .entries
                        .iter()
                        .filter(|e| self.picks.contains(&e.name))
                        .map(|e| e.name.clone())
                        .collect();
                    names.sort_by(|a, b| model::natural_cmp(a, b));
                    ctx.copy_text(names.join("\r\n"));
                    self.message = Some(format!("Copied {} picked filenames", names.len()));
                }
                if changed {
                    self.rebuild_visible();
                    self.reset_preview();
                }
            });
            if let Some(message) = self.message.clone() {
                ui.horizontal_wrapped(|ui| {
                    ui.colored_label(Color32::from_rgb(235, 194, 114), message);
                    if ui.small_button("Dismiss").clicked() {
                        self.message = None;
                    }
                });
            }
            ui.add_space(4.0);
        });
    }

    fn keyboard(&mut self, ctx: &egui::Context) {
        if ctx.wants_keyboard_input() || egui::Popup::is_any_open(ctx) {
            return;
        }
        if !self.preview && ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::A)) {
            self.selection.ids.extend(self.visible.iter().copied());
        }
        if !self.deleting
            && !self.selection.ids.is_empty()
            && ctx.input(|i| {
                i.events.iter().any(|e| matches!(e, egui::Event::Copy))
                    || (i.modifiers.command && i.key_pressed(egui::Key::C))
            })
        {
            self.copy_selected();
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Space)) {
            self.pick();
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.preview = false;
            self.scroll_to_selection = true;
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Enter)) && self.selection.focused.is_some() {
            self.preview = true;
            self.reset_preview();
        }
        let Some(selected) = self.selection.focused else {
            return;
        };
        for (key, dx, dy) in [
            (egui::Key::ArrowLeft, -1, 0),
            (egui::Key::ArrowRight, 1, 0),
            (egui::Key::ArrowUp, 0, -1),
            (egui::Key::ArrowDown, 0, 1),
        ] {
            if !ctx.input(|i| i.key_pressed(key)) {
                continue;
            }
            let next = if self.preview {
                if dx == 0 {
                    None
                } else {
                    self.visible
                        .iter()
                        .position(|&id| id == selected)
                        .and_then(|p| {
                            let next = p as i64 + dx as i64;
                            if next < 0 {
                                None
                            } else {
                                self.visible.get(next as usize).copied()
                            }
                        })
                }
            } else {
                model::spatial_neighbor(&self.rows, selected, dx, dy)
            };
            if let Some(id) = next {
                let modifiers = ctx.input(|i| i.modifiers);
                if self.preview {
                    self.selection.focused = Some(id);
                    self.reset_preview();
                    self.scroll_to_selection = true;
                } else if modifiers.shift {
                    self.selection
                        .click(id, &self.visible, modifiers.command, true);
                    self.scroll_to_selection = true;
                } else {
                    self.choose(id);
                }
            }
        }
    }

    /// Return a cached texture immediately; queue a sharper version when needed.
    fn texture(
        &mut self,
        id: usize,
        size: Vec2,
        preview: bool,
        ctx: &egui::Context,
    ) -> Option<TextureHandle> {
        let dimensions = self.entries[id].dimensions?;
        if self.entries[id].error.is_some() {
            return None;
        }
        let max_side = ctx.input(|i| i.max_texture_side).min(4096) as u32;
        let bucket = |n: f32| ((n.ceil() as u32).div_ceil(128) * 128).clamp(1, max_side);
        let key = Key {
            generation: self.generation,
            id,
            preview,
            width: if preview {
                dimensions[0].min(max_side)
            } else {
                bucket(size.x * ctx.pixels_per_point()).min(dimensions[0])
            },
            height: if preview {
                dimensions[1].min(max_side)
            } else {
                bucket(size.y * ctx.pixels_per_point()).min(dimensions[1])
            },
        };
        self.wanted.insert(key);
        if let Some(cached) = self.cache.get_mut(&key) {
            cached.used = self.tick;
            return Some(cached.texture.clone());
        }
        self.jobs.push(Job {
            key,
            path: self.entries[id].path.clone(),
        });
        let fallback = self
            .cache
            .iter()
            .filter(|(k, _)| k.id == id && k.generation == self.generation)
            .max_by_key(|(k, _)| k.width as u64 * k.height as u64)
            .map(|(k, _)| *k);
        fallback
            .and_then(|key| self.cache.get_mut(&key))
            .map(|cached| {
                cached.used = self.tick;
                cached.texture.clone()
            })
    }

    fn update_layout(&mut self, width: f32) {
        if self.layout_dirty
            || (width - self.layout_width).abs() > 0.5
            || self.layout_height != self.settings.height
        {
            self.rows =
                model::layout_rows(&self.entries, &self.visible, width, self.settings.height);
            self.layout_width = width;
            self.layout_height = self.settings.height;
            self.layout_dirty = false;
        }
    }

    fn grid(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let pinch = content_pinch(ui, ui.max_rect());
        if pinch != 1.0 {
            self.settings.height = (self.settings.height * pinch)
                .clamp(model::MIN_THUMBNAIL_HEIGHT, model::MAX_THUMBNAIL_HEIGHT);
            // The grid recalculates its rows below. Keep the current scroll
            // position instead of jumping back to a previous selection.
            ctx.request_repaint();
        }
        let row_height = self.settings.height + LABEL_HEIGHT + 16.0;
        let stride = row_height + ROW_GAP;
        egui::ScrollArea::vertical()
            .id_salt(("images", self.generation))
            .auto_shrink([false, false])
            .show_viewport(ui, |ui, viewport| {
                self.update_layout(ui.available_width());
                self.keyboard(ctx);
                let origin = ui.cursor().min;
                ui.set_min_size(Vec2::new(
                    self.layout_width,
                    (self.rows.len() as f32 * stride - ROW_GAP).max(0.0),
                ));
                if self.scroll_to_selection {
                    if let Some(row) = self.rows.iter().position(|row| {
                        row.iter()
                            .any(|tile| Some(tile.id) == self.selection.focused)
                    }) {
                        let rect = Rect::from_min_size(
                            origin + Vec2::new(0.0, row as f32 * stride),
                            Vec2::new(self.layout_width, row_height),
                        );
                        ui.scroll_to_rect(rect, Some(egui::Align::Center));
                    }
                    self.scroll_to_selection = false;
                }
                let start = (viewport.min.y / stride).floor().max(0.0) as usize;
                let end = ((viewport.max.y / stride).ceil() as usize + 1).min(self.rows.len());
                for row_index in start..end {
                    let row = self.rows[row_index].clone();
                    for tile in row {
                        let rect = Rect::from_min_size(
                            origin + Vec2::new(tile.x, row_index as f32 * stride),
                            Vec2::new(tile.width, row_height),
                        );
                        if !ui.is_rect_visible(rect) {
                            continue;
                        }
                        let response =
                            ui.interact(rect, ui.id().with(tile.id), Sense::click_and_drag());
                        if response.clicked() {
                            let modifiers = ctx.input(|i| i.modifiers);
                            self.selection.click(
                                tile.id,
                                &self.visible,
                                modifiers.command,
                                modifiers.shift,
                            );
                            self.scroll_to_selection = false;
                            clear_focus(ctx);
                        }
                        if response.double_clicked()
                            && ctx.input(|i| !i.modifiers.command && !i.modifiers.shift)
                        {
                            self.preview = true;
                            self.reset_preview();
                        }
                        if response.drag_started_by(egui::PointerButton::Primary) && !self.deleting
                        {
                            self.selection.target(tile.id);
                            self.scroll_to_selection = false;
                            self.pending_drag = Some(self.selected_paths());
                            clear_focus(ctx);
                        }
                        self.file_context_menu(&response, tile.id, ctx);
                        let selected = self.selection.ids.contains(&tile.id);
                        let background = if selected {
                            Color32::from_rgb(35, 56, 76)
                        } else if response.hovered() {
                            Color32::from_rgb(43, 46, 51)
                        } else {
                            Color32::from_rgb(30, 33, 37)
                        };
                        ui.painter().rect_filled(rect, 6.0, background);
                        if selected {
                            ui.painter().rect_stroke(
                                rect,
                                6.0,
                                Stroke::new(2.0_f32, Color32::from_rgb(105, 178, 242)),
                                egui::StrokeKind::Inside,
                            );
                        }
                        let image_box = Rect::from_min_size(
                            rect.min + Vec2::splat(8.0),
                            Vec2::new(rect.width() - 16.0, self.settings.height),
                        );
                        let dimensions = self.entries[tile.id].dimensions.unwrap_or([9, 16]);
                        let size = fit_size(dimensions, image_box.size());
                        let image_rect = Rect::from_center_size(image_box.center(), size);
                        if let Some(texture) = self.texture(tile.id, size, false, ctx) {
                            ui.painter().image(
                                texture.id(),
                                image_rect,
                                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                Color32::WHITE,
                            );
                        } else {
                            ui.painter().rect_filled(
                                image_rect,
                                2.0,
                                Color32::from_rgb(21, 23, 26),
                            );
                            let text = if self.entries[tile.id].error.is_some() {
                                "Cannot load image\nHover for details"
                            } else {
                                "Loading…"
                            };
                            ui.painter().text(
                                image_box.center(),
                                Align2::CENTER_CENTER,
                                text,
                                FontId::proportional(13.0),
                                Color32::GRAY,
                            );
                        }
                        let name = &self.entries[tile.id].name;
                        let picked = self.picks.contains(name);
                        if picked {
                            let badge = Rect::from_min_size(
                                rect.min + Vec2::splat(12.0),
                                Vec2::new(62.0, 23.0),
                            );
                            ui.painter()
                                .rect_filled(badge, 4.0, Color32::from_rgb(33, 112, 77));
                            ui.painter().text(
                                badge.center(),
                                Align2::CENTER_CENTER,
                                "PICKED",
                                FontId::proportional(11.0),
                                Color32::WHITE,
                            );
                        }
                        let label = Rect::from_min_size(
                            Pos2::new(rect.min.x + 8.0, image_box.max.y + 7.0),
                            Vec2::new(rect.width() - 16.0, LABEL_HEIGHT - 7.0),
                        );
                        let mut job = egui::text::LayoutJob::simple(
                            name.clone(),
                            FontId::proportional(14.0),
                            Color32::from_gray(225),
                            label.width(),
                        );
                        job.wrap.max_rows = 2;
                        job.wrap.break_anywhere = true;
                        job.halign = egui::Align::Center;
                        let galley = ui.fonts_mut(|f| f.layout_job(job));
                        ui.painter().galley(
                            Pos2::new(label.center().x, label.min.y),
                            galley,
                            Color32::WHITE,
                        );
                        let mut tooltip = name.clone();
                        if let Some([w, h]) = self.entries[tile.id].dimensions {
                            tooltip.push_str(&format!("\n{w} × {h}"));
                        }
                        if let Some(error) = &self.entries[tile.id].error {
                            tooltip.push_str(&format!("\n{error}"));
                        }
                        response.on_hover_text(tooltip);
                    }
                }
            });
    }

    fn preview(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        self.keyboard(ctx);
        let Some(id) = self.selection.focused else {
            return;
        };
        ui.horizontal_wrapped(|ui| {
            if ui.button("Back to grid (Esc)").clicked() {
                self.preview = false;
                self.scroll_to_selection = true;
                clear_focus(ctx);
            }
            if ui.button("Fit").clicked() {
                self.reset_preview();
                clear_focus(ctx);
            }
            if ui.button("100%").clicked() {
                self.zoom = Some(1.0 / ctx.pixels_per_point());
                self.pan = Vec2::ZERO;
                clear_focus(ctx);
            }
            if ui
                .button(if self.picks.contains(&self.entries[id].name) {
                    "Unpick (Space)"
                } else {
                    "Pick (Space)"
                })
                .clicked()
            {
                self.pick();
                clear_focus(ctx);
            }
            ui.weak("← / → Browse · Pinch or wheel to zoom · Drag to pan");
        });
        // Picked-only can change the selection during the controls above.
        let Some(id) = self.selection.focused else {
            return;
        };
        let (rect, response) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        if response.clicked() {
            clear_focus(ctx);
        }
        self.file_context_menu(&response, id, ctx);
        let dimensions = self.entries[id].dimensions.unwrap_or([9, 16]);
        let source = Vec2::new(dimensions[0] as f32, dimensions[1] as f32);
        let fitted = fit_size(
            dimensions,
            (rect.size() - Vec2::splat(24.0)).max(Vec2::splat(1.0)),
        );
        let mut scale = self.zoom.unwrap_or(fitted.x / source.x);
        let pinch = content_pinch(ui, rect);
        let factor = if pinch != 1.0 {
            pinch
        } else if response.hovered() {
            ctx.input(|i| (i.smooth_scroll_delta.y * 0.002).exp())
        } else {
            1.0
        };
        if factor != 1.0 {
            let new_scale = (scale * factor).clamp(0.01, 16.0);
            let anchor = response.hover_pos().unwrap_or(rect.center()) - rect.center();
            self.pan = anchor - (anchor - self.pan) * (new_scale / scale);
            scale = new_scale;
            self.zoom = Some(scale);
        }
        if response.dragged() {
            self.pan += ctx.input(|i| i.pointer.delta());
        }
        if response.double_clicked() {
            self.reset_preview();
            scale = fitted.x / source.x;
        }
        let size = source * scale;
        // Keep a small part of the image reachable when panning.
        let limits = (size + rect.size()) / 2.0 - Vec2::splat(40.0);
        self.pan.x = self.pan.x.clamp(-limits.x.max(0.0), limits.x.max(0.0));
        self.pan.y = self.pan.y.clamp(-limits.y.max(0.0), limits.y.max(0.0));
        let painter = ui.painter_at(rect);
        if let Some(texture) = self.texture(id, size, true, ctx) {
            painter.image(
                texture.id(),
                Rect::from_center_size(rect.center() + self.pan, size),
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );
        } else {
            let text = self.entries[id]
                .error
                .as_deref()
                .unwrap_or("Loading preview…");
            let galley = painter.layout(
                text.to_owned(),
                FontId::proportional(16.0),
                Color32::GRAY,
                (rect.width() - 40.0).max(1.0),
            );
            painter.galley(rect.center() - galley.size() / 2.0, galley, Color32::GRAY);
        }
        let preview_limit = ctx.input(|i| i.max_texture_side).min(4096) as u32;
        let capped = dimensions[0] > preview_limit || dimensions[1] > preview_limit;
        painter.text(
            rect.left_bottom() + Vec2::new(10.0, -10.0),
            Align2::LEFT_BOTTOM,
            format!(
                "{:.0}%{}",
                scale * ctx.pixels_per_point() * 100.0,
                if capped {
                    format!(" · Preview texture limited to {preview_limit} px")
                } else {
                    String::new()
                }
            ),
            FontId::proportional(12.0),
            Color32::LIGHT_GRAY,
        );
    }
}

fn fit_size([w, h]: [u32; 2], available: Vec2) -> Vec2 {
    let scale = (available.x / w.max(1) as f32).min(available.y / h.max(1) as f32);
    Vec2::new(w as f32 * scale, h as f32 * scale)
}

// egui-winit delivers trackpad magnification as incremental Zoom events.
// Consume only these events; two-finger scrolling follows the usual wheel path.
fn content_pinch(ui: &egui::Ui, rect: Rect) -> f32 {
    if egui::Popup::is_any_open(ui.ctx())
        || (ui.input(|i| i.pointer.hover_pos().is_some()) && !ui.rect_contains_pointer(rect))
    {
        return 1.0;
    }
    ui.input_mut(|input| take_pinch_factor(&mut input.events))
}

fn take_pinch_factor(events: &mut Vec<egui::Event>) -> f32 {
    let mut factor = 1.0;
    events.retain(|event| {
        if let egui::Event::Zoom(delta) = event {
            if delta.is_finite() && *delta > 0.0 {
                factor *= *delta;
            }
            false
        } else {
            true
        }
    });
    factor
}

fn clear_focus(ctx: &egui::Context) {
    ctx.memory_mut(|memory| {
        if let Some(id) = memory.focused() {
            memory.surrender_focus(id);
        }
    });
}

impl eframe::App for Viewer {
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        #[cfg(target_os = "macos")]
        {
            self.release_drag |= crate::macos::take_drag_end();
        }
        if std::mem::take(&mut self.release_drag) {
            // OLE can consume the release while its native drag loop is running.
            let pos = ctx.input(|i| i.pointer.latest_pos());
            if let Some(pos) = pos {
                raw.events.insert(
                    0,
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: raw.modifiers,
                    },
                );
            }
        }
        if !self.preview {
            let points = take_thumbnail_scroll(raw);
            if points != 0.0 {
                self.settings.height =
                    model::thumbnail_height_after_scroll(self.settings.height, points);
                self.layout_dirty = true;
                self.scroll_to_selection = true;
                ctx.request_repaint();
            }
        }
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let previous_state = (
            self.selection.focused,
            self.selection.ids.len(),
            self.preview,
            self.picked_count,
        );
        self.tick += 1;
        self.poll(ctx);
        if self.deleting && ctx.input(|input| input.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
        let dropped = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect::<Vec<_>>()
        });
        if let Some(path) = dropped.into_iter().find(|p| p.is_dir()) {
            self.open(path, ctx);
        }
        self.toolbar(ctx);
        self.status_bar(ctx);
        self.wanted.clear();
        self.jobs.clear();
        egui::CentralPanel::default().show(ctx, |ui| {
            if self.loading {
                ui.centered_and_justified(|ui| {
                    ui.label("Reading image directory…");
                });
            } else if self.entries.is_empty() {
                ui.centered_and_justified(|ui| {
                    ui.label("Open or drop a folder containing PNG, JPEG or WebP images.");
                });
            } else if self.visible.is_empty() {
                ui.centered_and_justified(|ui| {
                    ui.label("No images match the current filters.");
                });
            } else if self.preview {
                self.preview(ui, ctx);
            } else {
                self.grid(ui, ctx);
            }
        });
        self.loader.request(std::mem::take(&mut self.jobs));
        #[cfg(windows)]
        self.explorer_settings(ctx);
        if let Some(paths) = self.pending_drag.take() {
            if let Err(error) = file_transfer::drag_files(&paths) {
                self.message = Some(error);
            }
            self.release_drag = !cfg!(target_os = "macos");
            ctx.stop_dragging();
            ctx.request_repaint();
        }
        if previous_state
            != (
                self.selection.focused,
                self.selection.ids.len(),
                self.preview,
                self.picked_count,
            )
        {
            ctx.request_repaint();
        }
        if self.loading
            || !self.wanted.iter().all(|key| {
                self.cache.contains_key(key)
                    || self.entries.get(key.id).is_some_and(|e| e.error.is_some())
            })
        {
            ctx.request_repaint_after(Duration::from_millis(30));
        }
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, "settings", &self.settings);
    }
    fn auto_save_interval(&self) -> Duration {
        Duration::from_secs(5)
    }
}

/// Consume Ctrl+wheel before egui turns it into application-wide UI zoom.
fn take_thumbnail_scroll(raw: &mut egui::RawInput) -> f32 {
    let mut points = 0.0;
    raw.events.retain(|event| {
        if let egui::Event::MouseWheel {
            unit,
            delta,
            modifiers,
        } = event
            && (modifiers.ctrl || modifiers.command)
        {
            points += delta.y
                * match unit {
                    egui::MouseWheelUnit::Point => 1.0,
                    egui::MouseWheelUnit::Line => 24.0,
                    egui::MouseWheelUnit::Page => 240.0,
                };
            false
        } else {
            true
        }
    });
    points
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pinch_deltas_compose_once_and_leave_scroll_input_intact() {
        let mut events = vec![
            egui::Event::Zoom(1.25),
            egui::Event::Zoom(1.2),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: Vec2::new(0.0, 12.0),
                modifiers: Default::default(),
            },
            egui::Event::Zoom(f32::NAN),
        ];
        assert!((take_pinch_factor(&mut events) - 1.5).abs() < 0.0001);
        assert!(matches!(
            events.as_slice(),
            [egui::Event::MouseWheel { .. }]
        ));
        assert_eq!(take_pinch_factor(&mut events), 1.0);
        events.push(egui::Event::Zoom(0.75));
        assert_eq!(take_pinch_factor(&mut events), 0.75);
    }

    #[test]
    fn ctrl_wheel_resizes_without_zooming_ui_or_consuming_plain_scroll() {
        let wheel = |ctrl, unit, y| egui::Event::MouseWheel {
            unit,
            delta: Vec2::new(0.0, y),
            modifiers: egui::Modifiers {
                ctrl,
                ..Default::default()
            },
        };
        let mut raw = egui::RawInput {
            events: vec![
                wheel(true, egui::MouseWheelUnit::Line, 2.0),
                wheel(true, egui::MouseWheelUnit::Point, 4.0),
                wheel(false, egui::MouseWheelUnit::Line, -1.0),
            ],
            ..Default::default()
        };
        assert_eq!(take_thumbnail_scroll(&mut raw), 52.0);
        assert_eq!(raw.events.len(), 1);
        let ctx = egui::Context::default();
        let _ = ctx.run(raw, |ctx| assert_eq!(ctx.input(|i| i.zoom_delta()), 1.0));
        assert_eq!(ctx.zoom_factor(), 1.0);
    }
}
