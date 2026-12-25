//! 矢量图标：几何直接取自原型 HTML 的 SVG path（tools/sample_svg.py 精确采样），
//! 用 egui Painter 绘制，不依赖字体字形。
//!
//! 中文主字体（msyh）不含 emoji / 符号字形，硬编码符号会渲染成方框豆腐块，
//! 所以工具条图标一律程序化绘制 —— 与原型 SVG 几何一致，且不需要外部素材 / 依赖。

use super::icon_paths::{self, IconGeom, Ink};
use egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, Vec2};

/// 把色槽解析成实际颜色：Current 用图标墨色，Fixed 用固有色（橡皮白/淡紫等）。
fn resolve(slot: Ink, ink: Color32) -> Color32 {
    match slot {
        Ink::Current => ink,
        Ink::Fixed(r, g, b) => Color32::from_rgb(r, g, b),
    }
}

/// 图标种类，对应原型 SVG 里的各个图标。
#[derive(Clone, Copy)]
pub enum Icon {
    Trash,       // 删除
    Layers,      // 三层棱形（原型「层叠」图标）—— 表示锁定到桌面
    Pin,         // 置顶（原型无，贝塞尔手绘）
    EyeOff,      // 正文不可见（眼睛加斜线）
    Eye,         // 正文可见
    List,        // 列表
    Bell,        // 提醒
    Strike,      // 删除线（记事本风格）
    Link,        // 链接（记事本风格）
    ClearFormat, // 清除格式（记事本风格）
    Table,       // 插入表格（记事本风格）
    Gear,        // 齿轮（设置菜单）
    Close,       // 关闭当前便签（✕，隐藏到托盘但保留数据）
}

fn geom(icon: Icon) -> &'static IconGeom {
    match icon {
        Icon::Trash => &icon_paths::TRASH,
        Icon::Layers => &icon_paths::LAYERS,
        Icon::Pin => &icon_paths::PIN,
        Icon::EyeOff => &icon_paths::EYEOFF,
        Icon::Eye => &icon_paths::EYE,
        Icon::List => &icon_paths::LIST,
        Icon::Bell => &icon_paths::BELL,
        Icon::Strike => &icon_paths::STRIKE,
        Icon::Link => &icon_paths::LINK,
        Icon::ClearFormat => &icon_paths::CLEAR_FORMAT,
        Icon::Table => &icon_paths::TABLE,
        Icon::Gear => &icon_paths::GEAR,
        Icon::Close => &icon_paths::CLOSE,
    }
}

#[inline]
fn pt(rect: Rect, x: f32, y: f32) -> Pos2 {
    Pos2::new(rect.min.x + x * rect.width(), rect.min.y + y * rect.height())
}

/// 把按钮矩形换成居中的正方形图标区。原型 chip 27px 里 SVG 15px，比例 ≈ 0.56；
/// 真窗口按钮 26×22，0.68 让图标约 15px 且描边够清晰。
pub fn icon_rect(r: Rect) -> Rect {
    let s = r.height().min(r.width()) * 0.68;
    Rect::from_center_size(r.center(), Vec2::splat(s))
}

/// 底部格式栏专用：比顶部工具条的图标更大一号（0.86 vs 0.68），
/// 让删除线 / 链接 / 清除格式这些新图标的笔画足够粗、含义看得清。
pub fn icon_rect_lg(r: Rect) -> Rect {
    let s = r.height().min(r.width()) * 0.86;
    Rect::from_center_size(r.center(), Vec2::splat(s))
}

/// 中等图标比例（0.76）：删除线这类「要看得清但不想太抢眼」的图标专用。
pub fn icon_rect_md(r: Rect) -> Rect {
    let s = r.height().min(r.width()) * 0.76;
    Rect::from_center_size(r.center(), Vec2::splat(s))
}

/// 大号图标比例（0.90）：图钉专用，顶栏 26×22 chip 里也能看清放大的钉帽。
pub fn icon_rect_xl(r: Rect) -> Rect {
    let s = r.height().min(r.width()) * 0.90;
    Rect::from_center_size(r.center(), Vec2::splat(s))
}

/// 在 rect 上绘制图标。所有描边端点/拐角补圆，模拟 SVG 的 round cap / round join。
pub fn draw(p: &Painter, rect: Rect, icon: Icon, color: Color32) {
    let g = geom(icon);
    let short = rect.width().min(rect.height());
    let w = (g.stroke * short).max(1.0);
    let stroke = Stroke::new(w, color);
    let cap_r = w * 0.5;

    for (points, closed) in g.paths {
        if points.len() < 2 {
            continue;
        }
        let v: Vec<Pos2> = points.iter().map(|&(x, y)| pt(rect, x, y)).collect();
        // PathShape 用 miter join；补圆把拐角与端点磨圆，贴近 SVG round cap/join。
        p.add(Shape::line(v.clone(), stroke));
        for q in &v {
            p.circle_filled(*q, cap_r, color);
        }
        if *closed {
            // 闭合路径首尾之间也补一个圆，消掉接缝尖角。
            let mid = Pos2::new(
                (v[0].x + v[v.len() - 1].x) * 0.5,
                (v[0].y + v[v.len() - 1].y) * 0.5,
            );
            p.circle_filled(mid, cap_r, color);
        }
    }

    // 填充圆环（清除格式里 b 的肚子）：先画，稍后的橡皮多边形会压住其下缘。
    for &(cx, cy, r, wmul, slot) in g.rings {
        p.add(Shape::circle_stroke(
            pt(rect, cx, cy),
            r * short,
            Stroke::new((w * wmul).max(1.0), resolve(slot, color)),
        ));
    }

    // 填充多边形 + 可选描边：文字实心笔画、白橡皮、淡紫三角、虚线段。
    // 按数组顺序绘制，橡皮位于 b 圆环之后 → 自然形成「橡皮压住字母」的遮挡。
    for (points, fill_slot, outline) in g.polys {
        if points.len() < 3 {
            continue;
        }
        let v: Vec<Pos2> = points.iter().map(|&(x, y)| pt(rect, x, y)).collect();
        let os = match outline {
            Some(slot) => Stroke::new((w * 0.55).max(1.0), resolve(*slot, color)),
            None => Stroke::NONE,
        };
        p.add(Shape::convex_polygon(v, resolve(*fill_slot, color), os));
    }

    // 实心圆（调色板颜料点、列表项目符号）。
    for &(cx, cy, r) in g.fills {
        let c = pt(rect, cx, cy);
        p.circle_filled(c, r * short, color);
    }
}
