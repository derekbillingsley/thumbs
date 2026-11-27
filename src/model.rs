use std::{cmp::Ordering, collections::HashSet, path::PathBuf, time::SystemTime};

#[derive(Clone, Debug)]
pub struct Entry {
    pub path: PathBuf,
    pub name: String,
    pub dimensions: Option<[u32; 2]>,
    pub modified: Option<SystemTime>,
    pub error: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Sort {
    #[default]
    Name,
    Newest,
    Oldest,
}

pub const MIN_THUMBNAIL_HEIGHT: f32 = 150.0;
pub const MAX_THUMBNAIL_HEIGHT: f32 = 1200.0;

#[derive(Default, Debug)]
pub struct Selection {
    pub focused: Option<usize>,
    pub anchor: Option<usize>,
    pub ids: HashSet<usize>,
}

impl Selection {
    pub fn single(&mut self, id: usize) {
        self.ids.clear();
        self.ids.insert(id);
        self.focused = Some(id);
        self.anchor = Some(id);
    }

    pub fn click(&mut self, id: usize, visible: &[usize], ctrl: bool, shift: bool) {
        if shift {
            let anchor = self.anchor.or(self.focused).unwrap_or(id);
            let start = visible.iter().position(|&item| item == anchor);
            let end = visible.iter().position(|&item| item == id);
            if let (Some(start), Some(end)) = (start, end) {
                if !ctrl {
                    self.ids.clear();
                }
                self.ids.extend(&visible[start.min(end)..=start.max(end)]);
                self.anchor = Some(anchor);
            } else {
                self.single(id);
            }
        } else if ctrl {
            if !self.ids.remove(&id) {
                self.ids.insert(id);
            }
            self.anchor = Some(id);
        } else {
            self.single(id);
        }
        self.focused = Some(id);
    }

    /// Right-click and drag preserve an existing group when targeting a member.
    pub fn target(&mut self, id: usize) {
        if self.ids.contains(&id) {
            self.focused = Some(id);
        } else {
            self.single(id);
        }
    }

    pub fn reconcile(&mut self, old: &[usize], new: &[usize]) {
        let available: HashSet<_> = new.iter().copied().collect();
        self.ids.retain(|id| available.contains(id));
        self.focused = reconcile_selection(self.focused, old, new);
        if self.ids.is_empty()
            && let Some(id) = self.focused
        {
            self.ids.insert(id);
        }
        if !self.anchor.is_some_and(|id| available.contains(&id)) {
            self.anchor = self.focused;
        }
    }

    pub fn remove(&mut self, removed: usize, visible: &[usize]) {
        self.focused = selection_after_deletion(self.focused, visible, removed);
        self.ids = self
            .ids
            .iter()
            .copied()
            .filter(|&id| id != removed)
            .map(|id| if id > removed { id - 1 } else { id })
            .collect();
        self.anchor = self
            .anchor
            .filter(|&id| id != removed)
            .map(|id| if id > removed { id - 1 } else { id })
            .or(self.focused);
        if self.ids.is_empty()
            && let Some(id) = self.focused
        {
            self.ids.insert(id);
        }
    }
}

pub fn thumbnail_height_after_scroll(height: f32, points: f32) -> f32 {
    (height * (points * 0.002).exp()).clamp(MIN_THUMBNAIL_HEIGHT, MAX_THUMBNAIL_HEIGHT)
}

/// Return the selected index after Vec::remove, keeping the next visible image
/// when the selected file was removed. Visible order may differ from storage order.
pub fn selection_after_deletion(
    selected: Option<usize>,
    visible: &[usize],
    removed: usize,
) -> Option<usize> {
    let remaining: Vec<_> = visible
        .iter()
        .copied()
        .filter(|&id| id != removed)
        .collect();
    reconcile_selection(selected, visible, &remaining)
        .map(|id| if id > removed { id - 1 } else { id })
}

/// Compare digit runs as integers without parsing them (including arbitrarily long runs).
/// Compare stems before extensions: 1.png < 1.1.png < 2.png.
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let a_lower = a.to_lowercase();
    let b_lower = b.to_lowercase();
    let (a_stem, a_ext) = a_lower.rsplit_once('.').unwrap_or((&a_lower, ""));
    let (b_stem, b_ext) = b_lower.rsplit_once('.').unwrap_or((&b_lower, ""));
    natural_part_cmp(a_stem, b_stem)
        .then_with(|| natural_part_cmp(a_ext, b_ext))
        .then_with(|| a.cmp(b))
}

fn natural_part_cmp(a: &str, b: &str) -> Ordering {
    let (a_bytes, b_bytes) = (a.as_bytes(), b.as_bytes());
    let (mut i, mut j) = (0, 0);
    while i < a_bytes.len() && j < b_bytes.len() {
        if a_bytes[i].is_ascii_digit() && b_bytes[j].is_ascii_digit() {
            let (start_i, start_j) = (i, j);
            while i < a_bytes.len() && a_bytes[i].is_ascii_digit() {
                i += 1;
            }
            while j < b_bytes.len() && b_bytes[j].is_ascii_digit() {
                j += 1;
            }
            let aa = a[start_i..i].trim_start_matches('0');
            let bb = b[start_j..j].trim_start_matches('0');
            let order = aa.len().cmp(&bb.len()).then_with(|| aa.cmp(bb));
            if order != Ordering::Equal {
                return order;
            }
        } else {
            let order = a_bytes[i].cmp(&b_bytes[j]);
            if order != Ordering::Equal {
                return order;
            }
            i += 1;
            j += 1;
        }
    }
    (a_bytes.len() - i).cmp(&(b_bytes.len() - j))
}

pub fn visible_entries(
    entries: &[Entry],
    filter: &str,
    picked_only: bool,
    picks: &HashSet<String>,
    sort: Sort,
) -> Vec<usize> {
    let filter = filter.to_lowercase();
    let mut result: Vec<_> = entries
        .iter()
        .enumerate()
        .filter(|(_, e)| {
            e.name.to_lowercase().contains(&filter) && (!picked_only || picks.contains(&e.name))
        })
        .map(|(i, _)| i)
        .collect();
    result.sort_by(|&a, &b| {
        let name = || natural_cmp(&entries[a].name, &entries[b].name);
        match sort {
            Sort::Name => name(),
            Sort::Newest => entries[b]
                .modified
                .cmp(&entries[a].modified)
                .then_with(name),
            Sort::Oldest => entries[a]
                .modified
                .cmp(&entries[b].modified)
                .then_with(name),
        }
    });
    result
}

/// Keep selection by identity; if removed, select its former position (or the last item).
pub fn reconcile_selection(selected: Option<usize>, old: &[usize], new: &[usize]) -> Option<usize> {
    if selected.is_some_and(|id| new.contains(&id)) {
        return selected;
    }
    let position = selected
        .and_then(|id| old.iter().position(|&i| i == id))
        .unwrap_or(0);
    new.get(position.min(new.len().saturating_sub(1))).copied()
}

#[derive(Clone, Debug)]
pub struct Tile {
    pub id: usize,
    pub x: f32,
    pub width: f32,
}

pub fn layout_rows(
    entries: &[Entry],
    visible: &[usize],
    width: f32,
    height: f32,
) -> Vec<Vec<Tile>> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut x = 0.0;
    for &id in visible {
        let [w, h] = entries[id].dimensions.unwrap_or([9, 16]);
        let tile_width = (height * w as f32 / h.max(1) as f32 + 16.0)
            .max(112.0)
            .min(width.max(1.0));
        if !row.is_empty() && x + tile_width > width {
            rows.push(std::mem::take(&mut row));
            x = 0.0;
        }
        row.push(Tile {
            id,
            x,
            width: tile_width,
        });
        x += tile_width + 12.0;
    }
    if !row.is_empty() {
        rows.push(row);
    }
    rows
}

pub fn spatial_neighbor(rows: &[Vec<Tile>], selected: usize, dx: i32, dy: i32) -> Option<usize> {
    let (r, c) = rows
        .iter()
        .enumerate()
        .find_map(|(r, row)| row.iter().position(|t| t.id == selected).map(|c| (r, c)))?;
    if dx != 0 {
        let next = c as i32 + dx;
        return (next >= 0)
            .then(|| rows[r].get(next as usize).map(|t| t.id))
            .flatten();
    }
    let next = r as i32 + dy;
    if next < 0 {
        return None;
    }
    let center = rows[r][c].x + rows[r][c].width / 2.0;
    rows.get(next as usize)?
        .iter()
        .min_by(|a, b| {
            (a.x + a.width / 2.0 - center)
                .abs()
                .total_cmp(&(b.x + b.width / 2.0 - center).abs())
        })
        .map(|t| t.id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn range_toggle_and_context_target_follow_visible_order() {
        let mut selection = Selection::default();
        let visible = [7, 3, 1, 5, 9];
        selection.click(3, &visible, false, false);
        selection.click(5, &visible, false, true);
        assert_eq!(selection.ids, HashSet::from([3, 1, 5]));
        selection.click(1, &visible, true, false);
        selection.target(3);
        assert_eq!(selection.ids, HashSet::from([3, 5]));
        selection.reconcile(&visible, &[5, 9]);
        assert_eq!(selection.ids, HashSet::from([5]));
        selection.target(9);
        assert_eq!(selection.ids, HashSet::from([9]));
    }

    #[test]
    fn wheel_height_clamps_and_reverses_smoothly() {
        let larger = thumbnail_height_after_scroll(420.0, 48.0);
        assert!(larger > 420.0);
        assert!((thumbnail_height_after_scroll(larger, -48.0) - 420.0).abs() < 0.01);
        assert_eq!(thumbnail_height_after_scroll(1190.0, 1000.0), 1200.0);
        assert_eq!(thumbnail_height_after_scroll(160.0, -1000.0), 150.0);
        assert_eq!(thumbnail_height_after_scroll(420.0, 0.0), 420.0);
    }

    #[test]
    fn deleting_selected_file_uses_filtered_order_and_remaps_indices() {
        // Display order is independent of the indices in the entry vector.
        assert_eq!(selection_after_deletion(Some(3), &[4, 3, 1], 3), Some(1));
        assert_eq!(selection_after_deletion(Some(1), &[4, 3, 1], 1), Some(2));
        assert_eq!(selection_after_deletion(Some(4), &[4, 3, 1], 3), Some(3));
        assert_eq!(selection_after_deletion(Some(2), &[2], 2), None);
    }
    fn entries(names: &[&str]) -> Vec<Entry> {
        names
            .iter()
            .map(|s| Entry {
                path: s.into(),
                name: s.to_string(),
                dimensions: Some([1080, 2400]),
                modified: None,
                error: None,
            })
            .collect()
    }
    #[test]
    fn natural_filename_order() {
        let mut names = vec!["10.png", "3.1.png", "1.1.png", "2.png", "1.png", "3.png"];
        names.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(
            names,
            ["1.png", "1.1.png", "2.png", "3.png", "3.1.png", "10.png"]
        );
        assert_eq!(
            natural_cmp("x9.png", "x10000000000000000000000.png"),
            Ordering::Less
        );
        assert_eq!(natural_cmp("A2.PNG", "a10.png"), Ordering::Less);
        assert_eq!(natural_cmp("2.png", "a.png"), Ordering::Less);
    }
    #[test]
    fn filter_and_picks_intersect() {
        let items = entries(&["Login10.png", "Other.png", "login2.png"]);
        let picks = HashSet::from(["Login10.png".into(), "Other.png".into()]);
        assert_eq!(
            visible_entries(&items, "LOGIN", false, &picks, Sort::Name),
            [2, 0]
        );
        assert_eq!(
            visible_entries(&items, "LOGIN", true, &picks, Sort::Name),
            [0]
        );
    }
    #[test]
    fn selection_survives_sort_and_falls_back_after_unpick() {
        assert_eq!(reconcile_selection(Some(2), &[0, 1, 2], &[2, 0]), Some(2));
        assert_eq!(reconcile_selection(Some(1), &[0, 1, 2], &[0, 2]), Some(2));
        assert_eq!(reconcile_selection(Some(2), &[0, 1, 2], &[0]), Some(0));
        assert_eq!(reconcile_selection(Some(0), &[0], &[]), None);
    }
    #[test]
    fn spatial_navigation_uses_nearest_center() {
        let items = entries(&["1", "2", "3", "4", "5"]);
        let rows = layout_rows(&items, &[0, 1, 2, 3, 4], 340.0, 300.0);
        assert_eq!(rows.len(), 3);
        assert_eq!(spatial_neighbor(&rows, 1, 0, 1), Some(3));
        assert_eq!(spatial_neighbor(&rows, 3, 0, 1), Some(4));
        assert_eq!(spatial_neighbor(&rows, 0, -1, 0), None);
    }
    #[test]
    fn modification_sort_has_natural_tiebreaker() {
        let mut items = entries(&["10.png", "2.png", "3.png"]);
        items[2].modified = Some(SystemTime::UNIX_EPOCH);
        assert_eq!(
            visible_entries(&items, "", false, &HashSet::new(), Sort::Newest),
            [2, 1, 0]
        );
    }

    #[test]
    fn natural_order_is_total_with_zero_padding_and_unicode() {
        let names = [
            "a1",
            "a0001",
            "a0001a",
            "a1b",
            "a01b",
            "A1b",
            "0.png",
            "00.png",
            "1.png",
            "1.1.png",
            "10.png",
            "é2.png",
            "é10.png",
            "截图2.png",
            "截图10.png",
        ];
        assert_eq!(natural_cmp("a0001", "a1b"), Ordering::Less);
        for a in names {
            for b in names {
                assert_eq!(natural_cmp(a, b), natural_cmp(b, a).reverse());
                for c in names {
                    if natural_cmp(a, b) != Ordering::Greater
                        && natural_cmp(b, c) != Ordering::Greater
                    {
                        assert_ne!(natural_cmp(a, c), Ordering::Greater, "{a}, {b}, {c}");
                    }
                }
            }
        }
    }

    #[test]
    fn layout_reflows_and_preserves_variable_tile_widths() {
        let mut items = entries(&["portrait", "landscape", "portrait2"]);
        items[1].dimensions = Some([1920, 1080]);
        let wide = layout_rows(&items, &[0, 1, 2], 1200.0, 300.0);
        assert_eq!(wide.len(), 1);
        assert!(wide[0][0].width < wide[0][1].width);
        let narrow = layout_rows(&items, &[0, 1, 2], 300.0, 300.0);
        assert_eq!(narrow.len(), 3);
        assert_eq!(narrow[1][0].width, 300.0);
        assert_eq!(spatial_neighbor(&narrow, 2, 0, 1), None);
    }
}
