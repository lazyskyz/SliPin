//! 便携持久化：数据与 exe 同目录。
//!
//! ```
//! <exe 目录>/
//! ├── slipin.yaml              # 位置 / 颜色 / 锁定 / 标题 / 修改时间
//! ├── slips/
//! │   └── nXXXX.md            # 该便签唯一的纯 Markdown 正文
//! └── trash/                   # 回收站：7 天缓冲后自动彻底删除
//!     ├── nXXXX.md            # 被删便签的正文
//!     └── nXXXX.yaml          # 完整元数据 + deleted_at（Unix 秒）
//! ```
//! 配置文件用易读的 YAML，正文永远是可以直接用记事本 / VS Code 打开的 `*.md`；
//! 便签窗口序号只是显示层。旧版 `index.yaml` / `notes/` / `stickys/` / `DesktopSticky.yaml` /
//! `desktopsticky.yaml` / `Stickys/` 会在 load 时自动迁移到 `slipin.yaml` / `slips/`，不丢数据。

use crate::note::{self, Note, NoteColor};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Serialize, Deserialize, Default)]
struct IndexFile {
    /// 版本号，便于以后兼容升级。
    version: u32,
    #[serde(default)]
    notes: Vec<Note>,
}

/// 回收站缓冲天数：删除后 7 天内可还原，到期自动彻底删除。
pub const TRASH_TTL_SECS: u64 = 7 * 24 * 3600;

/// 回收站条目：便签完整元数据（含位置/颜色/样式/锁定/置顶）+ 删除时刻。
/// 正文单独存 `trash/<id>.md`，不进 YAML。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TrashEntry {
    pub deleted_at: u64,
    pub note: Note,
}

/// 全局默认字体/字号：新建便签沿用「上一次配置的字体、字号」，直到用户在
/// Aa 菜单里改成新的值。单独存放，避免与便签存档 slipin.yaml 互相污染。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StyleDefaults {
    #[serde(default)]
    pub font_family: String,
    #[serde(default = "default_font_size")]
    pub font_size: f32,
    #[serde(default = "default_language")]
    pub language: String,
    /// 提醒到期提示音 id（none / chime / dingdong / soft），默认静音。
    #[serde(default = "default_reminder_sound")]
    pub reminder_sound: String,
    /// 「稍后提醒」顺延分钟数（0～60）；0 表示关闭稍后提醒，默认 9 分钟。
    #[serde(default = "default_snooze_minutes")]
    pub snooze_minutes: u32,
    /// 提醒清单临期筛选时长模式的窗口（60～1440，步长 60），默认 60 分钟（1 小时）。
    #[serde(default = "default_soon_window_minutes")]
    pub soon_window_minutes: u32,
    /// 提醒清单临期筛选口径（duration / before_noon / before_evening / end_of_today），默认「今天剩余」。
    #[serde(default = "default_soon_mode")]
    pub soon_mode: String,
    /// 自动每 24 小时检查 GitHub Releases 新版本（默认开启）。
    #[serde(default = "default_auto_check_update")]
    pub auto_check_update: bool,
    /// 用户在更新提示中选择了「跳过此版本」的版本号；空串表示未跳过。
    #[serde(default)]
    pub skipped_version: String,
}

fn default_font_size() -> f32 { 18.0 }
fn default_language() -> String { "zh-cn".to_owned() }
fn default_reminder_sound() -> String { crate::sound::DEFAULT_SOUND.to_owned() }
fn default_snooze_minutes() -> u32 { 9 }
fn default_soon_window_minutes() -> u32 { crate::reminder::DEFAULT_SOON_WINDOW_MIN }
fn default_soon_mode() -> String { crate::reminder::DEFAULT_SOON_MODE.code().to_owned() }
fn default_auto_check_update() -> bool { true }

impl Default for StyleDefaults {
    fn default() -> Self {
        Self {
            font_family: String::new(),
            font_size: default_font_size(),
            language: default_language(),
            reminder_sound: default_reminder_sound(),
            snooze_minutes: default_snooze_minutes(),
            soon_window_minutes: default_soon_window_minutes(),
            soon_mode: default_soon_mode(),
            auto_check_update: default_auto_check_update(),
            skipped_version: String::new(),
        }
    }
}

/// 限制稍后提醒时长在 0～60 分钟（防手写坏配置）。
pub fn sanitize_snooze_minutes(mins: u32) -> u32 {
    mins.min(60)
}

/// 限制临期筛选窗口在 60～1440 分钟并按 60 分钟取整（防手写坏配置）。
pub fn sanitize_soon_window_minutes(mins: u32) -> u32 {
    crate::reminder::sanitize_soon_window_minutes(mins)
}

/// 将配置的临期筛选口径规范化为合法 code（非法回退到「今天剩余」）。
pub fn sanitize_soon_mode(code: &str) -> String {
    crate::reminder::SoonMode::from_code(code).code().to_owned()
}

// ---------------------------------------------------------------- 快捷键配置
//
// 键位配置单独放 hotkeys.yaml，与 settings.yaml（字体字号）隔离：
// 即使键位文件被手写坏掉，也不影响便签数据与字体设置。

/// 一个可改绑的快捷键：键名（egui::Key 的 Debug 名）+ 三个修饰键。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyBinding {
    pub key: String,
    #[serde(default)]
    pub ctrl: bool,
    #[serde(default)]
    pub shift: bool,
    #[serde(default)]
    pub alt: bool,
}

impl KeyBinding {
    pub fn new(key: &str, ctrl: bool, shift: bool, alt: bool) -> Self {
        Self { key: key.to_owned(), ctrl, shift, alt }
    }
}

/// 全部可改绑动作的定义（单一真相源）：id / 分组 / 显示名 / 默认键位。
/// 改绑 UI 的分组列表与默认值都从这里生成。
pub struct ActionDef {
    pub id: &'static str,
    pub group: &'static str,
    pub label: &'static str,
    pub key: &'static str,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

pub const ACTION_DEFS: &[ActionDef] = &[
    // 便签操作
    ActionDef { id: "new",           group: "便签操作", label: "新建便签",       key: "N",      ctrl: true,  shift: false, alt: false },
    ActionDef { id: "edit",          group: "便签操作", label: "编辑内容",       key: "E",      ctrl: true,  shift: false, alt: false },
    ActionDef { id: "finish_edit",   group: "便签操作", label: "完成编辑",       key: "S",      ctrl: true,  shift: false, alt: false },
    ActionDef { id: "hide",          group: "便签操作", label: "隐藏到托盘",     key: "H",      ctrl: true,  shift: false, alt: false },
    ActionDef { id: "show_all",      group: "便签操作", label: "显示全部",       key: "S",      ctrl: true,  shift: true,  alt: false },
    ActionDef { id: "hide_all",      group: "便签操作", label: "全部隐藏",       key: "H",      ctrl: true,  shift: true,  alt: false },
    ActionDef { id: "delete",        group: "便签操作", label: "删除此便签",     key: "Delete", ctrl: true,  shift: true,  alt: false },
    ActionDef { id: "quit",          group: "便签操作", label: "退出程序",       key: "Q",      ctrl: true,  shift: false, alt: false },
    // 便签状态
    ActionDef { id: "toggle_content",group: "便签状态", label: "隐藏/显示正文",  key: "Slash",  ctrl: true,  shift: false, alt: false },
    ActionDef { id: "lock",          group: "便签状态", label: "钉到桌面上",     key: "L",      ctrl: true,  shift: false, alt: false },
    ActionDef { id: "topmost",       group: "便签状态", label: "窗口置顶",       key: "T",      ctrl: true,  shift: false, alt: false },
    ActionDef { id: "color",         group: "便签状态", label: "切换便签颜色",   key: "C",      ctrl: false, shift: false, alt: true  },
    // 工具
    ActionDef { id: "finder",        group: "工具",     label: "便签中心/搜索",  key: "F",      ctrl: true,  shift: false, alt: false },
    ActionDef { id: "font_scale_up", group: "工具",     label: "字体放大",       key: "Equals", ctrl: true,  shift: false, alt: false },
    ActionDef { id: "font_scale_dn", group: "工具",     label: "字体缩小",       key: "Minus",  ctrl: true,  shift: false, alt: false },
    ActionDef { id: "font_scale_reset", group: "工具",  label: "恢复默认字号",   key: "0",      ctrl: true,  shift: false, alt: false },
    ActionDef { id: "reminder",      group: "工具",     label: "到期提醒",       key: "Y",      ctrl: true,  shift: true,  alt: false },
    // 编辑格式（仅编辑态生效）
    ActionDef { id: "bold",          group: "编辑格式", label: "粗体",           key: "B",      ctrl: true,  shift: false, alt: false },
    ActionDef { id: "italic",        group: "编辑格式", label: "斜体",           key: "I",      ctrl: true,  shift: false, alt: false },
    ActionDef { id: "strike",        group: "编辑格式", label: "删除线",         key: "G",      ctrl: true,  shift: true,  alt: false },
    ActionDef { id: "heading1",      group: "编辑格式", label: "一级标题",       key: "1",      ctrl: true,  shift: false, alt: true  },
    ActionDef { id: "heading2",      group: "编辑格式", label: "二级标题",       key: "2",      ctrl: true,  shift: false, alt: true  },
    ActionDef { id: "heading0",      group: "编辑格式", label: "清除标题",       key: "0",      ctrl: true,  shift: false, alt: true  },
    ActionDef { id: "clear_format",  group: "编辑格式", label: "清除格式",       key: "M",      ctrl: true,  shift: false, alt: false },
    ActionDef { id: "task_list",     group: "编辑格式", label: "任务列表",       key: "X",      ctrl: false, shift: false, alt: true  },
    ActionDef { id: "bullet",        group: "编辑格式", label: "项目符号",       key: "L",      ctrl: true,  shift: true,  alt: false },
    ActionDef { id: "font_dialog",   group: "编辑格式", label: "字体/字号",      key: "F",      ctrl: true,  shift: true,  alt: false },
    ActionDef { id: "link",          group: "编辑格式", label: "插入链接",       key: "K",      ctrl: true,  shift: false, alt: false },
];

/// 常识性/标准键位：固定走默认绑定，不在「快捷键设置」菜单列出、也不接受改绑。
/// 包括编辑格式 11 项与 Windows 记事本缩放规则 3 项；功能与键位本身照常生效。
pub const FIXED_ACTION_IDS: &[&str] = &[
    "bold", "italic", "strike", "heading1", "heading2", "heading0",
    "clear_format", "task_list", "bullet", "font_dialog", "link",
    "font_scale_up", "font_scale_dn", "font_scale_reset",
];

pub fn is_fixed_action(id: &str) -> bool {
    FIXED_ACTION_IDS.contains(&id)
}

/// 查询某个动作的默认键位（单一真相源来自 ACTION_DEFS）。
pub fn default_binding(id: &str) -> Option<KeyBinding> {
    ACTION_DEFS.iter().find(|d| d.id == id)
        .map(|d| KeyBinding::new(d.key, d.ctrl, d.shift, d.alt))
}

/// 全部动作的默认键位表。
pub fn default_bindings() -> std::collections::BTreeMap<String, KeyBinding> {
    ACTION_DEFS.iter().map(|d| {
        (d.id.to_owned(), KeyBinding::new(d.key, d.ctrl, d.shift, d.alt))
    }).collect()
}

/// 「双击提起便签」可选修饰键（双击任意修饰键两次）。
pub const PEEK_DOUBLE_KEYS: &[&str] = &["Alt", "Ctrl", "Shift", "Win"];

/// 「退回桌面」可选按键：只列不参与常规文字输入的键，避免打字时误触发。
pub const PEEK_RESTORE_KEYS: &[&str] = &[
    "Escape", "F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10", "F11", "F12",
    "Backtick", "Insert", "Home", "End", "PageUp", "PageDown",
];

fn default_peek_double_key() -> String { "Alt".to_owned() }
fn default_peek_window_ms() -> u32 { 350 }
fn default_peek_restore_key() -> String { "Escape".to_owned() }

/// 全局手势配置：双击某修饰键临时提起已钉便签，按退回键恢复桌面原位置。
/// 与单键改绑表隔离，走独立轮询线程，修改后即时生效、重启保留。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeekConfig {
    #[serde(default = "default_peek_double_key")]
    pub double_key: String,
    #[serde(default = "default_peek_window_ms")]
    pub window_ms: u32,
    #[serde(default = "default_peek_restore_key")]
    pub restore_key: String,
}

impl Default for PeekConfig {
    fn default() -> Self {
        Self {
            double_key: default_peek_double_key(),
            window_ms: default_peek_window_ms(),
            restore_key: default_peek_restore_key(),
        }
    }
}

impl PeekConfig {
    /// 纠正非法/手写坏掉的配置：键名必须在候选表中，间隔钳在 150..1500ms。
    pub fn sanitized(&self) -> Self {
        Self {
            double_key: if PEEK_DOUBLE_KEYS.contains(&self.double_key.as_str()) {
                self.double_key.clone()
            } else {
                default_peek_double_key()
            },
            window_ms: self.window_ms.clamp(150, 1500),
            restore_key: if PEEK_RESTORE_KEYS.contains(&self.restore_key.as_str()) {
                self.restore_key.clone()
            } else {
                default_peek_restore_key()
            },
        }
    }
}

/// 用户键位配置：动作 id → 键位。缺省的动作在加载时用默认值补齐。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct KeyBindings {
    #[serde(default = "default_bindings")]
    pub bindings: std::collections::BTreeMap<String, KeyBinding>,
    #[serde(default)]
    pub peek: PeekConfig,
}

impl Default for KeyBindings {
    fn default() -> Self {
        Self { bindings: default_bindings(), peek: PeekConfig::default() }
    }
}

impl KeyBindings {
    /// 固定键位强制恢复默认值，忽略旧配置中可能残留的改绑值。
    pub fn enforce_fixed_defaults(&mut self) {
        for id in FIXED_ACTION_IDS {
            if let Some(b) = default_binding(id) {
                self.bindings.insert((*id).to_owned(), b);
            }
        }
    }
}

static ID_COUNTER: AtomicU64 = AtomicU64::new(0);

/// 生成稳定短 id（不引入随机数 crate）。
pub fn new_id() -> String {
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let n = ID_COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("n{ms}{n}")
}

pub struct Store {
    pub dir: PathBuf,
}

impl Store {
    /// exe 所在目录即数据目录；拿不到时退回当前目录。
    pub fn new() -> Self {
        let dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf))
            .unwrap_or_else(|| PathBuf::from("."));
        Self { dir }
    }

    fn notes_dir(&self) -> PathBuf {
        self.dir.join("slips")
    }

    fn index_path(&self) -> PathBuf {
        self.dir.join("slipin.yaml")
    }

    /// 旧版路径（升级前）：若新路径尚不存在则自动迁移，避免升级后便签"消失"。
    /// 更名前依次为 index.yaml、desktopsticky.yaml，现统一为 slipin.yaml。
    fn legacy_index_path(&self) -> PathBuf {
        self.dir.join("index.yaml")
    }

    /// 返回目录里大小写不敏感匹配 `wanted` 的**磁盘真实文件名**。
    ///
    /// Windows 文件系统大小写不敏感，`Path::exists()` 无法区分 DesktopSticky.yaml
    /// 与 desktopsticky.yaml（两者都返回 true），因此判断"文件名是否已经是小写"
    /// 必须读目录拿 entry 的真实拼写。
    fn real_entry_name(&self, wanted: &str) -> Option<String> {
        let rd = std::fs::read_dir(&self.dir).ok()?;
        for entry in rd.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.eq_ignore_ascii_case(wanted) {
                return Some(name);
            }
        }
        None
    }

    /// 把旧版 index.yaml / notes/、DesktopSticky 时期的 desktopsticky.yaml / Stickys/、
    /// 以及 SliPin 早期的 stickys/ 迁移到 slipin.yaml / slips/，不丢数据。
    fn migrate_legacy(&self) {
        // 1) 真正不同名字的旧路径：index.yaml → slipin.yaml，
        //    desktopsticky.yaml → slipin.yaml（仅当新存档还没建立时才迁）。
        let legacy_index = self.legacy_index_path();
        let new_index = self.index_path();
        if legacy_index.exists() && !new_index.exists() {
            let _ = std::fs::rename(&legacy_index, &new_index);
        }
        if let Some(real) = self.real_entry_name("desktopsticky.yaml") {
            if self.real_entry_name("slipin.yaml").is_none() {
                let _ = std::fs::rename(self.dir.join(real), &new_index);
            }
        }
        // 2) 大小写规范化：Windows 上 exists() 分不清大小写，读目录拿真实拼写，
        //    只要不是期望的小写名就 rename（Win32 的 MoveFileEx 支持仅改大小写）。
        if let Some(real) = self.real_entry_name("slipin.yaml") {
            if real != "slipin.yaml" {
                let _ = std::fs::rename(self.dir.join(real), &new_index);
            }
        }

        // 3) 目录同理：notes/、stickys/ → slips/，再规范化 Slips/ 的大小写。
        //    仅当目标目录尚不存在时迁移，避免覆盖已存在的 slips/。
        let new_dir = self.notes_dir();
        for old in ["notes", "stickys"] {
            if let Some(real) = self.real_entry_name(old) {
                if self.real_entry_name("slips").is_none() {
                    let _ = std::fs::rename(self.dir.join(real), &new_dir);
                }
            }
        }
        if let Some(real) = self.real_entry_name("slips") {
            if real != "slips" {
                let _ = std::fs::rename(self.dir.join(real), &new_dir);
            }
        }
    }

    fn defaults_path(&self) -> PathBuf {
        self.dir.join("settings.yaml")
    }

    fn hotkeys_path(&self) -> PathBuf {
        self.dir.join("hotkeys.yaml")
    }

    fn scenes_path(&self) -> PathBuf {
        self.dir.join("scenes.yaml")
    }

    fn reminders_path(&self) -> PathBuf {
        self.dir.join("reminders.yaml")
    }

    /// 损坏配置原件保留为 `<文件名>.corrupt-<本地时间戳>`，返回备份文件名。
    /// 用改名而非复制：原路径随即不存在，后续保存不会覆盖原始损坏内容。
    fn backup_corrupt(&self, path: &Path) -> Option<String> {
        let name = path.file_name()?.to_string_lossy().to_string();
        let stamp = crate::platform::win32::local_compact_stamp();
        let mut backup = format!("{name}.corrupt-{stamp}");
        let mut seq = 1;
        while self.dir.join(&backup).exists() {
            if seq > 99 {
                return None;
            }
            backup = format!("{name}.corrupt-{stamp}-{seq}");
            seq += 1;
        }
        std::fs::rename(path, self.dir.join(&backup)).ok()?;
        Some(backup)
    }

    /// 读取 YAML 配置：解析失败时备份原件并把备份文件名写入 warnings；
    /// 文件不存在视为正常首次运行。
    fn read_config_recovered<T: serde::de::DeserializeOwned>(
        &self,
        path: &Path,
        warnings: &mut Vec<String>,
    ) -> Option<T> {
        let raw = match std::fs::read_to_string(path) {
            Ok(s) => s,
            Err(_) => return None,
        };
        match serde_yaml::from_str::<T>(&raw) {
            Ok(v) => Some(v),
            Err(_) => {
                if let Some(backup) = self.backup_corrupt(path) {
                    warnings.push(backup);
                }
                None
            }
        }
    }

    /// 启动时检查全部配置；发现解析失败即备份原件，返回备份文件名列表供界面提示。
    /// 需在 `load_defaults()` / `load()` 之前调用。
    pub fn recover_corrupt_configs(&self) -> Vec<String> {
        let mut warnings = Vec::new();
        let _ = self.read_config_recovered::<IndexFile>(&self.index_path(), &mut warnings);
        let _ = self.read_config_recovered::<crate::scene::SceneConfig>(&self.scenes_path(), &mut warnings);
        let _ = self.read_config_recovered::<KeyBindings>(&self.hotkeys_path(), &mut warnings);
        let _ = self.read_config_recovered::<StyleDefaults>(&self.defaults_path(), &mut warnings);
        let _ = self.read_config_recovered::<crate::reminder::ReminderState>(&self.reminders_path(), &mut warnings);
        warnings
    }

    /// 读取便签场景配置；文件缺失/损坏时回退到默认（无场景）。
    pub fn load_scenes(&self) -> crate::scene::SceneConfig {
        std::fs::read_to_string(self.scenes_path())
            .ok()
            .and_then(|s| serde_yaml::from_str::<crate::scene::SceneConfig>(&s).ok())
            .unwrap_or_default()
    }

    /// 立即写盘场景配置（原子替换，避免半截文件）。
    pub fn save_scenes(&self, cfg: &crate::scene::SceneConfig) {
        if let Ok(yaml) = serde_yaml::to_string(cfg) {
            let tmp = self.dir.join("scenes.yaml.tmp");
            if std::fs::write(&tmp, yaml).is_ok() {
                let _ = std::fs::rename(&tmp, self.scenes_path());
            }
        }
    }

    /// 读取键位配置：文件缺失/损坏时回退默认；已有文件按默认值补齐新增动作、
    /// 剔除已废弃动作，保证升级后新老键位都能用。
    pub fn load_keybindings(&self) -> KeyBindings {
        let yaml = match std::fs::read_to_string(self.hotkeys_path()) {
            Ok(s) => s,
            Err(_) => return KeyBindings::default(),
        };
        let saved: KeyBindings = match serde_yaml::from_str(&yaml) {
            Ok(k) => k,
            Err(_) => return KeyBindings::default(),
        };
        let mut merged = default_bindings();
        for (id, binding) in saved.bindings {
            // 只保留当前仍存在的动作，且键名不能为空（防手写坏配置造成按键失效）。
            if merged.contains_key(&id) && !binding.key.trim().is_empty() {
                merged.insert(id, binding);
            }
        }
        let mut kb = KeyBindings { bindings: merged, peek: saved.peek.sanitized() };
        kb.enforce_fixed_defaults();
        kb
    }

    /// 立即写盘键位配置（原子替换）。
    pub fn save_keybindings(&self, k: &KeyBindings) {
        if let Ok(yaml) = serde_yaml::to_string(k) {
            let tmp = self.dir.join("hotkeys.yaml.tmp");
            if std::fs::write(&tmp, yaml).is_ok() {
                let _ = std::fs::rename(&tmp, self.hotkeys_path());
            }
        }
    }

    /// 读取全局默认字体/字号；文件缺失或字段缺失时回退到内建默认。
    pub fn load_defaults(&self) -> StyleDefaults {
        let mut d = std::fs::read_to_string(self.defaults_path())
            .ok()
            .and_then(|s| serde_yaml::from_str::<StyleDefaults>(&s).ok())
            .unwrap_or_default();
        d.snooze_minutes = sanitize_snooze_minutes(d.snooze_minutes);
        d.soon_window_minutes = sanitize_soon_window_minutes(d.soon_window_minutes);
        d.soon_mode = sanitize_soon_mode(&d.soon_mode);
        d.skipped_version = d
            .skipped_version
            .trim()
            .trim_start_matches(['v', 'V'])
            .chars()
            .take(32)
            .collect();
        d
    }

    /// 立即写盘全局默认字体/字号（与便签存档分离，原子替换避免半截文件）。
    pub fn save_defaults(&self, d: &StyleDefaults) {
        if let Ok(yaml) = serde_yaml::to_string(d) {
            let tmp = self.dir.join("settings.yaml.tmp");
            if std::fs::write(&tmp, yaml).is_ok() {
                let _ = std::fs::rename(&tmp, self.defaults_path());
            }
        }
    }

    /// 读取提醒触发/稍后提醒状态；文件缺失或损坏时回退空状态。
    /// 损坏检测由 `recover_corrupt_configs()` 在启动时统一备份并告警。
    pub fn load_reminder_state(&self) -> crate::reminder::ReminderState {
        std::fs::read_to_string(self.reminders_path())
            .ok()
            .and_then(|s| serde_yaml::from_str::<crate::reminder::ReminderState>(&s).ok())
            .unwrap_or_default()
    }

    /// 立即写盘提醒状态（原子替换，避免半截文件）。
    pub fn save_reminder_state(&self, st: &crate::reminder::ReminderState) {
        if let Ok(yaml) = serde_yaml::to_string(st) {
            let tmp = self.dir.join("reminders.yaml.tmp");
            if std::fs::write(&tmp, yaml).is_ok() {
                let _ = std::fs::rename(&tmp, self.reminders_path());
            }
        }
    }

    /// 一张便签唯一一份正文文件。
    fn md_path(&self, id: &str) -> PathBuf {
        self.notes_dir().join(format!("{id}.md"))
    }

    /// 旧版多页正文文件，仅用于加载旧存档时合并迁移。
    fn tab_md_path(&self, id: &str, tab: usize) -> PathBuf {
        self.notes_dir().join(format!("{id}_t{tab}.md"))
    }

    /// 读取全部便签；首次运行生成一张空白便签。
    pub fn load(&self) -> Vec<Note> {
        // 损坏配置先改名备份，避免下方首次启动保存时覆盖原始损坏内容。
        let _ = self.recover_corrupt_configs();
        // 升级兼容：旧路径存在而新路径不存在时先整体迁移，再照常读取。
        self.migrate_legacy();
        let _ = std::fs::create_dir_all(self.notes_dir());

        let mut notes: Vec<Note> = match std::fs::read_to_string(self.index_path()) {
            Ok(s) => serde_yaml::from_str::<IndexFile>(&s)
                .map(|idx| idx.notes)
                .unwrap_or_default(),
            Err(_) => Vec::new(),
        };

        let mut migrated = false;
        for n in &mut notes {
            let legacy_tabs = std::mem::take(&mut n.legacy_tabs);
            if legacy_tabs.is_empty() {
                // 新格式：一张便签一份正文。
                n.text = std::fs::read_to_string(self.md_path(&n.id)).unwrap_or_default();
            } else {
                // 旧多页存档：按页序合并为一份正文，旧页面级提醒一次性迁移为行内 `@时间` 待办。
                let mut parts: Vec<String> = Vec::new();
                for (i, tab) in legacy_tabs.iter().enumerate() {
                    let mut body = if i == 0 {
                        std::fs::read_to_string(self.tab_md_path(&n.id, i))
                            .or_else(|_| std::fs::read_to_string(self.md_path(&n.id)))
                            .unwrap_or_default()
                    } else {
                        std::fs::read_to_string(self.tab_md_path(&n.id, i)).unwrap_or_default()
                    };
                    if let Some(due) = tab.reminder {
                        let marker = crate::reminder::format_due_marker(due, crate::note::now_sec());
                        body = crate::reminder::append_migration_line(&body, &marker);
                    }
                    if !body.trim().is_empty() {
                        if i == 0 {
                            parts.push(body);
                        } else {
                            let heading = if tab.title.trim().is_empty() {
                                crate::i18n::t("无标题")
                            } else {
                                &tab.title
                            };
                            parts.push(format!("## {heading}\n\n{body}"));
                        }
                    }
                    let _ = std::fs::remove_file(self.tab_md_path(&n.id, i));
                }
                n.text = parts.join("\n\n");
                if let Some(first) = legacy_tabs.first() {
                    if !first.title.trim().is_empty() {
                        n.title = first.title.clone();
                    }
                }
                migrated = true;
            }
            n.mode = note::Mode::Display;
            n.needs_geometry = true;
            n.resize_from = None;
        }
        if migrated {
            self.save(&notes);
        }

        if notes.is_empty() {
            // 首次启动（只有 exe、没有任何配置）：中心落在屏幕水平中点、垂直 0.618 处。
            let screen = crate::platform::win32::virtual_screen_logical();
            let pos = note::first_note_pos(screen, [413.0, 333.0]);
            let first = Note::new(new_id(), NoteColor::Gold, pos);
            notes.push(first);
            self.save(&notes);
        }

        notes
    }

    /// 立即写盘：元数据 + 每张便签唯一一份 .md（有序列表重编号后落盘）。
    /// 返回所有文件是否写入成功；失败时调用方应保留 dirty 以便重试。
    pub fn save(&self, notes: &[Note]) -> bool {
        let mut ok = std::fs::create_dir_all(self.notes_dir()).is_ok();

        for n in notes {
            let styled = crate::ui::rich_edit::normalize_styled_list_markers(n.text());
            let normalized = normalize_ordered_lists(&styled);
            ok &= std::fs::write(self.md_path(&n.id), normalized).is_ok();
        }

        let index = IndexFile {
            version: 2,
            notes: notes.to_vec(),
        };
        match serde_yaml::to_string(&index) {
            Ok(yaml) => {
                // 先写临时文件再原子替换，避免中途断电损坏 slipin.yaml。
                let tmp = self.dir.join("slipin.yaml.tmp");
                ok &= std::fs::write(&tmp, yaml).is_ok();
                ok &= std::fs::rename(&tmp, self.index_path()).is_ok();
            }
            Err(_) => ok = false,
        }
        ok
    }

    // ---------------------------------------------------------------- 回收站

    fn trash_dir(&self) -> PathBuf {
        self.dir.join("trash")
    }

    fn trash_md_path(&self, id: &str) -> PathBuf {
        self.trash_dir().join(format!("{id}.md"))
    }

    fn trash_yaml_path(&self, id: &str) -> PathBuf {
        self.trash_dir().join(format!("{id}.yaml"))
    }

    /// 读取回收站全部条目（按删除时间倒序），并加载各自的 Markdown 正文。
    pub fn load_trash(&self) -> Vec<TrashEntry> {
        let mut out = Vec::new();
        if let Ok(rd) = std::fs::read_dir(self.trash_dir()) {
            for entry in rd.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if !name.ends_with(".yaml") {
                    continue;
                }
                let id = &name[..name.len() - 5];
                let Ok(yaml) = std::fs::read_to_string(entry.path()) else { continue };
                let Ok(mut item) = serde_yaml::from_str::<TrashEntry>(&yaml) else { continue };
                item.note.text = std::fs::read_to_string(self.trash_md_path(id))
                    .unwrap_or_default();
                item.note.mode = note::Mode::Display;
                item.note.needs_geometry = true;
                item.note.pointer_inside = false;
                item.note.resize_from = None;
                out.push(item);
            }
        }
        out.sort_by(|a, b| {
            b.deleted_at.cmp(&a.deleted_at)
                .then_with(|| b.note.id.cmp(&a.note.id))
        });
        out
    }

    /// 把便签移入回收站：元数据 + `deleted_at` 写 `trash/<id>.yaml`，正文移到 `trash/<id>.md`。
    pub fn move_to_trash(&self, n: &Note) {
        let _ = std::fs::create_dir_all(self.trash_dir());
        let entry = TrashEntry {
            deleted_at: note::now_sec(),
            note: n.clone(),
        };
        if let Ok(yaml) = serde_yaml::to_string(&entry) {
            let tmp = self.trash_dir().join(format!("{}.yaml.tmp", n.id));
            if std::fs::write(&tmp, yaml).is_ok() {
                let _ = std::fs::rename(&tmp, self.trash_yaml_path(&n.id));
            }
        }
        let src = self.md_path(&n.id);
        let dst = self.trash_md_path(&n.id);
        if std::fs::rename(&src, &dst).is_err() {
            if let Ok(body) = std::fs::read_to_string(&src) {
                let _ = std::fs::write(&dst, body);
                let _ = std::fs::remove_file(&src);
            }
        }
        // 旧版可能残留的 _tN.md 一并清掉。
        if let Ok(rd) = std::fs::read_dir(self.notes_dir()) {
            let prefix = format!("{}_t", n.id);
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                if name.starts_with(&prefix) && name.ends_with(".md") {
                    let _ = std::fs::remove_file(e.path());
                }
            }
        }
    }

    /// 从回收站还原指定便签：位置/颜色/字号/锁定/置顶/正文完整恢复。
    pub fn restore_from_trash(&self, id: &str) -> Option<Note> {
        let yaml = std::fs::read_to_string(self.trash_yaml_path(id)).ok()?;
        let entry: TrashEntry = serde_yaml::from_str(&yaml).ok()?;
        let _ = std::fs::create_dir_all(self.notes_dir());
        let src = self.trash_md_path(id);
        let dst = self.md_path(id);
        if std::fs::rename(&src, &dst).is_err() {
            if let Ok(body) = std::fs::read_to_string(&src) {
                let _ = std::fs::write(&dst, body);
                let _ = std::fs::remove_file(&src);
            }
        }
        let _ = std::fs::remove_file(self.trash_yaml_path(id));
        let mut note = entry.note;
        note.text = std::fs::read_to_string(&dst).unwrap_or_default();
        note.hidden = false;
        note.mode = note::Mode::Display;
        note.needs_geometry = true;
        note.pointer_inside = false;
        note.resize_from = None;
        Some(note)
    }

    /// 彻底删除回收站中的一条（正文 + 元数据）。
    pub fn purge_trash_entry(&self, id: &str) {
        let _ = std::fs::remove_file(self.trash_md_path(id));
        let _ = std::fs::remove_file(self.trash_yaml_path(id));
    }

    /// 清空回收站文件（保留空目录）。
    pub fn clear_trash(&self) {
        if let Ok(rd) = std::fs::read_dir(self.trash_dir()) {
            for e in rd.flatten() {
                if e.path().is_file() {
                    let _ = std::fs::remove_file(e.path());
                }
            }
        }
    }

    /// 清理超过 7 天的回收站条目，返回清理条数。
    pub fn purge_expired_trash(&self) -> usize {
        let now = note::now_sec();
        let mut purged = 0;
        for item in self.load_trash() {
            if now.saturating_sub(item.deleted_at) >= TRASH_TTL_SECS {
                self.purge_trash_entry(&item.note.id);
                purged += 1;
            }
        }
        purged
    }
}

/// 把连续的有序列表块重编号为 1,2,3…；支持缩进层级，插入 / 删除条目后自动重排。
///
/// 只改行首的 `N. ` / `N) ` 标记，其余内容（含复选框、代码围栏里的文本）不动。
pub fn normalize_ordered_lists(text: &str) -> String {
    let mut out: Vec<String> = Vec::with_capacity(text.lines().count());
    let mut counters: Vec<(usize, u64)> = Vec::new();
    let mut in_fence = false;

    for line in text.split('\n') {
        let trimmed = line.trim_start_matches([' ', '\t']);
        let indent = line.len() - trimmed.len();

        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            counters.clear();
            out.push(line.to_owned());
            continue;
        }
        if in_fence {
            out.push(line.to_owned());
            continue;
        }

        let digits = trimmed.chars().take_while(|c| c.is_ascii_digit()).count();
        let after = &trimmed[digits..];
        let is_ordered = digits > 0 && (after.starts_with(". ") || after.starts_with(") "));

        if is_ordered {
            while counters.last().is_some_and(|(ind, _)| *ind > indent) {
                counters.pop();
            }
            let number = match counters.last_mut() {
                Some((ind, next)) if *ind == indent => {
                    *next += 1;
                    *next
                }
                _ => {
                    counters.push((indent, 1));
                    1
                }
            };
            let sep = &after[..2];
            let content = &after[2..];
            out.push(format!("{}{number}{sep}{content}", &line[..indent]));
        } else {
            if !trimmed.is_empty() {
                counters.clear();
            }
            out.push(line.to_owned());
        }
    }

    out.join("\n")
}

#[cfg(test)]
mod tests {
    use super::{new_id, normalize_ordered_lists, IndexFile, KeyBinding, KeyBindings, PeekConfig, Store, StyleDefaults, ACTION_DEFS};
    use crate::note::{Note, NoteColor};

    #[test]
    fn first_run_note_has_empty_body() {
        let dir = std::env::temp_dir().join(format!("slipin_first_run_{}", new_id()));
        let store = Store { dir: dir.clone() };
        let notes = store.load();
        assert_eq!(notes.len(), 1);
        assert!(notes[0].text.is_empty(), "首次打开的便签正文应为空");
        assert_eq!(notes[0].title, crate::i18n::t("无标题"), "首次打开的便签标题应为默认标题");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn save_reports_failure_when_data_dir_is_not_writable() {
        let blocker = std::env::temp_dir().join(format!("slipin_blocker_{}", new_id()));
        std::fs::write(&blocker, b"not a directory").unwrap();
        let store = Store { dir: blocker.clone() };
        let notes = vec![Note::new("n1".to_owned(), NoteColor::Yellow, [12.0, 34.0])];
        assert!(!store.save(&notes));
        let _ = std::fs::remove_file(blocker);
    }

    #[test]
    fn yaml_index_roundtrip_skips_runtime_fields() {
        let mut note = Note::new("n1".to_owned(), NoteColor::Yellow, [12.0, 34.0]);
        note.title = "无标题".to_owned();
        note.text = "正文不进 yaml".to_owned();
        let index = IndexFile { version: 2, notes: vec![note] };
        let yaml = serde_yaml::to_string(&index).expect("serialize yaml");
        // 持久化字段在，运行时字段与正文都不在。
        assert!(yaml.contains("Yellow"));
        assert!(yaml.contains("12.0"));
        assert!(!yaml.contains("pointer_inside"));
        assert!(!yaml.contains("needs_geometry"));
        assert!(!yaml.contains("正文不进 yaml"));
        assert!(!yaml.contains("tabs:"));
        // 能读回。
        let back: IndexFile = serde_yaml::from_str(&yaml).expect("parse yaml");
        assert_eq!(back.notes.len(), 1);
        assert_eq!(back.notes[0].id, "n1");
        assert_eq!(back.notes[0].title, "无标题");
        assert!(back.notes[0].text.is_empty());
    }


    #[test]
    fn renumbers_after_delete_and_insert() {
        let src = "1. a\n2. b\n5. c\n\ntext\n1. d\n3. e\n";
        assert_eq!(
            normalize_ordered_lists(src),
            "1. a\n2. b\n3. c\n\ntext\n1. d\n2. e\n"
        );
    }

    #[test]
    fn supports_nested_lists_and_paren_marker() {
        let src = "3) one\n7) two\n   9) nested\n   11) nested2\n8) three\n";
        assert_eq!(
            normalize_ordered_lists(src),
            "1) one\n2) two\n   1) nested\n   2) nested2\n3) three\n"
        );
    }

    #[test]
    fn keeps_code_fences_untouched() {
        let src = "1. a\n```\n9. not a list item\n```\n4. b\n";
        assert_eq!(
            normalize_ordered_lists(src),
            "1. a\n```\n9. not a list item\n```\n1. b\n"
        );
    }

    #[test]
    fn leaves_non_list_text_alone() {
        let src = "# Title\n\nSome **bold** text.\n- bullet\n";
        assert_eq!(normalize_ordered_lists(src), src);
    }

    // ---- normalize 回归：只重排已有编号，不给普通行造编号 ----

    #[test]
    fn normalize_never_invents_numbers_on_plain_lines() {
        // 退出编辑 / 隐藏 / 写盘都走 normalize：它绝不能给普通行造编号。
        let src = "湖北\n武汉";
        assert_eq!(normalize_ordered_lists(src), src);
    }

    #[test]
    fn normalize_only_renumbers_existing_markers() {
        // 已有编号只重排，普通行保持普通——这是「第一次显示正常」的原因。
        let src = "1. 湖北\n3. 武汉\n长沙";
        assert_eq!(normalize_ordered_lists(src), "1. 湖北\n2. 武汉\n长沙");
    }

    /// 字体/字号默认值必须写进 settings.yaml 并能跨「重启」读回，
    /// 否则新建便签不会沿用上一次的配置。
    #[test]
    fn style_defaults_roundtrip() {
        let dir = std::env::temp_dir().join(format!("slipin_defaults_{}", new_id()));
        let _ = std::fs::create_dir_all(&dir);
        let store = Store { dir: dir.clone() };

        let initial = store.load_defaults();
        assert_eq!(initial.font_size, 18.0, "首次默认字号应为 18");
        assert!(initial.font_family.is_empty(), "首次默认字体应为空");
        assert_eq!(initial.reminder_sound, "none", "首次默认提醒音应为静音");
        assert!(initial.auto_check_update, "首次默认应开启自动检查更新");
        assert!(initial.skipped_version.is_empty(), "首次默认无跳过版本");

        let changed = StyleDefaults {
            font_family: "msyh".to_owned(),
            font_size: 20.0,
            language: "en".to_owned(),
            reminder_sound: "dingdong".to_owned(),
            snooze_minutes: 15,
            soon_window_minutes: 120,
            soon_mode: "before_evening".to_owned(),
            auto_check_update: false,
            skipped_version: "v1.2.0".to_owned(),
        };
        store.save_defaults(&changed);
        let loaded = store.load_defaults();
        assert_eq!(loaded.font_family, "msyh", "字体默认值未写盘");
        assert_eq!(loaded.font_size, 20.0, "字号默认值未写盘");
        assert_eq!(loaded.language, "en", "语言设置未写盘");
        assert_eq!(loaded.reminder_sound, "dingdong", "提醒音设置未写盘");
        assert_eq!(loaded.snooze_minutes, 15, "稍后提醒时长未写盘");
        assert_eq!(loaded.soon_window_minutes, 120, "临期窗口未写盘");
        assert_eq!(loaded.soon_mode, "before_evening", "临期口径未写盘");
        assert!(!loaded.auto_check_update, "自动检查开关未写盘");
        assert_eq!(loaded.skipped_version, "1.2.0", "跳过版本未写盘或清洗异常");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn scenes_roundtrip() {
        let dir = std::env::temp_dir().join(format!("slipin_scenes_{}", new_id()));
        let _ = std::fs::create_dir_all(&dir);
        let store = Store { dir: dir.clone() };

        assert!(store.load_scenes().groups.is_empty(), "首次应无场景");

        let mut cfg = crate::scene::SceneConfig::default();
        cfg.ensure_groups(crate::scene::MAX_SCENE_GROUPS);
        cfg.groups[0].name = "写作".to_owned();
        cfg.groups[0].items.push(crate::scene::SceneItem {
            id: "n1".to_owned(),
            color: NoteColor::Blue,
            pos: [10.0, 20.0],
            size: [413.0, 333.0],
            locked: true,
            topmost: false,
        });
        store.save_scenes(&cfg);
        let loaded = store.load_scenes();
        assert_eq!(loaded.groups.len(), crate::scene::MAX_SCENE_GROUPS);
        assert_eq!(loaded.groups[0].name, "写作");
        assert_eq!(loaded.groups[0].items[0].id, "n1");
        assert_eq!(loaded.groups[0].items[0].pos, [10.0, 20.0]);
        assert!(loaded.groups[0].items[0].locked);

        // 损坏文件回退默认，不 panic。
        std::fs::write(store.scenes_path(), "not: [valid").unwrap();
        assert!(store.load_scenes().groups.is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn keybindings_default_and_roundtrip() {
        let dir = std::env::temp_dir().join(format!("slipin_keys_{}", new_id()));
        let _ = std::fs::create_dir_all(&dir);
        let store = Store { dir: dir.clone() };

        let initial = store.load_keybindings();
        assert_eq!(initial.bindings.len(), ACTION_DEFS.len(), "默认键位应覆盖全部动作");
        assert_eq!(initial.bindings["topmost"].key, "T", "置顶默认应为 Ctrl+T");
        assert!(initial.bindings["topmost"].ctrl && !initial.bindings["topmost"].shift);

        let mut changed = initial.clone();
        changed.bindings.insert("topmost".into(), KeyBinding::new("P", true, true, false));
        store.save_keybindings(&changed);
        let loaded = store.load_keybindings();
        assert_eq!(loaded.bindings["topmost"].key, "P", "改绑未写盘");
        assert!(loaded.bindings["topmost"].shift, "修饰键未写盘");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn keybindings_fill_missing_and_drop_unknown() {
        let dir = std::env::temp_dir().join(format!("slipin_keys_merge_{}", new_id()));
        let _ = std::fs::create_dir_all(&dir);
        let store = Store { dir: dir.clone() };

        // 手写一份残缺配置：只改一项 + 塞一个已废弃动作。
        let yaml = "bindings:\n  topmost:\n    key: Y\n    ctrl: true\n    shift: false\n    alt: false\n  obsolete_action:\n    key: Z\n    ctrl: true\n    shift: false\n    alt: false\n";
        std::fs::write(store.hotkeys_path(), yaml).unwrap();
        let loaded = store.load_keybindings();
        assert_eq!(loaded.bindings["topmost"].key, "Y", "已有动作应保留用户改绑");
        assert_eq!(loaded.bindings.len(), ACTION_DEFS.len(), "缺失动作应补齐、废弃动作应剔除");
        assert_eq!(loaded.bindings["new"].key, "N", "缺失动作应回退默认");
        // 老配置没有 peek 段时，应回退默认手势。
        assert_eq!(loaded.peek, PeekConfig::default(), "老配置应回退默认双击 Alt");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn peek_config_roundtrip_and_sanitize() {
        let dir = std::env::temp_dir().join(format!("slipin_peek_{}", new_id()));
        let _ = std::fs::create_dir_all(&dir);
        let store = Store { dir: dir.clone() };

        let mut kb = KeyBindings::default();
        kb.peek = PeekConfig { double_key: "Shift".into(), window_ms: 480, restore_key: "F12".into() };
        store.save_keybindings(&kb);
        let loaded = store.load_keybindings();
        assert_eq!(loaded.peek, kb.peek, "双击手势配置未写盘");

        // 手写坏值应被纠正（非法键名回退、超范围间隔钳位），不影响其它键位。
        let bad = "peek:\n  double_key: Bogus\n  window_ms: 99999\n  restore_key: KeyA\n";
        std::fs::write(store.hotkeys_path(), bad).unwrap();
        let fixed = store.load_keybindings();
        assert_eq!(fixed.peek.double_key, "Alt", "非法双击键应回退默认");
        assert_eq!(fixed.peek.restore_key, "Escape", "非法退回键应回退默认");
        assert_eq!(fixed.peek.window_ms, 1500, "超范围间隔应钳到上限");
        assert_eq!(fixed.bindings["new"].key, "N", "手势配置损坏不应影响单键改绑");

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 升级兼容：旧 index.yaml / notes/ 必须自动迁移到新路径，正文不能丢。
    #[test]
    fn legacy_layout_migrates_to_new_names() {
        let dir = std::env::temp_dir().join(format!("slipin_migrate_{}", new_id()));
        let _ = std::fs::create_dir_all(&dir);
        let store = Store { dir: dir.clone() };

        // 模拟旧版布局：一个存档 + 一个正文文件。
        std::fs::write(dir.join("index.yaml"), "version: 2\nnotes: []\n").unwrap();
        let old_notes = dir.join("notes");
        std::fs::create_dir_all(&old_notes).unwrap();
        std::fs::write(old_notes.join("n1_t0.md"), "旧版正文").unwrap();

        store.migrate_legacy();

        assert!(!dir.join("index.yaml").exists(), "旧存档应被移走");
        assert!(dir.join("slipin.yaml").exists(), "新存档未生成");
        assert!(!old_notes.exists(), "旧目录应被移走");
        let new_notes = dir.join("slips");
        assert!(new_notes.exists(), "新目录未生成");
        assert_eq!(
            std::fs::read_to_string(new_notes.join("n1_t0.md")).unwrap(),
            "旧版正文",
            "迁移后正文丢失"
        );

        // 重复迁移必须幂等，不能破坏已迁移的数据。
        store.migrate_legacy();
        assert_eq!(
            std::fs::read_to_string(new_notes.join("n1_t0.md")).unwrap(),
            "旧版正文"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 上一版的大小写路径 DesktopSticky.yaml / Stickys/ 必须迁移到 slipin.yaml / slips/，
    /// 否则用户升级后便签会"消失"（旧文件还在但程序读新路径）。
    #[test]
    fn uppercase_paths_migrate_to_lowercase() {
        let dir = std::env::temp_dir().join(format!("slipin_case_{}", new_id()));
        let _ = std::fs::create_dir_all(&dir);
        let store = Store { dir: dir.clone() };

        std::fs::write(dir.join("DesktopSticky.yaml"), "version: 2\nnotes: []\n").unwrap();
        let old_notes = dir.join("Stickys");
        std::fs::create_dir_all(&old_notes).unwrap();
        std::fs::write(old_notes.join("n9_t0.md"), "大小写迁移正文").unwrap();

        store.migrate_legacy();

        // Windows 大小写不敏感：exists() 分不清大小写，必须核对磁盘真实拼写。
        assert_eq!(
            store.real_entry_name("slipin.yaml").as_deref(),
            Some("slipin.yaml"),
            "存档真实文件名应已改为 slipin.yaml"
        );
        assert_eq!(
            store.real_entry_name("slips").as_deref(),
            Some("slips"),
            "目录真实文件名应已改为 slips"
        );
        let new_notes = dir.join("slips");
        assert!(new_notes.exists(), "目标目录未生成");
        assert_eq!(
            std::fs::read_to_string(new_notes.join("n9_t0.md")).unwrap(),
            "大小写迁移正文",
            "迁移后正文丢失"
        );

        // 幂等：再迁一次不能破坏数据。
        store.migrate_legacy();
        assert_eq!(
            std::fs::read_to_string(new_notes.join("n9_t0.md")).unwrap(),
            "大小写迁移正文"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 更名前的 desktopsticky.yaml 必须自动迁到 slipin.yaml，且正文不丢。
    #[test]
    fn branded_index_migrates_to_slipin() {
        let dir = std::env::temp_dir().join(format!("slipin_brand_{}", new_id()));
        let _ = std::fs::create_dir_all(&dir);
        let store = Store { dir: dir.clone() };

        std::fs::write(dir.join("desktopsticky.yaml"), "version: 2\nnotes: []\n").unwrap();
        let notes = dir.join("slips");
        std::fs::create_dir_all(&notes).unwrap();
        std::fs::write(notes.join("n1_t0.md"), "更名前正文").unwrap();

        store.migrate_legacy();

        assert!(!dir.join("desktopsticky.yaml").exists(), "旧名存档应被移走");
        assert!(dir.join("slipin.yaml").exists(), "新名存档未生成");
        assert_eq!(
            std::fs::read_to_string(notes.join("n1_t0.md")).unwrap(),
            "更名前正文"
        );

        // 幂等，且新存档已存在时不被旧名覆盖。
        std::fs::write(dir.join("desktopsticky.yaml"), "version: 2\nnotes: [old]\n").unwrap();
        store.migrate_legacy();
        assert_eq!(
            std::fs::read_to_string(dir.join("slipin.yaml")).unwrap(),
            "version: 2\nnotes: []\n",
            "新存档不应被旧名文件覆盖"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// SliPin 早期的 stickys/ 必须自动迁到 slips/，且已有 slips/ 时不得覆盖。
    #[test]
    fn stickys_dir_migrates_to_slips() {
        let dir = std::env::temp_dir().join(format!("slipin_slips_{}", new_id()));
        let _ = std::fs::create_dir_all(&dir);
        let store = Store { dir: dir.clone() };

        let old = dir.join("stickys");
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("n1_t0.md"), "旧目录正文").unwrap();

        store.migrate_legacy();

        assert!(!old.exists(), "旧目录应被移走");
        let new_dir = dir.join("slips");
        assert_eq!(
            std::fs::read_to_string(new_dir.join("n1_t0.md")).unwrap(),
            "旧目录正文"
        );

        // 幂等，且 slips/ 已存在时不被旧目录覆盖。
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("n2_t0.md"), "残留").unwrap();
        store.migrate_legacy();
        assert!(!new_dir.join("n2_t0.md").exists(), "新目录不应被旧目录覆盖");
        assert_eq!(
            std::fs::read_to_string(new_dir.join("n1_t0.md")).unwrap(),
            "旧目录正文"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 旧版页面级 reminder 必须一次性迁移为正文末尾的行内 `@时间`，且再次加载不重复。
    #[test]
    fn legacy_page_reminder_migrates_to_inline_marker() {
        let dir = std::env::temp_dir().join(format!("slipin_rem_{}", new_id()));
        let _ = std::fs::create_dir_all(&dir);
        let store = Store { dir: dir.clone() };

        let mut n = Note::new("n1".to_owned(), crate::note::NoteColor::Yellow, [10.0, 10.0]);
        n.title = "测试".to_owned();
        store.save(&[n]);
        std::fs::write(store.md_path("n1"), "原有正文").unwrap();
        let yaml = std::fs::read_to_string(store.index_path()).unwrap();
        assert!(!yaml.contains("reminder:"), "新版存档不应再写页面级提醒");
        std::fs::write(
            store.index_path(),
            yaml.replacen("title: 测试", "title: 测试\n  tabs:\n  - title: 测试\n    reminder: 1893456000", 1),
        ).unwrap();

        let loaded = store.load();
        let text = &loaded[0].text;
        assert!(text.starts_with("原有正文\n- [ ] 提醒 @"), "旧提醒未迁移: {text}");
        assert!(!std::fs::read_to_string(store.index_path()).unwrap().contains("reminder:"));
        assert!(!std::fs::read_to_string(store.index_path()).unwrap().contains("tabs:"));
        assert_eq!(store.load()[0].text, *text, "迁移必须幂等");

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 旧版多页存档必须合并成一份正文，旧 .md 文件清理，不丢内容。
    #[test]
    fn legacy_multi_page_migrates_into_single_body() {
        let dir = std::env::temp_dir().join(format!("slipin_pages_{}", new_id()));
        let _ = std::fs::create_dir_all(&dir);
        let store = Store { dir: dir.clone() };
        let mut n = Note::new("n1".to_owned(), crate::note::NoteColor::Gold, [10.0, 10.0]);
        n.title = "采购".to_owned();
        store.save(&[n]);

        let yaml = std::fs::read_to_string(store.index_path()).unwrap();
        let legacy = yaml.replacen(
            "title: 采购",
            "title: 采购\n  tabs:\n  - title: 采购\n  - title: 备选",
            1,
        );
        std::fs::write(store.index_path(), legacy).unwrap();
        std::fs::write(store.tab_md_path("n1", 0), "第一页内容").unwrap();
        std::fs::write(store.tab_md_path("n1", 1), "第二页内容").unwrap();

        let loaded = store.load();
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].title, "采购");
        assert_eq!(loaded[0].text, "第一页内容\n\n## 备选\n\n第二页内容");
        assert!(!store.tab_md_path("n1", 0).exists());
        assert!(!store.tab_md_path("n1", 1).exists());
        assert!(store.md_path("n1").exists());
        assert!(!std::fs::read_to_string(store.index_path()).unwrap().contains("tabs:"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 回收站：移入 / 还原 / 彻底删除 / 7 天过期清理，元数据与正文都不丢。
    #[test]
    fn trash_roundtrip_restore_and_expiry() {
        let dir = std::env::temp_dir().join(format!("slipin_trash_{}", new_id()));
        let _ = std::fs::create_dir_all(&dir);
        let store = Store { dir: dir.clone() };

        let mut n = Note::new("n_trash".to_owned(), NoteColor::Gold, [120.0, 240.0]);
        n.title = "周报草稿".to_owned();
        n.text = "原有正文".to_owned();
        n.locked = true;
        n.touch();
        store.save(&[n.clone()]);

        store.move_to_trash(&n);
        assert!(!store.md_path(&n.id).exists(), "移入回收站后 slips/ 正文应移走");
        let items = store.load_trash();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].note.title, "周报草稿");
        assert_eq!(items[0].note.text, "原有正文");
        assert_eq!(items[0].note.pos, [120.0, 240.0]);
        assert!(items[0].note.locked);
        assert!(items[0].deleted_at > 0);
        assert_eq!(store.purge_expired_trash(), 0, "刚删除不应被清理");

        let restored = store.restore_from_trash(&n.id).expect("应能还原");
        assert_eq!(restored.title, "周报草稿");
        assert_eq!(restored.text, "原有正文");
        assert_eq!(restored.pos, [120.0, 240.0]);
        assert!(restored.locked);
        assert!(store.md_path(&n.id).exists());
        assert!(store.load_trash().is_empty());

        // 模拟 7 天前的条目：过期扫描应清理。
        store.move_to_trash(&n);
        let yaml_path = store.trash_yaml_path(&n.id);
        let yaml = std::fs::read_to_string(&yaml_path).unwrap();
        let old = crate::note::now_sec() - super::TRASH_TTL_SECS - 10;
        let aged = yaml
            .lines()
            .map(|line| {
                if line.starts_with("deleted_at:") {
                    format!("deleted_at: {old}")
                } else {
                    line.to_owned()
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        std::fs::write(&yaml_path, aged).unwrap();
        assert_eq!(store.purge_expired_trash(), 1, "超过 7 天应自动彻底删除");
        assert!(store.load_trash().is_empty());
        assert!(!store.trash_md_path(&n.id).exists());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_configs_are_backed_up_before_rebuild() {
        let dir = std::env::temp_dir().join(format!("slipin_corrupt_{}", new_id()));
        let store = Store { dir: dir.clone() };
        std::fs::create_dir_all(&dir).unwrap();
        let broken = "::: broken: [yaml\n";
        let configs = ["slipin.yaml", "scenes.yaml", "hotkeys.yaml", "settings.yaml", "reminders.yaml"];
        for name in configs {
            std::fs::write(dir.join(name), broken).unwrap();
        }

        let warnings = store.recover_corrupt_configs();
        assert_eq!(warnings.len(), configs.len(), "全部损坏配置都应生成备份");
        for name in configs {
            assert!(!dir.join(name).exists(), "损坏文件应改名而非留在原路径");
        }
        for name in warnings {
            let content = std::fs::read_to_string(dir.join(&name)).unwrap();
            assert_eq!(content, broken, "备份必须完整保留原始内容");
            assert!(name.contains(".corrupt-"), "备份名应带时间戳标识");
        }

        // 首次启动重建后，便签与默认配置可用，且不再重复备份。
        let notes = store.load();
        assert_eq!(notes.len(), 1);
        assert!(store.recover_corrupt_configs().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reminder_state_roundtrip_and_snooze_default() {
        let dir = std::env::temp_dir().join(format!("slipin_remstate_{}", new_id()));
        let store = Store { dir: dir.clone() };
        std::fs::create_dir_all(&dir).unwrap();

        // 首次运行：空状态、snooze 默认 9 分钟、临期窗口默认 60 分钟。
        assert_eq!(store.load_reminder_state(), crate::reminder::ReminderState::default());
        assert_eq!(store.load_defaults().snooze_minutes, 9);
        assert_eq!(store.load_defaults().soon_window_minutes, 60);
        assert_eq!(store.load_defaults().soon_mode, "end_of_today");
        assert_eq!(super::sanitize_snooze_minutes(120), 60);
        assert_eq!(super::sanitize_soon_window_minutes(1000), 1020);
        assert_eq!(super::sanitize_soon_window_minutes(10000), 1440);
        assert_eq!(super::sanitize_soon_mode("garbage"), "end_of_today");

        let mut st = crate::reminder::ReminderState {
            last_seen: 1_700_000_000,
            fired: vec![crate::reminder::FiredKey { note_id: "n1".into(), due: 1_700_000_100, line: 2 }],
            snoozed: vec![crate::reminder::SnoozeKey {
                note_id: "n2".into(), due: 1_700_000_200, line: 0, until: 1_700_000_740,
            }],
            pending: vec![crate::reminder::PopupItem {
                note_id: "n3".into(), note_title: "工作".into(), line: 1,
                text: "交报表".into(), due: 1_700_000_300, recurrence: None, hidden: true,
            }],
        };
        store.save_reminder_state(&st);
        let loaded = store.load_reminder_state();
        assert_eq!(loaded.last_seen, st.last_seen);
        assert_eq!(loaded.fired, st.fired);
        assert_eq!(loaded.snoozed, st.snoozed);
        assert_eq!(loaded.pending, st.pending);

        // 旧 settings.yaml 无 snooze_minutes 字段时应回退 9。
        std::fs::write(dir.join("settings.yaml"), "font_size: 20.0\n").unwrap();
        assert_eq!(store.load_defaults().snooze_minutes, 9);
        let mut defaults = store.load_defaults();
        defaults.snooze_minutes = 0;
        store.save_defaults(&defaults);
        assert_eq!(store.load_defaults().snooze_minutes, 0);

        // GC：不存在的便签与失效行/过期记录应被清理，仍存在的行记录保留。
        st.fired.push(crate::reminder::FiredKey { note_id: "gone".into(), due: 1_700_000_000, line: 0 });
        let mut n1 = crate::note::Note::new("n1".into(), crate::note::NoteColor::Yellow, [0.0, 0.0]);
        let due = 1_700_000_100;
        let marker = crate::reminder::format_due_marker(due, 1_700_000_000);
        *n1.text_mut() = format!("第一行\n第二行\n交报表 {marker}");
        assert_eq!(
            crate::reminder::parse_inline_reminders(n1.text(), 1_700_000_000)[0].due,
            due,
        );
        crate::reminder::gc_state(&mut st, &[n1], 1_700_000_000);
        assert_eq!(st.fired.len(), 1);
        assert_eq!(st.fired[0].note_id, "n1");
        assert!(st.snoozed.is_empty());
        assert!(st.pending.is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
