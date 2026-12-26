//! ZIP / RAR 条目修改时间的换算。
//!
//! DOS 时间没有时区信息，惯例是**打包机器的本地时间**，精度 2 秒；ZIP 的扩展时间戳字段
//! （0x5455，"UT"）存的才是 UTC。因此读取时优先用 UT，没有才把 DOS 时间按本地时区解释；
//! 写入时两者都写。
//!
//! 本地时区用 `chrono` 而不是 `time`：后者在 macOS / Linux 的多线程进程里拒绝读取本地时区
//! （`localtime_r` 与 `setenv` 存在竞争），而引擎总是跑在多线程进程里。`chrono` 自行解析系统
//! 时区数据，不受此限制，并按给定时刻（而非当前）判断夏令时。

use chrono::{DateTime, Datelike, Duration, Local, NaiveDate, NaiveDateTime, TimeZone, Timelike};
use std::time::{Duration as StdDuration, SystemTime, UNIX_EPOCH};
use zip::extra_fields::ExtraField;

/// 扩展时间戳字段的 header ID。
pub(crate) const UT_HEADER_ID: u16 = 0x5455;

/// Unix 秒 → 系统时间；归档里的时间不可信，超出平台可表示范围时返回 `None`。
pub(crate) fn system_time(secs: i64) -> Option<SystemTime> {
    let offset = StdDuration::from_secs(secs.unsigned_abs());
    if secs >= 0 {
        UNIX_EPOCH.checked_add(offset)
    } else {
        UNIX_EPOCH.checked_sub(offset)
    }
}

/// 系统时间 → Unix 秒，向下取整（1970 年以前的小数秒也是）。
pub(crate) fn unix_seconds(t: SystemTime) -> i64 {
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs() as i64,
        Err(e) => {
            let d = e.duration();
            -(d.as_secs() as i64) - i64::from(d.subsec_nanos() > 0)
        }
    }
}

/// 本地墙上时间 → Unix 秒。
fn local_to_unix(naive: NaiveDateTime) -> Option<i64> {
    // 夏令时结束时重复的那一小时取较早的一次。
    if let Some(t) = Local.from_local_datetime(&naive).earliest() {
        return Some(t.timestamp());
    }
    // 夏令时开始时被跳过的那一小时：沿用跳变前的偏移，与 mktime 的常见行为一致。
    let before = Local
        .offset_from_local_datetime(&(naive - Duration::days(1)))
        .earliest()?;
    Some(naive.and_utc().timestamp() - i64::from(before.local_minus_utc()))
}

/// 32 位 DOS 时间（高 16 位日期、低 16 位时间）→ Unix 秒。
///
/// libunrar 的 `FileTime` 来自 `RarTime::GetDos()`，它先转成本地时间再打包，RAR4 / RAR5 皆然。
pub(crate) fn dos_to_unix(dos: u32) -> Option<i64> {
    if dos == 0 {
        return None;
    }
    let date = NaiveDate::from_ymd_opt(
        (dos >> 25) as i32 + 1980,
        (dos >> 21) & 0x0F,
        (dos >> 16) & 0x1F,
    )?;
    local_to_unix(date.and_hms_opt((dos >> 11) & 0x1F, (dos >> 5) & 0x3F, (dos & 0x1F) * 2)?)
}

/// 条目 UT 字段里的修改时间。
///
/// 该字段是有符号 32 位，但有的工具按无符号写 2038 年以后的时间；最高位为 1 时含义不明，
/// 当作没有，改用 DOS 时间。
pub(crate) fn zip_ut_mtime<R: std::io::Read>(f: &zip::read::ZipFile<'_, R>) -> Option<i64> {
    f.extra_data_fields()
        .find_map(|field| match field {
            ExtraField::ExtendedTimestamp(ts) => ts.mod_time(),
            _ => None,
        })
        .and_then(|secs| i32::try_from(secs).ok())
        .map(i64::from)
}

/// ZIP 条目的修改时间（Unix 秒）：优先 UT，其次按本地时间解释的 DOS 时间。
pub(crate) fn zip_mtime<R: std::io::Read>(f: &zip::read::ZipFile<'_, R>) -> Option<i64> {
    zip_ut_mtime(f).or_else(|| {
        let dt = f.last_modified()?;
        let date =
            NaiveDate::from_ymd_opt(dt.year().into(), dt.month().into(), dt.day().into())?;
        local_to_unix(date.and_hms_opt(
            dt.hour().into(),
            dt.minute().into(),
            dt.second().into(),
        )?)
    })
}

/// Unix 秒 → 写入 ZIP 的本地 DOS 时间；超出 1980–2107 年时返回 `None`。
pub(crate) fn unix_to_zip(secs: i64) -> Option<zip::DateTime> {
    let t = DateTime::from_timestamp(secs, 0)?.with_timezone(&Local);
    zip::DateTime::from_date_and_time(
        u16::try_from(t.year()).ok()?,
        t.month() as u8,
        t.day() as u8,
        t.hour() as u8,
        t.minute() as u8,
        t.second() as u8,
    )
    .ok()
}

/// UT 字段内容（只含修改时间）。1970–2038 年之外的时间无法无歧义地表示，返回 `None`。
pub(crate) fn ut_field(secs: i64) -> Option<[u8; 5]> {
    let secs = i32::try_from(secs).ok().filter(|s| *s >= 0)?;
    let mut data = [0u8; 5];
    data[0] = 0b001; // 仅修改时间
    data[1..].copy_from_slice(&secs.to_le_bytes());
    Some(data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_time_round_trips_and_rejects_overflow() {
        for secs in [0, 1, -1, 1_798_037_760, -86_400] {
            assert_eq!(unix_seconds(system_time(secs).unwrap()), secs);
        }
        let half = UNIX_EPOCH - StdDuration::from_millis(500);
        assert_eq!(unix_seconds(half), -1);
        // 只要求不 panic；能否表示取决于平台。
        let _ = system_time(i64::MAX);
        let _ = system_time(i64::MIN);
    }
}
