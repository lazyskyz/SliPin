//! 内置用户向使用说明：中英两份 Markdown 编译期内嵌，随界面语言切换。
//! 分为「常用层」与「详细设置与进阶规则」两级，细节层默认折叠但离线可查。
//! 与仓库 README.md 分离：README 面向 GitHub 简介，编译与验收记录见
//! docs/DEVELOPMENT.md 与 docs/QA.md；这里只保留面向最终用户的功能、操作、快捷键与常见问题。

use egui::Ui;

const HELP_ZH: &str = include_str!("../../docs/help_zh-cn.md");
const HELP_EN: &str = include_str!("../../docs/help_en.md");
const TITLE_ZH: &str = "# 使用说明\n";
const TITLE_EN: &str = "# User Guide\n";
const SPLIT_ZH: &str = "## 详细设置与进阶规则\n";
const SPLIT_EN: &str = "## Advanced settings and details\n";

/// 当前语言对应的（正文，标题，细节分界标题）。
fn current_parts() -> (&'static str, &'static str, &'static str) {
    match crate::i18n::current() {
        crate::i18n::Lang::ZhCn => (HELP_ZH, TITLE_ZH, SPLIT_ZH),
        crate::i18n::Lang::En => (HELP_EN, TITLE_EN, SPLIT_EN),
    }
}

/// 拆出常用层与细节层；两者都不含窗口标题与细节分界标题。
fn split_guide<'a>(raw: &'a str, title: &str, split: &str) -> (&'a str, &'a str) {
    let body = raw.strip_prefix(title).unwrap_or(raw).trim_start();
    match body.split_once(split) {
        Some((main, details)) => (main.trim_end(), details.trim_start()),
        None => (body, ""),
    }
}

/// 常用层正文（去掉与窗口标题重复的一级标题）。
pub fn current_text() -> &'static str {
    let (raw, title, split) = current_parts();
    split_guide(raw, title, split).0
}

/// 折叠区内的完整参数与进阶规则正文。
pub fn details_text() -> &'static str {
    let (raw, title, split) = current_parts();
    split_guide(raw, title, split).1
}

fn render_section(ui: &mut Ui, text: &str) {
    crate::ui::markdown::render(
        ui,
        text,
        ui.visuals().text_color(),
        13.0,
        1.0,
        egui::FontFamily::Proportional,
        1.2,
    );
}

/// 在对话框视口内渲染可滚动的使用说明。
pub fn show(ui: &mut Ui) {
    let main = current_text();
    let details = details_text();
    egui::ScrollArea::vertical()
        .id_salt("slipin_help_scroll")
        .auto_shrink([false, true])
        .show(ui, |ui| {
            render_section(ui, main);
            if !details.is_empty() {
                ui.add_space(6.0);
                ui.separator();
                egui::CollapsingHeader::new(
                    crate::i18n::t("详细设置与进阶规则（点开查看全部参数与说明）"),
                )
                .id_salt("slipin_help_details")
                .default_open(false)
                .show(ui, |ui| render_section(ui, details));
            }
        });
}

#[cfg(test)]
mod tests {
    #[test]
    fn embedded_guides_are_complete_and_localized() {
        assert!(super::HELP_ZH.starts_with(super::TITLE_ZH));
        assert!(super::HELP_EN.starts_with(super::TITLE_EN));
        assert!(super::HELP_ZH.contains("钉到桌面") && super::HELP_ZH.contains("Ctrl+小键盘"));
        let en_lower = super::HELP_EN.to_ascii_lowercase();
        assert!(en_lower.contains("pin to desktop") && en_lower.contains("numpad"));
        assert!(!super::current_text().contains(super::TITLE_ZH));
        assert!(!super::current_text().contains(super::TITLE_EN));
        // 不应把开发向内容带进用户说明。
        assert!(!super::HELP_ZH.contains("cargo build") && !super::HELP_EN.contains("cargo build"));
        assert!(!super::HELP_ZH.contains("MD5") && !super::HELP_EN.contains("MD5"));
    }

    #[test]
    fn guide_has_concise_main_and_collapsible_details() {
        let zh = super::split_guide(super::HELP_ZH, super::TITLE_ZH, super::SPLIT_ZH);
        let en = super::split_guide(super::HELP_EN, super::TITLE_EN, super::SPLIT_EN);
        // 两种语言都成功拆分，常用层与细节层均非空且常用层明显更短。
        for (main, details) in [zh, en] {
            assert!(!main.is_empty() && !details.is_empty());
            assert!(!main.contains(super::SPLIT_ZH) && !main.contains(super::SPLIT_EN));
            assert!(main.len() < details.len());
        }
        // 常用层覆盖特色与常用入口，琐碎参数留在细节层。
        for phrase in ["钉到桌面", "提醒清单", "便签场景", "Ctrl+Alt+N", "快捷键设置"] {
            assert!(zh.0.contains(phrase), "zh main missing {phrase}");
        }
        for phrase in ["soon_mode", "Ctrl+小键盘", "99 张"] {
            assert!(!zh.0.contains(phrase), "zh main should not contain {phrase}");
            assert!(zh.1.contains(phrase), "zh details missing {phrase}");
        }
        for phrase in ["Pin to desktop", "Reminder List", "Note Workspaces", "Ctrl+Alt+N"] {
            assert!(en.0.contains(phrase), "en main missing {phrase}");
        }
        assert!(en.1.contains("soon_mode") && en.1.contains("Numpad"));
        assert!(include_str!("../i18n.rs").contains("Advanced settings & details"));
    }
}
