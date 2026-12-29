//! 「关于 SliPin」窗口：居中极简式（B 方案）。

use egui::RichText;

const ABOUT_ICON: &[u8] = include_bytes!("../../resources/about_icon.png");

const INK: egui::Color32 = egui::Color32::from_rgb(31, 41, 55);
const MUTED: egui::Color32 = egui::Color32::from_rgb(120, 130, 142);
const SUBTLE: egui::Color32 = egui::Color32::from_rgb(140, 148, 158);
const COBALT: egui::Color32 = egui::Color32::from_rgb(0, 72, 155);

/// 解码并缓存嵌入的 PNG 图标；egui 0.38 默认不注册 PNG loader，
/// 因此直接用 eframe 自带的 PNG 解码生成为纹理。
fn icon_texture(ctx: &egui::Context) -> egui::TextureHandle {
    let id = egui::Id::unique("slipin_about_icon");
    if let Some(tex) = ctx.data(|d| d.get_temp::<egui::TextureHandle>(id)) {
        return tex;
    }
    let icon = eframe::icon_data::from_png_bytes(ABOUT_ICON)
        .expect("embedded about icon is a valid PNG");
    let image = egui::ColorImage::from_rgba_unmultiplied(
        [icon.width as usize, icon.height as usize],
        &icon.rgba,
    );
    let tex = ctx.load_texture("slipin_about_icon", image, egui::TextureOptions::LINEAR);
    ctx.data_mut(|d| d.insert_temp(id, tex.clone()));
    tex
}

#[derive(Clone, Copy, Debug, Default)]
pub struct AboutAction {
    pub check_clicked: bool,
    pub auto_check_changed: bool,
}

/// 渲染居中的品牌、版本与署名信息；使用说明入口统一放在齿轮菜单。
pub fn show(w: &mut egui::Ui, auto_check: &mut bool) -> AboutAction {
    let mut action = AboutAction::default();
    let tex = icon_texture(w.ctx());
    w.vertical_centered(|w| {
        w.set_max_width(300.0);
        w.add_space(8.0);
        w.add(
            egui::Image::from_texture(&tex)
                .fit_to_exact_size(egui::Vec2::splat(68.0)),
        );
        w.add_space(7.0);
        w.label(RichText::new("SliPin").size(21.0).strong().color(INK));
        w.add_space(2.0);
        w.label(RichText::new(crate::i18n::SLOGAN).size(12.0).color(MUTED));
        w.add_space(4.0);
        w.label(
            RichText::new(crate::i18n::fmt(
                "版本 {} · 贴桌面的便携便签",
                &[&env!("CARGO_PKG_VERSION")],
            ))
            .size(10.5)
            .color(SUBTLE),
        );
        w.add_space(9.0);
        w.separator();
        w.add_space(7.0);
        w.label(
            RichText::new(crate::i18n::fmt(
                "作者 {}   ·   开源许可 MIT",
                &[&"lazyskyz"],
            ))
            .size(11.0)
            .color(INK),
        );
        w.add_space(3.0);
        w.hyperlink_to(
            RichText::new("github.com/lazyskyz/SliPin")
                .size(11.5)
                .color(COBALT),
            "https://github.com/lazyskyz/SliPin",
        );
        w.add_space(6.0);
        if w.checkbox(auto_check, crate::i18n::t("自动检查更新")).changed() {
            action.auto_check_changed = true;
        }
        if w.button(RichText::new(crate::i18n::t("检查更新")).size(11.5).color(COBALT)).clicked() {
            action.check_clicked = true;
        }
        w.add_space(2.0);
    });
    action
}
