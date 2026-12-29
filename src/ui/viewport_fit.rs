//! 弹窗/菜单视口的统一几何管理（DPI/分辨率自适应 + 原生拖动）。
//!
//! `ViewportBuilder::with_position / with_inner_size` 只在视口新建时生效；系统缩放从
//! 100% 改到 150% 后，已有窗口的像素尺寸放大、却仍停在旧物理坐标，底部就被裁出屏幕。
//! 这里把「工作区夹取 → 命令重排 → 拖动位置记忆」收敛到一处：
//! - 边界取目标显示器工作区（`GetMonitorInfoW.rcWork`，排除任务栏），按该显示器 DPI 换算；
//! - 屏幕几何变化时，对已存在视口下发 `OuterPosition + InnerSize` 真正重排；
//! - 用户拖动后记住位置、暂停自动居中，直到视口关闭或屏幕几何再次变化。

use crate::platform::win32;
use egui::{Context, Pos2, Rect, Vec2, ViewportBuilder, ViewportCommand, ViewportId};
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// 弹窗与工作区边缘的最小留白（逻辑点）。
const EDGE: f32 = 8.0;

type GeomMap = HashMap<ViewportId, (Pos2, Vec2)>;
type PosMap = HashMap<ViewportId, Pos2>;
type ScreenSig = [u32; 5];

fn geom_map_id() -> egui::Id {
    egui::Id::unique("slipin_viewport_geom")
}
fn manual_map_id() -> egui::Id {
    egui::Id::unique("slipin_manual_viewport_pos")
}
fn screen_sig_id() -> egui::Id {
    egui::Id::unique("slipin_screen_sig")
}
/// 便签在 DPI/分辨率切换后的重排状态。
#[derive(Clone)]
struct NoteReflowState {
    /// 几何回写冻结截止（含瞬态帧与夹取复验期）。
    freeze_until: Instant,
    /// 仍待首次夹取：等便签 HWND 就绪后才消费，避免启动首帧白等。
    pending: bool,
    /// pending 的最长等待截止，防止全部便签隐藏时一直挂起。
    retry_until: Instant,
    /// 已夹取的目标位置（逻辑点）：复验期反复下发 `OuterPosition` 直到窗口到位。
    targets: HashMap<String, [f32; 2]>,
    /// 夹取复验截止。
    verify_until: Instant,
}

impl NoteReflowState {
    fn new(now: Instant) -> Self {
        Self {
            freeze_until: now + NOTE_FREEZE,
            pending: true,
            retry_until: now + NOTE_REFLOW_RETRY,
            targets: HashMap::new(),
            verify_until: now + NOTE_FREEZE,
        }
    }
}

fn note_reflow_id() -> egui::Id {
    egui::Id::unique("slipin_note_reflow")
}

/// 回写冻结时长：覆盖 winit 处理 `WM_DPICHANGED` 与命令下发的瞬态帧。
const NOTE_FREEZE: Duration = Duration::from_millis(400);
/// 等待便签 HWND 就绪的最长时间（启动首帧根视口早于便签视口）。
const NOTE_REFLOW_RETRY: Duration = Duration::from_secs(2);
/// 夹取命令下发后的窗口复验时长：防止窗口被重置到默认位置时被回写进存档。
pub const NOTE_VERIFY: Duration = Duration::from_millis(2500);

/// 目标显示器工作区（egui 逻辑点，排除任务栏）与该显示器缩放。
/// `anchor_physical` 传光标物理坐标取菜单所在屏；传 `[0.0, 0.0]` 取主屏用于居中对话框。
pub fn work_area(anchor_physical: [f32; 2]) -> ([f32; 4], f32) {
    let ([x, y, w, h], scale) = win32::work_area_at(anchor_physical[0], anchor_physical[1]);
    ([x / scale, y / scale, w / scale, h / scale], scale)
}

/// 尺寸封顶、位置上移/左移，使整个视口落在工作区内。
pub fn fit(pos: Pos2, size: Vec2, work: [f32; 4]) -> (Pos2, Vec2) {
    let [wx, wy, ww, wh] = work;
    let max_w = (ww - EDGE * 2.0).max(120.0);
    let max_h = (wh - EDGE * 2.0).max(80.0);
    let size = Vec2::new(size.x.min(max_w), size.y.min(max_h));
    let x = pos
        .x
        .clamp(wx + EDGE, (wx + ww - size.x - EDGE).max(wx + EDGE));
    let y = pos
        .y
        .clamp(wy + EDGE, (wy + wh - size.y - EDGE).max(wy + EDGE));
    (Pos2::new(x, y), size)
}

/// 在工作区内居中的左上角坐标。
pub fn center(size: Vec2, work: [f32; 4]) -> Pos2 {
    let [wx, wy, ww, wh] = work;
    Pos2::new(wx + (ww - size.x) * 0.5, wy + (wh - size.y) * 0.5)
}

/// 屏幕几何（工作区或 DPI）变化时清空拖动记忆与上次下发几何，让所有视口重排。
pub fn on_screen_change(ctx: &Context, work: [f32; 4], scale: f32) -> bool {
    let sig: ScreenSig = [
        work[0].to_bits(),
        work[1].to_bits(),
        work[2].to_bits(),
        work[3].to_bits(),
        scale.to_bits(),
    ];
    let prev = ctx.data(|d| d.get_temp::<ScreenSig>(screen_sig_id()));
    ctx.data_mut(|d| d.insert_temp(screen_sig_id(), sig));
    if prev.is_some_and(|p| p == sig) {
        return false;
    }
    let now = Instant::now();
    ctx.data_mut(|d| {
        d.remove_temp::<PosMap>(manual_map_id());
        d.remove_temp::<GeomMap>(geom_map_id());
        d.insert_temp(note_reflow_id(), NoteReflowState::new(now));
    });
    true
}

/// DPI/分辨率切换与夹取复验期内，暂缓便签从 `outer_rect / inner_rect` 回写几何，
/// 防止 winit 调整窗口的中间帧（或窗口被重置到默认位置）污染 `slipin.yaml`。
pub fn note_geometry_frozen(ctx: &Context) -> bool {
    let now = Instant::now();
    ctx.data(|d| d.get_temp::<NoteReflowState>(note_reflow_id()))
        .is_some_and(|s| now < s.freeze_until || now < s.verify_until)
}

/// 是否仍待首次夹取：只有至少一张便签 HWND 就绪并完成夹取计算后才消费。
pub fn note_reflow_pending(ctx: &Context) -> bool {
    let now = Instant::now();
    ctx.data_mut(|d| match d.get_temp::<NoteReflowState>(note_reflow_id()) {
        Some(mut s) => {
            let pending = s.pending;
            if pending && now >= s.retry_until {
                s.pending = false;
                d.insert_temp(note_reflow_id(), s);
            }
            pending
        }
        None => false,
    })
}

/// 记录夹取目标并进入复验期：期间冻结几何回写并持续下发命令，直到窗口到位或超时。
pub fn begin_note_reflow_verify(
    ctx: &Context,
    targets: HashMap<String, [f32; 2]>,
    until: Instant,
) {
    let now = Instant::now();
    ctx.data_mut(|d| {
        if let Some(mut s) = d.get_temp::<NoteReflowState>(note_reflow_id()) {
            s.pending = false;
            if targets.is_empty() {
                // 没有便签需要移动：只保留原有的瞬态冻结，不阻断正常拖动回写。
                s.targets.clear();
                s.freeze_until = s.freeze_until.min(now + NOTE_FREEZE);
                s.verify_until = now;
            } else {
                s.targets = targets;
                s.freeze_until = s.freeze_until.max(until);
                s.verify_until = until;
            }
            d.insert_temp(note_reflow_id(), s);
        }
    });
}

/// 取出待复验的夹取目标；复验到期后自动清空。
pub fn note_reflow_targets(ctx: &Context) -> HashMap<String, [f32; 2]> {
    let now = Instant::now();
    ctx.data_mut(|d| match d.get_temp::<NoteReflowState>(note_reflow_id()) {
        Some(mut s) => {
            if now >= s.verify_until {
                s.targets.clear();
                d.insert_temp(note_reflow_id(), s);
                HashMap::new()
            } else {
                s.targets.clone()
            }
        }
        None => HashMap::new(),
    })
}

/// 复验通过：结束冻结与复验，恢复正常的窗口几何回写。
pub fn finish_note_reflow_verify(ctx: &Context) {
    let now = Instant::now();
    ctx.data_mut(|d| {
        if let Some(mut s) = d.get_temp::<NoteReflowState>(note_reflow_id()) {
            s.pending = false;
            s.targets.clear();
            s.freeze_until = now;
            s.verify_until = now;
            d.insert_temp(note_reflow_id(), s);
        }
    });
}

/// 便签逻辑坐标所在显示器的工作区（逻辑点，排除任务栏）。
pub fn work_area_for_logical(pos: [f32; 2]) -> [f32; 4] {
    let base = win32::dpi_scale_at(0.0, 0.0);
    let (raw, scale) = win32::work_area_at(pos[0] * base, pos[1] * base);
    [raw[0] / scale, raw[1] / scale, raw[2] / scale, raw[3] / scale]
}

/// 按逻辑坐标夹取便签左上角（用于启动清洗，此时尚无窗口 HWND）。
pub fn fit_note_pos_logical(pos: [f32; 2], size: [f32; 2]) -> [f32; 2] {
    let work = work_area_for_logical(pos);
    fit_note_pos_in_work(pos, size, work)
}

/// 便签按所在显示器工作区夹取左上角逻辑坐标（不改动逻辑尺寸）。
/// `anchor_physical` 取原生窗口左上角的物理像素坐标，用于确定所属显示器及其 DPI。
pub fn fit_note_pos(anchor_physical: [f32; 2], pos: [f32; 2], size: [f32; 2]) -> [f32; 2] {
    let ([wx, wy, ww, wh], scale) = win32::work_area_at(anchor_physical[0], anchor_physical[1]);
    fit_note_pos_in_work(pos, size, [wx / scale, wy / scale, ww / scale, wh / scale])
}

/// `fit_note_pos` 的纯计算部分，便于在任意屏幕几何下回归测试。
pub fn fit_note_pos_in_work(pos: [f32; 2], size: [f32; 2], work: [f32; 4]) -> [f32; 2] {
    let (p, _) = fit(Pos2::new(pos[0], pos[1]), Vec2::new(size[0], size[1]), work);
    [p.x, p.y]
}

/// 视口关闭时清掉其位置记忆，下次打开重新自动居中。
pub fn forget(ctx: &Context, vid: ViewportId) {
    ctx.data_mut(|d| {
        if let Some(mut m) = d.get_temp::<PosMap>(manual_map_id()) {
            m.remove(&vid);
            d.insert_temp(manual_map_id(), m);
        }
        if let Some(mut m) = d.get_temp::<GeomMap>(geom_map_id()) {
            m.remove(&vid);
            d.insert_temp(geom_map_id(), m);
        }
    });
}

/// 计算视口几何并写入 builder；`sync` 须在 `show_viewport_immediate` 之后调用。
pub fn place(
    ctx: &Context,
    vid: ViewportId,
    builder: ViewportBuilder,
    desired_pos: Pos2,
    desired_size: Vec2,
    work: [f32; 4],
) -> Placement {
    let (pos, size) = fit(desired_pos, desired_size, work);
    let pos = ctx
        .data(|d| d.get_temp::<PosMap>(manual_map_id()))
        .and_then(|m| m.get(&vid).copied())
        .map(|p| fit(p, size, work).0)
        .unwrap_or(pos);
    Placement {
        pos,
        size,
        builder: builder.with_position(pos).with_inner_size(size),
    }
}

pub struct Placement {
    pub pos: Pos2,
    pub size: Vec2,
    builder: ViewportBuilder,
}

impl Placement {
    pub fn builder(&self) -> ViewportBuilder {
        self.builder.clone()
    }

    /// 以预估尺寸同步已有视口（DPI 变化后把窗口拉回工作区）。
    pub fn sync(&self, ctx: &Context, vid: ViewportId, work: [f32; 4]) {
        self.sync_with_size(ctx, vid, self.size, work);
    }

    /// 以真实内容尺寸同步已有视口：一并发 `OuterPosition` + `InnerSize`，
    /// 内容高度收紧/封顶后位置仍贴在工作区内。
    pub fn sync_with_size(&self, ctx: &Context, vid: ViewportId, size: Vec2, work: [f32; 4]) {
        let (pos, size) = fit(self.pos, size, work);
        let pos = ctx
            .data(|d| d.get_temp::<PosMap>(manual_map_id()))
            .and_then(|m| m.get(&vid).copied())
            .map(|p| fit(p, size, work).0)
            .unwrap_or(pos);
        let mut map = ctx
            .data(|d| d.get_temp::<GeomMap>(geom_map_id()))
            .unwrap_or_default();
        let prev = map.get(&vid).copied();
        // 只对「上一帧已存在」的视口发命令：新视口由 builder 定位，
        // 提前发命令会让 send_viewport_cmd_to 隐式造出幽灵窗口。
        if crate::app::viewport_existed_last_frame(ctx, vid) {
            match prev {
                Some((p, s)) => {
                    // 手动拖动的位置也夹进工作区，避免把窗口拖到任务栏外被裁。
                    if (p - pos).length() > 0.5 {
                        crate::app::send_viewport_cmd_safe(
                            ctx,
                            vid,
                            ViewportCommand::OuterPosition(pos),
                        );
                    }
                    if (s - size).length() > 0.5 {
                        crate::app::send_viewport_cmd_safe(
                            ctx,
                            vid,
                            ViewportCommand::InnerSize(size),
                        );
                    }
                }
                // DPI/分辨率刚变化、几何记录已清空：对仍开着的视口强制下发重排。
                None => {
                    crate::app::send_viewport_cmd_safe(
                        ctx,
                        vid,
                        ViewportCommand::OuterPosition(pos),
                    );
                    crate::app::send_viewport_cmd_safe(ctx, vid, ViewportCommand::InnerSize(size));
                }
            }
        }
        // 首帧只由 builder 定位、不下发命令；此时也不能把夹取后的目标几何记入缓存，
        // 否则下一帧比对会认为「已经对齐」，实际窗口仍停在未夹取的初始位置。
        if crate::app::viewport_existed_last_frame(ctx, vid) {
            map.insert(vid, (pos, size));
            ctx.data_mut(|d| d.insert_temp(geom_map_id(), map));
        }
    }
}

/// 在无边框窗口的标题栏/空白区绑定 Win32 原生拖动，并记住拖后的位置。
/// 返回本帧是否处于拖动中。
pub fn drag_bar(ui: &egui::Ui, rect: Rect, id: egui::Id, vid: ViewportId) -> bool {
    // 按下即触发原生拖动，不依赖 Sense::drag 抢到交互权：
    // 对话框标题栏由 egui Window 绘制，会先消费标题栏上的拖动交互。
    let pressed = ui.ctx().input(|i| {
        i.pointer.primary_pressed()
            && i.pointer.press_origin().is_some_and(|p| rect.contains(p))
    });
    if pressed {
        ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
    }
    let drag = ui.interact(rect, id, egui::Sense::drag());
    if pressed
        || drag.drag_started()
        || drag.dragged()
        || drag.drag_stopped()
        || ui.ctx().input(|i| i.pointer.primary_down())
    {
        if let Some(outer) = ui.ctx().input(|i| i.viewport().outer_rect) {
            ctx_remember(ui.ctx(), vid, outer.left_top());
        }
    }
    drag.dragged()
}

fn ctx_remember(ctx: &Context, vid: ViewportId, pos: Pos2) {
    ctx.data_mut(|d| {
        let mut m = d.get_temp::<PosMap>(manual_map_id()).unwrap_or_default();
        m.insert(vid, pos);
        d.insert_temp(manual_map_id(), m);
        let mut g = d.get_temp::<GeomMap>(geom_map_id()).unwrap_or_default();
        if let Some((_, size)) = g.get(&vid).copied() {
            g.insert(vid, (pos, size));
            d.insert_temp(geom_map_id(), g);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_keeps_dialog_inside_150_percent_work_area() {
        // 1920×1080 @150% 排除 40px 任务栏后，逻辑工作区约 1280×693。
        let work = [0.0, 0.0, 1280.0, 693.0];
        let desired = center(Vec2::new(480.0, 560.0), work);
        let (pos, size) = fit(desired, Vec2::new(480.0, 560.0), work);
        assert_eq!(size, Vec2::new(480.0, 560.0));
        assert!(pos.y >= EDGE && pos.y + size.y <= work[3] - EDGE);
        assert!(pos.x >= EDGE && pos.x + size.x <= work[2] - EDGE);
    }

    #[test]
    fn fit_shifts_overflowing_popup_up_and_left() {
        let work = [0.0, 0.0, 1280.0, 693.0];
        let (pos, size) = fit(Pos2::new(1250.0, 650.0), Vec2::new(300.0, 400.0), work);
        assert_eq!(size, Vec2::new(300.0, 400.0));
        assert_eq!(pos.x, work[2] - size.x - EDGE);
        assert_eq!(pos.y, work[3] - size.y - EDGE);
    }

    #[test]
    fn fit_caps_oversized_content_and_handles_negative_monitor_origin() {
        let work = [-640.0, 0.0, 1280.0, 700.0];
        let (pos, size) = fit(Pos2::new(-500.0, 100.0), Vec2::new(1600.0, 1200.0), work);
        assert_eq!(size, Vec2::new(work[2] - EDGE * 2.0, work[3] - EDGE * 2.0));
        assert!(pos.x >= work[0] + EDGE && pos.x + size.x <= work[0] + work[2] - EDGE);
        assert!(pos.y >= EDGE && pos.y + size.y <= work[3] - EDGE);
    }

    #[test]
    fn note_reflow_clamps_position_without_changing_logical_size() {
        // 100% → 150% 后逻辑工作区缩到 1280×693；右下侧便签按原 413×333 夹回区内。
        let work = [0.0, 0.0, 1280.0, 693.0];
        let size = [413.0, 333.0];
        let pos = fit_note_pos_in_work([900.0, 500.0], size, work);
        assert_eq!(pos, [work[2] - size[0] - EDGE, work[3] - size[1] - EDGE]);
        // 工作区内的便签不被挪动。
        assert_eq!(fit_note_pos_in_work([100.0, 100.0], size, work), [100.0, 100.0]);
    }

    #[test]
    fn note_reflow_handles_negative_origin_monitor() {
        let work = [-640.0, 0.0, 1280.0, 700.0];
        let size = [413.0, 333.0];
        let pos = fit_note_pos_in_work([-300.0, 450.0], size, work);
        assert!(pos[0] >= work[0] + EDGE && pos[0] + size[0] <= work[0] + work[2] - EDGE);
        assert!(pos[1] >= EDGE && pos[1] + size[1] <= work[3] - EDGE);
    }

    #[test]
    fn note_reflow_clamps_right_bottom_overflow() {
        let size = [489.0, 349.0];
        // 100% 1920×1080 工作区 1920×1032：右下角应留 8px 留白。
        assert_eq!(
            fit_note_pos_in_work([1600.0, 850.0], size, [0.0, 0.0, 1920.0, 1032.0]),
            [1920.0 - size[0] - EDGE, 1032.0 - size[1] - EDGE]
        );
        // 分辨率缩到 1600×900（工作区 1600×864）：原边界坐标也须左移/上移。
        assert_eq!(
            fit_note_pos_in_work([1423.0, 675.0], size, [0.0, 0.0, 1600.0, 864.0]),
            [1600.0 - size[0] - EDGE, 864.0 - size[1] - EDGE]
        );
        // 窗口被系统临时重置到默认 (120,120) 时，存档旧坐标仍按工作区夹取。
        assert_eq!(
            fit_note_pos_in_work([1600.0, 850.0], size, [0.0, 0.0, 1600.0, 864.0]),
            [1600.0 - size[0] - EDGE, 864.0 - size[1] - EDGE]
        );
    }
}
