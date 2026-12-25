//! 行内 `@时间` 提醒：在便签正文任意行标记时刻，实现「指定提醒哪一条」。
//!
//! 支持三种写法（@ 前不能是 ASCII 字母/数字/._-，避免误伤邮箱；@ 后必须是时间样式）：
//! - `@HH:MM` —— 今天 HH:MM；若已过，自动顺延到明天
//! - `@MM-DD HH:MM` —— 今年该月日；若已过，顺延到明年
//! - `@YYYY-MM-DD HH:MM` —— 指定日期时间
//!
//! 跳过代码围栏与已勾选的待办行（`- [x]`），勾选完成即自动不再提醒。
//! 铃铛 / `Ctrl+Shift+R` 的快捷时间与自定义日期时间也统一写入光标所在行的 `@时间`，
//! 与手写标记共用同一套解析与触发逻辑，不再有并行的页面级提醒。

/// 一条行内提醒。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InlineReminder {
    /// 0 起的正文行号。
    pub line: usize,
    /// 去掉 `@时间` 标记后的该行正文，用于到期弹窗。
    pub text: String,
    /// 到期时刻（Unix 秒，本地时区）。
    pub due: u64,
}

/// 某一行上已有的时间标记（字节偏移，相对该行不含换行的正文）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineMarker {
    pub start: usize,
    pub end: usize,
    pub due: u64,
}

enum Stamp {
    Time { h: u32, m: u32 },
    MonthDay { mo: u32, d: u32, h: u32, m: u32 },
    Full { y: i32, mo: u32, d: u32, h: u32, m: u32 },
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

/// 解析 `@` 之后的时间标记；返回 (标记字节长度, 时刻)。
fn parse_stamp(bytes: &[u8], at: usize) -> Option<(usize, Stamp)> {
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

fn stamp_due(stamp: Stamp, now: u64) -> Option<u64> {
    let (y, mo, d, _, _) = crate::platform::win32::local_now_parts();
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
    }
}

fn is_boundary(b: Option<u8>) -> bool {
    b.is_none() || b.is_some_and(|c| {
        c.is_ascii_whitespace() || matches!(c, b';' | b',' | b'.' | b')' | b']' | b'}' | b'(')
            || c >= 0x80 // 中文标点（UTF-8 首字节）
    })
}

/// 在单行内找第一个合法 `@时间` 标记。
fn first_stamp_in_line(line: &str, now: u64) -> Option<LineMarker> {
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
                    stamp_due(stamp, now).map(|due| (len, due))
                } else {
                    None
                }
            })
        } else {
            None
        };
        if let Some((len, due)) = found {
            return Some(LineMarker { start: i, end: after + len, due });
        }
        i += 1;
    }
    None
}

fn is_done_task(line: &str) -> bool {
    let low = line.trim_start().to_ascii_lowercase();
    low.starts_with("- [x]") || low.starts_with("* [x]") || low.starts_with("+ [x]")
}

/// 解析正文中的行内提醒；`now` 为当前 Unix 秒，用于判断 `@HH:MM` 是今天还是明天。
pub fn parse_inline_reminders(text: &str, now: u64) -> Vec<InlineReminder> {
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
            let mut clean = String::with_capacity(line.len());
            clean.push_str(&line[..m.start]);
            clean.push_str(&line[m.end..]);
            let text = clean.trim().to_owned();
            if !text.is_empty() {
                out.push(InlineReminder { line: line_idx, text, due: m.due });
            }
        }
    }
    out
}

/// 汇总清单里的一条行内提醒（跨便签）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReminderEntry {
    pub note_id: String,
    pub note_title: String,
    pub line: usize,
    pub text: String,
    pub due: u64,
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
            });
        }
    }
    out.sort_by_key(|r| r.due);
    out
}

/// 按行号取行在 `text` 中的字节区间 `[start, end)`（含行尾换行）。
fn line_byte_range(text: &str, line: usize) -> Option<(usize, usize)> {
    let mut start = 0;
    for (idx, part) in text.split_inclusive('\n').enumerate() {
        if idx == line {
            return Some((start, start + part.len()));
        }
        start += part.len();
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

/// 把提醒时间格式化成「X 分钟后 / X 小时后 / 提醒已到期」。
pub fn format_remaining(when: u64) -> String {
    let now = crate::note::now_sec();
    if when <= now {
        crate::i18n::t("提醒已到期").to_owned()
    } else {
        let secs = when - now;
        if secs < 3600 {
            crate::i18n::fmt("{} 分钟后", &[&((secs + 59) / 60)])
        } else {
            crate::i18n::fmt("{} 小时后", &[&((secs + 1799) / 3600)])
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
}
