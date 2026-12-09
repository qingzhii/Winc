//! `accessibility` 的测试：添加的方法与 `AppKit` 中的声明签名一致、每个类只添加一次，以及各内容
//! 视图分别回答自己的选中内容。

use objc2::rc::autoreleasepool;

use super::*;
use crate::macos::files::rust_string;
use crate::macos::tests::method_encoding;

#[test]
fn added_methods_match_appkit_and_are_added_once() {
    let flag = format!("{}@:", Bool::ENCODING);
    let range = format!("{}@:", NSRange::ENCODING);
    for (selector, encoding) in [
        (sel!(isAccessibilityElement), flag.as_str()),
        (sel!(accessibilityRole), "@@:"),
        (sel!(accessibilitySelectedText), "@@:"),
        (sel!(accessibilitySelectedTextRange), range.as_str()),
    ] {
        assert_eq!(method_encoding(c"NSView", selector, true), encoding);
    }

    let class = objc2::runtime::ClassBuilder::new(c"WincAccessibilityTestView", class!(NSView))
        .unwrap()
        .register();
    add_methods(class);
    let imp = class
        .instance_method(sel!(accessibilitySelectedText))
        .unwrap()
        .implementation();
    // 再次添加不替换已有的实现。
    add_methods(class);
    let again = class
        .instance_method(sel!(accessibilitySelectedText))
        .unwrap()
        .implementation();
    assert_eq!(imp as usize, again as usize);
    let element = class.instance_method(sel!(isAccessibilityElement)).unwrap();
    // SAFETY: 方法是 `add_methods` 添加的 `is_element`，其签名与 `Flag` 一致。
    let element: Flag = unsafe { std::mem::transmute(element.implementation()) };
    assert_eq!(
        element(std::ptr::null_mut(), sel!(isAccessibilityElement)),
        Bool::YES
    );
}

#[test]
fn each_view_answers_its_own_selection() {
    let text = |key: usize| {
        autoreleasepool(|_| {
            let string = selected_text(key as *mut AnyObject, sel!(accessibilitySelectedText));
            // SAFETY: `selected_text` 返回自动释放的 NSString 或空指针；`as_ref` 判空，非空时
            // 在自动释放池内有效。
            let string = unsafe { string.as_ref() }.expect("返回了 NSString");
            // SAFETY: `string` 是有效的 NSString。
            unsafe { rust_string(string) }.unwrap()
        })
    };
    let range =
        |key: usize| selected_range(key as *mut AnyObject, sel!(accessibilitySelectedTextRange));
    let (one, two) = (0x1000, 0x2000);

    store(one, Some(((3, 2), Box::new(|| "选中".to_owned()))));
    store(two, Some(((0, 5), Box::new(|| "other".to_owned()))));
    assert_eq!(
        (text(one), range(one)),
        (
            "选中".to_owned(),
            NSRange {
                location: 3,
                length: 2
            }
        )
    );
    assert_eq!(text(two), "other");

    // 撤下之后报告没有选中：空文字、空范围。
    store(one, None);
    assert_eq!(
        (text(one), range(one)),
        (
            String::new(),
            NSRange {
                location: 0,
                length: 0
            }
        )
    );
    assert_eq!(text(two), "other");
    store(two, None);
}
