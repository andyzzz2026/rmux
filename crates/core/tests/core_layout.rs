use rmux_core::{
    inner_rect, workspace_area, ClosePaneOutcome, CloseWindowResult, CoreError, LayoutNode,
    PaneMetadata, RemoveResult, SessionManager, MAX_SPLIT_RATIO, MIN_SPLIT_RATIO,
};
use rmux_protocol::{
    BorderId, FocusDir, PaneId, PaneModeFlags, Rect, ServerMsg, SplitDir, STATUS_BAR_HEIGHT,
    TAB_BAR_HEIGHT,
};

fn rects_overlap(a: Rect, b: Rect) -> bool {
    let ax2 = a.x.saturating_add(a.width);
    let ay2 = a.y.saturating_add(a.height);
    let bx2 = b.x.saturating_add(b.width);
    let by2 = b.y.saturating_add(b.height);

    a.x < bx2 && b.x < ax2 && a.y < by2 && b.y < ay2
}

fn assert_partition_invariant(area: Rect, panes: &[(PaneId, Rect, Rect)]) {
    let expected_area = u32::from(area.width) * u32::from(area.height);
    let mut total_area = 0u32;

    for (i, (_, outer, inner)) in panes.iter().enumerate() {
        assert_eq!(*inner, inner_rect(*outer));
        assert_eq!(inner.width, outer.width.saturating_sub(2));
        assert_eq!(inner.height, outer.height.saturating_sub(2));
        assert!(outer.x >= area.x && outer.y >= area.y);
        assert!(outer.x.saturating_add(outer.width) <= area.x.saturating_add(area.width));
        assert!(outer.y.saturating_add(outer.height) <= area.y.saturating_add(area.height));

        total_area += u32::from(outer.width) * u32::from(outer.height);

        for (_, other_outer, _) in panes.iter().skip(i + 1) {
            assert!(
                !rects_overlap(*outer, *other_outer),
                "panes overlap: {outer:?} and {other_outer:?}"
            );
        }
    }

    assert_eq!(total_area, expected_area);
}

#[test]
fn split_four_panes_partitions_workspace_without_overlap() {
    let p1 = PaneId(1);
    let p2 = PaneId(2);
    let p3 = PaneId(3);
    let p4 = PaneId(4);

    let mut tree = LayoutNode::leaf(p1);
    assert!(tree.split_pane(p1, p2, SplitDir::Vertical, BorderId(1)));
    assert!(tree.split_pane(p2, p3, SplitDir::Horizontal, BorderId(2)));
    assert!(tree.split_pane(p1, p4, SplitDir::Horizontal, BorderId(3)));
    assert_eq!(tree.pane_count(), 4);

    let area = workspace_area(120, 40);
    assert_eq!(
        area,
        Rect {
            x: 0,
            y: TAB_BAR_HEIGHT,
            width: 120,
            height: 40 - TAB_BAR_HEIGHT - STATUS_BAR_HEIGHT,
        }
    );

    let (panes, borders) = tree.compute_rects(area);
    assert_eq!(panes.len(), 4);
    assert_eq!(borders.len(), 3);
    assert_partition_invariant(area, &panes);

    // Check root vertical border spans 2 columns at the seam and covers parent_rect.
    let v_border = borders.iter().find(|b| b.id == BorderId(1)).unwrap();
    assert_eq!(v_border.direction, SplitDir::Vertical);
    assert_eq!(v_border.rect.width, 2);
    assert_eq!(v_border.rect.height, area.height);
    assert_eq!(v_border.rect.x, 59);
    assert_eq!(v_border.parent_rect, area);

    // Check right horizontal border spans 2 rows at the seam.
    let h_border = borders.iter().find(|b| b.id == BorderId(2)).unwrap();
    assert_eq!(h_border.direction, SplitDir::Horizontal);
    assert_eq!(h_border.rect.height, 2);
    assert_eq!(h_border.rect.width, 60);
    assert_eq!(h_border.rect.x, 60);
}

#[test]
fn remove_pane_handles_single_pair_and_nested_trees() {
    let p1 = PaneId(1);
    let p2 = PaneId(2);
    let p3 = PaneId(3);
    let p4 = PaneId(4);

    // Single pane -> WindowEmpty or NotFound.
    let mut single = LayoutNode::leaf(p1);
    assert_eq!(single.remove_pane(p2), RemoveResult::NotFound);
    assert_eq!(single.remove_pane(p1), RemoveResult::WindowEmpty);

    // Two panes -> removing either promotes the other.
    let mut pair = LayoutNode::leaf(p1);
    pair.split_pane(p1, p2, SplitDir::Vertical, BorderId(1));
    assert_eq!(pair.remove_pane(p1), RemoveResult::Focused(p2));
    assert_eq!(pair, LayoutNode::leaf(p2));

    // Three-level nested tree.
    let mut nested = LayoutNode::leaf(p1);
    nested.split_pane(p1, p2, SplitDir::Vertical, BorderId(1));
    nested.split_pane(p2, p3, SplitDir::Horizontal, BorderId(2));
    nested.split_pane(p3, p4, SplitDir::Vertical, BorderId(3));

    assert_eq!(nested.remove_pane(PaneId(99)), RemoveResult::NotFound);
    assert_eq!(nested.remove_pane(p4), RemoveResult::Focused(p3));
    assert_eq!(nested.pane_count(), 3);
    assert_eq!(nested.remove_pane(p2), RemoveResult::Focused(p3));
    assert_eq!(nested.pane_count(), 2);
    assert_eq!(nested.remove_pane(p3), RemoveResult::Focused(p1));
    assert_eq!(nested, LayoutNode::leaf(p1));
}

#[test]
fn find_neighbor_on_mockup_layout_all_directions() {
    // Mockup layout: p1 on left, p2 on top-right, p3 on bottom-right.
    let p1 = PaneId(1);
    let p2 = PaneId(2);
    let p3 = PaneId(3);

    let mut tree = LayoutNode::leaf(p1);
    tree.split_pane(p1, p2, SplitDir::Vertical, BorderId(1));
    tree.split_pane(p2, p3, SplitDir::Horizontal, BorderId(2));

    let area = workspace_area(100, 32);

    assert_eq!(tree.find_neighbor(area, p1, FocusDir::Right), Some(p2));
    assert_eq!(tree.find_neighbor(area, p1, FocusDir::Left), None);
    assert_eq!(tree.find_neighbor(area, p1, FocusDir::Up), None);
    assert_eq!(tree.find_neighbor(area, p1, FocusDir::Down), None);

    assert_eq!(tree.find_neighbor(area, p2, FocusDir::Left), Some(p1));
    assert_eq!(tree.find_neighbor(area, p2, FocusDir::Down), Some(p3));
    assert_eq!(tree.find_neighbor(area, p2, FocusDir::Right), None);
    assert_eq!(tree.find_neighbor(area, p2, FocusDir::Up), None);

    assert_eq!(tree.find_neighbor(area, p3, FocusDir::Left), Some(p1));
    assert_eq!(tree.find_neighbor(area, p3, FocusDir::Up), Some(p2));
    assert_eq!(tree.find_neighbor(area, p3, FocusDir::Right), None);
    assert_eq!(tree.find_neighbor(area, p3, FocusDir::Down), None);
}

#[test]
fn resize_and_border_ratio_clamping() {
    let p1 = PaneId(1);
    let p2 = PaneId(2);
    let p3 = PaneId(3);

    let mut tree = LayoutNode::leaf(p1);
    tree.split_pane(p1, p2, SplitDir::Vertical, BorderId(1));
    tree.split_pane(p2, p3, SplitDir::Horizontal, BorderId(2));

    assert_eq!(
        tree.find_border_for_resize(p1, FocusDir::Right),
        Some(BorderId(1))
    );
    assert_eq!(tree.find_border_for_resize(p1, FocusDir::Down), None);
    assert_eq!(
        tree.find_border_for_resize(p2, FocusDir::Down),
        Some(BorderId(2))
    );
    assert_eq!(
        tree.find_border_for_resize(p3, FocusDir::Left),
        Some(BorderId(1))
    );

    assert!(tree.set_border_ratio(BorderId(1), 0.01));
    assert_eq!(tree.border_ratio(BorderId(1)), Some(MIN_SPLIT_RATIO));

    assert!(tree.set_border_ratio(BorderId(1), 0.99));
    assert_eq!(tree.border_ratio(BorderId(1)), Some(MAX_SPLIT_RATIO));

    assert!(!tree.set_border_ratio(BorderId(1), f32::NAN));
    assert!(!tree.set_border_ratio(BorderId(1), f32::INFINITY));
    assert!(!tree.set_border_ratio(BorderId(42), 0.5));

    assert!(tree.adjust_border_ratio(BorderId(1), -0.35));
    assert!((tree.border_ratio(BorderId(1)).unwrap() - 0.5).abs() < 1e-6);

    assert!(tree.adjust_border_ratio(BorderId(1), -10.0));
    assert_eq!(tree.border_ratio(BorderId(1)), Some(MIN_SPLIT_RATIO));
}

#[test]
fn extreme_tiny_terminals_never_panic_or_underflow() {
    let p1 = PaneId(1);
    let p2 = PaneId(2);
    let p3 = PaneId(3);

    let mut tree = LayoutNode::leaf(p1);
    tree.split_pane(p1, p2, SplitDir::Vertical, BorderId(1));
    tree.split_pane(p2, p3, SplitDir::Horizontal, BorderId(2));

    for (cols, rows) in [(10, 5), (2, 1), (1, 1), (0, 0), (4, 3)] {
        let area = workspace_area(cols, rows);
        let (panes, borders) = tree.compute_rects(area);
        assert_eq!(panes.len(), 3);
        assert_eq!(borders.len(), 2);
        assert_partition_invariant(area, &panes);
    }
}

#[test]
fn session_manager_lifecycle_and_layout_update() {
    let mut mgr = SessionManager::new();
    let (sid, _w1, p1) = mgr.create_session("main").unwrap();
    assert_eq!(
        mgr.get_session(sid).unwrap().windows[0].name,
        ""
    );
    assert_eq!(
        mgr.create_session("main"),
        Err(CoreError::SessionAlreadyExists("main".into()))
    );
    assert_eq!(mgr.find_session_id_by_name("main"), Some(sid));

    let (p2, b1) = mgr.split_pane(sid, Some(p1), SplitDir::Vertical).unwrap();
    assert!(mgr.set_border_ratio(sid, b1, 0.4).is_ok());

    let (w2_idx, _w2, p3) = mgr.new_window(sid, Some("logs".into())).unwrap();
    assert_eq!(w2_idx, 1);

    // Rename and verify list_sessions summary.
    mgr.rename_window(sid, 0, "editor").unwrap();
    assert_eq!(mgr.get_session(sid).unwrap().windows[0].name, "editor");
    // Clearing name with whitespace resets window name back to empty string.
    mgr.rename_window(sid, 0, "   ").unwrap();
    assert_eq!(mgr.get_session(sid).unwrap().windows[0].name, "");
    mgr.rename_window(sid, 0, "editor").unwrap();
    let summaries = mgr.list_sessions(|_| 2);
    assert_eq!(summaries.len(), 1);
    assert_eq!(summaries[0].window_count, 2);
    assert_eq!(summaries[0].pane_count, 3);
    assert_eq!(summaries[0].attached_clients, 2);

    // Focus pane in first window automatically switches active window.
    mgr.focus_pane(sid, p1).unwrap();
    let msg = mgr
        .build_layout_update(sid, 100, 30, |pane_id| PaneMetadata {
            title: format!("pane-{}", pane_id.0),
            scroll_offset: 0,
            scrollback_len: 100,
            modes: PaneModeFlags::default(),
            is_busy: pane_id == p2,
        })
        .unwrap();

    match msg {
        ServerMsg::LayoutUpdate {
            session_name,
            tabs,
            panes,
            borders,
        } => {
            assert_eq!(session_name, "main");
            assert_eq!(tabs.len(), 2);
            assert!(tabs[0].active);
            assert_eq!(tabs[0].name, "editor");
            assert_eq!(tabs[1].name, "logs");
            assert_eq!(panes.len(), 2);
            assert_eq!(borders.len(), 1);
            assert!(panes.iter().find(|p| p.pane_id == p1).unwrap().focused);
            assert_eq!(
                panes
                    .iter()
                    .find(|p| p.pane_id == p1)
                    .unwrap()
                    .display_index,
                1
            );
            assert_eq!(
                panes
                    .iter()
                    .find(|p| p.pane_id == p2)
                    .unwrap()
                    .display_index,
                2
            );
            assert!(panes.iter().find(|p| p.pane_id == p2).unwrap().is_busy);
        }
        other => panic!("unexpected message: {other:?}"),
    }

    // Close panes until session closes.
    assert_eq!(
        mgr.close_pane(sid, Some(p3)).unwrap(),
        ClosePaneOutcome::WindowClosed {
            active_window_idx: 0
        }
    );
    assert_eq!(
        mgr.close_pane(sid, Some(p2)).unwrap(),
        ClosePaneOutcome::Focused { focused_pane: p1 }
    );
    assert_eq!(
        mgr.close_pane(sid, Some(p1)).unwrap(),
        ClosePaneOutcome::SessionClosed { session_id: sid }
    );
    assert_eq!(mgr.find_session_id_by_name("main"), None);

    // Direct close_window flow.
    let (sid2, _, _) = mgr.create_session("tmp").unwrap();
    mgr.new_window(sid2, None).unwrap();
    assert_eq!(mgr.get_session(sid2).unwrap().windows[0].name, "");
    assert_eq!(mgr.get_session(sid2).unwrap().windows[1].name, "");
    assert_eq!(
        mgr.close_window(sid2, 1).unwrap(),
        CloseWindowResult::Closed {
            active_window_idx: 0
        }
    );
    assert_eq!(
        mgr.close_window(sid2, 0).unwrap(),
        CloseWindowResult::SessionEmpty
    );
    assert_eq!(mgr.find_session_id_by_name("tmp"), None);
}

#[test]
fn toggle_zoom_maximizes_restores_and_clears_on_split_or_remove() {
    let mut mgr = SessionManager::new();
    let (sid, _wid, p1) = mgr.create_session("work").unwrap();
    let (p2, _) = mgr.split_pane(sid, Some(p1), SplitDir::Vertical).unwrap();

    // Zoom active pane p2 -> LayoutUpdate exposes only p2 covering full workspace with no borders.
    assert_eq!(mgr.toggle_zoom(sid, None).unwrap(), Some(p2));
    let layout = mgr
        .build_layout_update(sid, 100, 30, |_| PaneMetadata::default())
        .unwrap();
    match layout {
        ServerMsg::LayoutUpdate {
            tabs,
            panes,
            borders,
            ..
        } => {
            assert!(tabs[0].zoomed);
            assert_eq!(panes.len(), 1);
            assert_eq!(panes[0].pane_id, p2);
            assert!(panes[0].zoomed);
            assert_eq!(panes[0].outer_rect.width, 100);
            assert_eq!(panes[0].outer_rect.height, 28);
            assert!(borders.is_empty());
        }
        _ => panic!("expected LayoutUpdate"),
    }

    // Focus direction does not switch away while zoomed.
    assert_eq!(
        mgr.focus_direction(sid, 100, 30, FocusDir::Left).unwrap(),
        None
    );

    // Toggle zoom again restores both panes and borders.
    assert_eq!(mgr.toggle_zoom(sid, Some(p2)).unwrap(), None);
    let restored = mgr
        .build_layout_update(sid, 100, 30, |_| PaneMetadata::default())
        .unwrap();
    match restored {
        ServerMsg::LayoutUpdate {
            tabs,
            panes,
            borders,
            ..
        } => {
            assert!(!tabs[0].zoomed);
            assert_eq!(panes.len(), 2);
            assert!(!panes.iter().any(|p| p.zoomed));
            assert_eq!(borders.len(), 1);
        }
        _ => panic!("expected LayoutUpdate"),
    }

    // Splitting while zoomed automatically clears zoom so the new pane is visible.
    assert_eq!(mgr.toggle_zoom(sid, Some(p1)).unwrap(), Some(p1));
    let (p3, _) = mgr.split_pane(sid, Some(p1), SplitDir::Horizontal).unwrap();
    let after_split = mgr
        .build_layout_update(sid, 100, 30, |_| PaneMetadata::default())
        .unwrap();
    match after_split {
        ServerMsg::LayoutUpdate { tabs, panes, .. } => {
            assert!(!tabs[0].zoomed);
            assert_eq!(panes.len(), 3);
            assert!(panes.iter().any(|p| p.pane_id == p3));
        }
        _ => panic!("expected LayoutUpdate"),
    }
}
