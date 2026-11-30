# Screenshot Browser

A native, vibe-coded Rust/egui desktop app for visually comparing screenshot folders on Windows and macOS. Portrait tiles follow their image's aspect ratio at a common, adjustable height.

I used this app as a simple way of navigating a lot of ios/android screenshots for an appstore submission and found the windows explorer thumbnail view unhelpful.

## Build installers

Run each script on its matching platform with the Rust build prerequisites listed below. Both write versioned packages to `target/packages/`.

**Windows** — Install the .NET SDK and WiX 5 on the build machine, then run the packaging script from PowerShell.

```powershell
dotnet tool install --global wix --version 5.0.2  # Once
powershell -NoProfile -ExecutionPolicy Bypass -File .\package-windows.ps1
```

Double-click the resulting MSI to install **Thumbs** in Program Files and add a Start menu shortcut for all users. Installation requires administrator approval. Uninstall through **Settings → Apps → Installed apps**. The MSI is unsigned. The existing `build.bat` remains the shortcut for copying the executable to `C:\tools`.

**macOS** — Run the following from the project directory.

```sh
sh ./package-macos.sh
```

Open the resulting DMG, drag **Thumbs.app** onto the **Applications** shortcut, then eject the disk image. The script targets the build Mac's architecture and accepts the same `MACOS_TARGET` override as the bundle build. The app uses the existing ad hoc signature for local use. Gatekeeper may block downloaded copies until you approve them. Public distribution requires Developer ID signing and notarization.

## Build and run on macOS

Install stable Rust and the Xcode Command Line Tools (`xcode-select --install`). From the project directory, run:

```sh
sh build-macos.sh
```

The script builds for the Mac's native architecture and prints the location of **Thumbs.app**. Move the bundle into Applications and launch it. For a development build, `cargo run --release -- "$HOME/Pictures/Screenshots"` opens a folder directly. Finder Services require the app bundle. For an Intel build from an Apple Silicon Mac, install the Rust target with `rustup target add x86_64-apple-darwin` and run `MACOS_TARGET=x86_64-apple-darwin sh build-macos.sh`. The bundle uses an ad hoc signature for local use. Public distribution requires a separate signing and notarization process for a Developer ID release.

- **Open in Thumbs** is a Finder service for a selected folder. Look under **Finder → Services** or the folder's contextual Services menu. Enable or disable it in **System Settings → Keyboard → Keyboard Shortcuts → Services**. Dropping a folder onto the running viewer also opens it.
- Use **Command-click** to toggle a thumbnail, **Shift-click** for a range, and **Command+A** to select all visible images. Spread two fingers on the trackpad to enlarge thumbnails, or pinch them together to shrink them. In preview the same gesture zooms around the pointer. **Command+wheel** also adjusts thumbnail height.
- **Command+C** or **Copy** puts the selected files on the pasteboard. Use **Command+V** in Finder, or drag the selected group straight to a Finder folder to copy it.
- **Move to Trash** sends the selection to macOS Trash. Picks are saved under `~/Library/Application Support/ScreenshotBrowser/picks/`.

The macOS workflow tests Rust, checks the native pasteboard and Trash using disposable files, builds the bundle, and archives it as a ZIP. For an interactive check, open a folder from Finder Services, copy and drag two selected screenshots into another folder, cancel a drag with Escape, and verify that selection still works afterward.

## Build and run on Windows

Install stable Rust with the MSVC toolchain and Visual Studio Build Tools with **Desktop development with C++** (including the Windows SDK). The first build needs access to crates.io.

From this directory in PowerShell:

```powershell
cargo run --release
# Or open a folder immediately:
cargo run --release -- "C:\Users\you\Pictures\Screenshots"
```

To build an executable:

```powershell
cargo build --release
.\target\release\thumbnail-viewer.exe "C:\Users\you\Pictures\Screenshots"
```

To build and install it as `C:\tools\thumbs.exe`, run:

```powershell
.\build.bat
```

The script creates `C:\tools` if needed and replaces `thumbs.exe` only after a successful release build. Close any running copy before installing an update. Build or copy failures return a nonzero exit code.

For Explorer integration, open **Settings → File Explorer → Enable** in the copy of Thumbs you want Explorer to launch. Right-click a folder or the blank background inside it, then choose **Open in Thumbs**. On Windows 11, look under **Show more options**. The entry is registered for your Windows account. Use **Remove** to undo it, or **Update** from the new executable location if you move Thumbs.

The release build runs without a console window. You can also drag a folder onto the app window or use **Open folder**. Browsing is nonrecursive: only images directly inside the chosen folder are shown. Supported extensions are `.png`, `.jpg`, `.jpeg`, and `.webp`, case-insensitively. Other extensions are omitted; damaged or unsupported contents within these files appear as error tiles.

## Browsing and review

- Adjust **Thumbnail height** from 150 to 1,200 logical pixels. Each tile follows its image's aspect ratio. Wide images shrink to fit the window; images are never cropped or stretched.
- Filter by a case-insensitive filename substring. Sort naturally by name, or by modification time in either direction. For example: `1.png`, `1.1.png`, `2.png`, `3.png`, `3.1.png`, `10.png`.
- Click an image to select it. Ctrl-click toggles individual images, Shift-click selects a range, and Ctrl+A selects all visible images. Left/Right moves within a row and Up/Down chooses the closest image in the adjacent row. The bottom bar shows the focused filename, dimensions, counts, and size slider on one line. Ctrl+wheel adjusts thumbnail size in the grid.
- Right-click the selection and choose **Copy**, or press Ctrl+C. Paste into a destination folder in Windows Explorer with Ctrl+V. You can also drag a thumbnail or the selected group into Explorer to copy the files.
- Right-click and choose **Delete** to send the selected images to the Windows Recycle Bin.
- Double-click or press Enter for a fitted preview. Left/Right browses the current sorted and filtered list. Escape returns to the grid.
- In preview, the wheel zooms around the pointer and dragging pans. **Fit** or double-click resets the view. **100%** maps each source pixel to one physical display pixel, including on high-DPI monitors.
- Space toggles the selected image's **PICKED** badge. Enable **Picked only** to review picks. **Copy picked names** copies all picked filenames from this directory, one per line, in natural order, regardless of the current text filter.
- **Refresh** rescans files and discards old thumbnails. It preserves the selected filename where possible. Unpicking under **Picked only** selects the next remaining item, or the previous item at the end.
- Long filenames wrap to two lines with an ellipsis; hover for the full filename, dimensions, and any decoding error.

Keyboard shortcuts defer to focused text fields and toolbar controls. Click an image to return keyboard control to the grid. Picks are associated with exact filenames; renaming a file does not transfer its pick.

## Saved state

The last directory, thumbnail height, sorting, window size, and window position are restored between launches. eframe saves settings periodically and on normal exit. Picks are saved after each toggle on a dedicated writer thread, which drains outstanding saves on normal exit.

Picks live under `%LOCALAPPDATA%\ScreenshotBrowser\picks\`, with a JSON file for each canonical source directory. eframe keeps window and application preferences in its own local application data folder. No image is edited, and no app files are written into the source directory. Picks for temporarily missing files are retained, but do not count toward the current folder's displayed picked count or clipboard list. A failed save is reported in the toolbar.

## Loading and memory

- Directory scanning and image header reads run in the background. Up to three image workers decode, resize with Lanczos3, and convert pixels off the UI thread.
- The grid computes rows once per layout change and paints only tiles intersecting the viewport. Requests are limited to visible images; newly visible work replaces obsolete queued work.
- Thumbnail resolution uses display size and DPI, rounded up in 128-pixel steps. Existing textures remain visible while sharper ones load. Source images are not upsampled by workers.
- Texture storage is bounded by 256 MiB of pixel data and 256 entries, with least-recently-used eviction preferring offscreen entries. The results channel holds at most three decoded images. Driver allocations and temporary decoder memory are additional to the texture budget.
- Textures are limited to 4,096 pixels per side or the GPU's smaller limit. Preview loads only on demand. For unusually large images, **100%** still uses source-pixel geometry but the preview texture is downsampled; the preview labels this limit.
- Each decoder has a 256 MiB allocation limit and 32,768-pixel dimension limits. Images that exceed decoder limits produce useful error tiles. These limits keep pathological files from exhausting memory; they are not a total process-memory guarantee.
- Generation IDs reject obsolete scan and decode results after folder changes or refresh. A decode already running may finish, but its obsolete result is discarded.

## Checks

```powershell
cargo fmt --all -- --check
cargo check --all-targets
cargo test
cargo clippy --all-targets -- -D warnings
```

The browsing model has no external dependencies. Its focused tests can also run without downloading the GUI dependencies:

```powershell
New-Item -ItemType Directory -Force artifacts | Out-Null
rustc --edition=2024 --test src/model.rs -o artifacts/model-tests.exe
.\artifacts\model-tests.exe
```

Tests cover natural sorting, ordering consistency with zero padding and Unicode, filename/pick filter intersection, selection preservation and fallback, modification-time sorting, spatial navigation, and variable-width grid reflow.

For a GUI smoke test, open a folder containing portrait PNGs, a landscape JPEG, a WebP, and a deliberately damaged `.png`. Check both slider extremes, window resizing, keyboard navigation across row boundaries, a filter that removes the selected image, unpicking the final picked item, preview zoom/pan, folder switching during loading, refresh after replacing a file, and persistence after closing and reopening. Check high-DPI rendering on the intended monitor.


## Source layout

- `src/app.rs`: toolbar, virtualized grid, preview, selection integration, texture cache.
- `src/model.rs`: natural sorting, filtering, selection reconciliation, layout and navigation tests.
- `src/loader.rs`: asynchronous scans, visible-first worker queue, bounded decode results.
- `src/persistence.rs`: directory-specific picks and background writes.
- `src/main.rs`: native Windows application startup and command-line folder argument.
