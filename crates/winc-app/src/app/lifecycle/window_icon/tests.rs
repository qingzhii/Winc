//! 窗口图标的测试：从提交的 ICO 中取出并解码 256 像素的图像。

use super::*;

#[test]
fn the_icon_is_the_256_pixel_image_of_the_ico() {
    let (pixels, width, height) = decode(largest_png(ICO).unwrap()).unwrap();
    assert_eq!((width, height), (256, 256));
    assert_eq!(pixels.len(), 256 * 256 * 4);
    assert!(window_icon().is_some());
}

#[test]
fn a_damaged_ico_gives_no_icon() {
    assert_eq!(largest_png(b""), None);
    assert_eq!(largest_png(b"\0\0\x01\0\x05\0"), None);
    // 目录项声称的数据超出文件末尾。
    let mut ico = vec![0, 0, 1, 0, 1, 0, 0, 0, 0, 0, 1, 0, 32, 0];
    ico.extend(100u32.to_le_bytes());
    ico.extend(22u32.to_le_bytes());
    assert_eq!(largest_png(&ico), None);
    assert_eq!(decode(b"not a png"), None);
}
