//! 展开前台窗格时各拆分的比例：前台所在的一侧最大，另一侧为最小尺寸，其余拆分不小于最小尺寸。

use super::*;
use crate::app::workspace::panes::split_area;

fn pane(id: u32) -> Node {
    Node::Pane(PaneId(id))
}

fn split(axis: Axis, share: f32, first: Node, second: Node) -> Node {
    Node::Split {
        axis,
        share,
        first: Box::new(first),
        second: Box::new(second),
    }
}

/// 按 `axis` 拆成 `first`、`second`、长 `size`、保存的比例为 `share` 的拆分展开 `front` 时两侧
/// 的长度；按保存的比例划分时为 `None`。
fn expanded_lengths(
    axis: Axis,
    (size, share): (f32, f32),
    first: &Node,
    second: &Node,
    front: u32,
) -> Option<(f32, f32)> {
    let share = expanded_share(axis, size, share, first, second, PaneId(front))?;
    let area = match axis {
        Axis::Row => Rect::new(0.0, 0.0, size, 500.0),
        Axis::Column => Rect::new(0.0, 0.0, 500.0, size),
    };
    let (a, _, b) = split_area(area, axis, share);
    Some(match axis {
        Axis::Row => (a.w, b.w),
        Axis::Column => (a.h, b.h),
    })
}

#[test]
fn the_minimum_extent_adds_up_along_the_axis_and_takes_the_larger_across_it() {
    assert_eq!(min_extent(&pane(0), Axis::Row), PANE_MIN);
    assert_eq!(min_extent(&pane(0), Axis::Column), PANE_MIN);
    let side_by_side = split(Axis::Row, 0.5, pane(0), pane(1));
    assert_eq!(
        min_extent(&side_by_side, Axis::Row),
        2.0 * PANE_MIN + DIVIDER
    );
    assert_eq!(min_extent(&side_by_side, Axis::Column), PANE_MIN);
    // 左边一个，右边上下两个：横向是两列，纵向是右边的两行。
    let nested = split(
        Axis::Row,
        0.5,
        pane(0),
        split(Axis::Column, 0.5, pane(1), pane(2)),
    );
    assert_eq!(min_extent(&nested, Axis::Row), 2.0 * PANE_MIN + DIVIDER);
    assert_eq!(min_extent(&nested, Axis::Column), 2.0 * PANE_MIN + DIVIDER);
}

#[test]
fn the_expanded_side_takes_the_rest_and_the_other_side_its_minimum() {
    let (a, b) = (pane(0), pane(1));
    assert_eq!(
        expanded_lengths(Axis::Row, (1000.0, 0.5), &a, &b, 0),
        Some((1000.0 - DIVIDER - PANE_MIN, PANE_MIN))
    );
    assert_eq!(
        expanded_lengths(Axis::Column, (700.0, 0.5), &a, &b, 1),
        Some((PANE_MIN, 700.0 - DIVIDER - PANE_MIN))
    );
    // 长度不是整数时前一半取整，后一半不小于最小尺寸。
    let (first, second) = expanded_lengths(Axis::Row, (1000.5, 0.5), &a, &b, 0).unwrap();
    assert_eq!(first, 839.0);
    assert!(second >= PANE_MIN);
}

#[test]
fn splits_without_the_front_pane_keep_their_share_but_not_below_the_minimums() {
    let (a, b) = (pane(0), pane(1));
    // 保存的比例已使两侧都不小于最小尺寸：照原样。
    assert_eq!(expanded_lengths(Axis::Row, (1000.0, 0.5), &a, &b, 7), None);
    assert_eq!(
        expanded_lengths(Axis::Column, (800.0, 0.2), &a, &b, 7),
        None
    );
    // 越过最小尺寸的一侧拉回到最小尺寸。
    assert_eq!(
        expanded_lengths(Axis::Column, (800.0, 0.9), &a, &b, 7),
        Some((800.0 - DIVIDER - PANE_MIN, PANE_MIN))
    );
    assert_eq!(
        expanded_lengths(Axis::Row, (1000.0, 0.05), &a, &b, 7),
        Some((PANE_MIN, 1000.0 - DIVIDER - PANE_MIN))
    );
}

#[test]
fn nested_splits_squeeze_to_the_minimum_of_the_whole_other_side() {
    // 同向嵌套：右边是左右两个窗格，压小时至少放得下两个。
    let same = split(Axis::Row, 0.5, pane(1), pane(2));
    assert_eq!(
        expanded_lengths(Axis::Row, (1000.0, 0.5), &pane(0), &same, 0),
        Some((
            1000.0 - 2.0 * DIVIDER - 2.0 * PANE_MIN,
            2.0 * PANE_MIN + DIVIDER
        ))
    );
    assert_eq!(
        expanded_lengths(Axis::Row, (1000.0, 0.5), &pane(0), &same, 2),
        Some((PANE_MIN, 1000.0 - DIVIDER - PANE_MIN))
    );
    // 异向嵌套：右边是上下两个窗格，横向压到一个窗格的宽度。
    let across = split(Axis::Column, 0.5, pane(1), pane(2));
    assert_eq!(
        expanded_lengths(Axis::Row, (1000.0, 0.5), &pane(0), &across, 0),
        Some((1000.0 - DIVIDER - PANE_MIN, PANE_MIN))
    );
}

#[test]
fn splits_too_small_for_both_minimums_keep_their_saved_share() {
    let (a, b) = (pane(0), pane(1));
    let need = 2.0 * PANE_MIN + DIVIDER;
    assert!(expanded_lengths(Axis::Row, (need, 0.5), &a, &b, 0).is_some());
    for front in [0, 7] {
        assert_eq!(
            expanded_share(Axis::Row, need - 1.0, 0.9, &a, &b, PaneId(front)),
            None
        );
    }
    let same = split(Axis::Row, 0.5, pane(1), pane(2));
    assert_eq!(
        expanded_share(
            Axis::Row,
            3.0 * PANE_MIN + DIVIDER,
            0.5,
            &a,
            &same,
            PaneId(0)
        ),
        None
    );
}
