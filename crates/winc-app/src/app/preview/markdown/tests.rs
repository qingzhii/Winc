//! `markdown` 的测试：等待后台解析、读图和绘制完成的辅助方法，下载的 SVG 徽章绘制文字，以及
//! 专注模式的分段。

use super::*;

impl MarkdownPreview {
    /// 测试用：后台还有没做完的解析、读图或画图。
    pub fn is_busy(&self) -> bool {
        self.pending.is_some()
            || self.images.values().any(|slot| match slot {
                ImageSlot::Loading => true,
                ImageSlot::Ready { drawing, .. } => !drawing.is_empty(),
                ImageSlot::Failed => false,
            })
    }

    /// 测试用：等一个后台结果，最多等 10 秒。
    fn wait(&self) -> Option<Done> {
        self.receiver
            .recv_timeout(std::time::Duration::from_secs(10))
            .ok()
    }
}

impl App {
    /// 测试用：等后台正在做的解析、读图和绘制全部完成并收下结果（绘制一帧可能又提出新的
    /// 任务，调用方再次调用）。
    pub(crate) fn wait_for_markdown(&mut self) {
        self.advance_markdown();
        while self.preview.markdown.is_busy() {
            let done = self.preview.markdown.wait().expect("Markdown 预览超时");
            // 放回通道，按正常路径收下。
            let _ = self.preview.markdown.sender.send(done);
            self.poll_markdown();
        }
    }
}

#[test]
fn file_links_stay_local() {
    let doc = Path::new("/repo/docs/README.md");
    assert_eq!(
        local_target(doc, "file:///Applications/Calculator.app"),
        Some(PathBuf::from("/Applications/Calculator.app"))
    );
    assert_eq!(
        local_target(doc, "file://host/a%20b.md#top"),
        Some(PathBuf::from("/a b.md"))
    );
    assert_eq!(
        local_target(doc, "guide.md"),
        Some(PathBuf::from("/repo/docs/guide.md"))
    );
    for url in ["https://a.dev", "smb://host/share", "mailto:a@b.c", ""] {
        assert_eq!(local_target(doc, url), None, "{url}");
    }
}

#[cfg(windows)]
#[test]
fn windows_drive_uris_stay_local() {
    let doc = Path::new(r"C:\repo\README.md");
    assert_eq!(
        local_target(doc, "file:///D:/docs/a%20b.md"),
        Some(PathBuf::from("D:/docs/a b.md"))
    );
}

#[test]
fn focus_covers_paragraphs_and_single_table_rows() {
    let sample = concat!(
        "A paragraph\n",      // 0
        "continued here.\n",  // 1
        "| Name | Value |\n", // 2
        "| --- | --- |\n",    // 3
        "| Apple | 3 |\n",    // 4
        "\n",                 // 5
        "> Name | Value\n",   // 6
        "> --- | ---\n",      // 7
        "> Pear | 4\n",       // 8
    );
    let rope = ropey::Rope::from_str(sample);
    // 光标所在的行，专注的首行和末行。
    let cases = [(1, (0, 1)), (2, (2, 2)), (4, (4, 4)), (8, (8, 8))];
    for (line, range) in cases {
        let at = rope.line_to_char(line);
        assert_eq!(paragraph_lines(&rope, at), range, "第 {line} 行");
    }
}
