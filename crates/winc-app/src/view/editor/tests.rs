//! 编辑区中词语标记与可见选区的测试。

use winc_core::Selection;
use winc_editor::{Document, DocumentId};

use super::*;

/// 回归：光标所在的词不限长度，停在一长串没有分隔的字符里时，每个可见行都拿它逐处比较。
#[test]
fn long_words_under_the_caret_are_not_marked() {
    let long = "x".repeat(10_000);
    let mut doc = Document::from_text(DocumentId(1), &format!("{long} {long}\n"));
    doc.selection = Selection::point(5_000);
    assert!(Occurrences::of(&doc).is_none());
    // 上限以内的词仍然标注。
    let word = "y".repeat(200);
    let mut doc = Document::from_text(DocumentId(2), &format!("{word} {word}\n"));
    doc.selection = Selection::point(3);
    assert!(Occurrences::of(&doc).is_some());
}

/// 回归：每帧把全部其余选区逐个与可见范围比较（光标可能有上万个）。
///
/// 二分找出的一段与逐个比较的结果相同。
#[test]
fn visible_selections_match_a_linear_filter() {
    let mut seed = 0x5eed_u64;
    let mut next = |n: u64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        ((seed >> 33) % n) as usize
    };
    for _ in 0..2_000 {
        // 按位置排好、互不重叠的选区（可以是光标）。
        let mut all = Vec::new();
        let mut at = next(3);
        for _ in 0..next(12) {
            let len = next(4);
            all.push(Selection::new(at, at + len));
            at += len + 1 + next(3);
        }
        let start = next(at as u64 + 2);
        let shown = start..=start + next(10);
        let expected: Vec<Selection> = all
            .iter()
            .filter(|s| s.to() >= *shown.start() && s.from() <= *shown.end())
            .copied()
            .collect();
        assert_eq!(
            area::visible_selections(&all, &shown),
            expected,
            "{all:?} {shown:?}"
        );
    }
}
