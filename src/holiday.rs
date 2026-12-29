//! 中国大陆法定节假日与调休补班日（便携、离线、可编辑）。
//!
//! 随 exe 同目录的 `holidays.yaml` 保存 `off`（放假）与 `makeup`（周末调休上班）
//! 两组 `YYYY-MM-DD` 日期；首次启动若文件不存在，用内置国务院公布的 2026/2027
//! 官方安排生成一份，之后不覆盖用户编辑。文件变更时自动热加载，无需重启。
//! 工作日判定：周一～周五且不在 `off`，或日期在 `makeup`（补班优先于周末）。

use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::Path;
use std::sync::{Arc, Mutex, RwLock};
use std::time::SystemTime;

pub type Ymd = (i32, u32, u32);

/// 到期日相对常规周一～周五的节假日调整原因（供提醒清单角标说明）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HolidayAdjustment {
    /// 周末调休补班，被计入工作日。
    Makeup,
    /// 因 preceding 法定放假日而顺延到该日。
    OffShift,
}

/// `holidays.yaml` 的磁盘格式。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HolidayFile {
    #[serde(default)]
    pub off: Vec<String>,
    #[serde(default)]
    pub makeup: Vec<String>,
}

/// 解析后的进程内配置（O(1) 查表）。
#[derive(Clone, Debug, Default)]
pub struct HolidayConfig {
    off: HashSet<Ymd>,
    makeup: HashSet<Ymd>,
}

/// 保存时保留的文件头说明（与内置预置保持一致）。
pub const HEADER: &str = "\
# 中国大陆法定节假日与调休补班日（国务院办公厅公布，可由「节假日设置」编辑）
# off: 放假日期；makeup: 周末调休上班日期；格式 YYYY-MM-DD
# 工作日判定：周一～周五且不在 off，或日期在 makeup。
# 2026 年依据：国务院办公厅 2025-11-04 通知；2027 年依据：国务院办公厅 2026-11-05 通知。
";

/// 内置官方预置（2026/2027 国务院办公厅通知）。
const BUILTIN: &str = include_str!("../holidays.yaml");

const YAML_ERROR: &str = "<YAML 格式错误>";

static HOLIDAYS: RwLock<Option<Arc<HolidayConfig>>> = RwLock::new(None);
static LAST_MTIME: Mutex<Option<SystemTime>> = Mutex::new(None);
static LAST_ERROR: Mutex<Option<String>> = Mutex::new(None);

fn days_in_month(y: i32, mo: u32) -> u32 {
    match mo {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 { 29 } else { 28 }
        }
        _ => 0,
    }
}

/// 严格解析 `YYYY-MM-DD`，非法日期返回 None。
pub fn parse_ymd(s: &str) -> Option<Ymd> {
    let b = s.trim().as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return None;
    }
    let num = |a: &[u8]| -> Option<u32> {
        if !a.iter().all(|c| c.is_ascii_digit()) {
            return None;
        }
        std::str::from_utf8(a).ok()?.parse::<u32>().ok()
    };
    let y = num(&b[0..4])? as i32;
    let mo = num(&b[5..7])?;
    let d = num(&b[8..10])?;
    if (1..=12).contains(&mo) && d >= 1 && d <= days_in_month(y, mo) {
        Some((y, mo, d))
    } else {
        None
    }
}

impl HolidayConfig {
    /// 从磁盘文本解析；返回配置与所有无法识别的日期字符串。
    /// YAML 结构损坏时返回 `YAML_ERROR` 哨兵，调用方应保留旧配置。
    pub fn parse(text: &str) -> (Self, Vec<String>) {
        let file: HolidayFile = match serde_yaml::from_str(text) {
            Ok(f) => f,
            Err(_) => return (Self::default(), vec![YAML_ERROR.to_owned()]),
        };
        let mut cfg = Self::default();
        let mut invalid = Vec::new();
        for s in &file.off {
            if let Some(ymd) = parse_ymd(s) {
                cfg.off.insert(ymd);
            } else if !s.trim().is_empty() {
                invalid.push(s.clone());
            }
        }
        for s in &file.makeup {
            if let Some(ymd) = parse_ymd(s) {
                cfg.makeup.insert(ymd);
            } else if !s.trim().is_empty() {
                invalid.push(s.clone());
            }
        }
        (cfg, invalid)
    }

    pub fn is_workday(&self, y: i32, mo: u32, d: u32) -> bool {
        let ymd = (y, mo, d);
        if self.makeup.contains(&ymd) {
            return true;
        }
        if self.off.contains(&ymd) {
            return false;
        }
        (crate::platform::win32::civil_days(y, mo, d) + 3).rem_euclid(7) < 5
    }

    pub fn to_file(&self) -> HolidayFile {
        let mut off: Vec<String> = self.off.iter().map(ymd_to_str).collect();
        let mut makeup: Vec<String> = self.makeup.iter().map(ymd_to_str).collect();
        off.sort();
        makeup.sort();
        HolidayFile { off, makeup }
    }
}

pub fn ymd_to_str((y, mo, d): &Ymd) -> String {
    format!("{y:04}-{mo:02}-{d:02}")
}

/// 当前生效配置（供编辑窗口显示）。
pub fn current_file() -> HolidayFile {
    current_arc().to_file()
}

/// 内置官方预置文件。
pub fn official() -> HolidayFile {
    serde_yaml::from_str(BUILTIN).unwrap_or_default()
}

/// 最近一次热加载的错误提示（YAML 损坏或存在无效日期时设置）。
pub fn last_error() -> Option<String> {
    LAST_ERROR.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// 当前表内日期覆盖的年份范围。
pub fn year_range() -> Option<(i32, i32)> {
    let f = current_file();
    let all = f.off.iter().chain(f.makeup.iter()).filter_map(|s| parse_ymd(s).map(|(y, _, _)| y));
    let mut min = i32::MAX;
    let mut max = i32::MIN;
    let mut found = false;
    for y in all {
        found = true;
        min = min.min(y);
        max = max.max(y);
    }
    found.then_some((min, max))
}

/// 判断某个工作日到期日是否受节假日表调整，用于提醒清单角标。
pub fn adjustment_for(y: i32, mo: u32, d: u32) -> Option<HolidayAdjustment> {
    let cfg = current_arc();
    let ymd = (y, mo, d);
    if cfg.makeup.contains(&ymd) {
        return Some(HolidayAdjustment::Makeup);
    }
    let z0 = crate::platform::win32::civil_days(y, mo, d);
    for back in 1..=5 {
        let (py, pm, pd) = crate::platform::win32::civil_from_days(z0 - back);
        let pymd = (py, pm, pd);
        if cfg.off.contains(&pymd) {
            // 仅把周一～周五的法定放假视作顺延原因，普通周末不算。
            if (crate::platform::win32::civil_days(py, pm, pd) + 3).rem_euclid(7) < 5 {
                return Some(HolidayAdjustment::OffShift);
            }
        } else if cfg.is_workday(py, pm, pd) {
            break;
        }
    }
    None
}

fn current_arc() -> Arc<HolidayConfig> {
    HOLIDAYS
        .read()
        .ok()
        .and_then(|g| g.clone())
        .unwrap_or_default()
}

/// 进程级工作日判定（未加载配置时退化为仅跳过周末）。
pub fn is_workday(y: i32, mo: u32, d: u32) -> bool {
    current_arc().is_workday(y, mo, d)
}

/// 首次启动：不存在则写出内置官方预置，然后加载。
pub fn init(dir: &Path) {
    let path = dir.join("holidays.yaml");
    if !path.exists() && std::fs::write(&path, BUILTIN).is_err() {
        return;
    }
    refresh(dir);
}

/// 检测 `holidays.yaml` 变更并热加载；内容非法时保留旧配置。
pub fn refresh(dir: &Path) -> bool {
    let path = dir.join("holidays.yaml");
    let Ok(meta) = std::fs::metadata(&path) else {
        return false;
    };
    let Ok(mtime) = meta.modified() else {
        return false;
    };
    let mut last = LAST_MTIME.lock().unwrap_or_else(|e| e.into_inner());
    if last.as_ref() == Some(&mtime) {
        return false;
    }
    if let Ok(text) = std::fs::read_to_string(&path) {
        let (cfg, invalid) = HolidayConfig::parse(&text);
        let mut err = LAST_ERROR.lock().unwrap_or_else(|e| e.into_inner());
        if invalid.is_empty() {
            if let Ok(mut slot) = HOLIDAYS.write() {
                *slot = Some(Arc::new(cfg));
            }
            *err = None;
        } else {
            // 配置损坏时保留旧表，避免静默退化成「只跳周末」。
            *err = Some(if invalid.iter().any(|s| s == YAML_ERROR) {
                "holidays.yaml 格式错误，已保留原配置".to_owned()
            } else {
                format!("holidays.yaml 忽略 {} 个无效日期", invalid.len())
            });
        }
    }
    *last = Some(mtime);
    true
}

/// 保存用户编辑并立即生效；返回无效日期供界面提示（有效部分照常保存）。
pub fn save(dir: &Path, file: &HolidayFile) -> (std::io::Result<()>, Vec<String>) {
    let mut off = Vec::new();
    let mut makeup = Vec::new();
    let mut invalid = Vec::new();
    for s in &file.off {
        if parse_ymd(s).is_some() {
            off.push(s.trim().to_owned());
        } else if !s.trim().is_empty() {
            invalid.push(s.clone());
        }
    }
    for s in &file.makeup {
        if parse_ymd(s).is_some() {
            makeup.push(s.trim().to_owned());
        } else if !s.trim().is_empty() {
            invalid.push(s.clone());
        }
    }
    off.sort();
    off.dedup();
    makeup.sort();
    makeup.dedup();
    let text = format!("{HEADER}{}", serde_yaml::to_string(&HolidayFile { off, makeup }).unwrap_or_default());
    let res = std::fs::write(dir.join("holidays.yaml"), text);
    if res.is_ok() {
        *LAST_MTIME.lock().unwrap_or_else(|e| e.into_inner()) = None;
        refresh(dir);
    }
    (res, invalid)
}

/// 测试期间保护全局节假日表，避免并行单测互相覆盖。
#[cfg(test)]
pub fn test_lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
pub fn set_for_test(cfg: HolidayConfig) {
    if let Ok(mut slot) = HOLIDAYS.write() {
        *slot = Some(Arc::new(cfg));
    }
    *LAST_MTIME.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_ymd_rejects_invalid_dates() {
        assert_eq!(parse_ymd("2027-02-14"), Some((2027, 2, 14)));
        assert_eq!(parse_ymd("2026-02-29"), None);
        assert_eq!(parse_ymd("2027-13-01"), None);
        assert_eq!(parse_ymd("2027-2-14"), None);
        assert_eq!(parse_ymd("not-a-date"), None);
    }

    #[test]
    fn builtin_matches_official_2026_2027_arrangements() {
        let file = official();
        let (cfg, invalid) = HolidayConfig::parse(
            &std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/holidays.yaml"))
                .unwrap(),
        );
        assert!(invalid.is_empty(), "{invalid:?}");
        assert_eq!(file.off.len(), cfg.off.len());
        // 2026 春节 2/16（周一）放假，2/14（周六）调休上班。
        assert!(!cfg.is_workday(2026, 2, 16));
        assert!(cfg.is_workday(2026, 2, 14));
        // 2027 春节 2/8（周一）放假，1/31（周日）调休上班。
        assert!(!cfg.is_workday(2027, 2, 8));
        assert!(cfg.is_workday(2027, 1, 31));
        // 普通工作日与周末。
        assert!(cfg.is_workday(2027, 3, 1));
        assert!(!cfg.is_workday(2027, 3, 6));
        assert!(BUILTIN.starts_with(HEADER));
        assert!(official().off.len() > 50 && official().makeup.len() > 5);
    }

    #[test]
    fn malformed_yaml_is_reported_instead_of_silently_clearing() {
        let (_, invalid) = HolidayConfig::parse("off: [unclosed");
        assert_eq!(invalid, vec![YAML_ERROR]);
    }

    #[test]
    fn adjustment_for_detects_makeup_and_off_shift() {
        let _g = test_lock();
        let (cfg, invalid) = HolidayConfig::parse(BUILTIN);
        assert!(invalid.is_empty());
        set_for_test(cfg);
        // 2026-02-14（周六）为春节调休补班。
        assert_eq!(adjustment_for(2026, 2, 14), Some(HolidayAdjustment::Makeup));
        // 2026-02-24（周二）因 2/16~2/20 春节放假顺延而来。
        assert_eq!(adjustment_for(2026, 2, 24), Some(HolidayAdjustment::OffShift));
        // 普通工作日无调整标记。
        assert_eq!(adjustment_for(2026, 3, 2), None);
        assert_eq!(year_range(), Some((2026, 2027)));
        set_for_test(HolidayConfig::default());
    }
}
