use crate::geometry::{
    aligned_size_for, center_of, clamp, comparison_geometry, multi_pane_geometry, pan_by,
    scale_for, zoom_at, ComparisonGeometry, MultiComparisonGeometry,
};
use crate::model::{
    default_label_from_name, sanitize_text, AlignmentChoice, AlignmentMode, CompareMode,
    ComparisonConfig, ComparisonMetadata, ImageEntry, ImageMetadata, Point, Size, View, MAX_IMAGES,
    MAX_LABEL_CHARS, MAX_SIDE_PANES, MAX_ZOOM, MIN_SIDE_PANES, MIN_ZOOM,
};
use std::collections::HashSet;

/// Display entry for the `Comparison details` modal, pairing a loaded image's index in
/// `ComparisonState::images` with its active comparison slot (`0` = `A` .. `9` = `J`), if any.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DetailsDisplayEntry {
    /// Index of the image in `ComparisonState::images` (`Manage Images` order).
    pub image_index: usize,
    /// Active comparison slot index (`0` = `A` .. `9` = `J`), or `None` for loaded images not
    /// currently displayed in an active pane.
    pub active_slot: Option<usize>,
}

pub fn image_pair(images: &[ImageEntry], selected: [usize; 2]) -> Option<[String; 2]> {
    let a = images.get(selected[0])?;
    let b = images.get(selected[1])?;
    if a.id == b.id {
        return None;
    }
    if a.id < b.id {
        Some([a.id.clone(), b.id.clone()])
    } else {
        Some([b.id.clone(), a.id.clone()])
    }
}

fn sorted_id_pair(a: &ImageEntry, b: &ImageEntry) -> Option<[String; 2]> {
    if a.id == b.id {
        return None;
    }
    if a.id < b.id {
        Some([a.id.clone(), b.id.clone()])
    } else {
        Some([b.id.clone(), a.id.clone()])
    }
}

fn next_unused_image_index(image_count: usize, used: &[usize]) -> usize {
    (0..image_count)
        .find(|idx| !used.contains(idx))
        .unwrap_or(0)
}

/// Ensures every `ImageEntry` in `images` has a strictly unique, non-empty ID and advances
/// the global ID generator past all existing `"img-<N>"` values so future loads can never collide.
pub fn deduplicate_image_ids(images: &mut [ImageEntry]) {
    let mut reserved: HashSet<String> = HashSet::with_capacity(images.len());
    for entry in images.iter() {
        if !entry.id.trim().is_empty() {
            crate::loader::advance_image_id_past(&entry.id);
            reserved.insert(entry.id.clone());
        }
    }
    let mut seen: HashSet<String> = HashSet::with_capacity(images.len());
    for entry in images.iter_mut() {
        if entry.id.trim().is_empty() || !seen.insert(entry.id.clone()) {
            let fresh =
                crate::loader::generate_unique_image_id(reserved.iter().map(String::as_str));
            reserved.insert(fresh.clone());
            seen.insert(fresh.clone());
            entry.id = fresh;
        }
    }
}

fn ensure_unique_added_ids(existing: &[ImageEntry], added: &mut [ImageEntry]) {
    let mut reserved: HashSet<String> = HashSet::with_capacity(existing.len() + added.len());
    let mut seen: HashSet<String> = HashSet::with_capacity(existing.len() + added.len());
    for entry in existing {
        if !entry.id.trim().is_empty() {
            crate::loader::advance_image_id_past(&entry.id);
            reserved.insert(entry.id.clone());
            seen.insert(entry.id.clone());
        }
    }
    for entry in added.iter() {
        if !entry.id.trim().is_empty() {
            crate::loader::advance_image_id_past(&entry.id);
            reserved.insert(entry.id.clone());
        }
    }
    for entry in added.iter_mut() {
        if entry.id.trim().is_empty() || !seen.insert(entry.id.clone()) {
            let fresh =
                crate::loader::generate_unique_image_id(reserved.iter().map(String::as_str));
            reserved.insert(fresh.clone());
            seen.insert(fresh.clone());
            entry.id = fresh;
        }
    }
}

/// Remaps saved slot indices onto the surviving `new_images` list by matching image IDs
/// (for example when a restored session has missing files on disk), then normalizes all slots.
pub fn remap_config_slots_by_ids(
    config: &mut ComparisonConfig,
    old_images: &[ImageEntry],
    new_images: &[ImageEntry],
) {
    if new_images.len() < 2 {
        normalize_side_slots(config, new_images.len());
        return;
    }
    let target_panes = config
        .side_panes
        .clamp(MIN_SIDE_PANES, new_images.len().min(MAX_SIDE_PANES));
    let mut old_indices = Vec::with_capacity(MIN_SIDE_PANES + config.extra_selected.len());
    old_indices.push(config.selected[0]);
    old_indices.push(config.selected[1]);
    old_indices.extend(config.extra_selected.iter().copied());

    let mut used: Vec<usize> = Vec::with_capacity(target_panes);
    let mut resolved: Vec<Option<usize>> = Vec::with_capacity(target_panes);
    for s in 0..target_panes {
        let mapped = old_indices
            .get(s)
            .and_then(|&old_idx| old_images.get(old_idx))
            .and_then(|old_entry| new_images.iter().position(|e| e.id == old_entry.id))
            .filter(|idx| !used.contains(idx));
        if let Some(idx) = mapped {
            used.push(idx);
        }
        resolved.push(mapped);
    }
    for slot_opt in &mut resolved {
        if slot_opt.is_none() {
            let fill = next_unused_image_index(new_images.len(), &used);
            *slot_opt = Some(fill);
            used.push(fill);
        }
    }
    let final_slots: Vec<usize> = resolved.into_iter().map(|v| v.unwrap_or(0)).collect();
    config.side_panes = target_panes;
    config.selected = [final_slots[0], final_slots[1]];
    config.extra_selected = final_slots[MIN_SIDE_PANES..].to_vec();
    normalize_side_slots(config, new_images.len());
}

/// Validates and clamps `config.selected`, `config.side_panes`, and `config.extra_selected`
/// against `image_count` so restored or mutated configs are always internally consistent and
/// every active pane displays a distinct loaded image.
pub fn normalize_side_slots(config: &mut ComparisonConfig, image_count: usize) {
    if image_count == 0 {
        config.selected = [0, 1];
        config.side_panes = MIN_SIDE_PANES;
        config.extra_selected.clear();
        return;
    }
    if image_count == 1 {
        config.selected = [0, 0];
        config.side_panes = MIN_SIDE_PANES;
        config.extra_selected.clear();
        return;
    }

    let max_panes = image_count.min(MAX_SIDE_PANES);
    config.side_panes = config.side_panes.clamp(MIN_SIDE_PANES, max_panes);

    let mut used = Vec::with_capacity(config.side_panes);
    let a = if config.selected[0] < image_count {
        config.selected[0]
    } else {
        0
    };
    used.push(a);

    let b = if config.selected[1] < image_count && !used.contains(&config.selected[1]) {
        config.selected[1]
    } else {
        next_unused_image_index(image_count, &used)
    };
    used.push(b);
    config.selected = [a, b];

    let needed_extra = config.side_panes.saturating_sub(MIN_SIDE_PANES);
    let mut normalized_extra = Vec::with_capacity(needed_extra);

    for &idx in config.extra_selected.iter().take(needed_extra) {
        let valid = if idx < image_count && !used.contains(&idx) {
            idx
        } else {
            next_unused_image_index(image_count, &used)
        };
        normalized_extra.push(valid);
        used.push(valid);
    }

    while normalized_extra.len() < needed_extra {
        let next = next_unused_image_index(image_count, &used);
        normalized_extra.push(next);
        used.push(next);
    }

    config.extra_selected = normalized_extra;
}

fn is_centered_on(view: View, bounds: Size) -> bool {
    let center = center_of(bounds);
    (center.x - view.center.x).abs() <= 1e-6 && (center.y - view.center.y).abs() <= 1e-6
}

pub fn choice_for<'a>(
    choices: &'a [AlignmentChoice],
    pair: Option<&[String; 2]>,
) -> Option<&'a AlignmentChoice> {
    let pair = pair?;
    choices
        .iter()
        .find(|entry| &entry.pair == pair)
        .or_else(|| choices.last())
}

pub fn retain_choices(choices: &[AlignmentChoice], images: &[ImageEntry]) -> Vec<AlignmentChoice> {
    if images.is_empty() || choices.is_empty() {
        return Vec::new();
    }
    let retained: Vec<AlignmentChoice> = choices
        .iter()
        .filter(|entry| {
            entry
                .pair
                .iter()
                .all(|id| images.iter().any(|img| &img.id == id))
        })
        .cloned()
        .collect();
    if retained.is_empty() {
        choices.last().cloned().into_iter().collect()
    } else {
        retained
    }
}

fn preserve_view_for_anchor_change(
    view: View,
    old_a: Size,
    new_a: Size,
    mode: AlignmentMode,
    reversed: bool,
) -> View {
    if old_a.width <= 0.0
        || old_a.height <= 0.0
        || new_a.width <= 0.0
        || new_a.height <= 0.0
        || ((old_a.width - new_a.width).abs() <= f64::EPSILON
            && (old_a.height - new_a.height).abs() <= f64::EPSILON)
    {
        return view;
    }

    // In Original Size, both images share the same source-pixel scale (relative_scale = 1.0),
    // so swapping A <-> B keeps both images at their exact same on-screen visual size and origin.
    if reversed && mode == AlignmentMode::Original {
        return view;
    }

    let (zoom_ratio, center_scale_x, center_scale_y) = match mode {
        AlignmentMode::Width => {
            let ratio = old_a.width / new_a.width;
            let inv = new_a.width / old_a.width;
            (ratio, inv, inv)
        }
        AlignmentMode::Height => {
            let ratio = old_a.height / new_a.height;
            let inv = new_a.height / old_a.height;
            (ratio, inv, inv)
        }
        AlignmentMode::Original => (
            old_a.width / new_a.width,
            new_a.width / old_a.width,
            new_a.height / old_a.height,
        ),
    };

    View {
        zoom: view.zoom.map(|z| clamp(z * zoom_ratio, MIN_ZOOM, MAX_ZOOM)),
        center: Point::new(
            view.center.x * center_scale_x,
            view.center.y * center_scale_y,
        ),
    }
}

fn select_images_from_anchor(
    config: &ComparisonConfig,
    images: &[ImageEntry],
    selected: [usize; 2],
    choices: &[AlignmentChoice],
    center_fit: bool,
    swap: bool,
    old_a_size: Option<Size>,
) -> ComparisonConfig {
    let Some(a) = images.get(selected[0]) else {
        return ComparisonConfig {
            selected,
            ..config.clone()
        };
    };
    let Some(b) = images
        .get(selected[1])
        .filter(|_| selected[0] != selected[1])
    else {
        let next_view = if config.view.zoom.is_none() {
            if center_fit {
                View {
                    zoom: None,
                    center: center_of(a.size()),
                }
            } else {
                config.view
            }
        } else if let Some(old_a) = old_a_size {
            preserve_view_for_anchor_change(
                config.view,
                old_a,
                a.size(),
                AlignmentMode::Original,
                false,
            )
        } else {
            config.view
        };
        return ComparisonConfig {
            selected,
            view: next_view,
            ..config.clone()
        };
    };
    let pair = image_pair(images, selected);
    let mode = choice_for(choices, pair.as_ref())
        .or_else(|| choices.last())
        .map(|c| c.mode)
        .unwrap_or(AlignmentMode::Original);
    let geom = comparison_geometry(a.size(), b.size(), mode);
    let reversed = swap && config.selected[0] == selected[1] && config.selected[1] == selected[0];

    let next_view = if config.view.zoom.is_some() {
        if let Some(old_a) = old_a_size {
            preserve_view_for_anchor_change(config.view, old_a, a.size(), mode, reversed)
        } else {
            config.view
        }
    } else if reversed {
        if let Some(old_a) = old_a_size {
            preserve_view_for_anchor_change(config.view, old_a, a.size(), mode, true)
        } else {
            config.view
        }
    } else if center_fit || mode != AlignmentMode::Original {
        View {
            zoom: None,
            center: center_of(geom.bounds),
        }
    } else if let Some(old_a) = old_a_size {
        preserve_view_for_anchor_change(config.view, old_a, a.size(), mode, false)
    } else {
        config.view
    };

    ComparisonConfig {
        selected,
        view: next_view,
        ..config.clone()
    }
}

pub fn select_images(
    config: &ComparisonConfig,
    images: &[ImageEntry],
    selected: [usize; 2],
    choices: &[AlignmentChoice],
    center_fit: bool,
    swap: bool,
) -> ComparisonConfig {
    let old_a_size = images.get(config.selected[0]).map(ImageEntry::size);
    select_images_from_anchor(
        config, images, selected, choices, center_fit, swap, old_a_size,
    )
}

pub fn change_alignment(
    config: &ComparisonConfig,
    a: &ImageEntry,
    b: &ImageEntry,
    from: AlignmentMode,
    to: AlignmentMode,
) -> ComparisonConfig {
    if from == to || config.view.zoom.is_some() {
        return config.clone();
    }
    let old_center = center_of(comparison_geometry(a.size(), b.size(), from).bounds);
    if (old_center.x - config.view.center.x).abs() > 1e-6
        || (old_center.y - config.view.center.y).abs() > 1e-6
    {
        return config.clone();
    }
    ComparisonConfig {
        view: View {
            zoom: None,
            center: center_of(comparison_geometry(a.size(), b.size(), to).bounds),
        },
        ..config.clone()
    }
}

#[derive(Debug, Clone, Default)]
pub struct ComparisonState {
    pub images: Vec<ImageEntry>,
    pub config: ComparisonConfig,
    pub metadata: ComparisonMetadata,
    pub alignment_choices: Vec<AlignmentChoice>,
    pub dirty_session: bool,
}

impl ComparisonState {
    /// Returns `true` when at least one image is loaded and the stage can be displayed.
    pub fn has_images(&self) -> bool {
        !self.images.is_empty()
    }

    /// Returns `true` when at least two images are loaded and comparison controls are active.
    pub fn can_compare(&self) -> bool {
        self.images.len() >= 2
    }

    /// Returns `true` when the Side-by-Side pane-count selector should be visible (3+ images in Side mode).
    pub fn can_select_side_panes(&self) -> bool {
        self.config.mode == CompareMode::Side && self.images.len() >= 3
    }

    /// Returns the maximum selectable Side-by-Side pane count for the currently loaded images.
    pub fn max_side_panes(&self) -> usize {
        self.images.len().clamp(MIN_SIDE_PANES, MAX_SIDE_PANES)
    }

    /// Returns the number of panes actively displayed on the stage (`0`, `1`, `2`, or `2..=10`).
    pub fn active_pane_count(&self) -> usize {
        if self.images.is_empty() {
            0
        } else if self.images.len() == 1 {
            1
        } else if self.config.mode == CompareMode::Side {
            self.config
                .side_panes
                .clamp(MIN_SIDE_PANES, self.images.len().min(MAX_SIDE_PANES))
        } else {
            MIN_SIDE_PANES
        }
    }

    /// Returns `true` when displaying 3..=10 simultaneous panes in Side-by-Side mode.
    pub fn is_multi_pane_side(&self) -> bool {
        self.config.mode == CompareMode::Side && self.active_pane_count() >= 3
    }

    /// Returns the ordered list of loaded image indices assigned to each active pane (`A`..`J`).
    /// Every active pane is guaranteed to reference a distinct loaded image whenever 2+ images exist.
    pub fn active_slots(&self) -> Vec<usize> {
        let count = self.active_pane_count();
        if count == 0 {
            return Vec::new();
        }
        if count == 1 {
            return vec![self.config.selected[0].min(self.images.len() - 1)];
        }
        let len = self.images.len();
        let mut slots = Vec::with_capacity(count);
        let a = self.config.selected[0].min(len - 1);
        slots.push(a);
        let b = if self.config.selected[1] < len && !slots.contains(&self.config.selected[1]) {
            self.config.selected[1]
        } else {
            next_unused_image_index(len, &slots)
        };
        slots.push(b);
        for s in MIN_SIDE_PANES..count {
            let idx = self
                .config
                .extra_selected
                .get(s - MIN_SIDE_PANES)
                .copied()
                .filter(|&i| i < len && !slots.contains(&i))
                .unwrap_or_else(|| next_unused_image_index(len, &slots));
            slots.push(idx);
        }
        slots
    }

    /// Returns the loaded image index assigned to `slot` (`0` = A, `1` = B, ..., `9` = J).
    pub fn slot_image_index(&self, slot: usize) -> Option<usize> {
        self.active_slots().get(slot).copied()
    }

    /// Returns loaded images ordered for the `Comparison details` modal:
    /// 1. Currently active comparison images first, in exact active slot order (`A`..`J` in
    ///    Side-by-Side, `A`..`B` in Split Screen, `A` in single-image view), each tagged with its
    ///    matching `active_slot`.
    /// 2. Any remaining loaded images not currently displayed in an active pane, in their existing
    ///    `Manage Images` (`self.images`) order, with `active_slot: None`.
    pub fn details_display_order(&self) -> Vec<DetailsDisplayEntry> {
        let active = self.active_slots();
        let mut ordered = Vec::with_capacity(self.images.len());
        for (slot, &image_index) in active.iter().enumerate() {
            if image_index < self.images.len() {
                ordered.push(DetailsDisplayEntry {
                    image_index,
                    active_slot: Some(slot),
                });
            }
        }
        for image_index in 0..self.images.len() {
            if !active.contains(&image_index) {
                ordered.push(DetailsDisplayEntry {
                    image_index,
                    active_slot: None,
                });
            }
        }
        ordered
    }

    /// Applies edited comparison-level and per-image details (matched by `image_id`) back to the
    /// underlying loaded image records without changing `Manage Images` order or active slot
    /// assignments.
    pub fn apply_comparison_details(
        &mut self,
        metadata: ComparisonMetadata,
        image_updates: &[(String, ImageMetadata)],
    ) {
        let prev_session_game = self.metadata.game.clone();
        let next_session_game = sanitize_text(&metadata.game, 120);
        let session_game_changed = next_session_game != prev_session_game;

        self.metadata = ComparisonMetadata {
            game: next_session_game.clone(),
            gpu: sanitize_text(&metadata.gpu, 160),
            settings: sanitize_text(&metadata.settings, 2000),
            description: sanitize_text(&metadata.description, 2000),
        };
        for (image_id, edited) in image_updates {
            if let Some(existing) = self.images.iter_mut().find(|img| img.id == *image_id) {
                let edited_game = sanitize_text(&edited.game, 120);
                if edited_game != existing.metadata.game {
                    existing.metadata.game = edited_game;
                } else if session_game_changed
                    && (existing.metadata.game.is_empty()
                        || existing.metadata.game == prev_session_game)
                {
                    existing.metadata.game = next_session_game.clone();
                }
                existing.metadata.technology = sanitize_text(&edited.technology, 80);
                existing.metadata.input = sanitize_text(&edited.input, 80);
                existing.metadata.preset = sanitize_text(&edited.preset, 80);
                existing.metadata.rendering_resolution =
                    sanitize_text(&edited.rendering_resolution, 80);
            }
        }
        self.dirty_session = true;
    }

    /// Returns `true` when loaded images contain more than one distinct non-empty per-image game
    /// title, or when an image has a non-empty game title that differs from the session `game`.
    pub fn has_mixed_image_games(&self) -> bool {
        let session_game = self.metadata.game.trim();
        let mut first_game: Option<&str> = None;
        for img in &self.images {
            let g = img.metadata.game.trim();
            if g.is_empty() {
                continue;
            }
            if !session_game.is_empty() && !g.eq_ignore_ascii_case(session_game) {
                return true;
            }
            if let Some(first) = first_game {
                if !g.eq_ignore_ascii_case(first) {
                    return true;
                }
            } else {
                first_game = Some(g);
            }
        }
        false
    }

    /// Auto-fills the session-level `Game title` when it is currently empty and all images with a
    /// game title unambiguously agree on a single game.
    pub fn maybe_sync_session_game_from_images(&mut self) -> bool {
        if !self.metadata.game.trim().is_empty() {
            return false;
        }
        let mut unique_game: Option<&str> = None;
        for img in &self.images {
            let g = img.metadata.game.trim();
            if g.is_empty() {
                continue;
            }
            match unique_game {
                None => unique_game = Some(g),
                Some(existing) if existing.eq_ignore_ascii_case(g) => {}
                Some(_) => return false,
            }
        }
        if let Some(game) = unique_game {
            self.metadata.game = game.to_string();
            self.dirty_session = true;
            true
        } else {
            false
        }
    }

    /// Returns `true` when the viewer stage is active (1 to `MAX_IMAGES` images loaded).
    pub fn is_ready(&self) -> bool {
        self.has_images()
    }

    pub fn active_image_a(&self) -> Option<&ImageEntry> {
        self.images
            .get(self.config.selected[0])
            .or_else(|| self.images.first())
    }

    pub fn active_pair(&self) -> Option<(&ImageEntry, &ImageEntry)> {
        if self.images.len() < 2 {
            return None;
        }
        let a = self.images.get(self.config.selected[0])?;
        let b = self.images.get(self.config.selected[1])?;
        Some((a, b))
    }

    pub fn active_pair_ids(&self) -> Option<[String; 2]> {
        image_pair(&self.images, self.config.selected)
    }

    pub fn active_alignment(&self) -> AlignmentMode {
        let pair = self.active_pair_ids();
        choice_for(&self.alignment_choices, pair.as_ref())
            .or_else(|| self.alignment_choices.last())
            .map(|c| c.mode)
            .unwrap_or(AlignmentMode::Original)
    }

    /// Computes relative scales and union bounds across all active panes (`1..=10`).
    pub fn active_multi_geometry(&self) -> Option<MultiComparisonGeometry> {
        let slots = self.active_slots();
        let sizes: Vec<Size> = slots
            .iter()
            .filter_map(|&idx| self.images.get(idx).map(ImageEntry::size))
            .collect();
        multi_pane_geometry(&sizes, self.active_alignment())
    }

    pub fn active_geometry(&self) -> Option<ComparisonGeometry> {
        if self.is_multi_pane_side() {
            let multi = self.active_multi_geometry()?;
            let a = self.active_image_a()?;
            let b = self.images.get(self.config.selected[1]).unwrap_or(a);
            let (relative_scale, aligned_b) =
                aligned_size_for(a.size(), b.size(), self.active_alignment());
            return Some(ComparisonGeometry {
                relative_scale,
                aligned_b,
                bounds: multi.bounds,
            });
        }
        if let Some((a, b)) = self.active_pair() {
            return Some(comparison_geometry(
                a.size(),
                b.size(),
                self.active_alignment(),
            ));
        }
        let a = self.active_image_a()?;
        let size = a.size();
        Some(ComparisonGeometry {
            relative_scale: 1.0,
            aligned_b: size,
            bounds: size,
        })
    }

    /// Returns the first active slot (`>= 1`) whose pixel dimensions differ from Slot A.
    pub fn first_mismatched_active_slot(&self) -> Option<(usize, &ImageEntry, &ImageEntry)> {
        if !self.can_compare() {
            return None;
        }
        let slots = self.active_slots();
        let a = self.images.get(*slots.first()?)?;
        for (slot, &idx) in slots.iter().enumerate().skip(1) {
            if let Some(other) = self.images.get(idx) {
                if other.width != a.width || other.height != a.height {
                    return Some((slot, a, other));
                }
            }
        }
        None
    }

    pub fn should_prompt_alignment(&self) -> bool {
        if !self.can_compare() || !self.alignment_choices.is_empty() {
            return false;
        }
        self.first_mismatched_active_slot().is_some()
    }

    pub fn replace_all(&mut self, mut next_images: Vec<ImageEntry>) -> Result<(), String> {
        if next_images.is_empty() || next_images.len() > MAX_IMAGES {
            return Err(format!("Select up to {MAX_IMAGES} images."));
        }
        deduplicate_image_ids(&mut next_images);
        let initial = ComparisonConfig::default();
        let next_choices = Vec::new();
        let selected = if next_images.len() >= 2 {
            initial.selected
        } else {
            [0, 0]
        };
        let next_config = select_images_from_anchor(
            &initial,
            &next_images,
            selected,
            &next_choices,
            true,
            true,
            None,
        );
        self.images = next_images;
        self.config = next_config;
        self.metadata = ComparisonMetadata::default();
        self.alignment_choices = next_choices;
        self.dirty_session = true;
        Ok(())
    }

    /// Atomically applies a validated exported comparison and its surviving decoded images,
    /// restoring image order, custom labels, details, view mode, pane count, slot order (`A`..`J`),
    /// alignment mode, and centered Fit framing. Never mutates `self` if `loaded_images` is empty.
    pub fn apply_imported_comparison(
        &mut self,
        file: &crate::comparison_file::ComparisonFile,
        plan_entries: &[ImageEntry],
        mut loaded_images: Vec<ImageEntry>,
    ) -> Result<(), String> {
        if loaded_images.is_empty() || loaded_images.len() > MAX_IMAGES {
            return Err(format!("Select up to {MAX_IMAGES} images."));
        }
        deduplicate_image_ids(&mut loaded_images);

        let plan_count = plan_entries.len().max(loaded_images.len());
        let mut config = ComparisonConfig {
            mode: file.state.mode,
            selected: [0, 1],
            side_panes: file.state.pane_count,
            extra_selected: Vec::new(),
            divider: if file.state.divider.is_finite() {
                clamp(file.state.divider, 0.0, 1.0)
            } else {
                0.5
            },
            view: View::default(),
        };

        if plan_count >= 2 {
            let max_panes = plan_count.min(MAX_SIDE_PANES);
            let requested_panes = if file.state.pane_count == 0 {
                file.state.slots.len()
            } else {
                file.state.pane_count
            };
            let target_panes = requested_panes.clamp(MIN_SIDE_PANES, max_panes);
            let mut resolved_slots: Vec<usize> = Vec::with_capacity(target_panes);
            for &idx in &file.state.slots {
                if idx < plan_count && !resolved_slots.contains(&idx) {
                    resolved_slots.push(idx);
                    if resolved_slots.len() >= target_panes {
                        break;
                    }
                }
            }
            while resolved_slots.len() < target_panes {
                let next = next_unused_image_index(plan_count, &resolved_slots);
                resolved_slots.push(next);
            }
            config.side_panes = target_panes;
            config.selected = [resolved_slots[0], resolved_slots[1]];
            config.extra_selected = resolved_slots[MIN_SIDE_PANES..].to_vec();
        }
        normalize_side_slots(&mut config, plan_count);

        if !plan_entries.is_empty() {
            remap_config_slots_by_ids(&mut config, plan_entries, &loaded_images);
        } else {
            normalize_side_slots(&mut config, loaded_images.len());
        }

        let alignment_choices = if loaded_images.len() >= 2 {
            image_pair(&loaded_images, config.selected)
                .map(|pair| {
                    vec![AlignmentChoice {
                        pair,
                        mode: file.state.alignment,
                    }]
                })
                .unwrap_or_default()
        } else {
            Vec::new()
        };

        self.images = loaded_images;
        self.config = config;
        self.metadata = file.details.clone().into_sanitized_metadata();
        self.alignment_choices = alignment_choices;
        if let Some(geom) = self.active_geometry() {
            self.config.view = View {
                zoom: None,
                center: center_of(geom.bounds),
            };
        }
        self.dirty_session = true;
        Ok(())
    }

    pub fn add_images(&mut self, mut added: Vec<ImageEntry>) -> Result<(), String> {
        if added.is_empty() {
            return Ok(());
        }
        if self.images.len() + added.len() > MAX_IMAGES {
            let remaining = MAX_IMAGES.saturating_sub(self.images.len());
            return Err(if remaining == 0 {
                format!(
                    "A session can contain up to {MAX_IMAGES} images. Remove an image to add another."
                )
            } else {
                let noun = if remaining == 1 { "image" } else { "images" };
                format!("You can add up to {remaining} more {noun} (up to {MAX_IMAGES} total).")
            });
        }
        ensure_unique_added_ids(&self.images, &mut added);
        let was_comparable = self.can_compare();
        let old_a_size = self.active_image_a().map(ImageEntry::size);
        self.images.extend(added);
        self.alignment_choices = retain_choices(&self.alignment_choices, &self.images);
        if !was_comparable {
            let next_selected = if self.images.len() >= 2 {
                [0, 1]
            } else {
                [0, 0]
            };
            self.config = select_images_from_anchor(
                &self.config,
                &self.images,
                next_selected,
                &self.alignment_choices,
                true,
                true,
                old_a_size,
            );
            self.config.side_panes = MIN_SIDE_PANES;
            self.config.extra_selected.clear();
        }
        self.dirty_session = true;
        Ok(())
    }

    /// Adds a single Watch Folder screenshot and, once the session holds more than 2 images,
    /// automatically switches to `CompareMode::Side` and expands `side_panes` to
    /// `images.len().min(MAX_SIDE_PANES)` so newly captured screenshots appear immediately in
    /// active panes (`A`..`J`). Manual `add_images` / `replace_all` behavior is unaffected.
    pub fn add_watch_image(&mut self, entry: ImageEntry) -> Result<(), String> {
        self.add_images(vec![entry])?;
        if self.images.len() > MIN_SIDE_PANES {
            self.set_mode(CompareMode::Side);
            let target_panes = self.images.len().min(MAX_SIDE_PANES);
            self.set_side_panes(target_panes);
        }
        Ok(())
    }

    pub fn replace_one(&mut self, index: usize, mut replacement: ImageEntry) -> Result<(), String> {
        if index >= self.images.len() {
            return Err("Invalid image slot.".to_string());
        }
        ensure_unique_added_ids(&self.images, std::slice::from_mut(&mut replacement));
        let old_a_size = self.active_image_a().map(ImageEntry::size);
        let old_bounds = self.active_geometry().map(|g| g.bounds);
        let was_multi = self.is_multi_pane_side();
        let affected = self.images.len() == 1 || self.active_slots().contains(&index);
        self.images[index] = replacement;
        self.alignment_choices = retain_choices(&self.alignment_choices, &self.images);
        if self.has_images() && affected {
            if was_multi {
                let a_replaced = index == self.config.selected[0];
                if self.config.view.zoom.is_some() {
                    if a_replaced {
                        if let (Some(old_a), Some(new_a)) =
                            (old_a_size, self.active_image_a().map(ImageEntry::size))
                        {
                            self.config.view = preserve_view_for_anchor_change(
                                self.config.view,
                                old_a,
                                new_a,
                                self.active_alignment(),
                                false,
                            );
                        }
                    }
                } else if a_replaced
                    || old_bounds.is_some_and(|b| is_centered_on(self.config.view, b))
                {
                    if let Some(geom) = self.active_geometry() {
                        self.config.view = View {
                            zoom: None,
                            center: center_of(geom.bounds),
                        };
                    }
                }
            } else {
                let selected = if self.images.len() >= 2 {
                    self.config.selected
                } else {
                    [0, 0]
                };
                self.config = select_images_from_anchor(
                    &self.config,
                    &self.images,
                    selected,
                    &self.alignment_choices,
                    true,
                    true,
                    old_a_size,
                );
            }
        }
        self.dirty_session = true;
        Ok(())
    }

    pub fn remove_image(&mut self, index: usize) -> Option<ImageEntry> {
        if index >= self.images.len() {
            return None;
        }
        let old_a_size = self.active_image_a().map(ImageEntry::size);
        let old_slot_count = MIN_SIDE_PANES + self.config.extra_selected.len();
        let mut old_ids: Vec<Option<String>> = Vec::with_capacity(old_slot_count);
        old_ids.push(
            self.images
                .get(self.config.selected[0])
                .map(|i| i.id.clone()),
        );
        old_ids.push(
            self.images
                .get(self.config.selected[1])
                .map(|i| i.id.clone()),
        );
        for &slot_idx in &self.config.extra_selected {
            old_ids.push(self.images.get(slot_idx).map(|i| i.id.clone()));
        }

        let removed = self.images.remove(index);
        self.alignment_choices = retain_choices(&self.alignment_choices, &self.images);

        if self.images.is_empty() {
            self.config = ComparisonConfig::default();
            self.metadata = ComparisonMetadata::default();
            self.alignment_choices.clear();
        } else if self.images.len() == 1 {
            self.config.side_panes = MIN_SIDE_PANES;
            self.config.extra_selected.clear();
            self.config = select_images_from_anchor(
                &self.config,
                &self.images,
                [0, 0],
                &self.alignment_choices,
                true,
                false,
                old_a_size,
            );
        } else {
            let find_id = |opt: &Option<String>| -> Option<usize> {
                let target = opt.as_ref()?;
                self.images.iter().position(|img| &img.id == target)
            };
            let target_panes = self
                .config
                .side_panes
                .clamp(MIN_SIDE_PANES, self.images.len().min(MAX_SIDE_PANES));

            if target_panes <= MIN_SIDE_PANES {
                let a_surv = find_id(&old_ids[0]);
                let b_surv = find_id(&old_ids[1]).filter(|&b| Some(b) != a_surv);
                let a = a_surv.unwrap_or(if b_surv == Some(0) { 1 } else { 0 });
                let b = b_surv.unwrap_or(if a == 0 { 1 } else { 0 });
                self.config.side_panes = MIN_SIDE_PANES;
                self.config.extra_selected.clear();
                self.config = select_images_from_anchor(
                    &self.config,
                    &self.images,
                    [a, b],
                    &self.alignment_choices,
                    true,
                    false,
                    old_a_size,
                );
            } else {
                let mut used: Vec<usize> = Vec::with_capacity(target_panes);
                let mut resolved: Vec<Option<usize>> = Vec::with_capacity(target_panes);
                for s in 0..target_panes {
                    let found = old_ids
                        .get(s)
                        .and_then(find_id)
                        .filter(|idx| !used.contains(idx));
                    if let Some(idx) = found {
                        used.push(idx);
                    }
                    resolved.push(found);
                }
                for slot_opt in &mut resolved {
                    if slot_opt.is_none() {
                        let fill = next_unused_image_index(self.images.len(), &used);
                        *slot_opt = Some(fill);
                        used.push(fill);
                    }
                }
                let final_slots: Vec<usize> =
                    resolved.into_iter().map(|v| v.unwrap_or(0)).collect();
                self.config.selected = [final_slots[0], final_slots[1]];
                self.config.extra_selected = final_slots[MIN_SIDE_PANES..].to_vec();
                self.config.side_panes = target_panes;

                if self.config.view.zoom.is_some() {
                    if let (Some(old_a), Some(new_a)) =
                        (old_a_size, self.active_image_a().map(ImageEntry::size))
                    {
                        self.config.view = preserve_view_for_anchor_change(
                            self.config.view,
                            old_a,
                            new_a,
                            self.active_alignment(),
                            false,
                        );
                    }
                } else if let Some(geom) = self.active_geometry() {
                    self.config.view = View {
                        zoom: None,
                        center: center_of(geom.bounds),
                    };
                }
            }
        }
        self.dirty_session = true;
        Some(removed)
    }

    pub fn clear(&mut self) {
        self.images.clear();
        self.config = ComparisonConfig::default();
        self.metadata = ComparisonMetadata::default();
        self.alignment_choices.clear();
        self.dirty_session = true;
    }

    /// Sets the desired Side-by-Side pane count (`2..=images.len().min(10)`).
    /// Increasing preserves all existing slot assignments and auto-populates new slots with
    /// distinct undisplayed loaded images in loaded order.
    pub fn set_side_panes(&mut self, count: usize) {
        if !self.can_compare() {
            return;
        }
        let max_panes = self.images.len().min(MAX_SIDE_PANES);
        let target = count.clamp(MIN_SIDE_PANES, max_panes);
        let needed_extra = target.saturating_sub(MIN_SIDE_PANES);
        if self.config.side_panes == target && self.config.extra_selected.len() == needed_extra {
            return;
        }

        let old_bounds = self.active_geometry().map(|g| g.bounds);
        let was_centered = old_bounds.is_some_and(|b| is_centered_on(self.config.view, b));

        self.config.side_panes = target;
        normalize_side_slots(&mut self.config, self.images.len());

        if self.config.view.zoom.is_none() && was_centered {
            if let Some(geom) = self.active_geometry() {
                self.config.view = View {
                    zoom: None,
                    center: center_of(geom.bounds),
                };
            }
        }

        self.dirty_session = true;
    }

    pub fn select_slot(&mut self, slot: usize, target_index: usize) {
        if !self.can_compare() || target_index >= self.images.len() {
            return;
        }
        if !self.is_multi_pane_side() {
            if slot > 1 {
                return;
            }
            if self.config.selected[slot] == target_index {
                return;
            }
            let mut selected = self.config.selected;
            let other = 1 - slot;
            if selected[other] == target_index {
                selected[other] = selected[slot];
            }
            selected[slot] = target_index;
            self.config = select_images(
                &self.config,
                &self.images,
                selected,
                &self.alignment_choices,
                true,
                true,
            );
            self.dirty_session = true;
            return;
        }

        let mut slots = self.active_slots();
        if slot >= slots.len() {
            return;
        }
        let old_index = slots[slot];
        if old_index == target_index {
            return;
        }

        let old_a_index = slots[0];
        let old_a_size = self.images.get(old_a_index).map(ImageEntry::size);
        let old_bounds = self.active_geometry().map(|g| g.bounds);
        let was_centered = old_bounds.is_some_and(|b| is_centered_on(self.config.view, b));

        // Never allow duplicate images across active panes: if another active slot already
        // displays `target_index`, swap the two slots (matching 2-pane A/B swap behavior).
        let swapped_with = slots.iter().position(|&idx| idx == target_index);
        if let Some(other_slot) = swapped_with {
            slots[other_slot] = old_index;
        }
        slots[slot] = target_index;

        self.config.selected = [slots[0], slots[1]];
        self.config.extra_selected = slots[MIN_SIDE_PANES..].to_vec();

        let a_changed = slots[0] != old_a_index;
        let reversed = swapped_with.is_some();

        if a_changed {
            let mode = self.active_alignment();
            let new_a_size = self.images[slots[0]].size();
            if self.config.view.zoom.is_some() {
                if let Some(old_a) = old_a_size {
                    self.config.view = preserve_view_for_anchor_change(
                        self.config.view,
                        old_a,
                        new_a_size,
                        mode,
                        reversed,
                    );
                }
            } else if was_centered {
                if let Some(geom) = self.active_geometry() {
                    self.config.view = View {
                        zoom: None,
                        center: center_of(geom.bounds),
                    };
                }
            } else if let Some(old_a) = old_a_size {
                self.config.view = preserve_view_for_anchor_change(
                    self.config.view,
                    old_a,
                    new_a_size,
                    mode,
                    reversed,
                );
            }
        } else if self.config.view.zoom.is_none() && was_centered {
            if let Some(geom) = self.active_geometry() {
                self.config.view = View {
                    zoom: None,
                    center: center_of(geom.bounds),
                };
            }
        }

        self.dirty_session = true;
    }

    pub fn cycle_slot_a(&mut self, forward: bool) {
        let len = self.images.len();
        if len < 2 {
            return;
        }
        let current = self.config.selected[0];
        let next = if forward {
            (current + 1) % len
        } else {
            (current + len - 1) % len
        };
        if self.is_multi_pane_side() {
            self.select_slot(0, next);
            return;
        }
        let mut selected = self.config.selected;
        if selected[1] == next {
            selected[1] = selected[0];
        }
        selected[0] = next;
        self.config = select_images(
            &self.config,
            &self.images,
            selected,
            &self.alignment_choices,
            false,
            true,
        );
        self.dirty_session = true;
    }

    pub fn swap(&mut self) {
        if !self.can_compare() {
            return;
        }
        if self.is_multi_pane_side() {
            let b_index = self.config.selected[1];
            self.select_slot(0, b_index);
            return;
        }
        let swapped = [self.config.selected[1], self.config.selected[0]];
        self.config = select_images(
            &self.config,
            &self.images,
            swapped,
            &self.alignment_choices,
            false,
            true,
        );
        self.dirty_session = true;
    }

    pub fn set_mode(&mut self, mode: CompareMode) {
        if self.config.mode != mode {
            let old_bounds = self.active_geometry().map(|g| g.bounds);
            let was_centered = old_bounds.is_some_and(|b| is_centered_on(self.config.view, b));
            self.config.mode = mode;
            if mode == CompareMode::Side && self.can_compare() {
                normalize_side_slots(&mut self.config, self.images.len());
            }
            if self.config.view.zoom.is_none() && was_centered {
                if let Some(geom) = self.active_geometry() {
                    self.config.view = View {
                        zoom: None,
                        center: center_of(geom.bounds),
                    };
                }
            }
            self.dirty_session = true;
        }
    }

    pub fn set_divider(&mut self, divider: f64) {
        let clamped = clamp(divider, 0.0, 1.0);
        if (self.config.divider - clamped).abs() > f64::EPSILON {
            self.config.divider = clamped;
            self.dirty_session = true;
        }
    }

    pub fn nudge_divider(&mut self, delta: f64) {
        self.set_divider(self.config.divider + delta);
    }

    pub fn set_zoom(&mut self, zoom: Option<f64>) {
        match zoom {
            None => {
                if let Some(geom) = self.active_geometry() {
                    self.config.view = View {
                        zoom: None,
                        center: center_of(geom.bounds),
                    };
                } else {
                    self.config.view.zoom = None;
                }
            }
            Some(z) => {
                self.config.view.zoom = Some(clamp(z, MIN_ZOOM, MAX_ZOOM));
            }
        }
        self.dirty_session = true;
    }

    pub fn step_zoom(&mut self, factor: f64, panel: Size, dpr: f64) {
        let Some(geom) = self.active_geometry() else {
            return;
        };
        let current_scale = scale_for(self.config.view, panel, geom.bounds, dpr);
        let next_zoom = clamp(current_scale * dpr * factor, MIN_ZOOM, MAX_ZOOM);
        self.config.view.zoom = Some(next_zoom);
        self.dirty_session = true;
    }

    pub fn wheel_zoom(
        &mut self,
        zoom_multiplier: f64,
        cursor_offset: Point,
        panel: Size,
        panel_position: Point,
        dpr: f64,
    ) {
        let Some(geom) = self.active_geometry() else {
            return;
        };
        let old_scale = scale_for(self.config.view, panel, geom.bounds, dpr);
        let next_zoom = old_scale * dpr * zoom_multiplier;
        self.config.view = zoom_at(
            self.config.view,
            old_scale,
            next_zoom,
            cursor_offset,
            dpr,
            Some(panel),
            panel_position,
        );
        self.dirty_session = true;
    }

    pub fn pan(&mut self, delta: Point, panel: Size, dpr: f64) {
        let Some(geom) = self.active_geometry() else {
            return;
        };
        let scale = scale_for(self.config.view, panel, geom.bounds, dpr);
        self.config.view = pan_by(self.config.view, delta, scale);
        self.dirty_session = true;
    }

    pub fn rename_image(&mut self, index: usize, draft: &str) {
        let Some(image) = self.images.get_mut(index) else {
            return;
        };
        let cleaned = sanitize_text(draft, MAX_LABEL_CHARS);
        let next = if cleaned.is_empty() {
            default_label_from_name(&image.name)
        } else {
            cleaned
        };
        if image.label != next {
            image.label = next;
            self.dirty_session = true;
        }
    }

    pub fn set_alignment(&mut self, mode: AlignmentMode) {
        if !self.can_compare() {
            return;
        }
        let pair = self
            .active_pair_ids()
            .or_else(|| {
                let slots = self.active_slots();
                let a = self.images.get(*slots.first()?)?;
                slots
                    .iter()
                    .skip(1)
                    .find_map(|&idx| sorted_id_pair(a, self.images.get(idx)?))
            })
            .or_else(|| sorted_id_pair(self.images.first()?, self.images.get(1)?));
        let Some(pair) = pair else {
            return;
        };
        let current = self.active_alignment();
        if self.is_multi_pane_side() {
            let old_bounds = self.active_geometry().map(|g| g.bounds);
            let was_centered = old_bounds.is_some_and(|b| is_centered_on(self.config.view, b));
            self.alignment_choices = vec![AlignmentChoice { pair, mode }];
            if current != mode && self.config.view.zoom.is_none() && was_centered {
                if let Some(geom) = self.active_geometry() {
                    self.config.view = View {
                        zoom: None,
                        center: center_of(geom.bounds),
                    };
                }
            }
            self.dirty_session = true;
            return;
        }
        let Some((a, b)) = self.active_pair() else {
            return;
        };
        let a_clone = a.clone();
        let b_clone = b.clone();
        self.config = change_alignment(&self.config, &a_clone, &b_clone, current, mode);
        self.alignment_choices = vec![AlignmentChoice { pair, mode }];
        self.dirty_session = true;
    }
}
