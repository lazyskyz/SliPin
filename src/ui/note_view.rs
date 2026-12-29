//! 单张便签视口的绘制：圆角纸面 + 展示/悬停/编辑三态 + 右键菜单 + 拖动缩放。

use crate::note::{Mode, Note};
use crate::platform::win32;
use crate::ui::{editor_view, fonts, hotkeys, markdown, NoteAction};
use egui::{CornerRadius, Pos2, Rect, Sense, Stroke, Ui, UiBuilder, Vec2};

/// 画与纸面圆角同心的四角圆弧折线（替代原直角 L 形角标）。
/// `rect` 是折线矩形（比纸面内缩 4px），`radius` 取纸面圆角减去内缩量，
/// 这样四段弧与纸面四角是同心圆，视觉上"规格与便签四角匹配"。
fn draw_corner_arcs(p: &egui::Painter, rect: Rect, radius: f32, stroke: Stroke) {
    use std::f32::consts::PI;
    let seg = 12usize;
    // (圆心, 起始角, 终止角)；egui 坐标 y 向下，角度顺时针增大。
    let corners = [
        (Pos2::new(rect.min.x + radius, rect.min.y + radius), PI, PI * 1.5),
        (Pos2::new(rect.max.x - radius, rect.min.y + radius), PI * 1.5, PI * 2.0),
        (Pos2::new(rect.max.x - radius, rect.max.y - radius), 0.0, PI * 0.5),
        (Pos2::new(rect.min.x + radius, rect.max.y - radius), PI * 0.5, PI),
    ];
    for (center, a0, a1) in corners {
        let pts: Vec<Pos2> = (0..=seg)
            .map(|i| {
                let t = a0 + (a1 - a0) * (i as f32 / seg as f32);
                Pos2::new(center.x + radius * t.cos(), center.y + radius * t.sin())
            })
            .collect();
        p.add(egui::Shape::line(pts, stroke));
    }
}

/// 按 Windows 记事本规则处理 Ctrl+鼠标滚轮：每格 10% 字号，不滚动正文。
/// 展示态 / 悬停态 / 编辑态统一生效；返回缩放步数（每步 10%）。
fn ctrl_wheel_zoom_steps(ctx: &egui::Context) -> i32 {
    let (ctrl, lines) = ctx.input(|i| {
        let mut lines = 0.0f32;
        let mut ctrl = i.modifiers.ctrl;
        for ev in &i.events {
            if let egui::Event::MouseWheel { unit, delta, modifiers, .. } = ev {
                if modifiers.ctrl {
                    ctrl = true;
                    lines += match unit {
                        egui::MouseWheelUnit::Line => delta.y,
                        // egui 原生 InputOptions::line_scroll_speed = 40，40 点 ≈ 一格
                        egui::MouseWheelUnit::Point => delta.y / 40.0,
                        egui::MouseWheelUnit::Page => delta.y * 5.0,
                    };
                }
            }
        }
        (ctrl, lines)
    });
    if !ctrl || lines.abs() < 0.001 {
        return 0;
    }
    // 消费掉 Ctrl 滚轮，避免 ScrollArea 同时滚动正文。
    ctx.input_mut(|i| {
        i.events.retain(|ev| !matches!(ev, egui::Event::MouseWheel { modifiers, .. } if modifiers.ctrl));
        i.smooth_scroll_delta = Vec2::ZERO;
    });
    let key = egui::Id::unique("slipin_ctrl_wheel_lines");
    let mut acc = ctx.data(|d| d.get_temp::<f32>(key).unwrap_or(0.0));
    if acc.signum() != 0.0 && acc.signum() != lines.signum() {
        acc = 0.0;
    }
    acc += lines;
    let mut steps = acc.trunc() as i32;
    acc -= steps as f32;
    // 触控板小步累积到半格即触发一格，手感与鼠标滚轮一致。
    if steps == 0 && acc.abs() >= 0.5 {
        steps = if acc > 0.0 { 1 } else { -1 };
        acc -= steps as f32;
    }
    ctx.data_mut(|d| d.insert_temp(key, acc));
    steps
}

/// 绘制一张便签视口的全部内容并返回它产生的动作。
pub fn render_note(
    ui: &mut Ui,
    note: &mut Note,
    index: usize,
    _total: usize,
    font_scale: f32,
    auto_height_enabled: bool,
    actions: &mut Vec<NoteAction>,
) {
    let ctx = ui.ctx().clone();

    // Ctrl+滚轮放在 ScrollArea 之前：只调字号，不改窗体、不滚内容。
    let wheel_steps = ctrl_wheel_zoom_steps(&ctx);
    if wheel_steps != 0 {
        actions.push(NoteAction::FontZoom(wheel_steps));
    }

    // 统一快捷键：本视口有键盘焦点时，按键作用于当前便签。
    // 放在最前面，保证本帧产生的 action 与点击类 action 一起交给 App 处理。
    hotkeys::handle(&ctx, note, actions);

    // 记录窗口几何（拖动/缩放后持久化）。
    // DPI 切换瞬态期暂缓回写，避免 winit 调整窗口的中间帧污染存档尺寸/位置。
    if !crate::ui::viewport_fit::note_geometry_frozen(&ctx) {
        let (outer, inner) = ctx.input(|i| (i.viewport().outer_rect, i.viewport().inner_rect));
        if let Some(o) = outer {
            let p = [o.min.x, o.min.y];
            // 只接受仍然可见的坐标，避免窗口临时被摆到屏幕外时把坏坐标存档。
            if win32::sane_pos(p, note.size) {
                note.pos = p;
            }
        }
        if let Some(i) = inner {
            // 手动缩放期间不回写：inner_rect 可能滞后一帧，回写会抵消本次增量。
            if note.resize_from.is_none() {
                note.size = [i.width().max(120.0), i.height().max(80.0)];
            }
        }
    }
    // 用户点窗口关闭按钮 → 视为「隐藏到托盘」，不删除数据。
    if ctx.input(|i| i.viewport().close_requested()) {
        actions.push(NoteAction::Hide(note.id.clone()));
    }

    let rect = ui.available_rect_before_wrap();
    let ink = note.text_color();
    let content_visible = note.content_visible;

    // ---- 交互命中 ----
    // immediate viewport 里用显式 rect 的 ui.interact（已验证可靠的路径）承载
    // 点击 / 拖动 / 右键。不能用 ui.ui_contains_pointer()：它取当帧的 min_rect，
    // 此时还没展开，几乎恒为 false（曾导致编辑态每帧被收回展示态）。
    let resp = ui.interact(
        rect,
        egui::Id::unique(("note_bg", note.id.as_str())),
        Sense::click_and_drag(),
    );
    // 指针是否在窗口内：用视口 input 的 interact_pos 做几何包含，忽略 layer，
    // 这样指针移到菜单弹层上仍算在窗口内，不会误收编辑态。
    let inside_now = ctx
        .input(|i| i.pointer.interact_pos())
        .is_some_and(|p| rect.contains(p));

    // ---- 三态驱动：鼠标进出决定展示/悬停，点击黄块进入编辑 ----
    // 编辑态一旦进入就锁定：光标移出窗口不再自动退回展示态（用户要求），
    // 只有窗外单击（app 层全局检测）或 ESC 才退出编辑。悬停态移出仍回展示。
    if note.mode != Mode::Editor {
        if !inside_now {
            note.mode = Mode::Display;
        } else if !note.pointer_inside && note.mode == Mode::Display {
            note.mode = Mode::Hover;
        }
    }
    note.pointer_inside = inside_now;
    let mode = note.mode;

    // ---- 分层几何 ----
    // 顶部 30px 是透明带（露出桌面），按钮浮其上；黄纸主体从工具条下方起。
    // 展示态按钮与黄底衬一并收起（整条透明），悬停/编辑态只有按钮片浮着、
    // 按钮之间仍透明。三态的这一条都不画任何衬底。
    let toolbar_rect = Rect::from_min_max(
        Pos2::new(rect.left() + 4.0, rect.top() + 4.0),
        Pos2::new(rect.right() - 4.0, rect.top() + 30.0),
    );
    let paper_rect = Rect::from_min_max(
        Pos2::new(rect.left() + 3.0, rect.top() + 30.0),
        Pos2::new(rect.right() - 3.0, rect.bottom() - 3.0),
    );
    // 原地重命名期间强制保留工具条，避免鼠标移开时输入框凭空消失。
    let show_toolbar = mode == Mode::Hover
        || mode == Mode::Editor
        || editor_view::inline_rename_active(&ctx, &note.id);

    // ---- 四角折线矩形 + 底部通栏格式栏 ----
    // 纸面圆角 9，折线内缩 4：半径取 9-4=5 才是与纸面同心的圆弧（规格匹配）。
    let fold_inset = 4.0_f32;
    let fold_radius = 9.0_f32 - fold_inset; // = 5
    let fold_rect = Rect::from_min_max(
        Pos2::new(paper_rect.left() + fold_inset, paper_rect.top() + fold_inset),
        Pos2::new(paper_rect.right() - fold_inset, paper_rect.bottom() - fold_inset),
    );
    // 格式栏通栏：左右与折线左右对齐，底边贴折线底边；四角倒角半径同折线。
    // 格式栏按钮整体放大一号（高度 26 + 上下各 3 内边距），栏高随之从 30 增到 34。
    let bar_h = 34.0_f32;
    let margin = 9.0_f32;
    let bar_rect = Rect::from_min_max(
        Pos2::new(fold_rect.left(), fold_rect.bottom() - bar_h),
        Pos2::new(fold_rect.right(), fold_rect.bottom()),
    );
    // 正文区裁到格式栏上沿，避免编辑文字盖住通栏工具条。
    let content_rect = Rect::from_min_max(
        paper_rect.min,
        Pos2::new(paper_rect.max.x, bar_rect.min.y),
    );
    // 展示态渲染出的链接命中区（屏幕矩形 + URL），供下方点击检测打开浏览器。
    // 必须声明在外层 scope 之外：填充发生在内容区 scope 内，消费在其外。
    let mut link_hits: Vec<(Rect, String)> = Vec::new();
    // 内容实际所需高度（含换行/包裹），用于自动增高窗体。
    let mut content_height = 0.0_f32;

    ui.scope_builder(UiBuilder::new().max_rect(rect), |ui| {
            let p = ui.painter();
            // 纸面色：面板自定义色优先，展示/悬停态各一档，带不透明度。
            let paper = note.paper_with_opacity(mode == Mode::Display);
            p.rect_filled(paper_rect, CornerRadius::same(9), paper);
            if show_toolbar {
                // 四角圆弧折线：半径 5、与纸面同心，规格与便签四角圆角匹配。
                let border = note.color.border();
                draw_corner_arcs(&p, fold_rect, fold_radius, Stroke::new(1.5, border));
            }
            // 底部通栏格式栏画布：四角倒角半径同折线（5），左右下角与折线对齐。
            // 仅在编辑态画（悬停态保留纯净纸面，与原型一致）。
            if mode == Mode::Editor {
                p.rect_filled(bar_rect, CornerRadius::same(fold_radius as u8), note.color.format_bar());
            }

            // ---- 顶部工具条（悬停/编辑态，浮在纸面自带的顶部留白上）----
            if show_toolbar {
                ui.scope_builder(UiBuilder::new().max_rect(toolbar_rect), |ui| {
                    editor_view::toolbar(ui, note, actions);
                });
            }

            // ---- 黄块内容区（裁到格式栏上沿，避免正文盖住通栏工具条）----
            let mut selection_snapshot = None;
            ui.scope_builder(UiBuilder::new().max_rect(content_rect), |ui| {
                egui::Frame::NONE.inner_margin(margin).show(ui, |ui| {
                    // 正文可见性优先于编辑态：隐藏时任何模式都不画正文。
                    // 旧代码把 `_ if !content_visible` 放在 `Mode::Editor` 之后，
                    // 编辑态下点「隐藏正文」会被 Editor 分支抢先匹配 → 隐藏失效。
                    if !content_visible {
                        // 眼睛斜线：正文内容不可见（纸面仍显示）。
                    } else {
                        // 两种模式都走竖向 ScrollArea：
                        // 1. 内容超出窗口时滚动条兜底（尤其到达屏幕高度上限时）；
                        // 2. content_size 给出真实内容高度，供下方自动增高窗体。
                        let out = egui::ScrollArea::vertical()
                            .auto_shrink([false, false])
                            .scroll_bar_visibility(
                                egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded,
                            )
                            .show(ui, |ui| {
                                match mode {
                                    Mode::Editor => {
                                        selection_snapshot =
                                            editor_view::render(ui, note, index, font_scale, actions);
                                    }
                                    _ => {
                                        let text = note.text().to_owned();
                                        link_hits = markdown::render(
                                            ui,
                                            &text,
                                            ink,
                                            note.style.font_size,
                                            font_scale,
                                            fonts::family(&note.style.font_family),
                                            note.style.line_spacing,
                                        );
                                    }
                                }
                            });
                        content_height = out.content_size.y;
                    }
                });
            });
            // ---- 底部通栏格式栏按钮 ----
            if mode == Mode::Editor {
                editor_view::format_bar(ui, note, actions, bar_rect, selection_snapshot);
            }
    });

    // ---- 内容超出时自动增高窗体 ----
    // 优先把窗口撑到刚好容纳全文（用户偏好），不靠滚动条截断内容；
    // 到达屏幕可用高度上限后不再增高，由上面的 ScrollArea 滚动兜底。
    // 用「历史最大自动高度」做迟滞：用户手动缩小窗口时不会立刻弹回去，
    // 但之后再输入更多内容、需要更高时仍会自动继续增高。
    let auto_key = egui::Id::unique(("slipin_auto_height", note.id.as_str()));
    if !auto_height_enabled {
        // 字号缩放期间冻结「按内容自动增高」：记事本规则是只变文字、不变窗体。
        // 基线同步为当前高度，避免之后文字编辑时按旧缓存一次跳高。
        ctx.data_mut(|d| d.insert_temp(auto_key, rect.height()));
    } else if content_visible && content_height > 0.0 && note.resize_from.is_none() {
        let chrome_h = rect.height() - content_rect.height();
        let needed_h = chrome_h + 2.0 * margin + content_height;
        let [_, sy, _, sh] = win32::virtual_screen_logical();
        // 预留边框/任务栏余量，避免底部格式栏被屏幕边缘裁掉。
        let max_h = (sh - 80.0).max(240.0);
        let mut target_h = needed_h.clamp(120.0, max_h);
        // 增高后若会超出屏幕底部，就把窗口整体上移，保证末尾内容始终可见。
        let bottom_limit = sy + sh - 48.0;
        let mut target_y = note.pos[1];
        if target_y + target_h > bottom_limit {
            let overflow = target_y + target_h - bottom_limit;
            target_y = (target_y - overflow).max(sy + 8.0);
            target_h = target_h.min(bottom_limit - target_y);
        }
        let last_auto_h = ctx.data(|d| d.get_temp::<f32>(auto_key).unwrap_or(0.0));
        if target_h > rect.height() + 2.0 && target_h > last_auto_h + 4.0 {
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(Vec2::new(
                rect.width(),
                target_h,
            )));
            if (target_y - note.pos[1]).abs() > 1.0 {
                note.pos[1] = target_y;
                ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(Pos2::new(
                    note.pos[0],
                    target_y,
                )));
            }
            ctx.data_mut(|d| d.insert_temp(auto_key, target_h));
        }
    }

    // ---- 手动缩放：四边 + 四角热区 ----
    // immediate viewport 子窗口读不到 ctx.input 的指针，必须用 ui.interact（走 ui 自己的 hit-test）。
    // 拖动增量直接累加到 note.size 并发 InnerSize；resize_from 期间阻止 inner_rect 回写抵消。
    // 展示态 / 编辑态都支持。
    {
        let t = 8.0_f32;  // 边热区厚度
        let c = 14.0_f32; // 角热区边长
        let (l, tp, r, bt) = (rect.left(), rect.top(), rect.right(), rect.bottom());
        // 方向标记：(grow_w, grow_h, move_left, move_top)
        //   grow_w/grow_h：该轴是否随拖动改变尺寸；move_left/move_top：左/上边是否反向。
        type Dir = (bool, bool, bool, bool);
        let zones: [(Rect, Dir, egui::CursorIcon); 8] = [
            (Rect::from_min_max(Pos2::new(l, tp + c), Pos2::new(l + t, bt - c)), (true, false, true, false), egui::CursorIcon::ResizeHorizontal),
            (Rect::from_min_max(Pos2::new(r - t, tp + c), Pos2::new(r, bt - c)), (true, false, false, false), egui::CursorIcon::ResizeHorizontal),
            (Rect::from_min_max(Pos2::new(l + c, tp), Pos2::new(r - c, tp + t)), (false, true, false, true), egui::CursorIcon::ResizeVertical),
            (Rect::from_min_max(Pos2::new(l + c, bt - t), Pos2::new(r - c, bt)), (false, true, false, false), egui::CursorIcon::ResizeVertical),
            (Rect::from_min_max(Pos2::new(l, tp), Pos2::new(l + c, tp + c)), (true, true, true, true), egui::CursorIcon::ResizeNwSe),
            (Rect::from_min_max(Pos2::new(r - c, tp), Pos2::new(r, tp + c)), (true, true, false, true), egui::CursorIcon::ResizeNeSw),
            (Rect::from_min_max(Pos2::new(l, bt - c), Pos2::new(l + c, bt)), (true, true, true, false), egui::CursorIcon::ResizeNeSw),
            (Rect::from_min_max(Pos2::new(r - c, bt - c), Pos2::new(r, bt)), (true, true, false, false), egui::CursorIcon::ResizeNwSe),
        ];
        for (i, (zone, dir, cursor)) in zones.iter().enumerate() {
            let zr = ui.interact(
                *zone,
                egui::Id::unique(("note_resize_zone", note.id.as_str(), i)),
                egui::Sense::drag(),
            );
            if zr.hovered() {
                ctx.set_cursor_icon(*cursor);
            }
            if zr.drag_started() {
                note.resize_from = Some(note.size);
            }
            if zr.dragged() {
                let d = zr.drag_delta();
                let (grow_w, grow_h, move_left, move_top) = *dir;
                let old = note.size;
                let mut w = if grow_w { old[0] + d.x } else { old[0] };
                let mut h = if grow_h { old[1] + d.y } else { old[1] };
                // 左/上边：反向拖也增大，并移动窗口位置保持右下角不动。
                if move_left { w = old[0] - d.x; note.pos[0] -= d.x; }
                if move_top { h = old[1] - d.y; note.pos[1] -= d.y; }
                w = w.max(180.0);
                h = h.max(120.0);
                note.size = [w, h];
                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(Vec2::new(w, h)));
                if move_left || move_top {
                    ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(Pos2::new(note.pos[0], note.pos[1])));
                }
            }
            if zr.drag_stopped() {
                note.resize_from = None;
            }
        }
        // 右下角折角已去掉：用户截图里的 45° 灰线就是这条缩放提示，
        // 它落在格式栏画布右下角、看起来像多出来的杂线。缩放仍可通过四边/四角热区拖拽。
    }

    // 无边框窗口的拖动：展示态全窗口可拖；编辑态只允许拖动顶部工具条。
    // 起点若落在边缘缩放热区内，则不触发窗口移动，避免与 BeginResize 打架。
    if resp.dragged() {
        let start = resp.interact_pointer_pos().unwrap_or(rect.min);
        let title_rect = Rect::from_min_size(rect.min, Vec2::new(rect.width(), 30.0));
        let edge = 12.0_f32; // 缩放热区最大厚度（角 12px），拖动起点在此内视为缩放
        let on_resize_zone = start.x - rect.left() < edge
            || rect.right() - start.x < edge
            || start.y - rect.top() < edge
            || rect.bottom() - start.y < edge;
        if !on_resize_zone && (mode != Mode::Editor || title_rect.contains(start)) {
            ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
    }

    // ---- 点一下黄块进入编辑模式 ----
    // 用户流程：进入→悬停→点击黄块→编辑（光标即激活）。排除顶部工具条带的点击，
    // 避免点「删/锁/设」时误入编辑。缩放热区/窗口拖动已各自消费事件，不会落到 click。
    // 任何左键点击都先关掉可能开着的右键菜单（点菜单外关闭）。
    if resp.clicked() {
        actions.push(NoteAction::DismissMenu);
    }
    // 链接优先：点在链接矩形内则用系统浏览器打开 URL，并阻止「进编辑态」，
    // 否则一点链接就会立刻切到编辑，看起来像「点了没反应」。
    //
    // 不能用 resp.clicked()：展示态文字用 Label::layout_in_ui 绘制，egui 每帧只有
    // 一个 widget 拿到 clicked，文字/ScrollArea 的 widget 会抢走它，背景 resp 永远
    // 收不到点击。改用全局"左键刚抬起"沿 + 指针位置命中链接矩形，与谁拿到 widget
    // 点击无关。注意必须走 win32::open_url（ShellExecuteW）：egui 的 OpenUrl 命令
    // 原生 winit/glow 后端不消费。
    let mut clicked_link = false;
    if !link_hits.is_empty() && ctx.input(|i| i.pointer.button_clicked(egui::PointerButton::Primary)) {
        if let Some(pos) = ctx.input(|i| i.pointer.interact_pos()) {
            if let Some((_, url)) = link_hits.iter().rev().find(|(r, _)| r.contains(pos)) {
                win32::open_url(url);
                clicked_link = true;
            }
        }
    }
    let click_enter = resp.clicked() && !clicked_link && {
        match resp.interact_pointer_pos() {
            Some(pos) => !toolbar_rect.contains(pos),  // 点在黄块上（含内容区）
            None => false,
        }
    };
    if click_enter {
        actions.push(NoteAction::Edit(note.id.clone()));
    }

    // 右键菜单：不再画在便签视口内（小窗口会被 OS 裁掉），改为通知 App
    // 打开一个尺寸足够的独立菜单视口。菜单内容本身仍由 menu::show 渲染。
    // 不能用 resp.secondary_clicked()：编辑态的 TextEdit / ScrollArea 会抢走
    // 右键交互，背景 resp 永远收不到 secondary_clicked，导致编辑态右键不出菜单。
    // 改用本视口「右键刚抬起 + 指针命中便签矩形」，与哪个 widget 拿到交互无关。
    let right_clicked = ctx.input(|i| {
        i.pointer.button_clicked(egui::PointerButton::Secondary)
            && i.pointer.interact_pos().is_some_and(|p| rect.contains(p))
    });
    if right_clicked {
        actions.push(NoteAction::OpenMenu(note.id.clone()));
    }

    // 快捷键触发的轻量弹窗（链接 / 字体 / 提醒）：画在最后，
    // 不参与纸面几何与拖动热区，避免影响便签本体的交互。
    hotkeys::show_dialog(ui, note, actions);
}
