//! 文本截短的测试：`fit` 保留的字数与宽度上限，以及路径截短后保留文件名。

use cpui_render::{Font, Renderer};

use super::*;

/// 返回鼠标所在元素的提示（提示所依附的区域与文字）；见 `workspace::panel::tooltip`。
#[cfg(unix)]
pub(crate) fn tooltip(app: &App) -> Option<(Rect, String)> {
    workspace::panel::tooltip(app)
}

/// 回归：`fit` 按字符截，带肤色的 emoji、旗帜会被切开，留下半个。
#[test]
fn fit_never_splits_a_grapheme() {
    let mut renderer =
        Renderer::offscreen(10.0, 10.0, 2.0, Color::hex(0)).expect("测试机上有系统字体");
    renderer.draw(|frame| {
        let size = 13.0;
        let text = "👍🏽👍🏽👍🏽👍🏽e\u{301}e\u{301}e\u{301}";
        let full = frame.measure(Font::ui(size), text);
        for step in 1..20 {
            let max = full * step as f32 / 20.0;
            for middle in [false, true] {
                let out = fit(frame, text, size, max, middle).into_owned();
                let (head, tail) = out.split_once('…').unwrap_or((&out, ""));
                // 截下的两段都是整个字素：开头在原文的字素边界上结束，结尾从字素边界开始。
                let bounds: Vec<usize> = text
                    .grapheme_indices(true)
                    .map(|(i, _)| i)
                    .chain([text.len()])
                    .collect();
                assert!(bounds.contains(&head.len()), "{out:?}");
                assert!(bounds.contains(&(text.len() - tail.len())), "{out:?}");
            }
        }
    });
}
