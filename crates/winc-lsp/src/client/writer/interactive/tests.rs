//! 交互请求编码的测试。

use super::*;
use crate::json::Value;
use crate::{Diagnostic, DiagnosticTags, Severity};

/// 返回从 `line` 行 `start` 列到 `end` 列的协议范围。
fn span(line: usize, start: usize, end: usize) -> Range {
    Range {
        start: Position {
            line,
            character: start,
        },
        end: Position {
            line,
            character: end,
        },
    }
}

/// 代码操作的上下文按协议写回诊断的级别、来源、编号和标记。
#[test]
fn code_action_context_echoes_diagnostic_tags() {
    let diagnostic = Diagnostic {
        range: span(0, 3, 6),
        severity: Some(Severity::Hint),
        message: "unused import".into(),
        source: Some("rustc".into()),
        code: Some("unused_imports".into()),
        tags: DiagnosticTags {
            unnecessary: true,
            deprecated: true,
        },
    };
    let request = InteractiveRequest::Actions {
        range: span(0, 3, 3),
        diagnostics: vec![diagnostic.clone()],
    };
    let mut out = String::new();
    encode(&mut out, 7, "file:///a.rs", &request);
    let value = Value::parse(&out).unwrap();
    let item = value
        .field("params")
        .and_then(|params| params.field("context"))
        .and_then(|context| context.field("diagnostics"))
        .and_then(Value::array)
        .and_then(|mut items| items.next())
        .unwrap();
    assert_eq!(item.field("tags").unwrap().0, "[1,2]");
    assert_eq!(item.field("severity").unwrap().0, "4");
    assert_eq!(item.field("source").and_then(Value::text).unwrap(), "rustc");
    assert_eq!(
        item.field("code").and_then(Value::text).unwrap(),
        "unused_imports"
    );

    let mut plain = String::new();
    let request = InteractiveRequest::Actions {
        range: span(0, 3, 3),
        diagnostics: vec![Diagnostic {
            tags: DiagnosticTags::default(),
            ..diagnostic
        }],
    };
    encode(&mut plain, 8, "file:///a.rs", &request);
    assert!(!plain.contains("\"tags\""));
}

/// 文档高亮请求带文档 URI 和位置。
#[test]
fn document_highlight_request_names_the_position() {
    let mut out = String::new();
    let at = Position {
        line: 4,
        character: 9,
    };
    encode(
        &mut out,
        3,
        "file:///a.rs",
        &InteractiveRequest::Highlights(at),
    );
    let value = Value::parse(&out).unwrap();
    assert_eq!(
        value.field("method").and_then(Value::text).as_deref(),
        Some("textDocument/documentHighlight")
    );
    let params = value.field("params").unwrap();
    assert_eq!(
        params.field("position").unwrap().0,
        r#"{"line":4,"character":9}"#
    );
    assert_eq!(
        params
            .field("textDocument")
            .and_then(|doc| doc.field("uri"))
            .and_then(Value::text)
            .as_deref(),
        Some("file:///a.rs")
    );
}

/// 内联提示按范围请求；获取详情时原样发回服务器给出的提示。
#[test]
fn inlay_hint_requests_name_the_range_and_echo_the_hint() {
    let mut out = String::new();
    encode(
        &mut out,
        4,
        "file:///a.rs",
        &InteractiveRequest::InlayHints(span(2, 0, 9)),
    );
    let value = Value::parse(&out).unwrap();
    assert_eq!(
        value.field("method").and_then(Value::text).as_deref(),
        Some("textDocument/inlayHint")
    );
    assert_eq!(
        value
            .field("params")
            .and_then(|p| p.field("range"))
            .unwrap()
            .0,
        r#"{"start":{"line":2,"character":0},"end":{"line":2,"character":9}}"#
    );

    let original = r#"{"position":{"line":0,"character":1},"label":"x","data":7}"#;
    let hint = crate::protocol::inlay_hint(Value::parse(original).unwrap()).unwrap();
    out.clear();
    encode(
        &mut out,
        5,
        "file:///a.rs",
        &InteractiveRequest::ResolveInlay(Box::new(hint)),
    );
    let value = Value::parse(&out).unwrap();
    assert_eq!(
        value.field("method").and_then(Value::text).as_deref(),
        Some("inlayHint/resolve")
    );
    assert_eq!(value.field("params").unwrap().0, original);
}
