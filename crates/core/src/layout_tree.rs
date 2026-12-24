//! Pure binary split layout tree and geometry calculations for `rmux`.

use rmux_protocol::{
    BorderId, BorderInfo, FocusDir, PaneId, Rect, SplitDir, MIN_PANE_OUTER_HEIGHT,
    MIN_PANE_OUTER_WIDTH,
};
use serde::{Deserialize, Serialize};

/// Default split ratio for newly created splits.
pub const DEFAULT_SPLIT_RATIO: f32 = 0.5;

/// Minimum allowed split ratio for user-controlled resizing.
pub const MIN_SPLIT_RATIO: f32 = 0.15;

/// Maximum allowed split ratio for user-controlled resizing.
pub const MAX_SPLIT_RATIO: f32 = 0.85;

/// Outcome of attempting to remove a pane from a [`LayoutNode`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoveResult {
    /// The pane was removed and focus should move to the sibling pane.
    Focused(PaneId),
    /// The removed pane was the only remaining pane in the window.
    WindowEmpty,
    /// The requested pane was not found in the layout tree.
    NotFound,
}

/// Binary tree representing pane splits inside a single window.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum LayoutNode {
    Leaf(PaneId),
    Split {
        border_id: BorderId,
        direction: SplitDir,
        ratio: f32,
        first: Box<LayoutNode>,
        second: Box<LayoutNode>,
    },
}

/// Computes the inner content area of a pane by insetting each border by 1 cell.
///
/// Uses saturating arithmetic so tiny panes never panic or underflow.
pub fn inner_rect(outer: Rect) -> Rect {
    Rect {
        x: outer.x.saturating_add(1),
        y: outer.y.saturating_add(1),
        width: outer.width.saturating_sub(2),
        height: outer.height.saturating_sub(2),
    }
}

fn clamp_ratio(ratio: f32) -> f32 {
    if ratio.is_finite() {
        ratio.clamp(MIN_SPLIT_RATIO, MAX_SPLIT_RATIO)
    } else {
        DEFAULT_SPLIT_RATIO
    }
}

fn clamp_first_len(total: u16, ratio: f32, min_len: u16) -> u16 {
    if total == 0 {
        return 0;
    }
    let safe_ratio = clamp_ratio(ratio);
    let raw = (f32::from(total) * safe_ratio).round() as u16;
    if total >= min_len.saturating_mul(2) {
        raw.clamp(min_len, total.saturating_sub(min_len))
    } else if total >= 2 {
        raw.clamp(1, total.saturating_sub(1))
    } else {
        total
    }
}

fn overlap_len(a_start: u16, a_end: u16, b_start: u16, b_end: u16) -> u16 {
    let start = a_start.max(b_start);
    let end = a_end.min(b_end);
    end.saturating_sub(start)
}

impl LayoutNode {
    /// Creates a single-pane layout tree.
    pub fn leaf(pane_id: PaneId) -> Self {
        Self::Leaf(pane_id)
    }

    /// Computes `(pane_id, outer_rect, inner_rect)` for every leaf and all split [`BorderInfo`]s.
    pub fn compute_rects(&self, area: Rect) -> (Vec<(PaneId, Rect, Rect)>, Vec<BorderInfo>) {
        let mut panes = Vec::new();
        let mut borders = Vec::new();
        self.compute_rects_into(area, &mut panes, &mut borders);
        (panes, borders)
    }

    fn compute_rects_into(
        &self,
        area: Rect,
        panes: &mut Vec<(PaneId, Rect, Rect)>,
        borders: &mut Vec<BorderInfo>,
    ) {
        match self {
            Self::Leaf(pane_id) => {
                panes.push((*pane_id, area, inner_rect(area)));
            }
            Self::Split {
                border_id,
                direction,
                ratio,
                first,
                second,
            } => {
                let (first_rect, second_rect, border_rect) = match direction {
                    SplitDir::Vertical => {
                        let first_w = clamp_first_len(area.width, *ratio, MIN_PANE_OUTER_WIDTH);
                        let second_w = area.width.saturating_sub(first_w);
                        let first_rect = Rect {
                            x: area.x,
                            y: area.y,
                            width: first_w,
                            height: area.height,
                        };
                        let second_rect = Rect {
                            x: area.x.saturating_add(first_w),
                            y: area.y,
                            width: second_w,
                            height: area.height,
                        };
                        let border_x = second_rect.x.saturating_sub(1);
                        let border_w = if first_w > 0 && second_w > 0 {
                            2
                        } else {
                            u16::from(area.width > 0)
                        };
                        let border_rect = Rect {
                            x: border_x,
                            y: area.y,
                            width: border_w.min(area.width),
                            height: area.height,
                        };
                        (first_rect, second_rect, border_rect)
                    }
                    SplitDir::Horizontal => {
                        let first_h = clamp_first_len(area.height, *ratio, MIN_PANE_OUTER_HEIGHT);
                        let second_h = area.height.saturating_sub(first_h);
                        let first_rect = Rect {
                            x: area.x,
                            y: area.y,
                            width: area.width,
                            height: first_h,
                        };
                        let second_rect = Rect {
                            x: area.x,
                            y: area.y.saturating_add(first_h),
                            width: area.width,
                            height: second_h,
                        };
                        let border_y = second_rect.y.saturating_sub(1);
                        let border_h = if first_h > 0 && second_h > 0 {
                            2
                        } else {
                            u16::from(area.height > 0)
                        };
                        let border_rect = Rect {
                            x: area.x,
                            y: border_y,
                            width: area.width,
                            height: border_h.min(area.height),
                        };
                        (first_rect, second_rect, border_rect)
                    }
                };

                borders.push(BorderInfo {
                    id: *border_id,
                    direction: *direction,
                    rect: border_rect,
                    parent_rect: area,
                });

                first.compute_rects_into(first_rect, panes, borders);
                second.compute_rects_into(second_rect, panes, borders);
            }
        }
    }

    /// Replaces `Leaf(target)` with a `Split` containing `target` (first) and `new_pane` (second).
    pub fn split_pane(
        &mut self,
        target: PaneId,
        new_pane: PaneId,
        dir: SplitDir,
        border_id: BorderId,
    ) -> bool {
        match self {
            Self::Leaf(id) if *id == target => {
                *self = Self::Split {
                    border_id,
                    direction: dir,
                    ratio: DEFAULT_SPLIT_RATIO,
                    first: Box::new(Self::Leaf(target)),
                    second: Box::new(Self::Leaf(new_pane)),
                };
                true
            }
            Self::Leaf(_) => false,
            Self::Split { first, second, .. } => {
                first.split_pane(target, new_pane, dir, border_id)
                    || second.split_pane(target, new_pane, dir, border_id)
            }
        }
    }

    /// Removes `target` from the tree, promoting its sibling subtree when applicable.
    pub fn remove_pane(&mut self, target: PaneId) -> RemoveResult {
        match self {
            Self::Leaf(id) => {
                if *id == target {
                    RemoveResult::WindowEmpty
                } else {
                    RemoveResult::NotFound
                }
            }
            Self::Split { first, second, .. } => {
                if matches!(**first, Self::Leaf(id) if id == target) {
                    let focus = second.first_pane();
                    let replacement = std::mem::replace(second.as_mut(), Self::Leaf(focus));
                    *self = replacement;
                    return RemoveResult::Focused(focus);
                }
                if matches!(**second, Self::Leaf(id) if id == target) {
                    let focus = first.last_pane();
                    let replacement = std::mem::replace(first.as_mut(), Self::Leaf(focus));
                    *self = replacement;
                    return RemoveResult::Focused(focus);
                }

                match first.remove_pane(target) {
                    RemoveResult::NotFound => second.remove_pane(target),
                    res => res,
                }
            }
        }
    }

    /// Sets the absolute split ratio for `border_id`, clamped to `0.15..=0.85`.
    ///
    /// Returns `false` if `border_id` was not found or `ratio` is not finite.
    pub fn set_border_ratio(&mut self, border_id: BorderId, ratio: f32) -> bool {
        if !ratio.is_finite() {
            return false;
        }
        match self {
            Self::Leaf(_) => false,
            Self::Split {
                border_id: id,
                ratio: current,
                first,
                second,
                ..
            } => {
                if *id == border_id {
                    *current = ratio.clamp(MIN_SPLIT_RATIO, MAX_SPLIT_RATIO);
                    true
                } else {
                    first.set_border_ratio(border_id, ratio)
                        || second.set_border_ratio(border_id, ratio)
                }
            }
        }
    }

    /// Adjusts the split ratio for `border_id` by `delta_ratio`, clamped to `0.15..=0.85`.
    ///
    /// Returns `false` if `border_id` was not found or `delta_ratio` is not finite.
    pub fn adjust_border_ratio(&mut self, border_id: BorderId, delta_ratio: f32) -> bool {
        if !delta_ratio.is_finite() {
            return false;
        }
        match self {
            Self::Leaf(_) => false,
            Self::Split {
                border_id: id,
                ratio: current,
                first,
                second,
                ..
            } => {
                if *id == border_id {
                    *current = (*current + delta_ratio).clamp(MIN_SPLIT_RATIO, MAX_SPLIT_RATIO);
                    true
                } else {
                    first.adjust_border_ratio(border_id, delta_ratio)
                        || second.adjust_border_ratio(border_id, delta_ratio)
                }
            }
        }
    }

    /// Returns the stored ratio for `border_id`, if present.
    pub fn border_ratio(&self, border_id: BorderId) -> Option<f32> {
        match self {
            Self::Leaf(_) => None,
            Self::Split {
                border_id: id,
                ratio,
                first,
                second,
                ..
            } => {
                if *id == border_id {
                    Some(*ratio)
                } else {
                    first
                        .border_ratio(border_id)
                        .or_else(|| second.border_ratio(border_id))
                }
            }
        }
    }

    /// Finds the nearest ancestor split border matching the orientation implied by `dir`.
    pub fn find_border_for_resize(&self, pane: PaneId, dir: FocusDir) -> Option<BorderId> {
        let target_dir = match dir {
            FocusDir::Left | FocusDir::Right => SplitDir::Vertical,
            FocusDir::Up | FocusDir::Down => SplitDir::Horizontal,
        };
        let (found, border) = self.find_border_helper(pane, target_dir);
        if found {
            border
        } else {
            None
        }
    }

    fn find_border_helper(&self, pane: PaneId, target_dir: SplitDir) -> (bool, Option<BorderId>) {
        match self {
            Self::Leaf(id) => (*id == pane, None),
            Self::Split {
                border_id,
                direction,
                first,
                second,
                ..
            } => {
                let (found_first, b_first) = first.find_border_helper(pane, target_dir);
                if found_first {
                    let chosen = b_first.or((*direction == target_dir).then_some(*border_id));
                    return (true, chosen);
                }
                let (found_second, b_second) = second.find_border_helper(pane, target_dir);
                if found_second {
                    let chosen = b_second.or((*direction == target_dir).then_some(*border_id));
                    return (true, chosen);
                }
                (false, None)
            }
        }
    }

    /// Finds the best neighboring pane in `dir` based on `outer_rect` adjacency and overlap.
    pub fn find_neighbor(&self, area: Rect, current: PaneId, dir: FocusDir) -> Option<PaneId> {
        let (rects, _) = self.compute_rects(area);
        let (_, cur_rect, _) = rects.iter().copied().find(|(id, _, _)| *id == current)?;

        let cur_right = cur_rect.x.saturating_add(cur_rect.width);
        let cur_bottom = cur_rect.y.saturating_add(cur_rect.height);

        let mut best: Option<(u16, u16, PaneId)> = None; // (distance, overlap, pane_id)

        for (cand_id, cand_rect, _) in rects {
            if cand_id == current {
                continue;
            }
            let cand_right = cand_rect.x.saturating_add(cand_rect.width);
            let cand_bottom = cand_rect.y.saturating_add(cand_rect.height);

            let candidate = match dir {
                FocusDir::Right => {
                    if cand_rect.x >= cur_right {
                        let ov = overlap_len(cur_rect.y, cur_bottom, cand_rect.y, cand_bottom);
                        (ov > 0).then_some((cand_rect.x.saturating_sub(cur_right), ov))
                    } else {
                        None
                    }
                }
                FocusDir::Left => {
                    if cand_right <= cur_rect.x {
                        let ov = overlap_len(cur_rect.y, cur_bottom, cand_rect.y, cand_bottom);
                        (ov > 0).then_some((cur_rect.x.saturating_sub(cand_right), ov))
                    } else {
                        None
                    }
                }
                FocusDir::Down => {
                    if cand_rect.y >= cur_bottom {
                        let ov = overlap_len(cur_rect.x, cur_right, cand_rect.x, cand_right);
                        (ov > 0).then_some((cand_rect.y.saturating_sub(cur_bottom), ov))
                    } else {
                        None
                    }
                }
                FocusDir::Up => {
                    if cand_bottom <= cur_rect.y {
                        let ov = overlap_len(cur_rect.x, cur_right, cand_rect.x, cand_right);
                        (ov > 0).then_some((cur_rect.y.saturating_sub(cand_bottom), ov))
                    } else {
                        None
                    }
                }
            };

            if let Some((dist, ov)) = candidate {
                let replace = match best {
                    None => true,
                    Some((best_dist, best_ov, best_id)) => {
                        dist < best_dist
                            || (dist == best_dist && ov > best_ov)
                            || (dist == best_dist && ov == best_ov && cand_id < best_id)
                    }
                };
                if replace {
                    best = Some((dist, ov, cand_id));
                }
            }
        }

        best.map(|(_, _, id)| id)
    }

    /// Returns `true` if `pane` exists in this layout tree.
    pub fn contains(&self, pane: PaneId) -> bool {
        match self {
            Self::Leaf(id) => *id == pane,
            Self::Split { first, second, .. } => first.contains(pane) || second.contains(pane),
        }
    }

    /// Returns the total number of panes in this layout tree.
    pub fn pane_count(&self) -> usize {
        match self {
            Self::Leaf(_) => 1,
            Self::Split { first, second, .. } => first.pane_count() + second.pane_count(),
        }
    }

    /// Collects all pane IDs in left-to-right / top-to-bottom tree order.
    pub fn panes(&self) -> Vec<PaneId> {
        let mut out = Vec::new();
        self.collect_panes(&mut out);
        out
    }

    fn collect_panes(&self, out: &mut Vec<PaneId>) {
        match self {
            Self::Leaf(id) => out.push(*id),
            Self::Split { first, second, .. } => {
                first.collect_panes(out);
                second.collect_panes(out);
            }
        }
    }

    fn first_pane(&self) -> PaneId {
        match self {
            Self::Leaf(id) => *id,
            Self::Split { first, .. } => first.first_pane(),
        }
    }

    fn last_pane(&self) -> PaneId {
        match self {
            Self::Leaf(id) => *id,
            Self::Split { second, .. } => second.last_pane(),
        }
    }
}
