//! 界面多语言：以现有中文文案为 key，英文表给出对应译文。
//! 中文态直接返回 key 本身，因此中文界面零改动；未收录的 key 回退中文。

use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Lang {
    #[default]
    ZhCn,
    En,
}

impl Lang {
    pub fn from_code(code: &str) -> Self {
        if code.eq_ignore_ascii_case("en") {
            Lang::En
        } else {
            Lang::ZhCn
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Lang::ZhCn => "zh-cn",
            Lang::En => "en",
        }
    }

    /// 语言名始终以各自母语显示。
    pub fn native_name(self) -> &'static str {
        match self {
            Lang::ZhCn => "简体中文",
            Lang::En => "English",
        }
    }
}

/// 品牌 Slogan，中英同句，不随语言切换。
pub const SLOGAN: &str = "Slip it. Pin it.";

static LANG: AtomicU8 = AtomicU8::new(0);

pub fn current() -> Lang {
    if LANG.load(Ordering::Relaxed) == 1 {
        Lang::En
    } else {
        Lang::ZhCn
    }
}

pub fn set(lang: Lang) {
    LANG.store(match lang {
        Lang::ZhCn => 0,
        Lang::En => 1,
    }, Ordering::Relaxed);
}

/// 取当前语言的界面文案；英文缺失时回退中文，保证不出现空白。
pub fn t(zh: &'static str) -> &'static str {
    if current() == Lang::ZhCn {
        return zh;
    }
    en(zh).unwrap_or(zh)
}

/// 带 `{}` 占位符的模板替换；按出现顺序消费 args。
pub fn fmt(zh: &'static str, args: &[&dyn std::fmt::Display]) -> String {
    let mut out = String::new();
    let mut rest = t(zh);
    let mut it = args.iter();
    while let Some(pos) = rest.find("{}") {
        out.push_str(&rest[..pos]);
        if let Some(a) = it.next() {
            use std::fmt::Write;
            let _ = write!(out, "{a}");
        }
        rest = &rest[pos + 2..];
    }
    out.push_str(rest);
    out
}

/// 临期筛选窗口的界面标签（含跨日顺延提示）。
pub fn soon_window_label(mode: crate::reminder::SoonMode, minutes: u32, now: u64) -> String {
    use crate::reminder::SoonMode;
    match mode {
        SoonMode::Duration => {
            let hours = crate::reminder::sanitize_soon_window_minutes(minutes) / 60;
            fmt("{} 小时内", &[&hours])
        }
        SoonMode::BeforeNoon => {
            if crate::reminder::soon_cutoff(mode, minutes, now)
                > crate::reminder::end_of_today(now)
            {
                t("明天 12:00 前")
            } else {
                t("12:00 前")
            }
            .to_owned()
        }
        SoonMode::BeforeEvening => {
            if crate::reminder::soon_cutoff(mode, minutes, now)
                > crate::reminder::end_of_today(now)
            {
                t("明天 18:00 前")
            } else {
                t("18:00 前")
            }
            .to_owned()
        }
        SoonMode::EndOfToday => t("今天剩余时间内").to_owned(),
    }
}

/// 英文译文表。占位符 `{}` 的数量与顺序必须与中文一致。
fn en(zh: &'static str) -> Option<&'static str> {
    Some(match zh {
        // ---- 通用 ----
        "确定" => "OK",
        "取消" => "Cancel",
        "应用" => "Apply",
        "打开" => "Open",
        "清空" => "Clear",
        "无标题" => "Untitled",
        "（暂无便签）" => "(No notes yet)",
        "（空便签 · 单击编辑）" => "(Empty note · Click to edit)",
        "（空便签）" => "(Empty note)",
        "[图片] " => "[Image] ",
        "恢复默认" => "Reset to Defaults",
        "按下按键…" => "Press keys…",
        "已更新" => "Updated",
        "点击改绑「{}」" => "Click to rebind \"{}\"",
        "请按下新的组合键（Esc 取消）" => "Press a new key combination (Esc to cancel)",
        "点右侧键位按钮即可改绑" => "Click a shortcut button on the right to rebind",
        "点任意一行即可改绑键位" => "Click any row to rebind its shortcut",
        "重置" => "Reset",
        "与「{}」冲突，请换一个组合" => "Conflicts with \"{}\". Choose a different combination.",
        "3 秒内再点一次删除以确认" => "Click Delete again within 3 seconds to confirm",
        "已移到回收站" => "Moved to Trash",
        "保存失败，将自动重试" => "Save failed, retrying automatically",
        "查看" => "View",
        "提示" => "Notice",
        "{}：{}" => "{}: {}",

        // ---- 托盘 / 窗口标题 ----
        "SliPin - 桌面便签" => "SliPin - Desktop Notes",
        "菜单" => "Menu",
        "设置菜单" => "Settings Menu",
        "SliPin 设置" => "SliPin Settings",
        "便签中心 · 搜索" => "Search Notes",
        "在所有便签中查找内容" => "Search across all notes",
        "便签设置" => "Note Settings",
        "快捷键设置" => "Shortcut Settings",
        "临时提起便签" => "Peek at Pinned Notes",
        "双击选定修饰键临时提起已钉便签，按退回键恢复桌面原位置" => "Double-tap the selected modifier key to temporarily raise pinned notes; press the restore key to return them to their original desktop position",
        "双击修饰键临时提起已钉便签" => "Double-tap a modifier to raise pinned notes",
        "按退回键恢复桌面原位置" => "Press the restore key to return to the desktop",
        "双击提起键" => "Double-Tap Key",
        "双击间隔" => "Double-Tap Interval",
        "退回桌面键" => "Restore Key",
        "关于 SliPin" => "About SliPin",
        "版本 {} · 贴桌面的便携便签" => "Version {} · Portable desktop sticky notes",
        "作者 {}   ·   开源许可 MIT" => "Author {}   ·   License MIT",
        "便签场景" => "Note Workspaces",
        "新场景" => "New Workspace",
        "新场景 —— 点此改名" => "New Workspace — Click to rename",
        "{} · 未设置" => "{} · Not set",

        // ---- 齿轮菜单 ----
        "便签设置…" => "Note Settings…",
        "快捷键设置…" => "Shortcut Settings…",
        "使用说明…" => "User Guide…",
        "使用说明" => "User Guide",
        "详细设置与进阶规则（点开查看全部参数与说明）" => "Advanced settings & details (expand for full parameters)",
        "关于…" => "About…",
        "语言" => "Language",
        "设置" => "Settings",

        // ---- 右键菜单 ----
        "提醒已到期" => "Reminder due",
        "{} 分钟后" => "In {} min",
        "{} 小时后" => "In {} hr",
        "{} 天后" => "In {} d",
        "{}天{}小时后" => "In {} d {} hr",
        "便签提醒：{}" => "Note Reminder: {}",
        "重命名便签" => "Rename Note",
        "重命名便签…" => "Rename Note…",
        "便签 {} / {}" => "Note {} / {}",
        "复制" => "Copy",
        "剪切" => "Cut",
        "粘贴" => "Paste",
        "全选" => "Select All",
        "完成编辑（保存）" => "Finish Editing (Save)",
        "编辑内容…" => "Edit Content…",
        "隐藏到托盘" => "Hide to Tray",
        "取消钉到桌面" => "Unpin from Desktop",
        "钉到桌面" => "Pin to Desktop",
        "退回桌面" => "Return to Desktop",
        "钉到桌面后 Win+D 不隐藏" => "Pinned to desktop — unaffected by Win+D",
        "取消窗口置顶" => "Turn Off Always on Top",
        "窗口置顶" => "Always on Top",
        "便签颜色" => "Note Color",
        "添加到便签场景" => "Add to Note Workspace",
        "便签中心（搜索）" => "Search Notes",
        "显示全部便签" => "Show All Notes",
        "全部隐藏" => "Hide All",
        "开机自动启动" => "Start with Windows",
        "删除此便签" => "Delete This Note",
        "回收站 ({})" => "Trash ({})",
        "回收站" => "Trash",
        "回收站为空" => "Trash is empty",
        "共 {} 条 · {} 天后自动彻底删除" => "{} items · Permanently deleted after {} days",
        "还原" => "Restore",
        "彻底删除" => "Delete Permanently",
        "清空回收站" => "Empty Trash",
        "剩余 {} 天" => "{} days left",
        "删除于" => "Deleted",
        "退出 SliPin" => "Exit SliPin",
        "退出" => "Exit",

        // ---- 编辑态工具条 ----
        "最后修改时间" => "Last modified",
        "最后修改时间：{}" => "Last modified: {}",
        "点击可重命名" => "Click to rename",
        "回车生效，Esc 取消，窗外双击确认" => "Enter to apply, Esc to cancel, double-click outside to apply",
        "点击左上角便签名字可重命名" => "Click the note name at the top-left to rename it",
        "关闭此便签（隐藏到托盘，数据保留）" => "Close this note (hide to tray; data is kept)",
        "隐藏正文" => "Hide Note Content",
        "显示正文" => "Show Note Content",
        "当前置顶，点击取消" => "Always on top — click to turn off",
        "在此输入内容 …" => "Start typing here …",
        "+ 行" => "+ Row",
        "+ 列" => "+ Col",
        "- 行" => "- Row",
        "- 列" => "- Col",
        "为选中的文字添加超链接" => "Add a hyperlink to the selected text",
        "插入表" => "Insert Table",
        "{} 列 × {} 行" => "{} cols × {} rows",
        "选择行列" => "Select rows and columns",
        "标题" => "Title",
        "副标题" => "Subtitle",
        "正文" => "Body",
        "{} ({})" => "{} ({})",
        "样式" => "Style",
        "列表样式" => "List Style",
        "•  项目符号列表" => "•  Bullet List",
        "1.  编号列表" => "1.  Numbered List",
        "○ 任务列表" => "○ Task List",
        "加粗" => "Bold",
        "粗体" => "Bold",
        "斜体" => "Italic",
        "删除线" => "Strikethrough",
        "链接" => "Link",
        "表" => "Table",
        "插入链接" => "Insert Link",
        "清除格式设置" => "Clear Formatting",
        "新建便签" => "New Note",
        "提醒" => "Reminder",
        "5 分钟后" => "In 5 min",
        "30 分钟后" => "In 30 min",
        "1 小时后" => "In 1 hr",
        "明日此刻" => "Tomorrow",
        "后日此刻" => "In 2 days",
        "下周此刻" => "Next week",
        "本行提醒：{}" => "Line reminder: {}",
        "点击清除" => "Click to clear",
        "自定义…" => "Custom…",
        "自定义提醒" => "Custom Reminder",
        "日期" => "Date",
        "时间" => "Time",
        "请选择未来的时间" => "Choose a future date and time",
        "日 一 二 三 四 五 六" => "Su Mo Tu We Th Fr Sa",
        "上一月" => "Previous month",
        "下一月" => "Next month",
        "重复" => "Repeat",
        "不重复" => "Does not repeat",
        "每天" => "Daily",
        "每个工作日" => "Every weekday",
        "每周" => "Weekly",
        "每{}周" => "Every {} weeks",
        "每月" => "Monthly",
        "每月{}日" => "Monthly on day {}",
        "每{}个月" => "Every {} months",
        "每月最后一天" => "Monthly last day",
        "每月最后一个工作日" => "Monthly last weekday",
        "每季度" => "Quarterly",
        "每年" => "Yearly",
        "每{}天" => "Every {} days",
        "每周第{}个工作日" => "Weekly weekday {}",
        "每月第{}个工作日" => "Monthly weekday {}",
        "次数" => "N",
        "停止重复" => "Stop repeat",
        "停重复" => "Stop",
        "行内提醒" => "Inline Reminders",
        "行内提醒：{} · 共 {} 条" => "Inline reminders: {} · {} total",
        "提醒清单" => "Reminder List",
        "提醒清单…" => "Reminder List…",
        "提醒清单（{}）…" => "Reminder List ({})…",
        "暂无提醒" => "No reminders yet",
        "在任意行尾写 @HH:MM，或用下方快捷设置" => "Add @HH:MM to the end of any line, or use the quick actions below",
        "共 {} 条提醒 · 按到期时间排序" => "{} reminders · sorted by due time",
        "共 {} 条 · 隐藏 {} 条 · {} {} 条" => "{} total · {} hidden · {}: {}",
        "全部" => "All",
        "仅隐藏" => "Hidden Only",
        "{} 小时内" => "Within {} h",
        "双击调整临期窗口" => "Double-click to adjust the upcoming window",
        "临期窗口（小时）" => "Upcoming window (h)",
        "步长 1 · 范围 1–24 小时" => "Step 1 · range 1–24 h",
        "时长（从现在起）" => "Duration (from now)",
        "截止时刻（按当天）" => "Cutoff (today)",
        "12:00 前" => "Before 12:00",
        "18:00 前" => "Before 18:00",
        "今天剩余" => "Rest of today",
        "今天剩余时间内" => "Rest of today",
        "明天 12:00 前" => "Before 12:00 tomorrow",
        "明天 18:00 前" => "Before 18:00 tomorrow",
        "Enter / 点击外部生效 · Esc 取消" => "Enter / click outside to apply · Esc to cancel",
        "{} 分钟" => "{} min",
        "{} 小时" => "{} h",
        "已提醒" => "Notified",
        "隐藏" => "Hidden",
        "[隐藏]" => "[Hidden]",
        "+ 已提醒 {} 条（展开）" => "+ Notified: {} (expand)",
        "- 已提醒 {} 条（收起）" => "- Notified: {} (collapse)",
        "{}（隐藏）" => "{} (hidden)",
        "稍后提醒" => "Snooze",
        "稍后提醒（{} 分钟）" => "Snooze ({} min)",
        "稍后提醒（分钟）" => "Snooze (min)",
        "已关闭" => "Off",
        "{} 分钟后再提醒" => "Remind again in {} min",
        "错过的提醒" => "Missed Reminders",
        "便签提醒" => "Note Reminders",
        "跳转" => "Jump",
        "清除" => "Clear",
        "为当前行设置提醒" => "Set reminder for current line",
        "清除本行提醒" => "Clear current line reminder",
        "提醒声音" => "Sound",
        "试听" => "Preview",
        "第 {} 行" => "Line {}",

        // ---- 便签设置 ----
        "黄色" => "Yellow",
        "藕粉" => "Lotus Pink",
        "红" => "R",
        "红色" => "Red",
        "绿" => "G",
        "绿色" => "Green",
        "蓝" => "B",
        "黑板绿" => "Chalkboard Green",
        "蓝色" => "Blue",
        "紫色" => "Purple",
        "酒红" => "Burgundy",
        "钴蓝" => "Cobalt Blue",
        "明黄" => "Marigold",
        "驼棕" => "Tan",
        "关闭" => "Close",

        // ---- 节假日设置 ----
        "节假日设置…" => "Holidays…",
        "节假日设置" => "Holidays",
        "工作日循环提醒按此表推算；日期格式 YYYY-MM-DD，逗号或换行分隔。" => "Workday reminders follow this table. Use YYYY-MM-DD, separated by commas or newlines.",
        "放假日（off）" => "Days off",
        "调休上班日（makeup）" => "Make-up workdays",
        "保存" => "Save",
        "恢复官方预置" => "Restore Official Preset",
        "已保存并立即生效" => "Saved and applied",
        "已保存；忽略 {} 个无效日期" => "Saved; ignored {} invalid date(s)",
        "保存失败：{}" => "Save failed: {}",
        "已填入 2026/2027 官方安排，点「保存」生效" => "Official 2026/2027 schedule loaded; click Save to apply",
        "工作日按「节假日设置」表推算（含调休补班）" => "Workday rules follow the Holidays table (including make-up workdays)",
        "设置…" => "Edit…",
        "表内范围 {}–{}；超出按周一～周五推算，请自行补充" => "Table: {}-{}; Mon-Fri beyond. Add dates as needed",
        "表内仅到 {} 年；{} 年按周一～周五推算，请补充放假与调休日期" => "Table ends in {}; {} uses Mon-Fri. Add the new schedule",
        "holidays.yaml 格式错误，已保留原配置" => "Invalid holidays.yaml syntax; previous configuration kept",
        "holidays.yaml 忽略 {} 个无效日期" => "holidays.yaml: {} invalid date(s) ignored",
        "[调休]" => "[Make-up]",
        "[假日顺延]" => "[Holiday shift]",
        "靛墨蓝" => "Indigo Ink",
        "象牙白" => "Ivory Ink",
        "靛墨" => "Indigo",
        "象牙" => "Ivory",
        "自\n定\n义" => "C\nU\nS\nT\nO\nM",
        "自定义" => "Custom",
        "默认" => "Default",
        "恢复默认字体颜色" => "Reset to Default Text Color",
        "预设{}便签" => "Preset {} Note",
        "自定义纸面颜色" => "Custom Paper Color",
        "不透明度" => "Opacity",
        "字体与字号" => "Font & Size",
        "字体" => "Font",
        "系统默认" => "System Default",
        "字号" => "Font Size",
        "字体颜色" => "Text Color",
        "自定义字体颜色" => "Custom Text Color",
        "行间距" => "Line Spacing",
        "大小" => "Size",
        "宽度" => "Width",
        "高度" => "Height",
        "锁定纵横比" => "Lock Aspect Ratio",
        "微软雅黑" => "Microsoft YaHei",
        "宋体" => "SimSun",
        "黑体" => "SimHei",
        "楷体" => "KaiTi",
        "等线" => "DengXian",

        // ---- 场景管理 ----
        "勾选便签" => "Select Notes",
        "最多 {} 张；勾选即记录当前颜色/位置/大小/置顶/锁定" => "Select up to {} notes; their current color, position, size, always-on-top, and pinned state are saved in the snapshot",
        "刷新状态" => "Refresh Status",
        "用当前状态覆盖已勾选便签的快照" => "Overwrite the snapshots of selected notes with their current state",
        "管理场景…" => "Manage Workspaces…",
        "打开便签" => "Open Notes",
        "呼出场景时隐藏其他便签" => "Hide other notes when opening a workspace",
        "先隐藏当前可见的其他便签，只显示该组便签" => "Hide other visible notes first, leaving only this workspace's notes on screen",
        "打开 / 收起（同键切换）" => "Open / Collapse (same shortcut toggles)",
        "已保存 {} 张正在编辑的便签" => "Saved {} note(s) that were being edited",
        "更新场景快照？" => "Update Workspace Snapshot?",
        "场景「{}」中有 {} 张便签的状态已变化，是否更新该场景快照？" => "{} note(s) in workspace \"{}\" changed. Update the workspace snapshot?",
        "保存为新快照并收起" => "Save New Snapshot & Collapse",
        "仅收起" => "Collapse Only",

        // ---- 快捷键分组与动作 ----
        "便签操作" => "Note Actions",
        "便签状态" => "Note State",
        "工具" => "Tools",
        "编辑格式" => "Formatting",
        "编辑内容" => "Edit Content",
        "完成编辑" => "Finish Editing",
        "显示全部" => "Show All",
        "隐藏/显示正文" => "Toggle Content",
        "钉到桌面上" => "Pin to Desktop",
        "切换便签颜色" => "Cycle Note Color",
        "便签中心/搜索" => "Search Notes",
        "字体放大" => "Zoom In",
        "字体缩小" => "Zoom Out",
        "恢复默认字号" => "Reset Zoom",
        "一级标题" => "Heading 1",
        "二级标题" => "Heading 2",
        "清除标题" => "Clear Heading",
        "清除格式" => "Clear Formatting",
        "任务列表" => "Task List",
        "项目符号" => "Bullet List",
        "字体/字号" => "Font / Size",
        "字体 / 字号" => "Font / Size",
        "退出程序" => "Exit Program",

        // ---- 配置损坏恢复 ----
        "配置文件已备份" => "Corrupted Config Backed Up",
        "检测到 {} 个损坏的配置文件，原件已作为备份保留，程序按默认设置启动：" => "{} corrupted configuration file(s) detected. The originals were kept as backups and SliPin started with default settings:",
        "知道了" => "Got it",
        "已达 {} 张活动便签上限，其余保持隐藏" => "Active note limit reached ({}). Extra notes stay hidden.",
        "再点一次彻底删除" => "Click again to Delete Permanently",
        "再点一次清空回收站" => "Click again to Empty Trash",
        "全局热键不可改绑，请换一个组合" => "Global hotkeys cannot be rebound. Choose another combination.",
        "全局热键（新建/显示全部/场景）不可改绑" => "Global hotkeys (New / Show All / Workspaces) cannot be rebound.",

        // ---- 自动更新 ----
        "检查更新" => "Check for Updates",
        "自动检查更新" => "Check for updates automatically",
        "每 24 小时检查一次新版本" => "Check for a new version every 24 hours",
        "发现新版本" => "New Version Available",
        "当前版本 {}" => "Current version {}",
        "新版本 {}" => "New version {}",
        "更新内容" => "What's new",
        "立即更新" => "Update Now",
        "稍后" => "Later",
        "跳过此版本" => "Skip This Version",
        "已是最新版本" => "You're up to date",
        "已跳过此版本 {}" => "Version {} is skipped",
        "正在检查更新…" => "Checking for updates…",
        "正在下载更新…" => "Downloading update…",
        "下载完成，正在准备替换…" => "Download complete, preparing to replace…",
        "更新失败" => "Update Failed",
        "检查更新失败，请稍后重试或手动下载" => "Could not check for updates. Try again later or download manually.",
        "下载失败：{}" => "Download failed: {}",
        "更新程序已启动，SliPin 即将重启" => "Updater started, SliPin will restart shortly",
        "打开发布页" => "Open Release Page",
        "自动更新不会改动你的便签与设置；旧版备份为 SliPin.exe.bak" => "Updating only replaces SliPin.exe; your notes and settings stay untouched. The previous exe is kept as SliPin.exe.bak",

        _ => return None,
    })
}
