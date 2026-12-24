//! 字体注册表：Windows 系统字体按需注册为 egui 命名字体族。
//! 不打包字体文件；空 key 表示「系统默认」（沿用启动时注入的中文 Proportional）。

use egui::{Context, FontData, FontFamily, FontInsert, FontPriority, InsertFontFamily};
use std::sync::Arc;

/// key 同时是 egui 命名字体族名和 NoteStyle 里的持久化值。
const FONTS: &[(&str, &str, &str)] = &[
    ("msyh", "微软雅黑", r"C:\Windows\Fonts\msyh.ttc"),
    ("simsun", "宋体", r"C:\Windows\Fonts\simsun.ttc"),
    ("simhei", "黑体", r"C:\Windows\Fonts\simhei.ttf"),
    ("simkai", "楷体", r"C:\Windows\Fonts\simkai.ttf"),
    ("deng", "等线", r"C:\Windows\Fonts\deng.ttf"),
    ("consola", "Consolas", r"C:\Windows\Fonts\consola.ttf"),
    ("arial", "Arial", r"C:\Windows\Fonts\arial.ttf"),
];
/// 西文字体缺中文字形时兜底（微软雅黑）。
const CJK_FALLBACK: &str = r"C:\Windows\Fonts\msyh.ttc";

/// 只列出本机真实存在的字体，避免选到加载不了的字体族。
pub fn available() -> impl Iterator<Item = (&'static str, &'static str)> {
    FONTS
        .iter()
        .filter(|(_, _, path)| std::path::Path::new(path).exists())
        .map(|(key, label, _)| (*key, crate::i18n::t(label)))
}

/// 把持久化 key 转成 egui 字体族；字体文件缺失时退回系统默认。
pub fn family(key: &str) -> FontFamily {
    let known = FONTS
        .iter()
        .any(|(k, _, path)| *k == key && std::path::Path::new(path).exists());
    if key.is_empty() || !known {
        FontFamily::Proportional
    } else {
        FontFamily::Name(Arc::from(key))
    }
}

/// 重建 UI 字体后，重新注册全部命名字体族（便签正文用）。
pub fn ensure_loaded_all(ctx: &Context) {
    for (key, _, _) in FONTS {
        ensure_loaded(ctx, key);
    }
}

/// 按需把字体注入 egui。同一字体重复调用会被 add_font 忽略，开销很小。
pub fn ensure_loaded(ctx: &Context, key: &str) {
    let Some((_, _, path)) = FONTS.iter().find(|(k, _, _)| *k == key) else {
        return;
    };
    let Ok(bytes) = std::fs::read(path) else {
        return;
    };
    let fam = family(key);
    ctx.add_font(FontInsert::new(
        key,
        FontData::from_owned(bytes),
        vec![InsertFontFamily {
            family: fam.clone(),
            priority: FontPriority::Highest,
        }],
    ));

    // 西文字体没有中文字形，给同一个命名族补一个最低优先级的中文字体兜底。
    if key != "msyh" {
        if let Ok(cjk) = std::fs::read(CJK_FALLBACK) {
            ctx.add_font(FontInsert::new(
                &format!("{key}_cjk"),
                FontData::from_owned(cjk),
                vec![InsertFontFamily {
                    family: fam,
                    priority: FontPriority::Lowest,
                }],
            ));
        }
    }
}
