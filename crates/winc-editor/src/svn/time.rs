//! SVN 的时间：ISO 日期解析、本机时区的偏移与显示。
//!
//! `svn` 的 XML 输出里日期一律是 UTC（`2026-11-27T12:34:56.789012Z`），显示的本地时间在这里
//! 换算；公历日期的算法与提交时间显示（`winc-app` 的 `app/git/log/time.rs`）同源。

use std::time::{SystemTime, UNIX_EPOCH};

/// ISO 8601 的 UTC 日期（`2026-11-27T12:34:56.789012Z`）换成 Unix 秒；解析不出时为 `None`。
///
/// 秒以下的小数和时区后缀（`Z`）忽略：显示精确到分。
pub(super) fn parse_svn_date(text: &str) -> Option<i64> {
    let (date, rest) = text.split_once('T')?;
    let mut date = date.split('-');
    let (y, m, day) = (
        date.next()?.parse::<i64>().ok()?,
        date.next()?.parse::<i64>().ok()?,
        date.next()?.parse::<i64>().ok()?,
    );
    let mut clock = rest.trim_end_matches('Z').split(':');
    let (h, min) = (
        clock.next()?.parse::<i64>().ok()?,
        clock.next()?.parse::<i64>().ok()?,
    );
    let sec = clock
        .next()
        .and_then(|sec| sec.split('.').next())
        .and_then(|sec| sec.parse::<i64>().ok())
        .unwrap_or(0);
    Some(days_from_civil(y, m, day) * 86_400 + h * 3600 + min * 60 + sec)
}

/// `days` 天前的日期的 UTC 写法（`2026-11-20`），日志按日期起点筛选时用。
pub(super) fn days_ago(days: u32) -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs()) as i64;
    let (y, m, d) = civil_from_days(now.div_euclid(86_400) - i64::from(days));
    format!("{y:04}-{m:02}-{d:02}")
}

/// 本机时区与 UTC 的差（秒，东八区是 28800）。
///
/// 显示的「今天」「昨天」按这个偏移算，与 git 侧的 `format-local` 效果一致。
pub(super) fn utc_offset() -> i64 {
    #[cfg(unix)]
    {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs()) as libc::time_t;
        let mut tm = std::mem::MaybeUninit::<libc::tm>::zeroed();
        // SAFETY: `localtime_r` 只读 `now`、只写传入的结构体，失败时返回空指针。
        #[allow(unsafe_code)]
        if unsafe { libc::localtime_r(&now, tm.as_mut_ptr()).is_null() } {
            return 0;
        }
        // SAFETY: 调用成功时结构体已初始化。
        #[allow(unsafe_code)]
        let tm = unsafe { tm.assume_init() };
        // `tm_gmtoff` 是 `c_long`：64 位平台上就是 `i64`，32 位上经这里的转换拓宽。
        tm.tm_gmtoff as i64
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Time::GetTimeZoneInformation;
        let mut zone = std::mem::MaybeUninit::zeroed();
        // SAFETY: `GetTimeZoneInformation` 只写传入的结构体，不会失败。
        #[allow(unsafe_code)]
        let mode = unsafe { GetTimeZoneInformation(zone.as_mut_ptr()) };
        // SAFETY: 调用后结构体已初始化。
        #[allow(unsafe_code)]
        let zone = unsafe { zone.assume_init() };
        // Bias 是「UTC − 本地时间」（分钟，东八区为 −480）：本地 = UTC − Bias，夏令时再减去
        // DaylightBias（通常 −60）。
        // 返回值 0=UNKNOWN、1=STANDARD、2=DAYLIGHT（常量名在各版本的位置不同，直接比较数值）。
        let mut offset = -zone.Bias * 60;
        if mode == 1 {
            offset -= zone.StandardBias * 60;
        } else if mode == 2 {
            offset -= zone.DaylightBias * 60;
        }
        i64::from(offset)
    }
}

/// Unix 秒 `time` 在与 UTC 差 `offset` 秒的时区里的写法「2026-11-27 14:32」。
pub(super) fn local_text(time: i64, offset: i64) -> String {
    let local = time + offset;
    let (days, secs) = (local.div_euclid(86_400), local.rem_euclid(86_400));
    let (y, m, d) = civil_from_days(days);
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}",
        secs / 3600,
        secs % 3600 / 60
    )
}

/// 公历日期是 1970-01-01 之后第几天（Howard Hinnant 的算法）。
pub(super) fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// 1970-01-01 之后第 `days` 天的（年，月，日）（Howard Hinnant 的算法）。
pub(super) fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}
