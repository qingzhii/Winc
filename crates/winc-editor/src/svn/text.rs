//! SVN 的非 XML 文本使用本机编码；不能据此转换 `cat` 返回的文件字节。

pub(super) fn native(bytes: &[u8]) -> String {
    if let Ok(text) = std::str::from_utf8(bytes) {
        return text.to_owned();
    }
    #[cfg(windows)]
    {
        decode(bytes, windows_sys::Win32::Globalization::CP_ACP)
    }
    #[cfg(not(windows))]
    {
        String::from_utf8_lossy(bytes).into_owned()
    }
}

#[cfg(windows)]
#[allow(unsafe_code)]
fn decode(bytes: &[u8], codepage: u32) -> String {
    use windows_sys::Win32::Globalization::MultiByteToWideChar;
    let Ok(len) = i32::try_from(bytes.len()) else {
        return String::from_utf8_lossy(bytes).into_owned();
    };
    if len == 0 {
        return String::new();
    }
    // SAFETY: 输入指针在 len 字节内有效；第一次调用只查询所需的 UTF-16 长度。
    let needed =
        unsafe { MultiByteToWideChar(codepage, 0, bytes.as_ptr(), len, std::ptr::null_mut(), 0) };
    if needed <= 0 {
        return String::from_utf8_lossy(bytes).into_owned();
    }
    let mut wide = vec![0; needed as usize];
    // SAFETY: 输出缓冲区恰好按上一次调用返回的长度分配，输入在调用期间不变。
    let written =
        unsafe { MultiByteToWideChar(codepage, 0, bytes.as_ptr(), len, wide.as_mut_ptr(), needed) };
    String::from_utf16_lossy(&wide[..written as usize])
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn native_path_codepages() {
        let path = "百分% 空 格.txt";
        let (gbk, _, errors) = encoding_rs::GBK.encode(path);
        assert!(!errors);
        assert_eq!(decode(&gbk, 936), path);
        assert_eq!(decode(path.as_bytes(), 65001), path);
        assert_eq!(
            native("SVN operation failed".as_bytes()),
            "SVN operation failed"
        );
    }
}
