//! 图片预览绘制的测试：图片位于预览区域内的部分，以及测试辅助。

use super::*;

#[test]
fn sizes_shrink_in_proportion_to_the_longest_edge_limit() {
    assert_eq!(bounded((1824, 1216), 8192), (1824, 1216));
    assert_eq!(bounded((8192, 100), 8192), (8192, 100));
    // 超过上限时按比例缩小，长边等于上限，短边至少为 1。
    assert_eq!(bounded((16_384, 8192), 8192), (8192, 4096));
    assert_eq!(bounded((3000, 12_288), 8192), (2000, 8192));
    assert_eq!(bounded((131_072, 1), 8192), (8192, 1));
    assert_eq!(bounded((7296, 4864), 1024), (1024, 682));
}

impl PictureCache {
    /// 返回按显示大小光栅化的部分。
    ///
    /// # Panics
    ///
    /// 尚未光栅化时 panic。
    pub(crate) fn sharp(&self) -> &Raster {
        self.sharp.as_ref().expect("已光栅化")
    }

    /// 返回缓存的位图的宽度（物理像素）。
    pub(crate) fn width(&self) -> u32 {
        self.sharp().pixels.width
    }
}
