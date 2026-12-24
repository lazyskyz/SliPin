//! 行内 `@时间` 提醒：在便签正文任意行标记时刻，实现「指定提醒哪一条」。
//!
//! 支持三种写法（@ 前不能是 ASCII 字母/数字/._-，避免误伤邮箱；@ 后必须是时间样式）：
//! - `@HH:MM` —— 今天 HH:MM；若已过，自动顺延到明天
//! - `@MM-DD HH:MM` —— 今年该月日；若已过，顺延到明年
//! - `@YYYY-MM-DD HH:MM` —— 指定日期时间
//!
//! 跳过代码围栏与已勾选的待办行（`- [x]`），勾选完成即自动不再提醒。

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
        if in_fence {
            continue;
        }
        let low = trimmed.to_ascii_lowercase();
        if low.starts_with("- [x]") || low.starts_with("* [x]") || low.starts_with("+ [x]") {
            continue;
        }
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
                let mut clean = String::with_capacity(line.len());
                clean.push_str(&line[..i]);
                clean.push_str(&line[after + len..]);
                let text = clean.trim().to_owned();
                if !text.is_empty() {
                    out.push(InlineReminder { line: line_idx, text, due });
                }
                break; // 一行只取首个时间标记，避免同一条重复提醒
            }
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hhmm_and_strips_marker() {
        let now = crate::platform::win32::local_datetime_to_unix(2026, 12, 24, 10, 0).unwrap();
        let got = parse_inline_reminders("- [ ] 交报表 @18:30\n普通行", now);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].line, 0);
        assert_eq!(got[0].text, "- [ ] 交报表");
        assert_eq!(
            got[0].due,
            crate::platform::win32::local_datetime_to_unix(2026, 12, 24, 18, 30).unwrap(),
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
}
