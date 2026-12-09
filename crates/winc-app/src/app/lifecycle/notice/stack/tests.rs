//! `stack` 的测试：新提示排在上面、同一来源原地更新、相同内容只延长期限、超过上限时收起最早的
//! 一条、常驻的提示不受上限和到期影响、指针停留时推迟到期。

use super::*;

fn posted(text: &str, life: Option<u64>) -> Posted {
    Posted {
        key: None,
        kind: NoticeKind::Info,
        text: text.to_owned(),
        detail: None,
        action: None,
        life: life.map(Duration::from_secs),
    }
}

fn texts(notices: &Notices) -> Vec<&str> {
    notices
        .cards()
        .iter()
        .map(|card| card.text.as_str())
        .collect()
}

#[test]
fn a_source_keeps_one_notice_and_updates_it_in_place() {
    let now = Instant::now();
    let mut notices = Notices::default();
    let pinned = |text: &str| Posted {
        key: Some(NoticeKey::Copy),
        action: Some(NoticeAction::CancelCopy),
        ..posted(text, None)
    };
    let first = notices.post(pinned("10%"), now, None, None);
    notices.post(posted("saved", Some(5)), now, None, None);
    // 同一来源的更新留在原来的位置，编号不变。
    assert_eq!(notices.post(pinned("20%"), now, None, None), first);
    assert_eq!(texts(&notices), ["saved", "20%"]);
    assert!(notices.shows(NoticeKey::Copy));

    // 常驻的提示不会到期，由来源撤下。
    notices.expire(now + Duration::from_secs(60), None);
    assert_eq!(texts(&notices), ["20%"]);
    assert!(notices.dismiss(NoticeKey::Copy, None));
    assert!(!notices.shows(NoticeKey::Copy));
    assert!(!notices.dismiss(NoticeKey::Copy, None));
}

#[test]
fn taking_the_action_removes_the_notice() {
    let now = Instant::now();
    let mut notices = Notices::default();
    let with = Posted {
        action: Some(NoticeAction::GitOutput),
        ..posted("push failed", Some(10))
    };
    let id = notices.post(with, now, None, None);
    assert_eq!(notices.action(), Some(&NoticeAction::GitOutput));
    assert_eq!(notices.take_action(id), Some(NoticeAction::GitOutput));
    assert!(notices.get(id).is_none());
}

#[test]
fn timed_notices_enter_the_history_once() {
    let now = Instant::now();
    let mut notices = Notices::default();
    let busy = Posted {
        key: Some(NoticeKey::Copy),
        action: Some(NoticeAction::CancelCopy),
        ..posted("copying", None)
    };
    notices.post(busy, now, None, None);
    notices.post(posted("saved", Some(5)), now, None, None);
    notices.post(posted("saved", Some(5)), now, None, None);
    notices.post(posted("failed", Some(5)), now, None, None);
    let logged: Vec<&str> = notices.history().iter().map(|l| l.text.as_str()).collect();
    assert_eq!(logged, ["failed", "saved"]);

    for i in 0..HISTORY_LEN + 5 {
        notices.post(posted(&i.to_string(), Some(5)), now, None, None);
    }
    assert_eq!(notices.history().len(), HISTORY_LEN);
    assert_eq!(notices.history()[0].text, (HISTORY_LEN + 4).to_string());
}

#[test]
fn unseen_warnings_and_errors_are_missed_until_reviewed() {
    let now = Instant::now();
    let later = now + Duration::from_secs(60);
    let kinded = |kind, text: &str| Posted {
        kind,
        ..posted(text, Some(5))
    };
    let mut notices = Notices::default();
    // 一般的信息到期不算错过；关闭的、指针停留过的警告不算错过。
    notices.post(kinded(NoticeKind::Info, "copied"), now, None, None);
    let closed = notices.post(kinded(NoticeKind::Warning, "closed"), now, None, None);
    notices.close(closed, None);
    notices.post(kinded(NoticeKind::Warning, "seen"), now, None, None);
    notices.hold(now);
    notices.expire(later, None);
    assert_eq!(notices.missed(), None);

    // 未经查看即到期：记下最严重的种类。
    notices.post(kinded(NoticeKind::Error, "failed"), now, None, None);
    notices.post(kinded(NoticeKind::Warning, "partial"), now, None, None);
    notices.expire(later, None);
    assert_eq!(notices.missed(), Some(NoticeKind::Error));
    notices.reviewed();
    assert_eq!(notices.missed(), None);
}
