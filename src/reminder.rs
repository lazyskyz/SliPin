//! 行内 `@时间` 提醒：在便签正文任意行标记时刻，实现「指定提醒哪一条」。
//!
//! 支持以下写法（@ 前不能是 ASCII 字母/数字/._-，避免误伤邮箱；@ 后必须是时间样式）：
//! - `@HH:MM` —— 今天 HH:MM；若已过，自动顺延到明天
//! - `@MM-DD HH:MM` —— 今年该月日；若已过，顺延到明年
//! - `@YYYY-MM-DD HH:MM` —— 指定日期时间
//! - `@YYYY-MM-DD HH:MM <重复规则>` —— 以该绝对时刻为锚点循环提醒；
//!   支持 每天 / 每个工作日 / 每周 / 每N周 / 每月 / 每月N日 / 每N个月 / 每月最后一天 /
//!   每月最后一个工作日 / 每季度 / 每年 / 每N天 / 每周第N个工作日 / 每月第N个工作日，
//!   中文规则兼容对应英文关键词，确认后不改正文、由锚点自动推算下一次到期。
//!
//! 跳过代码围栏与已勾选的待办行（`- [x]`），勾选完成即自动不再提醒。
//! 铃铛 / `Ctrl+Shift+Y` 的快捷时间与自定义日期时间也统一写入光标所在行的 `@时间`，
//! 与手写标记共用同一套解析与触发逻辑，不再有并行的页面级提醒。
//!
//! 提醒触发状态（已确认 / 稍后提醒 / 待确认 / 上次运行心跳）统一由 `reminders.yaml`
//! 持久化：关程序期间漏掉的提醒在下次启动时补弹一次；已确认接收的不再重复弹。

use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// 循环提醒规则；始终配合正文中的绝对锚点 `@YYYY-MM-DD HH:MM <规则>` 使用。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Recurrence {
    Daily,
    /// 周一～周五，不含法定节假日。
    Workdays,
    /// 与锚点相同的星期几。
    Weekly,
    /// 与锚点相同的星期几，自锚点起每 N 周（N>=1）。
    EveryWeeks(u32),
    /// 与锚点相同的日号，短月钳到月末。
    Monthly,
    /// 指定日号（1..=31），短月钳到月末。
    MonthlyOn(u32),
    /// 与锚点相同的日号，自锚点起每 N 个月（N>=1），短月钳到月末。
    EveryMonths(u32),
    /// 每月最后一天（按实际月长）。
    MonthlyLastDay,
    /// 每月最后一个周一～周五。
    MonthlyLastWorkday,
    /// 按锚点月份起每 3 个月，短月钳到月末。
    Quarterly,
    /// 与锚点相同的月日，2/29 平年落 2/28。
    Yearly,
    /// 自锚点起每 N 天（N>=1）。
    EveryDays(u32),
    /// 周一为第 1 个工作日，按节假日表计数（含调休补班），N>7 钳到 7。
    WeeklyWorkday(u32),
    /// N 大于当月工作日数时取最后一个工作日。
    MonthlyWorkday(u32),
}

/// 一条行内提醒。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InlineReminder {
    /// 0 起的正文行号。
    pub line: usize,
    /// 去掉 `@时间` 标记后的该行正文，用于到期弹窗。
    pub text: String,
    /// 到期时刻（Unix 秒，本地时区）。
    pub due: u64,
    /// 循环规则；None 为一次性提醒。
    pub recurrence: Option<Recurrence>,
}

/// 某一行上已有的时间标记（字节偏移，相对该行不含换行的正文）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineMarker {
    pub start: usize,
    pub end: usize,
    pub due: u64,
    pub recurrence: Option<Recurrence>,
}

enum Stamp {
    Time { h: u32, m: u32 },
    MonthDay { mo: u32, d: u32, h: u32, m: u32 },
    Full { y: i32, mo: u32, d: u32, h: u32, m: u32 },
    Recurring { y: i32, mo: u32, d: u32, h: u32, m: u32, rule: Recurrence },
}

fn num(bytes: &[u8], at: usize, len: usize) -> Option<u32> {
    if at + len > bytes.len() { return None; }
    let mut v = 0u32;
    for &b in &bytes[at..at + len] {
        if !b.is_ascii_digit() { return None; }
        v = v * 10 + (b - b'0') as u32;
    }
    Some(v)
}

fn parse_uint_prefix(s: &str) -> Option<(u32, usize)> {
    let mut n = 0u32;
    let mut len = 0usize;
    for (i, c) in s.char_indices() {
        if !c.is_ascii_digit() {
            break;
        }
        n = n.checked_mul(10)?.checked_add(c.to_digit(10)?)?;
        len = i + 1;
        if len > 3 {
            return None;
        }
    }
    (len > 0).then_some((n, len))
}

/// 解析绝对时刻后的重复规则；返回 (规则字节长度, 规则)。
/// 中文与英文关键词双向支持，切换界面语言后旧标记仍可解析。
fn parse_recurrence(s: &str) -> Option<(usize, Recurrence)> {
    const WORKDAY: &str = "个工作日";
    // 中文「每月最后…」必须先于「每月第」「每月」匹配，避免被短前缀截断。
    for (prefix, rule) in [
        ("每月最后一个工作日", Recurrence::MonthlyLastWorkday),
        ("每月最后一天", Recurrence::MonthlyLastDay),
    ] {
        if s.starts_with(prefix) {
            return Some((prefix.len(), rule));
        }
    }
    if let Some(rest) = s.strip_prefix("每周第") {
        let (n, len) = parse_uint_prefix(rest)?;
        if rest[len..].starts_with(WORKDAY) && (1..=7).contains(&n) {
            return Some(("每周第".len() + len + WORKDAY.len(), Recurrence::WeeklyWorkday(n.clamp(1, 7))));
        }
    }
    if let Some(rest) = s.strip_prefix("每月第") {
        let (n, len) = parse_uint_prefix(rest)?;
        if rest[len..].starts_with(WORKDAY) && (1..=31).contains(&n) {
            return Some(("每月第".len() + len + WORKDAY.len(), Recurrence::MonthlyWorkday(n)));
        }
    }
    if let Some(rest) = s.strip_prefix("每月") {
        if let Some((n, len)) = parse_uint_prefix(rest) {
            if rest[len..].starts_with('日') && (1..=31).contains(&n) {
                return Some(("每月".len() + len + '日'.len_utf8(), Recurrence::MonthlyOn(n)));
            }
        }
    }
    if s.starts_with("每个工作日") {
        return Some(("每个工作日".len(), Recurrence::Workdays));
    }
    if let Some(rest) = s.strip_prefix("每") {
        if let Some((n, len)) = parse_uint_prefix(rest) {
            let tail = &rest[len..];
            if tail.starts_with('天') && (1..=365).contains(&n) {
                return Some(("每".len() + len + '天'.len_utf8(), Recurrence::EveryDays(n)));
            }
            if tail.starts_with('周') && (1..=52).contains(&n) {
                return Some(("每".len() + len + '周'.len_utf8(), Recurrence::EveryWeeks(n)));
            }
            if tail.starts_with("个月") && (1..=120).contains(&n) {
                return Some(("每".len() + len + "个月".len(), Recurrence::EveryMonths(n)));
            }
        }
    }
    for (prefix, rule) in [
        ("每天", Recurrence::Daily),
        ("每周", Recurrence::Weekly),
        ("每月", Recurrence::Monthly),
        ("每季度", Recurrence::Quarterly),
        ("每年", Recurrence::Yearly),
    ] {
        if s.starts_with(prefix) {
            return Some((prefix.len(), rule));
        }
    }
    let low = s.to_ascii_lowercase();
    for (prefix, rule) in [
        ("every weekday", Recurrence::Workdays),
        ("workdays", Recurrence::Workdays),
        ("weekdays", Recurrence::Workdays),
        ("monthly last weekday", Recurrence::MonthlyLastWorkday),
        ("monthly last day", Recurrence::MonthlyLastDay),
    ] {
        if low.starts_with(prefix) {
            return Some((prefix.len(), rule));
        }
    }
    if let Some(rest) = low.strip_prefix("weekly weekday ") {
        if let Some((n, len)) = parse_uint_prefix(rest) {
            if (1..=7).contains(&n) {
                return Some((("weekly weekday ").len() + len, Recurrence::WeeklyWorkday(n.clamp(1, 7))));
            }
        }
    }
    if let Some(rest) = low.strip_prefix("monthly weekday ") {
        if let Some((n, len)) = parse_uint_prefix(rest) {
            if (1..=31).contains(&n) {
                return Some((("monthly weekday ").len() + len, Recurrence::MonthlyWorkday(n)));
            }
        }
    }
    if let Some(rest) = low.strip_prefix("monthly on day ") {
        if let Some((n, len)) = parse_uint_prefix(rest) {
            if (1..=31).contains(&n) {
                return Some((("monthly on day ").len() + len, Recurrence::MonthlyOn(n)));
            }
        }
    }
    if let Some(rest) = low.strip_prefix("monthly ") {
        if let Some((n, len)) = parse_uint_prefix(rest) {
            if (1..=31).contains(&n) {
                return Some((("monthly ").len() + len, Recurrence::MonthlyOn(n)));
            }
        }
    }
    for prefix in ["every ", "each "] {
        if let Some(rest) = low.strip_prefix(prefix) {
            if let Some((n, len)) = parse_uint_prefix(rest) {
                let tail = rest[len..].trim_start();
                let ws = rest.len() - len - tail.len();
                let head = prefix.len() + len + ws;
                for (unit, rule) in [
                    ("days", Recurrence::EveryDays(n)),
                    ("day", Recurrence::EveryDays(n)),
                    ("weeks", Recurrence::EveryWeeks(n)),
                    ("week", Recurrence::EveryWeeks(n)),
                    ("months", Recurrence::EveryMonths(n)),
                    ("month", Recurrence::EveryMonths(n)),
                ] {
                    let ok = match unit {
                        "days" | "day" => (1..=365).contains(&n),
                        "weeks" | "week" => (1..=52).contains(&n),
                        _ => (1..=120).contains(&n),
                    };
                    if ok && tail.starts_with(unit) {
                        return Some((head + unit.len(), rule));
                    }
                }
            }
        }
    }
    for (prefix, rule) in [
        ("daily", Recurrence::Daily),
        ("weekly", Recurrence::Weekly),
        ("monthly", Recurrence::Monthly),
        ("quarterly", Recurrence::Quarterly),
        ("yearly", Recurrence::Yearly),
        ("annually", Recurrence::Yearly),
    ] {
        if low.starts_with(prefix) {
            return Some((prefix.len(), rule));
        }
    }
    None
}

/// 解析 `@` 之后的时间标记；返回 (标记字节长度, 时刻/规则)。
fn parse_stamp(bytes: &[u8], at: usize) -> Option<(usize, Stamp)> {
    // YYYY-MM-DD HH:MM <重复规则>（规则在绝对时刻之后，优先于一次性 Full 匹配）
    if let (Some(y), Some(mo), Some(d), Some(h), Some(m)) = (
        num(bytes, at, 4), num(bytes, at + 5, 2), num(bytes, at + 8, 2),
        num(bytes, at + 11, 2), num(bytes, at + 14, 2),
    ) {
        if bytes.get(at + 4) == Some(&b'-') && bytes.get(at + 7) == Some(&b'-')
            && bytes.get(at + 10) == Some(&b' ') && bytes.get(at + 13) == Some(&b':')
            && valid_hm(h, m) && (1970..=2100).contains(&(y as i32))
            && bytes.get(at + 16).copied().is_some_and(|b| b.is_ascii_whitespace())
        {
            let after = at + 16;
            let skip = bytes[after..].iter().take_while(|b| b.is_ascii_whitespace()).count();
            let rule_start = after + skip;
            if let Ok(rest) = std::str::from_utf8(&bytes[rule_start..]) {
                if let Some((rule_len, rule)) = parse_recurrence(rest) {
                    return Some((rule_start + rule_len - at, Stamp::Recurring {
                        y: y as i32, mo, d, h, m, rule,
                    }));
                }
            }
        }
    }
    // YYYY-MM-DD HH:MM（16 字节）
    if let (Some(y), Some(mo), Some(d), Some(h), Some(m)) = (
        num(bytes, at, 4), num(bytes, at + 5, 2), num(bytes, at + 8, 2),
        num(bytes, at + 11, 2), num(bytes, at + 14, 2),
    ) {
        if bytes.get(at + 4) == Some(&b'-') && bytes.get(at + 7) == Some(&b'-')
            && bytes.get(at + 10) == Some(&b' ') && bytes.get(at + 13) == Some(&b':')
            && valid_hm(h, m) && (1970..=2100).contains(&(y as i32))
        {
            return Some((16, Stamp::Full {
                y: y as i32, mo, d, h, m,
            }));
        }
    }
    // MM-DD HH:MM（11 字节）
    if let (Some(mo), Some(d), Some(h), Some(m)) = (
        num(bytes, at, 2), num(bytes, at + 3, 2),
        num(bytes, at + 6, 2), num(bytes, at + 9, 2),
    ) {
        if bytes.get(at + 2) == Some(&b'-') && bytes.get(at + 5) == Some(&b' ')
            && bytes.get(at + 8) == Some(&b':')
            && valid_hm(h, m) && (1..=12).contains(&mo) && (1..=31).contains(&d)
        {
            return Some((11, Stamp::MonthDay { mo, d, h, m }));
        }
    }
    // HH:MM（5 字节）
    if let (Some(h), Some(m)) = (num(bytes, at, 2), num(bytes, at + 3, 2)) {
        if bytes.get(at + 2) == Some(&b':') && valid_hm(h, m) {
            return Some((5, Stamp::Time { h, m }));
        }
    }
    None
}

fn valid_hm(h: u32, m: u32) -> bool {
    h <= 23 && m <= 59
}

fn days_in_month(y: i32, mo: u32) -> u32 {
    match mo {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 { 29 } else { 28 },
        _ => 30,
    }
}

/// 从指定日期起顺延到第一个实际工作日（最多一年，避免节假日表全放假时死循环）。
fn next_workday_from(y: i32, mo: u32, d: u32) -> Option<(i32, u32, u32)> {
    let mut z = crate::platform::win32::civil_days(y, mo, d);
    for _ in 0..370 {
        let (yy, mm, dd) = crate::platform::win32::civil_from_days(z);
        if (1970..=2100).contains(&yy) && crate::holiday::is_workday(yy, mm, dd) {
            return Some((yy, mm, dd));
        }
        z += 1;
    }
    None
}

/// 当月第 n 个工作日（按本地节假日表扣除休假日、计入调休补班）；不足则取当月最后一个实际工作日。
fn nth_workday_of_month(y: i32, mo: u32, n: u32) -> Option<u32> {
    let mut count = 0u32;
    let mut last = None;
    for d in 1..=days_in_month(y, mo) {
        if crate::holiday::is_workday(y, mo, d) {
            count += 1;
            last = Some(d);
            if count == n {
                return Some(d);
            }
        }
    }
    last
}

/// 锚点所在周的第 n 个工作日（周一为第 1 个，按节假日表扣除休假日、计入调休补班）。
/// 不足则取该周最后一个实际工作日；整周放假则顺延到下一周第一个工作日。
fn nth_workday_of_week(anchor_days: i64, n: u32) -> i64 {
    let monday = anchor_days - weekday_mon0_of_days(anchor_days);
    let mut count = 0u32;
    let mut last = None;
    for off in 0..7 {
        let z = monday + off;
        let (y, mo, d) = crate::platform::win32::civil_from_days(z);
        if crate::holiday::is_workday(y, mo, d) {
            count += 1;
            last = Some(z);
            if count == n {
                return z;
            }
        }
    }
    if let Some(z) = last {
        return z;
    }
    let (y, mo, d) = crate::platform::win32::civil_from_days(monday + 7);
    next_workday_from(y, mo, d)
        .map(|(yy, mm, dd)| crate::platform::win32::civil_days(yy, mm, dd))
        .unwrap_or(monday + 7)
}

/// 是否属于受节假日表影响的工作类循环规则。
pub fn is_workday_rule(r: Recurrence) -> bool {
    matches!(
        r,
        Recurrence::Workdays
            | Recurrence::WeeklyWorkday(_)
            | Recurrence::MonthlyWorkday(_)
            | Recurrence::MonthlyLastWorkday
    )
}

fn weekday_mon0_of_days(z: i64) -> i64 {
    (z + 3).rem_euclid(7)
}

fn month_step(y: i32, mo: u32, step: i64) -> Option<(i32, u32)> {
    let total = (y as i64) * 12 + (mo as i64 - 1) + step;
    let ny = total.div_euclid(12);
    let nmo = total.rem_euclid(12) + 1;
    ((1970..=2100).contains(&ny)).then_some((ny as i32, nmo as u32))
}

/// 从锚点起第 step 个周期的本地日期；短月按锚点日钳位，永不跳过。
fn recurrence_candidate(
    anchor: (i32, u32, u32),
    rule: Recurrence,
    step: i64,
) -> Option<(i32, u32, u32)> {
    use crate::platform::win32::{civil_from_days, civil_days};
    let (ay, amo, ad) = anchor;
    match rule {
        Recurrence::Daily | Recurrence::EveryDays(_) | Recurrence::Workdays => {
            let stride = match rule {
                Recurrence::Daily | Recurrence::Workdays => 1,
                Recurrence::EveryDays(n) => n as i64,
                _ => unreachable!(),
            };
            let z = civil_days(ay, amo, ad) + step * stride;
            let (y, mo, d) = civil_from_days(z);
            ((1970..=2100).contains(&y)).then_some((y, mo, d))
        }
        Recurrence::Weekly | Recurrence::EveryWeeks(_) | Recurrence::WeeklyWorkday(_) => {
            let stride = match rule {
                Recurrence::Weekly | Recurrence::WeeklyWorkday(_) => 7,
                Recurrence::EveryWeeks(n) => 7 * n as i64,
                _ => unreachable!(),
            };
            let mut z = civil_days(ay, amo, ad) + step * stride;
            if let Recurrence::WeeklyWorkday(n) = rule {
                z = nth_workday_of_week(z, n);
            }
            let (y, mo, d) = civil_from_days(z);
            ((1970..=2100).contains(&y)).then_some((y, mo, d))
        }
        Recurrence::Monthly | Recurrence::MonthlyOn(_) | Recurrence::EveryMonths(_)
        | Recurrence::Quarterly | Recurrence::MonthlyWorkday(_)
        | Recurrence::MonthlyLastDay | Recurrence::MonthlyLastWorkday => {
            let months = match rule {
                Recurrence::Quarterly => 3 * step,
                Recurrence::EveryMonths(n) => n as i64 * step,
                _ => step,
            };
            let (y, mo) = month_step(ay, amo, months)?;
            let dim = days_in_month(y, mo);
            let d = match rule {
                Recurrence::MonthlyOn(nd) => nd.min(dim),
                Recurrence::MonthlyWorkday(n) => return match nth_workday_of_month(y, mo, n) {
                    Some(d) => Some((y, mo, d)),
                    None => next_workday_from(y, mo, 1),
                },
                Recurrence::MonthlyLastDay => dim,
                Recurrence::MonthlyLastWorkday => return match nth_workday_of_month(y, mo, u32::MAX) {
                    Some(d) => Some((y, mo, d)),
                    None => next_workday_from(y, mo, 1),
                },
                _ => ad.min(dim),
            };
            Some((y, mo, d))
        }
        Recurrence::Yearly => {
            let y = ay + step as i32;
            if !(1970..=2100).contains(&y) {
                return None;
            }
            let d = ad.min(days_in_month(y, amo));
            Some((y, amo, d))
        }
    }
}

/// 严格晚于 `after` 的下一次循环到期时刻；由正文锚点与规则纯函数推导，不依赖历史状态。
fn recurrence_due(
    anchor: (i32, u32, u32),
    h: u32,
    m: u32,
    rule: Recurrence,
    after: u64,
) -> Option<u64> {
    for step in 0..20_000 {
        let (y, mo, d) = recurrence_candidate(anchor, rule, step)?;
        // 「每个工作日」逐日推进时按本地节假日表跳过休假日、计入调休补班。
        if rule == Recurrence::Workdays && !crate::holiday::is_workday(y, mo, d) {
            continue;
        }
        if let Some(due) = crate::platform::win32::local_datetime_to_unix(y, mo, d, h, m) {
            if due > after {
                return Some(due);
            }
        }
    }
    None
}

fn stamp_due(stamp: Stamp, now: u64) -> Option<u64> {
    // 以传入的 now 为准取本地日期，而非墙上时钟，确保 parse_inline_reminders(text, now) 确定性。
    let (y, mo, d) = crate::platform::win32::local_date_from_unix(now);
    match stamp {
        Stamp::Time { h, m } => {
            let mut due = crate::platform::win32::local_datetime_to_unix(y, mo, d, h, m)?;
            if due <= now {
                let (ny, nm, nd) = crate::platform::win32::civil_from_days(
                    crate::platform::win32::civil_days(y, mo, d) + 1,
                );
                due = crate::platform::win32::local_datetime_to_unix(ny, nm, nd, h, m)?;
            }
            Some(due)
        }
        Stamp::MonthDay { mo, d, h, m } => {
            let mut due = crate::platform::win32::local_datetime_to_unix(y, mo, d, h, m)?;
            if due <= now && y < 2100 {
                due = crate::platform::win32::local_datetime_to_unix(y + 1, mo, d, h, m)?;
            }
            Some(due)
        }
        Stamp::Full { y, mo, d, h, m } => {
            crate::platform::win32::local_datetime_to_unix(y, mo, d, h, m)
        }
        Stamp::Recurring { y, mo, d, h, m, rule } => {
            recurrence_due((y, mo, d), h, m, rule, now)
        }
    }
}

fn is_boundary(b: Option<u8>) -> bool {
    b.is_none() || b.is_some_and(|c| {
        c.is_ascii_whitespace() || matches!(c, b';' | b',' | b'.' | b')' | b']' | b'}' | b'(')
            || c >= 0x80 // 中文标点（UTF-8 首字节）
    })
}

/// 在单行内找第一个合法 `@时间` 标记。
pub(crate) fn first_stamp_in_line(line: &str, now: u64) -> Option<LineMarker> {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'@' {
            i += 1;
            continue;
        }
        let prev = if i == 0 { None } else { Some(bytes[i - 1]) };
        let prev_ok = prev.is_none_or(|b| {
            !(b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'@'))
        });
        let after = i + 1;
        let found = if prev_ok {
            parse_stamp(bytes, after).and_then(|(len, stamp)| {
                if is_boundary(bytes.get(after + len).copied()) {
                    let rule = match stamp {
                        Stamp::Recurring { rule, .. } => Some(rule),
                        _ => None,
                    };
                    stamp_due(stamp, now).map(|due| (len, due, rule))
                } else {
                    None
                }
            })
        } else {
            None
        };
        if let Some((len, due, recurrence)) = found {
            return Some(LineMarker { start: i, end: after + len, due, recurrence });
        }
        i += 1;
    }
    None
}

/// 返回文本内所有合法行内提醒标记 `@时间 [重复规则]` 的字符区间 [start, end)。
/// 跳过围栏代码块；只取每行第一个合法标记，与 `parse_inline_with` 的识别口径一致。
/// 供展示态/编辑态弱化渲染定位字符，不改动原文。
pub fn inline_marker_char_ranges(text: &str, now: u64) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut char_offset = 0usize;
    let mut in_fence = false;
    for line in text.split_inclusive('\n') {
        let body = line.trim_end_matches(['\n', '\r']);
        let trimmed = body.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
        } else if !in_fence {
            if let Some(m) = first_stamp_in_line(body, now) {
                let s = char_offset + body[..m.start].chars().count();
                let e = char_offset + body[..m.end].chars().count();
                out.push((s, e));
            }
        }
        char_offset += line.chars().count();
    }
    out
}

fn is_done_task(line: &str) -> bool {
    let low = line.trim_start().to_ascii_lowercase();
    low.starts_with("- [x]") || low.starts_with("* [x]") || low.starts_with("+ [x]")
}

fn parse_inline_with(text: &str, now: u64, accept: impl Fn(u64) -> bool) -> Vec<InlineReminder> {
    let mut out = Vec::new();
    let mut in_fence = false;
    for (line_idx, line) in text.lines().enumerate() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence || is_done_task(line) {
            continue;
        }
        if let Some(m) = first_stamp_in_line(line, now) {
            if !accept(m.due) {
                continue;
            }
            let mut clean = String::with_capacity(line.len());
            clean.push_str(&line[..m.start]);
            clean.push_str(&line[m.end..]);
            let text = clean.trim().to_owned();
            if !text.is_empty() {
                out.push(InlineReminder { line: line_idx, text, due: m.due, recurrence: m.recurrence });
            }
        }
    }
    out
}

/// 解析正文中的行内提醒；`now` 为当前 Unix 秒，用于判断 `@HH:MM` 是今天还是明天。
pub fn parse_inline_reminders(text: &str, now: u64) -> Vec<InlineReminder> {
    parse_inline_with(text, now, |_| true)
}

/// 解析在 `(prev, current]` 区间内到期的行内提醒。
/// 相对标记用 `prev` 解析，得到本次心跳实际跨过的到期时刻，避免自动顺延导致运行中永不触发。
pub fn parse_inline_reminders_due_between(
    text: &str,
    prev: u64,
    current: u64,
) -> Vec<InlineReminder> {
    parse_inline_with(text, prev, |due| due > prev && due <= current)
}

/// 把指定行上的相对 `@HH:MM` / `@MM-DD HH:MM` 固化为完整 `@YYYY-MM-DD HH:MM`。
/// 确认提醒时调用，使清单与补弹重新解析得到与 `FiredKey.due` 相同的时刻。
/// 已是绝对标记或无合法标记时返回 `None`，正文不变。
pub fn freeze_relative_stamp(text: &str, line_idx: usize, due: u64) -> Option<String> {
    let mut out = String::with_capacity(text.len() + 8);
    let mut changed = false;
    for (i, seg) in text.split_inclusive('\n').enumerate() {
        let body = seg.trim_end_matches(['\r', '\n']);
        let eol = &seg[body.len()..];
        if i == line_idx {
            let marker = first_stamp_in_line(body, due)?;
            let raw = &body[marker.start..marker.end];
            // 绝对标记或循环标记本就不需要固化；固化会抹掉循环规则。
            if raw.len() == 17 || marker.recurrence.is_some() {
                return None;
            }
            let (y, mo, d, h, m) = local_ymd_hm(due);
            out.push_str(&body[..marker.start]);
            out.push_str(&format!("@{y:04}-{mo:02}-{d:02} {h:02}:{m:02}"));
            out.push_str(&body[marker.end..]);
            changed = true;
        } else {
            out.push_str(body);
        }
        out.push_str(eol);
    }
    changed.then_some(out)
}

/// 汇总清单里的一条行内提醒（跨便签）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReminderEntry {
    pub note_id: String,
    pub note_title: String,
    pub line: usize,
    pub text: String,
    pub due: u64,
    /// 循环规则；None 为一次性提醒。
    pub recurrence: Option<Recurrence>,
    /// 来源便签当前是否处于隐藏/关闭窗口状态。
    pub hidden: bool,
}

/// 收集所有便签的行内提醒，按到期时间升序，供「提醒清单」使用。
pub fn collect_inline_reminders(notes: &[crate::note::Note], now: u64) -> Vec<ReminderEntry> {
    let mut out = Vec::new();
    for n in notes {
        for r in parse_inline_reminders(n.text(), now) {
            out.push(ReminderEntry {
                note_id: n.id.clone(),
                note_title: if n.title.trim().is_empty() {
                    crate::i18n::t("无标题").to_owned()
                } else {
                    n.title.clone()
                },
                line: r.line,
                text: r.text,
                due: r.due,
                recurrence: r.recurrence,
                hidden: n.hidden,
            });
        }
    }
    out.sort_by_key(|r| r.due);
    out
}

/// 到期弹窗里的一条提醒（来自到期触发、启动补弹或稍后提醒重响）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PopupItem {
    pub note_id: String,
    pub note_title: String,
    pub line: usize,
    pub text: String,
    pub due: u64,
    #[serde(default)]
    pub recurrence: Option<Recurrence>,
    #[serde(default)]
    pub hidden: bool,
}

impl PopupItem {
    pub fn key(&self) -> FiredKey {
        FiredKey { note_id: self.note_id.clone(), due: self.due, line: self.line }
    }
}

/// 唯一标识一条行内提醒：便签 id + 到期时刻 + 行号。
/// 行内 `@HH:MM` 每天顺延产生新的 due，因此每天都是独立的一条。
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FiredKey {
    pub note_id: String,
    pub due: u64,
    pub line: usize,
}

/// 稍后提醒（贪睡）条目：到 `until` 时刻再次弹窗。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnoozeKey {
    pub note_id: String,
    pub due: u64,
    pub line: usize,
    pub until: u64,
}

impl SnoozeKey {
    pub fn key(&self) -> FiredKey {
        FiredKey { note_id: self.note_id.clone(), due: self.due, line: self.line }
    }
}

/// `reminders.yaml`：提醒触发与稍后提醒的持久化状态。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReminderState {
    /// 上次运行时的最后心跳时刻（Unix 秒）；用于界定「关机期间」区间。
    #[serde(default)]
    pub last_seen: u64,
    /// 用户已点「知道了」确认接收过的提醒，不再重复弹。
    #[serde(default)]
    pub fired: Vec<FiredKey>,
    /// 已点「稍后提醒」、等待到点重响的提醒。
    #[serde(default)]
    pub snoozed: Vec<SnoozeKey>,
    /// 已弹出但用户尚未确认的提醒；未确认就关程序时下次启动补弹。
    #[serde(default)]
    pub pending: Vec<PopupItem>,
}

/// 判断某条提醒是否已确认接收。
pub fn is_fired(fired: &HashSet<FiredKey>, note_id: &str, due: u64, line: usize) -> bool {
    fired.contains(&FiredKey { note_id: note_id.to_owned(), due, line })
}

/// 启动补弹判定：用 `last_seen` 解析正文，得到上次运行时每条提醒指向的到期时刻；
/// 若该时刻落在 `(last_seen, startup_now]` 内，且既未确认接收也不在稍后提醒队列中，
/// 则属于程序关闭期间漏掉的提醒，需在启动时补弹一次。
///
/// 关机跨越多天时，`@HH:MM` 以 `last_seen` 为基准只解析出最近一次到期，
/// 因此最多补弹一次，不会用多天前的旧提醒轰炸用户。
pub fn missed_reminders(
    notes: &[crate::note::Note],
    last_seen: u64,
    startup_now: u64,
    state: &ReminderState,
) -> Vec<PopupItem> {
    if last_seen == 0 || last_seen >= startup_now {
        return Vec::new();
    }
    let fired: HashSet<FiredKey> = state.fired.iter().cloned().collect();
    let snoozed: HashSet<FiredKey> = state.snoozed.iter().map(SnoozeKey::key).collect();
    let pending: HashSet<FiredKey> = state.pending.iter().map(PopupItem::key).collect();
    let mut out = Vec::new();
    for n in notes {
        for r in parse_inline_reminders(n.text(), last_seen) {
            if r.due <= last_seen || r.due > startup_now {
                continue;
            }
            let key = FiredKey { note_id: n.id.clone(), due: r.due, line: r.line };
            if fired.contains(&key) || snoozed.contains(&key) || pending.contains(&key) {
                continue;
            }
            out.push(PopupItem {
                note_id: n.id.clone(),
                note_title: if n.title.trim().is_empty() {
                    crate::i18n::t("无标题").to_owned()
                } else {
                    n.title.clone()
                },
                line: r.line,
                text: r.text,
                due: r.due,
                recurrence: r.recurrence,
                hidden: n.hidden,
            });
        }
    }
    out.sort_by_key(|p| p.due);
    out
}

/// 清理长时间累积的已触发/稍后提醒记录：
/// 便签已不存在、该行已无提醒标记，或已确认超过 7 天的条目均移除。
pub fn gc_state(state: &mut ReminderState, notes: &[crate::note::Note], now: u64) {
    const KEEP_SECS: u64 = 7 * 24 * 3600;
    let ids: HashSet<&str> = notes.iter().map(|n| n.id.as_str()).collect();
    // 同时用当前时刻与上次心跳解析，避免 `@HH:MM` 顺延后误判旧 due 对应的行失效。
    let mut lines: HashSet<(String, usize)> = HashSet::new();
    for t in [now, state.last_seen] {
        if t == 0 { continue; }
        for n in notes {
            for r in parse_inline_reminders(n.text(), t) {
                lines.insert((n.id.clone(), r.line));
            }
        }
    }
    state.fired.retain(|k| {
        ids.contains(k.note_id.as_str())
            && lines.contains(&(k.note_id.clone(), k.line))
            && now.saturating_sub(k.due) <= KEEP_SECS
    });
    state.snoozed.retain(|k| {
        let key = k.key();
        ids.contains(k.note_id.as_str()) && lines.contains(&(k.note_id.clone(), k.line))
            && (!state.fired.contains(&key) && now.saturating_sub(k.due) <= KEEP_SECS)
    });
    state.pending.retain(|p| ids.contains(p.note_id.as_str()));
}

/// 提醒清单筛选方式。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ReminderFilter {
    #[default]
    All,
    /// 只看来自隐藏/关闭便签的提醒。
    Hidden,
    /// 只看临期窗口内到期（含已到期）的提醒；窗口时长可由用户调整。
    Soon,
}

/// 临期筛选口径。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SoonMode {
    /// 从当前时刻起 N 小时（时长模式）。
    Duration,
    /// 截止 12:00（已过则顺延到明天 12:00）。
    BeforeNoon,
    /// 截止 18:00（已过则顺延到明天 18:00）。
    BeforeEvening,
    /// 截止今天 24:00（默认口径，即今天剩余时间）。
    #[default]
    EndOfToday,
}

impl SoonMode {
    /// 配置串 ↔ 枚举；非法值回退到默认「今天剩余」。
    pub fn from_code(code: &str) -> Self {
        match code {
            "duration" => Self::Duration,
            "before_noon" => Self::BeforeNoon,
            "before_evening" => Self::BeforeEvening,
            "end_of_today" => Self::EndOfToday,
            _ => Self::EndOfToday,
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::Duration => "duration",
            Self::BeforeNoon => "before_noon",
            Self::BeforeEvening => "before_evening",
            Self::EndOfToday => "end_of_today",
        }
    }
}

/// 临期筛选时长模式默认值（60 分钟 = 1 小时）。
pub const DEFAULT_SOON_WINDOW_MIN: u32 = 60;
/// 临期筛选时长模式默认口径。
pub const DEFAULT_SOON_MODE: SoonMode = SoonMode::EndOfToday;
/// 临期筛选窗口下限（60 分钟 = 1 小时）。
pub const SOON_WINDOW_MIN: u32 = 60;
/// 临期筛选窗口上限（1440 分钟 = 24 小时）。
pub const SOON_WINDOW_MAX: u32 = 1440;
/// 临期筛选窗口调整步长（60 分钟 = 1 小时）。
pub const SOON_WINDOW_STEP: u32 = 60;

/// 将临期窗口钳位到 60..=1440 并按 60 分钟取整（防手写坏配置）。
pub fn sanitize_soon_window_minutes(minutes: u32) -> u32 {
    let clamped = minutes.clamp(SOON_WINDOW_MIN, SOON_WINDOW_MAX);
    let steps = (clamped + SOON_WINDOW_STEP / 2) / SOON_WINDOW_STEP;
    (steps * SOON_WINDOW_STEP).clamp(SOON_WINDOW_MIN, SOON_WINDOW_MAX)
}

/// 临期筛选窗口秒数。
pub fn soon_window_secs(minutes: u32) -> u64 {
    sanitize_soon_window_minutes(minutes) as u64 * 60
}

/// 今天 24:00（次日 00:00）的本地时间戳。
pub fn end_of_today(now: u64) -> u64 {
    let (y, mo, d) = crate::platform::win32::local_date_from_unix(now);
    let (ty, tm, td) = crate::platform::win32::civil_from_days(
        crate::platform::win32::civil_days(y, mo, d) + 1,
    );
    crate::platform::win32::local_datetime_to_unix(ty, tm, td, 0, 0)
        .unwrap_or_else(|| now.saturating_add(86400))
}

/// 按口径计算临期筛选的截止时刻（Unix 秒）；时段口径若已过则顺延到次日同一时刻。
pub fn soon_cutoff(mode: SoonMode, minutes: u32, now: u64) -> u64 {
    match mode {
        SoonMode::Duration => now.saturating_add(soon_window_secs(minutes)),
        SoonMode::BeforeNoon | SoonMode::BeforeEvening => {
            let (y, mo, d) = crate::platform::win32::local_date_from_unix(now);
            let hour = if mode == SoonMode::BeforeNoon { 12 } else { 18 };
            if let Some(t) = crate::platform::win32::local_datetime_to_unix(y, mo, d, hour, 0) {
                if t > now {
                    return t;
                }
            }
            let (ty, tm, td) = crate::platform::win32::civil_from_days(
                crate::platform::win32::civil_days(y, mo, d) + 1,
            );
            crate::platform::win32::local_datetime_to_unix(ty, tm, td, hour, 0)
                .unwrap_or_else(|| now.saturating_add(86400))
        }
        SoonMode::EndOfToday => end_of_today(now),
    }
}

/// 按筛选方式过滤提醒清单；`soon_cutoff` 为临期筛选截止时刻（Unix 秒）。
pub fn filter_entries(
    entries: &[ReminderEntry],
    filter: ReminderFilter,
    _now: u64,
    soon_cutoff: u64,
) -> Vec<ReminderEntry> {
    match filter {
        ReminderFilter::All => entries.to_vec(),
        ReminderFilter::Hidden => entries.iter().filter(|e| e.hidden).cloned().collect(),
        ReminderFilter::Soon => entries
            .iter()
            .filter(|e| e.due <= soon_cutoff)
            .cloned()
            .collect(),
    }
}

/// 按行号取行在 `text` 中的字节区间 `[start, end)`（含行尾换行）。
fn line_byte_range(text: &str, line: usize) -> Option<(usize, usize)> {
    let mut start = 0;
    let mut count = 0;
    for part in text.split_inclusive('\n') {
        if count == line {
            return Some((start, start + part.len()));
        }
        start += part.len();
        count += 1;
    }
    // 末尾换行之后的空行：编辑态光标可以停在这里，行内提醒也应能写入。
    if text.ends_with('\n') && count == line {
        return Some((text.len(), text.len()));
    }
    None
}

fn strip_eol(s: &str) -> (&str, &str) {
    if let Some(rest) = s.strip_suffix("\r\n") {
        (rest, "\r\n")
    } else if let Some(rest) = s.strip_suffix('\n') {
        (rest, "\n")
    } else {
        (s, "")
    }
}

/// 查询指定行已有的行内提醒标记。
pub fn line_reminder(text: &str, line: usize, now: u64) -> Option<LineMarker> {
    let (start, end) = line_byte_range(text, line)?;
    let (content, _) = strip_eol(&text[start..end]);
    if is_done_task(content) {
        return None;
    }
    first_stamp_in_line(content, now)
}

fn local_ymd_hm(unix_sec: u64) -> (i32, u32, u32, u32, u32) {
    let s = crate::platform::win32::format_local_datetime(unix_sec);
    let nums: Vec<i32> = s
        .split(|c: char| c == '/' || c == ' ' || c == ':')
        .filter_map(|p| p.parse().ok())
        .collect();
    if nums.len() == 5 {
        (nums[0], nums[1] as u32, nums[2] as u32, nums[3] as u32, nums[4] as u32)
    } else {
        let (y, mo, d, h, m) = crate::platform::win32::local_now_parts();
        (y, mo, d, h, m)
    }
}

/// 把提醒时间格式化成「X 分钟后 / X 小时后 / X天X小时后 / 提醒已到期」。
/// 超过 24 小时按「x天x小时」向下取整，小时为 0 时只显示「x天」。
pub fn format_remaining(when: u64) -> String {
    let now = crate::note::now_sec();
    if when <= now {
        crate::i18n::t("提醒已到期").to_owned()
    } else {
        let secs = when - now;
        if secs < 3600 {
            crate::i18n::fmt("{} 分钟后", &[&((secs + 59) / 60)])
        } else if secs < 86400 {
            crate::i18n::fmt("{} 小时后", &[&((secs + 1799) / 3600)])
        } else {
            let days = secs / 86400;
            let hours = (secs % 86400) / 3600;
            if hours == 0 {
                crate::i18n::fmt("{} 天后", &[&days])
            } else {
                crate::i18n::fmt("{}天{}小时后", &[&days, &hours])
            }
        }
    }
}

/// 把到期时刻格式化为最短无歧义的 `@时间` 标记：
/// 今天 `@HH:MM`，今年其他日 `@MM-DD HH:MM`，跨年 `@YYYY-MM-DD HH:MM`。
pub fn format_due_marker(due: u64, now: u64) -> String {
    let (dy, dm, dd, dh, dmin) = local_ymd_hm(due);
    let (ny, nm, nd, _, _) = local_ymd_hm(now);
    if (dy, dm, dd) == (ny, nm, nd) {
        format!("@{dh:02}:{dmin:02}")
    } else if dy == ny {
        format!("@{dm:02}-{dd:02} {dh:02}:{dmin:02}")
    } else {
        format!("@{dy:04}-{dm:02}-{dd:02} {dh:02}:{dmin:02}")
    }
}

/// 完整绝对标记 `@YYYY-MM-DD HH:MM`（循环提醒必须带锚点，不能用短格式）。
pub fn format_abs_marker(due: u64) -> String {
    let (y, mo, d, h, m) = local_ymd_hm(due);
    format!("@{y:04}-{mo:02}-{d:02} {h:02}:{m:02}")
}

/// 循环规则的当前语言短标签（弹窗选项 / 清单徽标 / 写入正文共用）。
pub fn recurrence_label(rule: Recurrence) -> String {
    match rule {
        Recurrence::Daily => crate::i18n::t("每天").to_owned(),
        Recurrence::Workdays => crate::i18n::t("每个工作日").to_owned(),
        Recurrence::Weekly => crate::i18n::t("每周").to_owned(),
        Recurrence::EveryWeeks(n) => crate::i18n::fmt("每{}周", &[&n]),
        Recurrence::Monthly => crate::i18n::t("每月").to_owned(),
        Recurrence::MonthlyOn(n) => crate::i18n::fmt("每月{}日", &[&n]),
        Recurrence::EveryMonths(n) => crate::i18n::fmt("每{}个月", &[&n]),
        Recurrence::MonthlyLastDay => crate::i18n::t("每月最后一天").to_owned(),
        Recurrence::MonthlyLastWorkday => crate::i18n::t("每月最后一个工作日").to_owned(),
        Recurrence::Quarterly => crate::i18n::t("每季度").to_owned(),
        Recurrence::Yearly => crate::i18n::t("每年").to_owned(),
        Recurrence::EveryDays(n) => crate::i18n::fmt("每{}天", &[&n]),
        Recurrence::WeeklyWorkday(n) => crate::i18n::fmt("每周第{}个工作日", &[&n]),
        Recurrence::MonthlyWorkday(n) => crate::i18n::fmt("每月第{}个工作日", &[&n]),
    }
}

/// 锚点＋规则的完整循环标记。
pub fn format_recurring_marker(due: u64, rule: Recurrence) -> String {
    format!("{} {}", format_abs_marker(due), recurrence_label(rule))
}

/// 去掉该行的重复规则尾巴，保留绝对锚点（退化为一次性提醒）。
pub fn stop_recurrence(text: &str, line_idx: usize, now: u64) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    let mut changed = false;
    for (i, seg) in text.split_inclusive('\n').enumerate() {
        let body = seg.trim_end_matches(['\r', '\n']);
        let eol = &seg[body.len()..];
        if i == line_idx {
            let marker = first_stamp_in_line(body, now)?;
            if marker.recurrence.is_none() {
                return None;
            }
            // 去掉规则与其前置空白，保留 `@YYYY-MM-DD HH:MM`（17 字节）。
            let keep = marker.start + 17;
            out.push_str(&body[..keep]);
            out.push_str(&body[marker.end..]);
            changed = true;
        } else {
            out.push_str(body);
        }
        out.push_str(eol);
    }
    changed.then_some(out)
}

/// 到期时刻的 `HH:MM` 文本（测试辅助）。
#[cfg(test)]
pub fn format_due_hm(due: u64) -> String {
    let (_, _, _, h, min) = local_ymd_hm(due);
    format!("{h:02}:{min:02}")
}

/// 在指定行写入或清除 `@时间` 标记；写入时自动替换该行原有标记，其余行不变。
pub fn apply_line_marker(text: &str, line: usize, marker: Option<&str>, now: u64) -> String {
    let Some((start, end)) = line_byte_range(text, line) else {
        return text.to_owned();
    };
    let (content, eol) = strip_eol(&text[start..end]);
    let mut clean = if let Some(m) = first_stamp_in_line(content, now) {
        let mut s = String::with_capacity(content.len());
        s.push_str(&content[..m.start]);
        s.push_str(&content[m.end..]);
        s.trim_end().to_owned()
    } else {
        content.trim_end().to_owned()
    };
    if let Some(marker) = marker {
        if !clean.is_empty() {
            clean.push(' ');
        }
        clean.push_str(marker);
    }
    let mut out = String::with_capacity(text.len() + 16);
    out.push_str(&text[..start]);
    out.push_str(&clean);
    out.push_str(eol);
    out.push_str(&text[end..]);
    out
}

/// 旧版页面级提醒迁移：在正文末尾追加一条待办行承载原到期时刻。
pub fn append_migration_line(text: &str, marker: &str) -> String {
    let line = format!("- [ ] 提醒 {marker}");
    if text.trim().is_empty() {
        line
    } else if text.ends_with('\n') {
        format!("{text}{line}")
    } else {
        format!("{text}\n{line}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hhmm_and_strips_marker() {
        let (y, m, d, _, _) = local_ymd_hm(crate::note::now_sec());
        let now = crate::platform::win32::local_datetime_to_unix(y, m, d, 0, 0).unwrap();
        let got = parse_inline_reminders("- [ ] 交报表 @18:30\n普通行", now);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].line, 0);
        assert_eq!(got[0].text, "- [ ] 交报表");
        assert_eq!(
            got[0].due,
            crate::platform::win32::local_datetime_to_unix(y, m, d, 18, 30).unwrap(),
        );
    }

    #[test]
    fn relative_hhmm_fires_when_heartbeat_crosses_due() {
        let due = crate::platform::win32::local_datetime_to_unix(2026, 12, 28, 13, 12).unwrap();
        let prev = due - 30;
        let current = due + 15;
        let got = parse_inline_reminders_due_between("交报表 @13:12", prev, current);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].due, due);
        assert_eq!(got[0].text, "交报表");
        // 下一心跳区间内不再重复触发同一时刻。
        assert!(parse_inline_reminders_due_between("交报表 @13:12", current, current + 60).is_empty());
    }

    #[test]
    fn freeze_relative_stamp_to_full_date() {
        let due = crate::platform::win32::local_datetime_to_unix(2026, 12, 28, 13, 12).unwrap();
        let text = "A @13:12\r\nB @12-28 13:12\r\nC @2027-01-05 14:00\r\n";
        assert_eq!(
            freeze_relative_stamp(text, 0, due).unwrap(),
            "A @2026-12-28 13:12\r\nB @12-28 13:12\r\nC @2027-01-05 14:00\r\n",
        );
        assert_eq!(
            freeze_relative_stamp(text, 1, due).unwrap(),
            "A @13:12\r\nB @2026-12-28 13:12\r\nC @2027-01-05 14:00\r\n",
        );
        // 绝对标记无需改写，越界行号也无改写。
        assert_eq!(freeze_relative_stamp(text, 2, due), None);
        assert_eq!(freeze_relative_stamp(text, 9, due), None);
        // 固化后重新解析得到与 FiredKey.due 相同的时刻，不再顺延。
        let frozen = freeze_relative_stamp(text, 0, due).unwrap();
        assert_eq!(parse_inline_reminders(&frozen, due + 3600)[0].due, due);
    }

    #[test]
    fn past_hhmm_rolls_to_tomorrow() {
        let now = crate::platform::win32::local_datetime_to_unix(2026, 12, 24, 20, 0).unwrap();
        let got = parse_inline_reminders("开会@09:00", now);
        assert_eq!(got.len(), 1);
        assert_eq!(
            got[0].due,
            crate::platform::win32::local_datetime_to_unix(2026, 12, 25, 9, 0).unwrap(),
        );
    }

    #[test]
    fn parses_month_day_and_full_date() {
        let now = crate::platform::win32::local_datetime_to_unix(2026, 12, 24, 10, 0).unwrap();
        let got = parse_inline_reminders(
            "A @12-25 09:30\nB @2027-01-05 14:00", now,
        );
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].text, "A");
        assert_eq!(
            got[0].due,
            crate::platform::win32::local_datetime_to_unix(2026, 12, 25, 9, 30).unwrap(),
        );
        assert_eq!(got[1].text, "B");
        assert_eq!(
            got[1].due,
            crate::platform::win32::local_datetime_to_unix(2027, 1, 5, 14, 0).unwrap(),
        );
    }

    #[test]
    fn ignores_emails_code_fences_and_done_tasks() {
        let now = crate::platform::win32::local_datetime_to_unix(2026, 12, 24, 10, 0).unwrap();
        let src = concat!(
            "联系 user@20:30\n",
            "```\n",
            "代码示例 @18:00\n",
            "```\n",
            "- [x] 已完成 @19:00\n",
            "有效 @20:30",
        );
        let got = parse_inline_reminders(src, now);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].line, 5);
        assert_eq!(got[0].text, "有效");
    }

    #[test]
    fn invalid_times_are_ignored() {
        let now = crate::platform::win32::local_datetime_to_unix(2026, 12, 24, 10, 0).unwrap();
        let got = parse_inline_reminders("A @25:99\nB @20:30\nC @13-40 09:00", now);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].text, "B");
    }

    #[test]
    fn format_due_marker_uses_shortest_unambiguous_form() {
        let now = crate::platform::win32::local_datetime_to_unix(2026, 12, 24, 10, 0).unwrap();
        let today = crate::platform::win32::local_datetime_to_unix(2026, 12, 24, 18, 30).unwrap();
        let tomorrow = crate::platform::win32::local_datetime_to_unix(2026, 12, 25, 9, 0).unwrap();
        let next_year = crate::platform::win32::local_datetime_to_unix(2027, 1, 5, 14, 0).unwrap();
        assert_eq!(format_due_marker(today, now), "@18:30");
        assert_eq!(format_due_marker(tomorrow, now), "@12-25 09:00");
        assert_eq!(format_due_marker(next_year, now), "@2027-01-05 14:00");
    }

    #[test]
    fn apply_line_marker_inserts_replaces_and_clears() {
        let (y, m, d, _, _) = local_ymd_hm(crate::note::now_sec());
        let now = crate::platform::win32::local_datetime_to_unix(y, m, d, 0, 0).unwrap();
        let due = crate::platform::win32::local_datetime_to_unix(y, m, d, 18, 30).unwrap();
        let src = "第一行\n交报表\n第三行\n";
        let set = apply_line_marker(src, 1, Some("@18:30"), now);
        assert_eq!(set, "第一行\n交报表 @18:30\n第三行\n");
        assert_eq!(line_reminder(&set, 1, now).unwrap().due, due);
        let replaced = apply_line_marker(&set, 1, Some("@12-25 09:00"), now);
        assert_eq!(replaced, "第一行\n交报表 @12-25 09:00\n第三行\n");
        let cleared = apply_line_marker(&replaced, 1, None, now);
        assert_eq!(cleared, src);
        // 末尾换行后的空行也可写入/清除提醒。
        let trailing = apply_line_marker(src, 3, Some("@18:30"), now);
        assert_eq!(trailing, "第一行\n交报表\n第三行\n@18:30");
        assert_eq!(line_reminder(&trailing, 3, now).unwrap().due, due);
        assert_eq!(apply_line_marker(&trailing, 3, None, now), src);
    }

    #[test]
    fn collects_inline_reminders_across_notes_sorted_by_due() {
        use crate::note::Note;
        let now = crate::note::now_sec();
        let marker_in = |secs: u64| {
            let (y, m, d, h, min) = local_ymd_hm(now + secs);
            format!("@{y:04}-{m:02}-{d:02} {h:02}:{min:02}")
        };
        let mut n1 = Note::new("n1".to_owned(), crate::note::NoteColor::Yellow, [0.0, 0.0]);
        *n1.text_mut() = format!("晚些交报表 {}\n明早开会 {}", marker_in(7200), marker_in(3600));
        let mut n2 = Note::new("n2".to_owned(), crate::note::NoteColor::Green, [10.0, 10.0]);
        *n2.text_mut() = format!("上午提醒 {}", marker_in(1800));
        let got = collect_inline_reminders(&[n1, n2], now);
        assert_eq!(got.len(), 3);
        assert_eq!(got[0].text, "上午提醒");
        assert_eq!(got[0].note_id, "n2");
        assert_eq!(got[1].text, "明早开会");
        assert_eq!(got[1].note_id, "n1");
        assert_eq!(got[2].text, "晚些交报表");
        assert_eq!(got[2].note_id, "n1");
    }

    #[test]
    fn migration_line_keeps_existing_content() {
        assert_eq!(append_migration_line("", "@18:30"), "- [ ] 提醒 @18:30");
        assert_eq!(append_migration_line("已记", "@18:30"), "已记\n- [ ] 提醒 @18:30");
        assert_eq!(append_migration_line("已记\n", "@18:30"), "已记\n- [ ] 提醒 @18:30");
    }

    #[test]
    fn missed_reminders_captures_hhmm_due_during_shutdown_once() {
        use crate::note::Note;
        let (y, mo, d, _, _) = crate::platform::win32::local_now_parts();
        let last_seen = crate::platform::win32::local_datetime_to_unix(y, mo, d, 9, 0).unwrap();
        let startup = crate::platform::win32::local_datetime_to_unix(y, mo, d, 12, 0).unwrap();
        let due = crate::platform::win32::local_datetime_to_unix(y, mo, d, 11, 0).unwrap();
        let mut n = Note::new("n1".to_owned(), crate::note::NoteColor::Yellow, [0.0, 0.0]);
        n.hidden = true;
        *n.text_mut() = "交报表 @11:00".to_owned();

        let state = ReminderState { last_seen, ..Default::default() };
        let got = missed_reminders(&[n.clone()], last_seen, startup, &state);
        assert_eq!(got.len(), 1, "关机期间到期的 @HH:MM 应补弹一次");
        assert_eq!(got[0].due, due);
        assert!(got[0].hidden);

        // 已确认接收 / 已在待确认弹窗 / 已在稍后提醒队列中，均不再重复补弹。
        let ack = ReminderState {
            last_seen, fired: vec![got[0].key()], ..Default::default()
        };
        assert!(missed_reminders(&[n.clone()], last_seen, startup, &ack).is_empty());
        let pending = ReminderState {
            last_seen, pending: got.clone(), ..Default::default()
        };
        assert!(missed_reminders(&[n.clone()], last_seen, startup, &pending).is_empty());
        let snoozed = ReminderState {
            last_seen,
            snoozed: vec![SnoozeKey {
                note_id: got[0].note_id.clone(), due, line: got[0].line, until: startup + 600,
            }],
            ..Default::default()
        };
        assert!(missed_reminders(&[n], last_seen, startup, &snoozed).is_empty());
    }

    #[test]
    fn filter_entries_by_hidden_and_soon() {
        use crate::note::Note;
        let now = crate::note::now_sec();
        let marker_in = |secs: u64| {
            let (y, m, d, h, min) = local_ymd_hm(now + secs);
            format!("@{y:04}-{m:02}-{d:02} {h:02}:{min:02}")
        };
        let mut a = Note::new("a".into(), crate::note::NoteColor::Yellow, [0.0, 0.0]);
        a.hidden = true;
        *a.text_mut() = format!("隐藏便签提醒 {}", marker_in(600));
        let mut b = Note::new("b".into(), crate::note::NoteColor::Green, [10.0, 10.0]);
        *b.text_mut() = format!("45 分钟后提醒 {}", marker_in(2700));
        let mut c = Note::new("c".into(), crate::note::NoteColor::Blue, [20.0, 20.0]);
        *c.text_mut() = format!("两小时后提醒 {}", marker_in(7200));
        let entries = collect_inline_reminders(&[a, b, c], now);
        assert_eq!(entries.len(), 3);
        assert!(entries[0].hidden);
        assert_eq!(DEFAULT_SOON_WINDOW_MIN, 60);
        assert_eq!(DEFAULT_SOON_MODE, SoonMode::EndOfToday);
        assert_eq!(soon_window_secs(60), 60 * 60);
        let cut = |m| soon_cutoff(SoonMode::Duration, m, now);
        assert_eq!(filter_entries(&entries, ReminderFilter::All, now, cut(60)).len(), 3);
        assert_eq!(filter_entries(&entries, ReminderFilter::Hidden, now, cut(60)).len(), 1);
        assert_eq!(filter_entries(&entries, ReminderFilter::Soon, now, cut(60)).len(), 2);
        assert_eq!(cut(30), cut(60), "30 分钟向上钳位到 1 小时");
        assert_eq!(filter_entries(&entries, ReminderFilter::Soon, now, cut(1440)).len(), 3);
    }

    #[test]
    fn sanitize_soon_window_minutes_clamps_and_rounds_to_step() {
        assert_eq!(sanitize_soon_window_minutes(0), 60);
        assert_eq!(sanitize_soon_window_minutes(30), 60);
        assert_eq!(sanitize_soon_window_minutes(59), 60);
        assert_eq!(sanitize_soon_window_minutes(60), 60);
        assert_eq!(sanitize_soon_window_minutes(89), 60);
        assert_eq!(sanitize_soon_window_minutes(90), 120);
        assert_eq!(sanitize_soon_window_minutes(120), 120);
        assert_eq!(sanitize_soon_window_minutes(1439), 1440);
        assert_eq!(sanitize_soon_window_minutes(1440), 1440);
        assert_eq!(sanitize_soon_window_minutes(10000), 1440);
        assert_eq!(SOON_WINDOW_STEP, 60);
        assert_eq!(SOON_WINDOW_MAX, 1440);
        assert_eq!(SOON_WINDOW_MIN, 60);
    }

    #[test]
    fn soon_cutoff_by_modes_and_rollover() {
        use crate::platform::win32::local_datetime_to_unix as dt;
        let morning = dt(2026, 12, 27, 9, 30).unwrap();
        assert_eq!(soon_cutoff(SoonMode::BeforeNoon, 60, morning), dt(2026, 12, 27, 12, 0).unwrap());
        assert_eq!(soon_cutoff(SoonMode::BeforeEvening, 60, morning), dt(2026, 12, 27, 18, 0).unwrap());
        assert_eq!(soon_cutoff(SoonMode::EndOfToday, 60, morning), dt(2026, 12, 28, 0, 0).unwrap());
        assert_eq!(soon_cutoff(SoonMode::Duration, 180, morning), morning + 3 * 3600);

        let afternoon = dt(2026, 12, 27, 15, 0).unwrap();
        assert_eq!(soon_cutoff(SoonMode::BeforeNoon, 60, afternoon), dt(2026, 12, 28, 12, 0).unwrap());
        assert_eq!(soon_cutoff(SoonMode::BeforeEvening, 60, afternoon), dt(2026, 12, 27, 18, 0).unwrap());

        let night = dt(2026, 12, 27, 20, 0).unwrap();
        assert_eq!(soon_cutoff(SoonMode::BeforeEvening, 60, night), dt(2026, 12, 28, 18, 0).unwrap());
        assert_eq!(soon_cutoff(SoonMode::EndOfToday, 60, night), dt(2026, 12, 28, 0, 0).unwrap());
        assert_eq!(end_of_today(night), dt(2026, 12, 28, 0, 0).unwrap());
        assert!(soon_cutoff(SoonMode::BeforeNoon, 60, morning) > morning);
        assert!(soon_cutoff(SoonMode::BeforeEvening, 60, night) > end_of_today(night));
    }

    #[test]
    fn soon_mode_code_roundtrip() {
        for m in [
            SoonMode::Duration,
            SoonMode::BeforeNoon,
            SoonMode::BeforeEvening,
            SoonMode::EndOfToday,
        ] {
            assert_eq!(SoonMode::from_code(m.code()), m);
        }
        assert_eq!(SoonMode::from_code(""), SoonMode::EndOfToday);
        assert_eq!(SoonMode::from_code("garbage"), SoonMode::EndOfToday);
    }

    #[test]
    fn format_remaining_uses_days_hours_past_one_day() {
        let now = crate::note::now_sec();
        assert_eq!(format_remaining(now.saturating_sub(10)), "提醒已到期");
        assert_eq!(format_remaining(now + 10 * 60 + 30), "11 分钟后");
        assert_eq!(format_remaining(now + 3 * 3600 + 120), "3 小时后");
        assert_eq!(
            format_remaining(now + 2 * 86400 + 5 * 3600 + 120),
            "2天5小时后",
        );
        assert_eq!(format_remaining(now + 3 * 86400 + 120), "3 天后");
    }

    fn ts(y: i32, mo: u32, d: u32, h: u32, m: u32) -> u64 {
        crate::platform::win32::local_datetime_to_unix(y, mo, d, h, m).unwrap()
    }

    #[test]
    fn parse_recurrence_accepts_zh_and_en_rules() {
        for (text, want) in [
            ("每天", Recurrence::Daily),
            ("daily", Recurrence::Daily),
            ("每周", Recurrence::Weekly),
            ("weekly", Recurrence::Weekly),
            ("每月", Recurrence::Monthly),
            ("monthly", Recurrence::Monthly),
            ("每个工作日", Recurrence::Workdays),
            ("every weekday", Recurrence::Workdays),
            ("每月15日", Recurrence::MonthlyOn(15)),
            ("monthly on day 15", Recurrence::MonthlyOn(15)),
            ("monthly 15", Recurrence::MonthlyOn(15)),
            ("每月最后一天", Recurrence::MonthlyLastDay),
            ("monthly last day", Recurrence::MonthlyLastDay),
            ("每月最后一个工作日", Recurrence::MonthlyLastWorkday),
            ("monthly last weekday", Recurrence::MonthlyLastWorkday),
            ("每季度", Recurrence::Quarterly),
            ("quarterly", Recurrence::Quarterly),
            ("每年", Recurrence::Yearly),
            ("yearly", Recurrence::Yearly),
            ("每3天", Recurrence::EveryDays(3)),
            ("every 3 days", Recurrence::EveryDays(3)),
            ("每2周", Recurrence::EveryWeeks(2)),
            ("every 2 weeks", Recurrence::EveryWeeks(2)),
            ("每2个月", Recurrence::EveryMonths(2)),
            ("every 2 months", Recurrence::EveryMonths(2)),
            ("每周第2个工作日", Recurrence::WeeklyWorkday(2)),
            ("weekly weekday 2", Recurrence::WeeklyWorkday(2)),
            ("每月第3个工作日", Recurrence::MonthlyWorkday(3)),
            ("monthly weekday 3", Recurrence::MonthlyWorkday(3)),
        ] {
            let (len, got) = parse_recurrence(text).unwrap_or_else(|| panic!("{text}"));
            assert_eq!(&text[..len], text, "{text} 应完整匹配");
            assert_eq!(got, want, "{text}");
        }
        assert!(parse_recurrence("随便写").is_none());
    }

    #[test]
    fn recurrence_monthly_clamps_without_drift_and_every_days_advances() {
        let anchor = ts(2026, 1, 31, 9, 0);
        let due = recurrence_due((2026, 1, 31), 9, 0, Recurrence::Monthly, anchor - 1).unwrap();
        assert_eq!(due, anchor);
        let feb = recurrence_due((2026, 1, 31), 9, 0, Recurrence::Monthly, due).unwrap();
        assert_eq!(feb, ts(2026, 2, 28, 9, 0));
        let mar = recurrence_due((2026, 1, 31), 9, 0, Recurrence::Monthly, feb).unwrap();
        assert_eq!(mar, ts(2026, 3, 31, 9, 0), "钳位不应累积漂移");
        let apr = recurrence_due((2026, 1, 31), 9, 0, Recurrence::Monthly, mar).unwrap();
        assert_eq!(apr, ts(2026, 4, 30, 9, 0));

        let d1 = recurrence_due((2026, 1, 1), 9, 0, Recurrence::EveryDays(3), anchor - 1).unwrap();
        assert_eq!(d1, anchor);
        let d2 = recurrence_due((2026, 1, 1), 9, 0, Recurrence::EveryDays(3), d1).unwrap();
        assert_eq!(d2, ts(2026, 2, 3, 9, 0));
    }

    #[test]
    fn recurrence_quarterly_yearly_and_workdays() {
        let q1 = recurrence_due((2026, 11, 30), 9, 0, Recurrence::Quarterly, 0).unwrap();
        assert_eq!(q1, ts(2026, 11, 30, 9, 0));
        assert_eq!(
            recurrence_due((2026, 11, 30), 9, 0, Recurrence::Quarterly, q1).unwrap(),
            ts(2027, 2, 28, 9, 0),
        );
        assert_eq!(
            recurrence_due((2026, 11, 30), 9, 0, Recurrence::Quarterly, ts(2027, 2, 28, 9, 0)).unwrap(),
            ts(2027, 5, 30, 9, 0),
        );
        assert_eq!(
            recurrence_due((2024, 2, 29), 9, 0, Recurrence::Yearly, ts(2025, 2, 28, 9, 0)).unwrap(),
            ts(2026, 2, 28, 9, 0),
        );
        assert_eq!(
            recurrence_due((2024, 2, 29), 9, 0, Recurrence::Yearly, ts(2027, 2, 28, 9, 0)).unwrap(),
            ts(2028, 2, 29, 9, 0),
        );
        // 2026-12-01 是周二：第 1/2/3 个工作日为 12/01、12/02、12/03。
        assert_eq!(
            recurrence_due((2026, 12, 3), 9, 0, Recurrence::MonthlyWorkday(3), 0).unwrap(),
            ts(2026, 12, 3, 9, 0),
        );
        assert_eq!(
            recurrence_due((2026, 12, 3), 9, 0, Recurrence::MonthlyWorkday(3), ts(2026, 12, 3, 9, 0)).unwrap(),
            ts(2027, 1, 5, 9, 0),
        );
        // 超出当月工作日数时落最后一个工作日（2026-12 最后工作日为 12/31）。
        assert_eq!(
            recurrence_due((2026, 12, 3), 9, 0, Recurrence::MonthlyWorkday(30), 0).unwrap(),
            ts(2026, 12, 31, 9, 0),
        );
        // 2026-12-28 是周一：每周第 2 个工作日为周二 12/29。
        assert_eq!(
            recurrence_due((2026, 12, 28), 9, 0, Recurrence::WeeklyWorkday(2), 0).unwrap(),
            ts(2026, 12, 29, 9, 0),
        );
        assert_eq!(
            recurrence_due((2026, 12, 28), 9, 0, Recurrence::WeeklyWorkday(2), ts(2026, 12, 29, 9, 0)).unwrap(),
            ts(2027, 1, 5, 9, 0),
        );
    }

    #[test]
    fn recurring_marker_roundtrip_and_stop() {
        let due = ts(2026, 12, 3, 9, 0);
        let text = "交报表 @2026-12-03 09:00 每月第3个工作日\n普通行";
        let got = parse_inline_reminders(text, due - 1);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].due, due);
        assert_eq!(got[0].recurrence, Some(Recurrence::MonthlyWorkday(3)));
        assert_eq!(got[0].text, "交报表");
        // 确认时不能固化循环标记，否则规则丢失。
        assert_eq!(freeze_relative_stamp(text, 0, due), None);
        // 下一步由规则算出。
        let next = parse_inline_reminders(text, due);
        assert_eq!(next[0].due, ts(2027, 1, 5, 9, 0));
        // 停止重复后只保留绝对锚点。
        let stopped = stop_recurrence(text, 0, due - 1).unwrap();
        assert_eq!(stopped, "交报表 @2026-12-03 09:00\n普通行");
        let one = parse_inline_reminders(&stopped, due - 1);
        assert_eq!(one[0].recurrence, None);
        assert_eq!(one[0].due, due);
        assert_eq!(stop_recurrence(&stopped, 0, due - 1), None);
    }

    #[test]
    fn missed_reminders_recurring_catches_up_once() {
        let anchor = ts(2026, 12, 28, 9, 0);
        let mut n = crate::note::Note::new("n1".into(), crate::note::NoteColor::Yellow, [0.0, 0.0]);
        *n.text_mut() = "每天开会 @2026-12-28 09:00 每天".into();
        let got = missed_reminders(&[n], anchor - 60, anchor + 3 * 86400, &ReminderState::default());
        assert_eq!(got.len(), 1, "关机多天只补最近一次");
        assert_eq!(got[0].due, anchor);
        assert_eq!(got[0].recurrence, Some(Recurrence::Daily));
    }

    #[test]
    fn recurrence_workdays_every_weeks_months_and_month_ends() {
        // 2026-12-25 周五 -> 下一个工作日为周一 12/28。
        assert_eq!(
            recurrence_due((2026, 12, 25), 9, 0, Recurrence::Workdays, 0).unwrap(),
            ts(2026, 12, 25, 9, 0),
        );
        assert_eq!(
            recurrence_due((2026, 12, 25), 9, 0, Recurrence::Workdays, ts(2026, 12, 25, 9, 0)).unwrap(),
            ts(2026, 12, 28, 9, 0),
        );
        assert_eq!(
            recurrence_due((2026, 12, 25), 9, 0, Recurrence::Workdays, ts(2026, 12, 28, 9, 0)).unwrap(),
            ts(2026, 12, 29, 9, 0),
        );
        // 每 2 周：锚点周一 -> 两周后的周一。
        assert_eq!(
            recurrence_due((2026, 12, 28), 9, 0, Recurrence::EveryWeeks(2), 0).unwrap(),
            ts(2026, 12, 28, 9, 0),
        );
        assert_eq!(
            recurrence_due((2026, 12, 28), 9, 0, Recurrence::EveryWeeks(2), ts(2026, 12, 28, 9, 0)).unwrap(),
            ts(2027, 1, 11, 9, 0),
        );
        // 每 2 个月：以锚点日 31 为基准钳位，不累积漂移。
        assert_eq!(
            recurrence_due((2026, 12, 31), 9, 0, Recurrence::EveryMonths(2), 0).unwrap(),
            ts(2026, 12, 31, 9, 0),
        );
        let m1 = recurrence_due((2026, 12, 31), 9, 0, Recurrence::EveryMonths(2), ts(2026, 12, 31, 9, 0)).unwrap();
        assert_eq!(m1, ts(2027, 2, 28, 9, 0));
        assert_eq!(
            recurrence_due((2026, 12, 31), 9, 0, Recurrence::EveryMonths(2), m1).unwrap(),
            ts(2027, 4, 30, 9, 0),
        );
        // 每月最后一天：1/31 是周日仍是最后一天，2 月落 28 日。
        let d1 = recurrence_due((2026, 12, 31), 9, 0, Recurrence::MonthlyLastDay, ts(2026, 12, 31, 9, 0)).unwrap();
        assert_eq!(d1, ts(2027, 1, 31, 9, 0));
        assert_eq!(
            recurrence_due((2026, 12, 31), 9, 0, Recurrence::MonthlyLastDay, d1).unwrap(),
            ts(2027, 2, 28, 9, 0),
        );
        // 每月最后一个工作日：1/31 周日 -> 1/29 周五；2/28 周日 -> 2/26 周五。
        let w1 = recurrence_due((2026, 12, 31), 9, 0, Recurrence::MonthlyLastWorkday, ts(2026, 12, 31, 9, 0)).unwrap();
        assert_eq!(w1, ts(2027, 1, 29, 9, 0));
        assert_eq!(
            recurrence_due((2026, 12, 31), 9, 0, Recurrence::MonthlyLastWorkday, w1).unwrap(),
            ts(2027, 2, 26, 9, 0),
        );
        // 中英标签写入后均可回解，切语言不失效。
        for rule in [
            Recurrence::Workdays,
            Recurrence::EveryWeeks(2),
            Recurrence::EveryMonths(2),
            Recurrence::MonthlyLastDay,
            Recurrence::MonthlyLastWorkday,
        ] {
            let label = super::recurrence_label(rule);
            assert_eq!(parse_recurrence(&label).map(|(_, r)| r), Some(rule), "{label}");
        }
    }

    #[test]
    fn inline_marker_char_ranges_cover_time_and_rule_and_skip_fence() {
        let now = ts(2026, 12, 28, 20, 0);
        let src = "交报表 @2026-12-29 09:00 每天 备注\n开会 @09:30\n```\n示例 @10:00\n```\n中文@18:00";
        let ranges = inline_marker_char_ranges(src, now);
        assert_eq!(ranges.len(), 3);
        let chars: Vec<char> = src.chars().collect();
        let slice = |(a, b): (usize, usize)| -> String { chars[a..b].iter().collect() };
        assert_eq!(slice(ranges[0]), "@2026-12-29 09:00 每天");
        assert_eq!(slice(ranges[1]), "@09:30");
        assert_eq!(slice(ranges[2]), "@18:00", "紧贴中文的 @ 合法标记也应命中");
    }

    #[test]
    fn workday_rules_respect_holidays_and_makeup_days() {
        let _g = crate::holiday::test_lock();
        use crate::holiday::HolidayConfig;
        let (cfg, invalid) = HolidayConfig::parse(
            "off:\n  - 2028-02-01\n  - 2028-02-02\n  - 2028-02-07\n  - 2028-02-08\nmakeup:\n  - 2028-02-05\n",
        );
        assert!(invalid.is_empty());
        crate::holiday::set_for_test(cfg);
        // 2028-02-04 周五之后：2/5 周六补班算工作日；2/7、2/8 放假跳过，落到 2/9。
        let t1 = recurrence_due((2028, 2, 4), 9, 0, Recurrence::Workdays, ts(2028, 2, 4, 9, 0)).unwrap();
        assert_eq!(t1, ts(2028, 2, 5, 9, 0));
        let t2 = recurrence_due((2028, 2, 4), 9, 0, Recurrence::Workdays, t1).unwrap();
        assert_eq!(t2, ts(2028, 2, 9, 9, 0));
        // 当月第 1 个工作日：跳过 2/1、2/2 休假日，落到 2/3。
        assert_eq!(
            recurrence_due((2028, 2, 1), 9, 0, Recurrence::MonthlyWorkday(1), 0).unwrap(),
            ts(2028, 2, 3, 9, 0),
        );
        // 每周第 1 个工作日：锚点 2/7 所在周周一 2/7、周二 2/8 均放假，落到 2/9。
        assert_eq!(
            recurrence_due((2028, 2, 7), 9, 0, Recurrence::WeeklyWorkday(1), 0).unwrap(),
            ts(2028, 2, 9, 9, 0),
        );
        crate::holiday::set_for_test(HolidayConfig::default());
    }

    #[test]
    fn weekly_workday_falls_back_to_actual_workday_when_week_is_shorter() {
        let _g = crate::holiday::test_lock();
        use crate::holiday::HolidayConfig;
        // 2028-02-07（周一）~ 02-11（周五）全周放假，仅 02-12（周六）调休补班。
        let (cfg, invalid) = HolidayConfig::parse(
            "off:\n  - 2028-02-07\n  - 2028-02-08\n  - 2028-02-09\n  - 2028-02-10\n  - 2028-02-11\nmakeup:\n  - 2028-02-12\n",
        );
        assert!(invalid.is_empty());
        crate::holiday::set_for_test(cfg);
        // 第 5 个工作日不存在，回退到该周最后一个实际工作日 2/12，而非硬编码周五 2/11。
        assert_eq!(
            recurrence_due((2028, 2, 7), 9, 0, Recurrence::WeeklyWorkday(5), 0).unwrap(),
            ts(2028, 2, 12, 9, 0),
        );
        // 整周全放假且无补班时顺延到下一周第一个工作日。
        let (cfg2, invalid2) = HolidayConfig::parse(
            "off:\n  - 2028-02-07\n  - 2028-02-08\n  - 2028-02-09\n  - 2028-02-10\n  - 2028-02-11\n  - 2028-02-12\n  - 2028-02-13\n",
        );
        assert!(invalid2.is_empty());
        crate::holiday::set_for_test(cfg2);
        assert_eq!(
            recurrence_due((2028, 2, 7), 9, 0, Recurrence::WeeklyWorkday(1), 0).unwrap(),
            ts(2028, 2, 14, 9, 0),
        );
        crate::holiday::set_for_test(HolidayConfig::default());
    }
}
