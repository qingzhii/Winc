use super::*;

/// 每个字符宽 10 逻辑像素、行高 18 逻辑像素的样本：一段正文折成两行（含一个链接），之后是
/// 分隔线和两行代码。
fn sample() -> TextMap {
    let mut map = TextMap::default();
    let prose = "Returns the value of the item.";
    let link = vec![(12..17, "https://example.com/value".to_owned())];
    let para = map.push_para(Some(prose), &link);
    // 在 `of` 之前折行：第一行 `Returns the value `，第二行 `of the item.`。
    map.push_row(para, 0..18, (0.0, 18.0), &[10.0; 18]);
    map.push_row(para, 18..prose.len(), (18.0, 18.0), &[10.0; 12]);
    map.push_para(None, &[]);
    let first = map.push_para(Some("let x = 1;"), &[]);
    map.push_row(first, 0..10, (45.0, 18.0), &[10.0; 10]);
    let second = map.push_para(Some("x + 1"), &[]);
    map.push_row(second, 0..5, (63.0, 18.0), &[10.0; 5]);
    map
}

fn pos(section: usize, para: usize, byte: usize) -> TipPos {
    TipPos {
        section,
        para,
        byte,
    }
}

#[test]
fn copied_text_follows_the_source_not_the_wrapped_rows() {
    let map = sample();
    let maps = [&map];
    // 跨越折行处：同一段落中的文字连续，不插入换行。
    assert_eq!(
        selected_text(&maps, pos(0, 0, 12), pos(0, 0, 24)),
        "value of the"
    );
    // 跨越分隔线和代码行：段落之间以换行连接，分隔线不计入。
    assert_eq!(
        selected_text(&maps, pos(0, 0, 18), pos(0, 3, 5)),
        "of the item.\nlet x = 1;\nx + 1"
    );
    // 止于下一段的开头时不多出换行。
    assert_eq!(selected_text(&maps, pos(0, 2, 4), pos(0, 3, 0)), "x = 1;");
    assert_eq!(
        selected_text(&maps, pos(0, 2, 0), pos(0, 2, 10)),
        "let x = 1;"
    );
}
