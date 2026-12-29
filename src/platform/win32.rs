//! Win32 原生能力（仅 Windows x64）：
//! - 单实例互斥量 + 命名事件唤醒已运行实例
//! - 定位桌面 `SHELLDLL_DefView`，把锁定态便签窗口 owner 挂到桌面层
//! - 扩展样式 / Z 序 / Topmost 同步，Win+D 之后的低频兜底恢复
//! - 开机自启（HKCU\...\Run）
//!
//! 所有 `unsafe extern "system"` 与裸句柄集中在本文件，且对外一律用 `isize` 表示 HWND/HANDLE。

#![allow(unsafe_op_in_unsafe_fn)]

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::ptr;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, ERROR_SUCCESS, HANDLE, HWND, LPARAM, POINT,
    RECT, WAIT_OBJECT_0,
};
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
};
use windows_sys::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows_sys::Win32::System::Ole::CF_UNICODETEXT;
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_SZ,
};
use windows_sys::Win32::System::Threading::{
    CreateEventW, CreateMutexW, OpenEventW, ResetEvent, SetEvent, WaitForSingleObject,
    EVENT_MODIFY_STATE,
};
use windows_sys::Win32::UI::Input::Ime::{
    ImmGetCompositionStringW, ImmGetContext, ImmNotifyIME, ImmReleaseContext, CPS_CANCEL,
    GCS_COMPSTR, NI_COMPOSITIONSTR,
};
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, GetDpiForSystem, MDT_EFFECTIVE_DPI};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetDoubleClickTime, VK_CONTROL, VK_LBUTTON, VK_V,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, FindWindowExW, FindWindowW, GetClientRect, GetCursorPos,
    GetForegroundWindow, GetShellWindow,
    GetSystemMetrics, GetWindowLongPtrW, GetWindowRect, GetWindowTextW, IsIconic,
    IsWindowVisible, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    GWL_EXSTYLE, GWL_STYLE, GWLP_HWNDPARENT, HWND_BOTTOM, HWND_NOTOPMOST, HWND_TOPMOST,
    SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
    SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER,
    SW_RESTORE,
    SW_SHOWNOACTIVATE, WS_BORDER, WS_CAPTION, WS_DLGFRAME, WS_MAXIMIZEBOX, WS_MINIMIZEBOX,
    WS_SYSMENU, WS_THICKFRAME, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
};

const MUTEX_NAME: &str = "Local\\SliPin_SingleInstance_Mutex";
const EVENT_NAME: &str = "Local\\SliPin_Wake_Event";
const NOTE_TITLE_PREFIX: &str = "SliPin::Note::";
const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const RUN_VALUE: &str = "SliPin";

// DWM 非客户区绘制策略：关掉后系统不再给无边框窗口补 1px 亮边。
const DWMWA_NCRENDERING_POLICY: u32 = 2;
const DWMNCRP_DISABLED: i32 = 1;

#[inline]
fn as_hwnd(h: isize) -> HWND {
    h as HWND
}

thread_local! {
    /// 已禁用 DWM 非客户区绘制的窗口。DWM 属性由窗口自己持有，winit 不会重置，
    /// 只需设一次；region 是否还在则每帧读回自检（见 strip_top_line），不再缓存尺寸。
    static BORDERLESS_DONE: std::cell::RefCell<std::collections::HashSet<isize>> =
        std::cell::RefCell::new(std::collections::HashSet::new());
    /// 上一帧左键是否按下，用于检测「按下沿」：编辑态窗外单击退出要用，
    /// 不能只看按下状态（按住不放会每帧触发）。
    static LBUTTON_WAS_DOWN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// 上一帧 V 键是否按下，用于检测 Ctrl+V 按下沿（IME 组合态会吞掉按键事件）。
    static VKEY_WAS_DOWN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// 彻底消除无装饰窗口顶部的 1px 系统亮线。
///
/// winit 的 frameless 是靠 `WM_NCCALCSIZE` 拦截实现，系统仍可能沿窗口顶边画一条
/// 亮线；清 WS_BORDER/WS_DLGFRAME 只解决一部分。这里两道兜底：
/// 1) 关掉 DWM 非客户区绘制（只设一次，随窗口生命周期）；
/// 2) 用 SetWindowRgn 把可见区域裁掉最上面 1px——顶部 30px 本就是透明工具条带，
///    不画任何内容，裁掉对布局与交互零影响。
///
/// 关键：**每次都读回当前 region 自检**，而不是靠缓存判断"要不要裁"。
/// 置顶/锁定切换会让 winit 异步改 Z 序/样式，DWM 随之重画非客户区并可能把
/// region 弄丢；只靠 thread_local 缓存或 `*_changed` 事件会漏掉这种时序。
/// 读回自检对「谁、在何时破坏了 region」都免疫：形状不对就重裁，对就零开销。
fn strip_top_line(h: HWND) {
    extern "system" {
        fn DwmSetWindowAttribute(
            hwnd: HWND,
            attribute: u32,
            value: *const std::ffi::c_void,
            size: u32,
        ) -> i32;
        fn CreateRectRgn(x1: i32, y1: i32, x2: i32, y2: i32) -> isize;
        fn SetWindowRgn(hwnd: HWND, region: isize, redraw: i32) -> i32;
        fn GetWindowRgn(hwnd: HWND, hrgn: isize) -> i32;
        fn GetRgnBox(hrgn: isize, lprc: *mut RECT) -> i32;
        fn DeleteObject(hobj: isize) -> i32;
    }
    unsafe {
        let key = h as isize;
        let fresh = BORDERLESS_DONE.with(|set| set.borrow_mut().insert(key));
        if fresh {
            let policy = DWMNCRP_DISABLED;
            DwmSetWindowAttribute(
                h,
                DWMWA_NCRENDERING_POLICY,
                &policy as *const _ as *const std::ffi::c_void,
                std::mem::size_of::<i32>() as u32,
            );
        }

        let mut cr: RECT = std::mem::zeroed();
        if GetClientRect(h, &mut cr) == 0 {
            return;
        }
        let (w, height) = (cr.right - cr.left, cr.bottom - cr.top);
        if w <= 0 || height <= 1 {
            return;
        }

        // 读回当前裁剪区，判断是否仍是期望的 (0,1,w,height)：
        //   COMPLEXREGION=3 / SIMPLEREGION=2 都可能 legitimate，NULLREGION=1/ERROR=0 视为丢失。
        // 用临时 region 接收 GetWindowRgn 的拷贝，读完即删（临时句柄归我们）。
        let probe = CreateRectRgn(0, 0, 0, 0);
        if probe != 0 {
            let kind = GetWindowRgn(h, probe);
            let mut rb: RECT = std::mem::zeroed();
            let got_box = GetRgnBox(probe, &mut rb);
            DeleteObject(probe);
            // 注意：region 由 CreateRectRgn(0,1,w,height) 建立，GetRgnBox 读回的
            // bottom 是坐标值 height、top 是 1，故「高度」= height-1。直接比对四个
            // 边界坐标最稳——曾误写成 (bottom-top)==height，导致每帧误判丢失而反复重裁。
            if kind >= 2
                && got_box != 0
                && rb.left == 0
                && rb.top == 1
                && rb.right == w
                && rb.bottom == height
            {
                // 裁剪区完好且与当前客户区一致：不动，避免每帧 SetWindowRgn 闪烁。
                return;
            }
        }

        let region = CreateRectRgn(0, 1, w, height);
        if region != 0 {
            // 成功后区域句柄归系统所有，窗口销毁时自动释放，不能再 DeleteObject。
            SetWindowRgn(h, region, 1);
        }
    }
}

/// 幂等地清掉系统标题栏/边框样式位。
///
/// eframe 0.38 的 immediate viewport 子视口上 `with_decorations(false)` 未完全生效，
/// 窗口可能带系统标题栏；置顶/锁定切换经 winit 改 Z 序时还可能把这些位重新加回。
/// 只在真的带着这些位时才改并发 SWP_FRAMECHANGED，幂等且不会周期闪烁。
unsafe fn ensure_borderless(h: HWND) {
    let style = GetWindowLongPtrW(h, GWL_STYLE) as u32;
    let strip = WS_CAPTION
        | WS_SYSMENU
        | WS_THICKFRAME
        | WS_MINIMIZEBOX
        | WS_MAXIMIZEBOX
        | WS_BORDER
        | WS_DLGFRAME;
    if style & strip != 0 {
        SetWindowLongPtrW(h, GWL_STYLE, (style & !strip) as isize);
        SetWindowPos(
            h,
            ptr::null_mut(),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
    }
}

/// 每帧自愈顶部黑线：清样式位 + 读回裁剪区自检补裁。
///
/// 放在便签渲染路径每帧调用，而非只靠 400ms 的 sync_window 守护——后者太慢，
/// 且 winit 异步应用 WindowLevel 的时序会让"检测状态变化"漏判。黑线有两个来源：
/// 1) 样式位（WS_BORDER/WS_DLGFRAME）被 winit 重新加回 → ensure_borderless；
/// 2) DWM 重画非客户区 / region 丢失 → strip_top_line 读回自检补裁。
/// 两者都幂等，region 完好时零开销，不会闪烁。
pub fn heal_top_line(hwnd: isize) {
    if hwnd == 0 {
        return;
    }
    let h = as_hwnd(hwnd);
    unsafe {
        ensure_borderless(h);
        strip_top_line(h);
    }
}

#[inline]
fn as_handle(h: isize) -> HANDLE {
    h as HANDLE
}

/// UTF-8 转 Windows 宽字符（末尾补 NUL）。
pub fn wide(s: &str) -> Vec<u16> {
    OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

/// 用系统默认浏览器打开 URL。
///
/// 不能走 `egui::Context::open_url`：eframe 0.38 的原生（winit/glow）后端
/// 根本不消费 `OutputCommand::OpenUrl`，只有 web 后端处理它——表现为链接
/// 渲染/命中都正常，点击却「毫无反应」。这里直接用 ShellExecuteW 兜底。
/// 返回值 > 32 视为成功（ShellExecute 的约定）。
pub fn open_url(url: &str) -> bool {
    extern "system" {
        fn ShellExecuteW(
            hwnd: HWND,
            lp_operation: *const u16,
            lp_file: *const u16,
            lp_parameters: *const u16,
            lp_directory: *const u16,
            n_show_cmd: i32,
        ) -> isize;
    }
    const SW_SHOWNORMAL: i32 = 1;
    let operation = wide("open");
    let file = wide(url);
    let ret = unsafe {
        ShellExecuteW(
            ptr::null_mut(),
            operation.as_ptr(),
            file.as_ptr(),
            ptr::null(),
            ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    ret > 32
}

// ---------------------------------------------------------------- 屏幕与坐标

/// 所有显示器合起来的虚拟屏幕矩形 `[x, y, w, h]`（物理像素，支持负坐标副屏）。
/// 系统原生像素/逻辑点比例（主屏 DPI；仅作回退值）。
pub fn native_pixels_per_point() -> f32 {
    unsafe { (GetDpiForSystem() as f32 / 96.0).max(1.0) }
}

/// 物理屏幕点 `(px, py)` 所在显示器的有效缩放（96 DPI = 1.0）。
/// 混合 DPI 多屏下必须按点查询，GetDpiForSystem 只反映主屏。
pub fn dpi_scale_at(px: f32, py: f32) -> f32 {
    unsafe {
        let pt = POINT {
            x: px.round() as i32,
            y: py.round() as i32,
        };
        let monitor = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let mut dx = 0u32;
        let mut dy = 0u32;
        if !monitor.is_null()
            && GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) == 0
            && dx > 0
        {
            return (dx as f32 / 96.0).max(1.0);
        }
    }
    native_pixels_per_point()
}

pub fn virtual_screen() -> [f32; 4] {
    unsafe {
        [
            GetSystemMetrics(SM_XVIRTUALSCREEN) as f32,
            GetSystemMetrics(SM_YVIRTUALSCREEN) as f32,
            (GetSystemMetrics(SM_CXVIRTUALSCREEN) as f32).max(800.0),
            (GetSystemMetrics(SM_CYVIRTUALSCREEN) as f32).max(600.0),
        ]
    }
}

/// 虚拟屏幕矩形 `[x, y, w, h]`（egui 逻辑点，以虚拟屏原点所在显示器 DPI 为基准）。
/// 用于便签/视口定位与贴靠；与 GetWindowRect 比对时仍须用物理像素版 `virtual_screen()`。
pub fn virtual_screen_logical() -> [f32; 4] {
    let [x, y, w, h] = virtual_screen();
    let scale = dpi_scale_at(x, y);
    [x / scale, y / scale, w / scale, h / scale]
}

/// 指定物理点所在显示器的工作区 `[x, y, w, h]`（物理像素，已排除任务栏）及该显示器 DPI 缩放。
/// 弹窗/菜单必须按工作区而非整个虚拟屏夹取，否则底部会被任务栏和屏幕边缘裁掉。
pub fn work_area_at(px: f32, py: f32) -> ([f32; 4], f32) {
    unsafe {
        let pt = POINT {
            x: px.round() as i32,
            y: py.round() as i32,
        };
        let monitor = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        let mut dx = 0u32;
        let mut dy = 0u32;
        if !monitor.is_null()
            && GetMonitorInfoW(monitor, &mut info) != 0
            && GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) == 0
            && dx > 0
        {
            let scale = (dx as f32 / 96.0).max(1.0);
            let r = info.rcWork;
            return (
                [
                    r.left as f32,
                    r.top as f32,
                    (r.right - r.left).max(1) as f32,
                    (r.bottom - r.top).max(1) as f32,
                ],
                scale,
            );
        }
    }
    let [x, y, w, h] = virtual_screen();
    ([x, y, w, h], dpi_scale_at(px, py))
}

/// 左键「刚按下」沿：本帧按下且上帧未按下。编辑态靠它判断"窗外单击退出"，
/// 按住不放不会重复触发。immediate viewport 收不到发生在别的窗口的点击，
/// 只能从这里全局轮询。
pub fn left_click_edge() -> bool {
    let down = primary_button_down();
    LBUTTON_WAS_DOWN.with(|prev| {
        let edge = down && !prev.get();
        prev.set(down);
        edge
    })
}

/// 系统双击的时间阈值（毫秒，通常 500ms）。用于便签外双击确认重命名。
pub fn double_click_time_ms() -> u64 {
    (unsafe { GetDoubleClickTime() } as u64).clamp(150, 2000)
}

/// 系统双击位移容差（物理像素，来自 `SM_CXDOUBLECLK / SM_CYDOUBLECLK`）。
pub fn double_click_dist() -> [f32; 2] {
    const SM_CXDOUBLECLK: i32 = 36;
    const SM_CYDOUBLECLK: i32 = 37;
    [
        unsafe { GetSystemMetrics(SM_CXDOUBLECLK) }.max(1) as f32,
        unsafe { GetSystemMetrics(SM_CYDOUBLECLK) }.max(1) as f32,
    ]
}

/// Ctrl+V 中 V 键的「刚按下」沿（硬件轮询）。
/// IME 拼音组合态会把 Ctrl+V 吞掉、不送进 egui 事件队列，所以不能靠
/// `i.key_pressed(Key::V)` 判断；硬件状态始终准确。
pub fn ctrl_v_edge() -> bool {
    let ctrl = unsafe { GetAsyncKeyState(VK_CONTROL as i32) as u16 & 0x8000 != 0 };
    let v = unsafe { GetAsyncKeyState(VK_V as i32) as u16 & 0x8000 != 0 };
    VKEY_WAS_DOWN.with(|prev| {
        let edge = ctrl && v && !prev.get();
        prev.set(v);
        edge
    })
}

/// 指定窗口是否处于输入法组合态（拼音预编辑串非空）。
pub fn is_ime_composing(hwnd: isize) -> bool {
    if hwnd == 0 {
        return false;
    }
    unsafe {
        let himc = ImmGetContext(as_hwnd(hwnd));
        if himc.is_null() {
            return false;
        }
        let len = ImmGetCompositionStringW(himc, GCS_COMPSTR, ptr::null_mut(), 0);
        ImmReleaseContext(as_hwnd(hwnd), himc);
        len > 0
    }
}

/// 指定窗口是否是当前前台窗口（避免多便签同时响应硬件快捷键）。
pub fn is_foreground(hwnd: isize) -> bool {
    hwnd != 0 && unsafe { GetForegroundWindow() == as_hwnd(hwnd) }
}

/// 当前物理左键是否按下（硬件轮询，不消费边沿、不依赖 egui 视口输入）。
/// 供 immediate viewport 里的控件做可靠的「按下边沿」门闩——那些视口的
/// widget clicked() / pointer 事件每帧重建后不可靠，硬件状态则始终准确。
pub fn primary_button_down() -> bool {
    unsafe { GetAsyncKeyState(VK_LBUTTON as i32) as u16 & 0x8000 != 0 }
}

/// 光标是否落在指定窗口矩形内（窗口无效/不可见时返回 false）。
pub fn cursor_in_window(hwnd: isize) -> bool {
    cursor_in_window_at(hwnd, cursor_pos())
}

/// 指定物理坐标是否落在窗口矩形内（供窗口外双击事件按发生位置判定）。
pub fn cursor_in_window_at(hwnd: isize, pos: [f32; 2]) -> bool {
    if hwnd == 0 {
        return false;
    }
    unsafe {
        let mut r: RECT = std::mem::zeroed();
        if GetWindowRect(as_hwnd(hwnd), &mut r) == 0 || IsWindowVisible(as_hwnd(hwnd)) == 0 {
            return false;
        }
        pos[0] >= r.left as f32
            && pos[0] <= r.right as f32
            && pos[1] >= r.top as f32
            && pos[1] <= r.bottom as f32
    }
}

unsafe extern "system" fn enum_popup_proc(hwnd: HWND, lparam: LPARAM) -> i32 {
    let state = &mut *(lparam as *mut (bool, bool, [f32; 2]));
    if IsWindowVisible(hwnd) == 0 {
        return 1;
    }
    let mut buf = [0u16; 256];
    let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
    if n > 0 {
        let title = String::from_utf16_lossy(&buf[..n as usize]);
        // 弹出菜单视口无标题栏，标题仅用于此处识别；中英两态都匹配，避免切语言后
        // 「点菜单外不消失」失效。
        if matches!(title.as_str(), "菜单" | "设置菜单" | "语言" | "Menu" | "Settings Menu" | "Language" | "SliPin::Submenu") {
            let mut r: RECT = std::mem::zeroed();
            if GetWindowRect(hwnd, &mut r) != 0 {
                state.0 = true; // 菜单窗口已映射
                let [x, y] = state.2;
                if x >= r.left as f32
                    && x <= r.right as f32
                    && y >= r.top as f32
                    && y <= r.bottom as f32
                {
                    state.1 = true;
                }
            }
        }
    }
    1
}

/// 弹出菜单窗口状态：`(是否有已映射的菜单窗口, 光标是否落在菜单窗口内)`。
/// immediate viewport 收不到发生在别的窗口的点击，click-outside 只能全局轮询。
/// 无菜单窗口时第二项为 false，不能把它当作"在菜单内"，否则会挡住编辑态点窗外退出。
pub fn popup_state() -> (bool, bool) {
    let [x, y] = cursor_pos();
    let mut state = (false, false, [x, y]);
    unsafe {
        EnumWindows(Some(enum_popup_proc), &mut state as *mut _ as LPARAM);
    }
    (state.0, state.1)
}

/// 当前鼠标的屏幕坐标（物理像素，与 GetWindowRect 同坐标系）。
pub fn cursor_pos() -> [f32; 2] {
    unsafe {
        let mut p: windows_sys::Win32::Foundation::POINT = std::mem::zeroed();
        if GetCursorPos(&mut p) == 0 {
            let [x, y, _, _] = virtual_screen();
            return [x + 200.0, y + 200.0];
        }
        [p.x as f32, p.y as f32]
    }
}

/// 当前鼠标的屏幕坐标（egui 逻辑点）。右键菜单等独立视口用它定位。
pub fn cursor_pos_logical() -> [f32; 2] {
    let [x, y] = cursor_pos();
    let scale = dpi_scale_at(x, y);
    [x / scale, y / scale]
}

/// 取消指定窗口上正在进行的输入法组合（拼音预编辑串）。
/// 中文输入法处于组合态时会吞掉 Ctrl+V 等快捷键，粘贴前先取消组合。
pub fn cancel_ime_composition(hwnd: isize) {
    if hwnd == 0 {
        return;
    }
    unsafe {
        let himc = ImmGetContext(as_hwnd(hwnd));
        if !himc.is_null() {
            ImmNotifyIME(himc, NI_COMPOSITIONSTR, CPS_CANCEL, 0);
            ImmReleaseContext(as_hwnd(hwnd), himc);
        }
    }
}

/// 读取系统剪贴板中的 Unicode 文本（UTF-16LE → String）。
/// 供右键菜单「粘贴」跨视口投递 `Event::Paste` 使用。
pub fn clipboard_text() -> Option<String> {
    unsafe {
        if OpenClipboard(ptr::null_mut()) == 0 {
            return None;
        }
        let result = (|| {
            if IsClipboardFormatAvailable(CF_UNICODETEXT as u32) == 0 {
                return None;
            }
            let h = GetClipboardData(CF_UNICODETEXT as u32);
            if h.is_null() {
                return None;
            }
            let ptr = GlobalLock(h);
            if ptr.is_null() {
                return None;
            }
            let units = GlobalSize(h) / 2;
            let slice = std::slice::from_raw_parts(ptr as *const u16, units);
            let end = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
            let text = String::from_utf16_lossy(&slice[..end]);
            GlobalUnlock(h);
            Some(text)
        })();
        CloseClipboard();
        result
    }
}

/// 便签左上角坐标是否还落在用户看得见的范围内。
///
/// 曾出现过存档把 `pos.y` 记成 -581 的情况：启动时按该坐标摆放窗口，
/// 整张便签跑到屏幕上方，用户以为「窗口出现不了」。这里用于三层防护：
/// 启动清洗、每帧回写过滤、运行期守护拉回。
pub fn sane_pos(pos: [f32; 2], size: [f32; 2]) -> bool {
    let [x, y, w, h] = virtual_screen_logical();
    pos[0] >= x - 60.0
        && pos[0] <= x + w - 60.0
        && pos[1] >= y - 60.0
        && pos[1] <= y + h - 60.0
        && pos[0] + size[0] > x + 20.0
        && pos[1] + size[1] > y + 20.0
}

/// 位置已损坏时给一个可见的默认坐标（相对虚拟屏左上角，按序号错开避免重叠）。
pub fn safe_pos(index: usize) -> [f32; 2] {
    let [x, y, _, _] = virtual_screen_logical();
    let off = (index as f32 % 6.0) * 26.0;
    [x + 120.0 + off, y + 120.0 + off]
}

/// 原生窗口左上角的物理像素坐标（与 `GetWindowRect` 同坐标系）。
pub fn window_origin_physical(hwnd: isize) -> Option<[f32; 2]> {
    if hwnd == 0 {
        return None;
    }
    unsafe {
        let mut r: RECT = std::mem::zeroed();
        if GetWindowRect(as_hwnd(hwnd), &mut r) == 0 {
            return None;
        }
        Some([r.left as f32, r.top as f32])
    }
}

/// 窗口当前矩形是否完全落在虚拟屏幕之外（用户完全看不到）。
pub fn offscreen(hwnd: isize) -> bool {
    if hwnd == 0 {
        return false;
    }
    unsafe {
        let mut r: RECT = std::mem::zeroed();
        if GetWindowRect(as_hwnd(hwnd), &mut r) == 0 {
            return false;
        }
        let [x, y, w, h] = virtual_screen();
        (r.right as f32) < x + 20.0
            || (r.left as f32) > x + w - 20.0
            || (r.bottom as f32) < y + 20.0
            || (r.top as f32) > y + h - 20.0
    }
}

// ---------------------------------------------------------------- 单实例

pub struct SingleInstance {
    pub already_running: bool,
    /// 命名事件句柄，主实例在 logic 里轮询；重复启动的实例 SetEvent 唤醒它。
    pub wake_event: isize,
}

/// 创建/打开互斥量；`already_running=true` 表示已有实例在跑。
/// 互斥量句柄故意不 CloseHandle：进程存活期间保持，退出由系统回收。
pub fn init_single_instance() -> SingleInstance {
    unsafe {
        let mutex_name = wide(MUTEX_NAME);
        let _mutex = CreateMutexW(ptr::null(), 0, mutex_name.as_ptr());
        let already_running = GetLastError() == ERROR_ALREADY_EXISTS;

        let event_name = wide(EVENT_NAME);
        let wake_event = CreateEventW(ptr::null(), 1, 0, event_name.as_ptr()) as isize;

        SingleInstance {
            already_running,
            wake_event,
        }
    }
}

/// 重复启动时调用：置位命名事件，并把已运行的便签窗口前置。
pub fn wake_existing() {
    unsafe {
        let name = wide(EVENT_NAME);
        let h = OpenEventW(EVENT_MODIFY_STATE, 0, name.as_ptr());
        if !h.is_null() {
            SetEvent(h);
            CloseHandle(h);
        }
        if let Some(hwnd) = find_visible_note_window() {
            ShowWindow(as_hwnd(hwnd), SW_RESTORE);
            SetForegroundWindow(as_hwnd(hwnd));
        }
    }
}

/// 非阻塞检查唤醒事件；命中后复位并返回 true。
pub fn poll_wake_event(handle: isize) -> bool {
    if handle == 0 {
        return false;
    }
    unsafe {
        if WaitForSingleObject(as_handle(handle), 0) == WAIT_OBJECT_0 {
            ResetEvent(as_handle(handle));
            true
        } else {
            false
        }
    }
}

// ---------------------------------------------------------------- 窗口查找

unsafe extern "system" fn enum_defview_proc(hwnd: HWND, lparam: LPARAM) -> i32 {
    let out = &mut *(lparam as *mut HWND);
    let cls = wide("SHELLDLL_DefView");
    let d = FindWindowExW(hwnd, ptr::null_mut(), cls.as_ptr(), ptr::null());
    if !d.is_null() {
        *out = d;
        return 0; // 找到即停止枚举
    }
    1
}

/// 定位桌面图标层 `SHELLDLL_DefView`（Win+D 免疫的关键 owner）。
/// 优先 Progman，其次遍历所有 WorkerW；都失败时退回 shell 桌面窗口。
pub fn find_defview() -> isize {
    unsafe {
        let cls = wide("Progman");
        let progman = FindWindowW(cls.as_ptr(), ptr::null());
        if !progman.is_null() {
            let defview_cls = wide("SHELLDLL_DefView");
            let d = FindWindowExW(
                progman,
                ptr::null_mut(),
                defview_cls.as_ptr(),
                ptr::null(),
            );
            if !d.is_null() {
                return d as isize;
            }
        }

        let mut found: HWND = ptr::null_mut();
        EnumWindows(Some(enum_defview_proc), &mut found as *mut _ as LPARAM);
        if !found.is_null() {
            return found as isize;
        }

        GetShellWindow() as isize
    }
}

/// 按窗口标题反查 HWND（eframe 多视口的标题由 ViewportBuilder 设置）。
pub fn find_window(title: &str) -> isize {
    let t = wide(title);
    unsafe { FindWindowW(ptr::null(), t.as_ptr()) as isize }
}

unsafe extern "system" fn enum_note_proc(hwnd: HWND, lparam: LPARAM) -> i32 {
    let out = &mut *(lparam as *mut HWND);
    let mut buf = [0u16; 256];
    let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
    if n > 0 {
        let title = String::from_utf16_lossy(&buf[..n as usize]);
        if title.starts_with(NOTE_TITLE_PREFIX) && IsWindowVisible(hwnd) != 0 {
            *out = hwnd;
            return 0;
        }
    }
    1
}

fn find_visible_note_window() -> Option<isize> {
    unsafe {
        let mut found: HWND = ptr::null_mut();
        EnumWindows(Some(enum_note_proc), &mut found as *mut _ as LPARAM);
        if found.is_null() {
            None
        } else {
            Some(found as isize)
        }
    }
}

// ---------------------------------------------------------------- 桌面锁定

/// 该便签是否应以「工具窗口」样式呈现（工具窗口不进任务栏 / Alt+Tab）。
///
/// 规则：只有「既未置顶、也未锁定桌面」的便签才占任务栏按钮。因此只要还存在
/// 这种便签，任务栏就有软件图标；当所有便签都置顶或锁定时，无一占任务栏，
/// 图标自动消失，程序只剩常驻的托盘图标可供恢复。
pub(crate) fn is_toolwindow(locked: bool, topmost: bool) -> bool {
    locked || topmost
}

/// 读取窗口原生左上角坐标（用于双击 Alt 提起前的原位置快照）。
pub fn outer_pos(hwnd: isize) -> Option<[f32; 2]> {
    if hwnd == 0 {
        return None;
    }
    let mut r = windows_sys::Win32::Foundation::RECT::default();
    let ok = unsafe { GetWindowRect(as_hwnd(hwnd), &mut r) != 0 };
    if ok && r.right > r.left && r.bottom > r.top {
        Some([r.left as f32, r.top as f32])
    } else {
        None
    }
}

/// 直接把窗口摆回指定坐标（不改 Z 序、不激活、不动 owner）。
pub fn set_outer_pos(hwnd: isize, pos: [f32; 2]) {
    if hwnd == 0 {
        return;
    }
    unsafe {
        SetWindowPos(
            as_hwnd(hwnd),
            ptr::null_mut(),
            pos[0].round() as i32,
            pos[1].round() as i32,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
        );
    }
}

/// 幂等同步一个便签窗口的原生状态。
///
/// 根因免疫：锁定态把 owner 设为桌面 DefView，Win+D 的 ShowDesktop 只处理普通
/// 顶层应用窗口，桌面 owner 窗口不进入该列表；锁定态 Z 序贴底（非 TOPMOST），
/// 因此普通窗口可以正常盖住它。
///
/// 任务栏联动：置顶与锁定都会走 WS_EX_TOOLWINDOW 摘除任务栏按钮（见
/// is_toolwindow），于是「全部置顶/锁定」时任务栏图标自动收起到托盘。
///
/// `peek_raised`：双击 Alt 的临时提起态，仅改 Z 序、不写回 locked/topmost 存档。
/// 提起时锁定便签临时 TOPMOST，退出时显式压回 HWND_BOTTOM（仅撤 TOPMOST 不够）。
///
/// 兜底：仅当锁定态窗口确实被隐藏/最小化时才静默恢复（SW_SHOWNOACTIVATE，
/// 不激活、不抢焦点），正常状态下不做任何 SetWindowPos，避免屏幕频闪。
pub fn sync_window(hwnd: isize, defview: isize, locked: bool, topmost: bool, peek_raised: bool) {
    if hwnd == 0 {
        return;
    }
    let h = as_hwnd(hwnd);
    unsafe {
        // 0) 去标题栏兜底 + 顶部裁剪自检（与每帧 heal_top_line 同源，幂等）。
        ensure_borderless(h);
        strip_top_line(h);

        // 1) owner
        let want_owner = if locked { defview } else { 0 };
        let owner = GetWindowLongPtrW(h, GWLP_HWNDPARENT) as isize;
        let owner_changed = owner != want_owner;
        if owner_changed {
            SetWindowLongPtrW(h, GWLP_HWNDPARENT, want_owner);
        }

        // 2) 扩展样式：置顶或锁定 → 工具窗口（不占任务栏）/ 否则普通窗口。
        let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
        let want_ex = if is_toolwindow(locked, topmost) {
            ex | WS_EX_TOOLWINDOW
        } else {
            ex & !WS_EX_TOOLWINDOW
        };
        let ex_changed = want_ex != ex;
        if ex_changed {
            SetWindowLongPtrW(h, GWL_EXSTYLE, want_ex as isize);
            // 通知窗口管理器重算窗口样式：让 shell 立刻摘除/恢复任务栏按钮。
            // 只在样式真正变化时调用，不会造成周期性重绘或屏幕频闪。
            SetWindowPos(
                h,
                ptr::null_mut(),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }

        // 3) 置顶开关（锁定优先，不置顶；双击 Alt 的临时提起态例外）
        // owner 切换时 Windows 会重插 Z 序，必须一并重排，否则「取消钉→重新钉」
        // 会让便签留在普通窗口上层，视觉上像是没解除置顶。
        let is_top = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST != 0;
        let want_top = (topmost && !locked) || (peek_raised && locked);
        if is_top != want_top || owner_changed {
            let target = if want_top {
                HWND_TOPMOST
            } else if locked {
                HWND_BOTTOM
            } else {
                HWND_NOTOPMOST
            };
            let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
            if want_top && !is_top {
                // 桌面底层（HWND_BOTTOM + DefView owner）的窗口直接给 HWND_TOPMOST
                // 会被 Windows 静默忽略（返回 1 但 Z 序与 WS_EX_TOPMOST 都不变）；
                // 先脱离底层带，再置顶才稳定生效。
                SetWindowPos(h, HWND_NOTOPMOST, 0, 0, 0, 0, flags);
            }
            SetWindowPos(h, target, 0, 0, 0, 0, flags);
        }

        // 4) 仅在异常被隐藏时恢复，并重新贴回桌面底层（提起态不压底）
        if locked && !peek_raised && (IsIconic(h) != 0 || IsWindowVisible(h) == 0) {
            ShowWindow(h, SW_SHOWNOACTIVATE);
            SetWindowPos(
                h,
                HWND_BOTTOM,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }

        // 5) 置顶/锁定切换会经 SWP_FRAMECHANGED 让 DWM 重画非客户区，可能把
        //    region 弄丢而露出顶部 1px 系统线（黑线）。上面所有 SetWindowPos
        //    做完后再自检一次，读回 region 不合法就补裁；完好则零开销。
        //    真正的"每帧自愈"在 note_view 渲染路径里调用 heal_top_line。
        strip_top_line(h);
    }
}

/// 把窗口前置（单实例唤醒 / 显示全部时用）。
pub fn bring_to_front(hwnd: isize) {
    if hwnd == 0 {
        return;
    }
    unsafe {
        let h = as_hwnd(hwnd);
        ShowWindow(h, SW_RESTORE);
        SetForegroundWindow(h);
    }
}

// ---------------------------------------------------------------- 开机自启

fn open_run_key(access: u32) -> Option<HKEY> {
    unsafe {
        let sub = wide(RUN_KEY);
        let mut hkey: HKEY = ptr::null_mut();
        let r = RegOpenKeyExW(HKEY_CURRENT_USER, sub.as_ptr(), 0, access, &mut hkey);
        if r == ERROR_SUCCESS {
            Some(hkey)
        } else {
            None
        }
    }
}

/// 写入 / 删除 HKCU Run 项，值 = 带引号的 exe 绝对路径。
pub fn set_autostart(enable: bool) -> bool {
    let Some(hkey) = open_run_key(KEY_SET_VALUE | KEY_READ) else {
        return false;
    };
    let name = wide(RUN_VALUE);
    let ok = unsafe {
        if enable {
            let exe = std::env::current_exe()
                .map(|p| format!("\"{}\"", p.display()))
                .unwrap_or_default();
            let data = wide(&exe);
            let bytes = (data.len() * 2) as u32;
            RegSetValueExW(
                hkey,
                name.as_ptr(),
                0,
                REG_SZ,
                data.as_ptr() as *const u8,
                bytes,
            ) == ERROR_SUCCESS
        } else {
            RegDeleteValueW(hkey, name.as_ptr()) == ERROR_SUCCESS
        }
    };
    unsafe {
        RegCloseKey(hkey);
    }
    ok
}

/// 读取自启状态（只判断 Run 值是否存在）。
pub fn autostart_enabled() -> bool {
    let Some(hkey) = open_run_key(KEY_READ) else {
        return false;
    };
    let name = wide(RUN_VALUE);
    let mut size: u32 = 0;
    let r = unsafe {
        RegQueryValueExW(
            hkey,
            name.as_ptr(),
            ptr::null(),
            ptr::null_mut(),
            ptr::null_mut(),
            &mut size,
        )
    };
    unsafe {
        RegCloseKey(hkey);
    }
    r == ERROR_SUCCESS
}

/// 注册全局热键 Ctrl+Alt+N（新建便签）与 Ctrl+Shift+S（显示全部便签）。
/// 两者共用同一个隐藏消息窗口与消息泵，分别置位命名事件，供 `poll_hotkey_new` 使用。
/// 返回 (新建事件, 显示全部事件)。
pub fn install_hotkeys() -> (isize, isize) {
    extern "system" {
        fn RegisterHotKey(hwnd: isize, id: i32, fs_modifiers: u32, vk: u32) -> i32;
        fn CreateWindowExW(
            ex_style: u32, class_name: *const u16, window_name: *const u16,
            style: u32, x: i32, y: i32, w: i32, h: i32,
            parent: isize, menu: isize, instance: isize, param: *const std::ffi::c_void,
        ) -> isize;
        fn GetMessageW(msg: *mut Msg, hwnd: isize, min: u32, max: u32) -> i32;
        fn TranslateMessage(msg: *const Msg) -> i32;
        fn DispatchMessageW(msg: *const Msg) -> isize;
        fn DefWindowProcW(hwnd: isize, msg: u32, wparam: isize, lparam: isize) -> isize;
        fn RegisterClassW(wc: *const WndClass) -> u16;
        fn GetModuleHandleW(lp_module_name: *const u16) -> isize;
    }
    #[repr(C)]
    struct Msg { hwnd: isize, message: u32, wparam: isize, lparam: isize, time: u32, pt_x: i32, pt_y: i32 }
    #[repr(C)]
    struct WndClass {
        style: u32, lpfn_wnd_proc: usize, cb_cls_extra: i32, cb_wnd_extra: i32,
        h_instance: isize, h_icon: isize, h_cursor: isize, hbr_background: isize,
        lpsz_menu_name: *const u16, lpsz_class_name: *const u16,
    }
    const MOD_ALT: u32 = 0x0001;
    const MOD_CONTROL: u32 = 0x0002;
    const MOD_SHIFT: u32 = 0x0004;
    const WM_HOTKEY: u32 = 0x0312;

    let new_event = unsafe {
        CreateEventW(ptr::null(), 1, 0, wide("Local\\SliPin_NewNote_Event").as_ptr())
    } as isize;
    let show_event = unsafe {
        CreateEventW(ptr::null(), 1, 0, wide("Local\\SliPin_ShowAll_Event").as_ptr())
    } as isize;
    if new_event == 0 || show_event == 0 { return (0, 0); }

    std::thread::spawn(move || {
        unsafe extern "system" fn wnd_proc(hwnd: isize, msg: u32, wparam: isize, lparam: isize) -> isize {
            if msg == WM_HOTKEY {
                // 按热键 id 分发到对应命名事件
                let name = match wparam {
                    1 => wide("Local\\SliPin_NewNote_Event"),
                    2 => wide("Local\\SliPin_ShowAll_Event"),
                    _ => return 0,
                };
                let ev = OpenEventW(EVENT_MODIFY_STATE, 0, name.as_ptr());
                if !ev.is_null() {
                    SetEvent(ev);
                    CloseHandle(ev);
                }
                return 0;
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        unsafe {
            let cls = wide("SliPinHotkeyHost");
            let instance = GetModuleHandleW(ptr::null());
            let wc = WndClass {
                style: 0, lpfn_wnd_proc: wnd_proc as *const () as usize, cb_cls_extra: 0, cb_wnd_extra: 0,
                h_instance: instance, h_icon: 0, h_cursor: 0, hbr_background: 0,
                lpsz_class_name: cls.as_ptr(), lpsz_menu_name: ptr::null(),
            };
            RegisterClassW(&wc);
            let hwnd = CreateWindowExW(0, cls.as_ptr(), ptr::null(), 0, 0, 0, 0, 0, 0, 0, 0, ptr::null());
            if hwnd != 0 {
                RegisterHotKey(hwnd, 1, MOD_ALT | MOD_CONTROL, 'N' as u32);
                RegisterHotKey(hwnd, 2, MOD_CONTROL | MOD_SHIFT, 'S' as u32);
                let mut msg = Msg { hwnd: 0, message: 0, wparam: 0, lparam: 0, time: 0, pt_x: 0, pt_y: 0 };
                while GetMessageW(&mut msg, 0, 0, 0) > 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        }
    });
    (new_event, show_event)
}

/// 检查全局热键/手势事件是否被置位（并复位事件）。
pub fn poll_hotkey_new(event: isize) -> bool {
    if event == 0 { return false; }
    let r = unsafe { WaitForSingleObject(event as HANDLE, 0) };
    if r == WAIT_OBJECT_0 {
        unsafe { ResetEvent(event as HANDLE); }
        true
    } else {
        false
    }
}

/// 注册全局热键 Ctrl+Alt+1..5（打开对应便签场景）。
/// 与新建热键同一套机制：独立隐藏窗口线程 + 命名事件，主线程用 poll 轮询。
/// 返回 MAX_SCENE_GROUPS 个事件句柄，下标 0..5 对应场景 1..5。
pub fn install_scene_hotkeys() -> [isize; crate::scene::MAX_SCENE_GROUPS] {
    let mut events = [0isize; crate::scene::MAX_SCENE_GROUPS];
    for i in 0..crate::scene::MAX_SCENE_GROUPS {
        let name = wide(&format!("Local\\SliPin_Scene_{}_Event", i + 1));
        let ev = unsafe { CreateEventW(ptr::null(), 1, 0, name.as_ptr()) } as isize;
        if ev != 0 {
            events[i] = ev;
        }
    }

    std::thread::spawn(move || {
        extern "system" {
            fn RegisterHotKey(hwnd: isize, id: i32, fs_modifiers: u32, vk: u32) -> i32;
            fn CreateWindowExW(
                ex_style: u32, class_name: *const u16, window_name: *const u16,
                style: u32, x: i32, y: i32, w: i32, h: i32,
                parent: isize, menu: isize, instance: isize, param: *const std::ffi::c_void,
            ) -> isize;
            fn GetMessageW(msg: *mut Msg, hwnd: isize, min: u32, max: u32) -> i32;
            fn TranslateMessage(msg: *const Msg) -> i32;
            fn DispatchMessageW(msg: *const Msg) -> isize;
            fn DefWindowProcW(hwnd: isize, msg: u32, wparam: isize, lparam: isize) -> isize;
            fn RegisterClassW(wc: *const WndClass) -> u16;
            fn GetModuleHandleW(lp_module_name: *const u16) -> isize;
        }
        #[repr(C)]
        struct Msg { hwnd: isize, message: u32, wparam: isize, lparam: isize, time: u32, pt_x: i32, pt_y: i32 }
        #[repr(C)]
        struct WndClass {
            style: u32, lpfn_wnd_proc: usize, cb_cls_extra: i32, cb_wnd_extra: i32,
            h_instance: isize, h_icon: isize, h_cursor: isize, hbr_background: isize,
            lpsz_menu_name: *const u16, lpsz_class_name: *const u16,
        }
        const MOD_ALT: u32 = 0x0001;
        const MOD_CONTROL: u32 = 0x0002;
        const WM_HOTKEY: u32 = 0x0312;

        unsafe extern "system" fn wnd_proc(hwnd: isize, msg: u32, wparam: isize, lparam: isize) -> isize {
            if msg == WM_HOTKEY {
                // wparam 低 16 位 = RegisterHotKey 时传的 id（1..=5 = 场景 1..5）。
                let id = (wparam & 0xFFFF) as usize;
                if (1..=crate::scene::MAX_SCENE_GROUPS).contains(&id) {
                    let name = wide(&format!("Local\\SliPin_Scene_{}_Event", id));
                    let ev = OpenEventW(EVENT_MODIFY_STATE, 0, name.as_ptr());
                    if !ev.is_null() {
                        SetEvent(ev);
                        CloseHandle(ev);
                    }
                }
                return 0;
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        unsafe {
            let cls = wide("SliPinSceneHotkeyHost");
            let instance = GetModuleHandleW(ptr::null());
            let wc = WndClass {
                style: 0, lpfn_wnd_proc: wnd_proc as *const () as usize, cb_cls_extra: 0, cb_wnd_extra: 0,
                h_instance: instance, h_icon: 0, h_cursor: 0, hbr_background: 0,
                lpsz_class_name: cls.as_ptr(), lpsz_menu_name: ptr::null(),
            };
            RegisterClassW(&wc);
            let hwnd = CreateWindowExW(0, cls.as_ptr(), ptr::null(), 0, 0, 0, 0, 0, 0, 0, 0, ptr::null());
            if hwnd != 0 {
                // Ctrl+Alt+1..5：虚拟键码 '1'..'5'（0x31..0x35），id 1..5。
                for i in 0..crate::scene::MAX_SCENE_GROUPS {
                    RegisterHotKey(hwnd, (i + 1) as i32, MOD_ALT | MOD_CONTROL, 0x31 + i as u32);
                }
                let mut msg = Msg { hwnd: 0, message: 0, wparam: 0, lparam: 0, time: 0, pt_x: 0, pt_y: 0 };
                while GetMessageW(&mut msg, 0, 0, 0) > 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        }
    });
    events
}

/// 弹出提醒对话框（在独立线程里，避免阻塞 UI）。
/// 播放内存中的 16-bit PCM WAV。
/// 用独立线程同步播放：异步 `SND_MEMORY` 要求调用方在播放结束前保持缓冲存活，
/// 同步播放则可让线程结束时自然释放 Vec，既不阻塞 UI 也不泄漏内存。
pub fn play_wav_memory(bytes: Vec<u8>) {
    std::thread::spawn(move || {
        #[link(name = "winmm")]
        extern "system" {
            fn PlaySoundW(psz_sound: *const u16, hmod: isize, fdw_sound: u32) -> i32;
        }
        const SND_SYNC: u32 = 0x0000;
        const SND_NODEFAULT: u32 = 0x0002;
        const SND_MEMORY: u32 = 0x0004;
        unsafe {
            PlaySoundW(
                bytes.as_ptr() as *const u16,
                0,
                SND_MEMORY | SND_SYNC | SND_NODEFAULT,
            );
        }
    });
}

#[repr(C)]
#[derive(Default)]
struct SystemTime {
    w_year: u16, w_month: u16, w_day_of_week: u16, w_day: u16,
    w_hour: u16, w_minute: u16, w_second: u16, w_milliseconds: u16,
}

/// 本地时间相对 UTC 的偏移秒数（含分钟，修正跨日边界）。
/// 不引入 chrono，保持依赖轻量。
fn local_utc_offset_secs() -> i64 {
    extern "system" {
        fn GetLocalTime(st: *mut SystemTime);
        fn GetSystemTime(st: *mut SystemTime);
    }
    let mut local = SystemTime::default();
    let mut utc = SystemTime::default();
    unsafe {
        GetLocalTime(&mut local);
        GetSystemTime(&mut utc);
    }
    let local_mins = local.w_hour as i64 * 60 + local.w_minute as i64;
    let utc_mins = utc.w_hour as i64 * 60 + utc.w_minute as i64;
    let mut off = (local_mins - utc_mins) * 60;
    if off > 12 * 3600 { off -= 24 * 3600; }
    if off < -12 * 3600 { off += 24 * 3600; }
    off
}

/// 当前本地日期时间分量，用于初始化自定义提醒选择器。
pub fn local_now_parts() -> (i32, u32, u32, u32, u32) {
    extern "system" {
        fn GetLocalTime(st: *mut SystemTime);
    }
    let mut st = SystemTime::default();
    unsafe { GetLocalTime(&mut st); }
    (
        st.w_year as i32, st.w_month as u32, st.w_day as u32,
        st.w_hour as u32, st.w_minute as u32,
    )
}

/// Unix 秒 → 本地公历日期（年、月、日）。
pub fn local_date_from_unix(unix_sec: u64) -> (i32, u32, u32) {
    let local = unix_sec as i64 + local_utc_offset_secs();
    civil_from_days(local.div_euclid(86400))
}

/// 本地时间的紧凑时间戳 `YYYYMMDD-HHMMSS`，用于损坏配置备份文件名。
pub fn local_compact_stamp() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let local = now as i64 + local_utc_offset_secs();
    let days = local.div_euclid(86400);
    let secs = local.rem_euclid(86400);
    let (y, mo, d) = civil_from_days(days);
    format!(
        "{y:04}{mo:02}{d:02}-{:02}{:02}{:02}",
        secs / 3600,
        (secs % 3600) / 60,
        secs % 60
    )
}

/// 公历日期 → 自 1970-01-01 起的天数（Howard Hinnant days_from_civil）。
pub fn civil_days(year: i32, month: u32, day: u32) -> i64 {
    let y = year as i64 - if month <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = month as i64 + if month > 2 { -3 } else { 9 };
    let doy = (153 * mp + 2) / 5 + day as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// 自 1970-01-01 起的天数 → 公历 (年, 月, 日)（Howard Hinnant civil_from_days 逆向）。
pub fn civil_from_days(z: i64) -> (i32, u32, u32) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    ( (y + if m <= 2 { 1 } else { 0 }) as i32, m as u32, d as u32 )
}

/// 把本地日期时间转成 Unix 秒；非法日期（如 2 月 30 日）返回 None。
/// 与 `format_local_datetime` 共用同一时区偏移计算，保证往返一致。
pub fn local_datetime_to_unix(
    year: i32, month: u32, day: u32, hour: u32, minute: u32,
) -> Option<u64> {
    if !(1970..=2100).contains(&year) || !(1..=12).contains(&month) || hour > 23 || minute > 59 {
        return None;
    }
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let max_day = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => if leap { 29 } else { 28 },
        _ => return None,
    };
    if day == 0 || day > max_day {
        return None;
    }
    let days = civil_days(year, month, day);
    let local_as_utc = days * 86400 + hour as i64 * 3600 + minute as i64 * 60;
    let unix = local_as_utc - local_utc_offset_secs();
    (unix >= 0).then_some(unix as u64)
}

/// 把 Unix 秒格式化为本地时间的 `2026/12/11 9:08`。
///
/// 用 Win32 `GetLocalTime` 拿当前本地时区偏移，再把 UTC 时间平移到同一时区。
/// 不用引入 chrono，保持依赖轻量。
pub fn format_local_datetime(unix_sec: u64) -> String {
    let off = local_utc_offset_secs();
    let target = (unix_sec as i64 + off).max(0) as u64;
    // 从 1970-01-01 起算的民用日期（按 UTC 规则，偏移已手动加上）。
    let days = (target / 86400) as i64;
    let secs_of_day = target % 86400;
    let hour = secs_of_day / 3600;
    let minute = (secs_of_day % 3600) / 60;

    // 公历日期换算（Howard Hinnant 的 days_from_civil 逆向）。
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    let year = y + if m <= 2 { 1 } else { 0 };

    format!("{}/{}/{} {}:{:02}", year, m, d, hour, minute)
}

// ---------------------------------------------------------------- 双击修饰键临时提起
//
// RegisterHotKey 无法注册"单独某修饰键连按两次"，因此用独立轮询线程：
// 可配置的窗口内两次独立修饰键抬键（中间无其他键）置位 raise 事件；
// 可配置的退回键按下边沿置位 escape 事件。主线程只改临时 Z 序，不写回存档。

static PEEK_RAISE_EVENT: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
static PEEK_ESCAPE_EVENT: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
/// 左键双击事件（只旁听、不拦截），供所有便签窗口外的原地重命名确认使用。
static OUTSIDE_DBL_EVENT: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
static OUTSIDE_DBL_X: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
static OUTSIDE_DBL_Y: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// 纯判定：两次左键按下沿是否构成系统双击（时间 + 位移阈值）。
pub fn is_double_click(
    first: Option<(Instant, [f32; 2])>,
    now: Instant,
    pos: [f32; 2],
) -> bool {
    match first {
        Some((t, p)) => {
            now.duration_since(t) <= Duration::from_millis(double_click_time_ms())
                && (p[0] - pos[0]).abs() <= double_click_dist()[0]
                && (p[1] - pos[1]).abs() <= double_click_dist()[1]
        }
        None => false,
    }
}

/// 取走一次全局左键双击的物理坐标；无新事件返回 None。
pub fn poll_outside_double_click() -> Option<[f32; 2]> {
    let ev = OUTSIDE_DBL_EVENT.load(std::sync::atomic::Ordering::Relaxed);
    if ev == 0 || unsafe { WaitForSingleObject(ev as HANDLE, 0) } != WAIT_OBJECT_0 {
        return None;
    }
    use std::sync::atomic::Ordering;
    Some([
        f32::from_bits(OUTSIDE_DBL_X.load(Ordering::Relaxed)),
        f32::from_bits(OUTSIDE_DBL_Y.load(Ordering::Relaxed)),
    ])
}

/// 当前生效的手势参数，改绑后即时更新（原子读写，轮询线程无需重启）。
static PEEK_DOUBLE_VK: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0x12); // VK_MENU
static PEEK_WINDOW_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(350);
static PEEK_RESTORE_VK: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0x1B); // VK_ESCAPE

const POLL_INTERVAL_MS: u32 = 10;

/// 把配置里的键名映射到 Win32 虚拟键码。未知键回退到默认（Alt / Esc）。
fn peek_double_vk(name: &str) -> usize {
    match name {
        "Ctrl" => 0x11,   // VK_CONTROL
        "Shift" => 0x10,  // VK_SHIFT
        "Win" => 0x5B,    // VK_LWIN
        _ => 0x12,        // VK_MENU (Alt)
    }
}

fn peek_restore_vk(name: &str) -> usize {
    if let Some(n) = name.strip_prefix('F').and_then(|s| s.parse::<u8>().ok()) {
        if (1..=12).contains(&n) {
            return 0x70 + (n - 1) as usize;
        }
    }
    match name {
        "Backtick" => 0xC0, // VK_OEM_3
        "Insert" => 0x2D,
        "Home" => 0x24,
        "End" => 0x23,
        "PageUp" => 0x21,
        "PageDown" => 0x22,
        _ => 0x1B, // VK_ESCAPE
    }
}

/// 同一修饰键的左右键与通用键归为一组（如 LAlt / RAlt / Alt）。
#[inline]
fn is_peek_mod_vk(vk: usize, target: usize) -> bool {
    match target {
        0x12 => vk == 0x12 || vk == 0xA4 || vk == 0xA5, // Alt
        0x11 => vk == 0x11 || vk == 0xA2 || vk == 0xA3, // Ctrl
        0x10 => vk == 0x10 || vk == 0xA0 || vk == 0xA1, // Shift
        0x5B => vk == 0x5B || vk == 0x5C,               // Win
        _ => vk == target,
    }
}

/// 启动或改绑全局双击手势：参数存原子量，轮询线程热更新、无需重启。
pub fn set_peek_config(double_key: &str, window_ms: u32, restore_key: &str) {
    use std::sync::atomic::Ordering;
    PEEK_DOUBLE_VK.store(peek_double_vk(double_key), Ordering::Relaxed);
    PEEK_WINDOW_MS.store(window_ms.clamp(150, 1500) as u64, Ordering::Relaxed);
    PEEK_RESTORE_VK.store(peek_restore_vk(restore_key), Ordering::Relaxed);
}

/// 启动全局按键轮询，返回 (双击提起事件, 退回桌面事件) 供 `poll_hotkey_new` 轮询。
pub fn install_peek_hook() -> (isize, isize) {
    use std::sync::atomic::Ordering;
    let raise = unsafe {
        CreateEventW(ptr::null(), 1, 0, wide("Local\\SliPin_Peek_Raise_Event").as_ptr())
    } as isize;
    let esc = unsafe {
        CreateEventW(ptr::null(), 1, 0, wide("Local\\SliPin_Peek_Escape_Event").as_ptr())
    } as isize;
    // 自动重置事件：左键双击只唤醒一次，只旁听、不拦截。
    let dbl_ev = unsafe {
        CreateEventW(ptr::null(), 0, 0, wide("Local\\SliPin_Outside_DoubleClick_Event").as_ptr())
    } as isize;
    PEEK_RAISE_EVENT.store(raise, Ordering::Relaxed);
    PEEK_ESCAPE_EVENT.store(esc, Ordering::Relaxed);
    OUTSIDE_DBL_EVENT.store(dbl_ev, Ordering::Relaxed);

    // 不用 WH_KEYBOARD_LL：Win7+ 的 LowLevelHooksTimeout 会在拖动桌面便签等场景下
    // 静默摘除低层钩子，反复重装还会扰动系统全局钩子链。GetAsyncKeyState 轮询不挂钩、
    // 不拦键，任何窗口拖动/切换后都稳定工作；10ms 扫描 256 个虚拟键开销可忽略。
    std::thread::spawn(move || {
        extern "system" {
            fn GetAsyncKeyState(vk: i32) -> i16;
            fn Sleep(ms: u32);
        }
        let mut prev = [false; 256];
        let mut mod_down = false;
        let mut last_mod_up: Option<std::time::Instant> = None;
        let mut dirty = false;
        let mut prev_lbutton = false;
        let mut last_lbutton_click: Option<(Instant, [f32; 2])> = None;
        loop {
            let target_vk = PEEK_DOUBLE_VK.load(Ordering::Relaxed);
            let window_ms = PEEK_WINDOW_MS.load(Ordering::Relaxed) as u128;
            let restore_vk = PEEK_RESTORE_VK.load(Ordering::Relaxed);

            let mut down = [false; 256];
            for (vk, slot) in down.iter_mut().enumerate() {
                *slot = (unsafe { GetAsyncKeyState(vk as i32) } as u16) & 0x8000 != 0;
            }
            // 左键按下沿（10ms 采样，可分辨 150ms 主循环间隔内的快速双击）。
            // 只置事件、不拦截任何窗口的正常双击。
            let lbutton = down[VK_LBUTTON as usize];
            if lbutton && !prev_lbutton {
                let now = Instant::now();
                let mut pt: POINT = unsafe { std::mem::zeroed() };
                unsafe { GetCursorPos(&mut pt); }
                let pos = [pt.x as f32, pt.y as f32];
                if is_double_click(last_lbutton_click, now, pos) {
                    OUTSIDE_DBL_X.store(pos[0].to_bits(), Ordering::Relaxed);
                    OUTSIDE_DBL_Y.store(pos[1].to_bits(), Ordering::Relaxed);
                    let ev = OUTSIDE_DBL_EVENT.load(Ordering::Relaxed);
                    if ev != 0 {
                        unsafe { SetEvent(ev as HANDLE); }
                    }
                    last_lbutton_click = None;
                } else {
                    last_lbutton_click = Some((now, pos));
                }
            }
            prev_lbutton = lbutton;
            // 退回键按下边沿：只置事件、不拦截，便签弹窗自身的 Esc 关闭仍可用。
            if down[restore_vk] && !prev[restore_vk] {
                let ev = PEEK_ESCAPE_EVENT.load(Ordering::Relaxed);
                if ev != 0 {
                    unsafe { SetEvent(ev as HANDLE); }
                }
            }
            // 两次目标修饰键抬键之间若按过别的键，则不算双击。
            let other_down = down.iter().enumerate().any(|(vk, &d)| {
                d && !prev[vk] && !is_peek_mod_vk(vk, target_vk)
            });
            if other_down {
                dirty = true;
            }
            let now_mod = (0..256).any(|vk| is_peek_mod_vk(vk, target_vk) && down[vk]);
            if now_mod && !mod_down {
                let dbl = !dirty && last_mod_up.map_or(false, |t| {
                    t.elapsed().as_millis() <= window_ms
                });
                dirty = false;
                last_mod_up = None;
                if dbl {
                    let ev = PEEK_RAISE_EVENT.load(Ordering::Relaxed);
                    if ev != 0 {
                        unsafe { SetEvent(ev as HANDLE); }
                    }
                }
            } else if !now_mod && mod_down {
                if !dirty {
                    last_mod_up = Some(std::time::Instant::now());
                }
                dirty = false;
            }
            mod_down = now_mod;
            prev = down;
            unsafe { Sleep(POLL_INTERVAL_MS); }
        }
    });
    (raise, esc)
}

#[cfg(test)]
mod tests {
    use super::{
        autostart_enabled, double_click_dist, double_click_time_ms, is_double_click,
        is_peek_mod_vk, is_toolwindow, peek_double_vk, peek_restore_vk, set_autostart,
    };

    #[test]
    fn peek_vk_mapping() {
        assert_eq!(peek_double_vk("Alt"), 0x12);
        assert_eq!(peek_double_vk("Ctrl"), 0x11);
        assert_eq!(peek_double_vk("Shift"), 0x10);
        assert_eq!(peek_double_vk("Win"), 0x5B);
        assert!(is_peek_mod_vk(0xA4, 0x12) && is_peek_mod_vk(0xA5, 0x12));
        assert!(is_peek_mod_vk(0xA0, 0x10) && is_peek_mod_vk(0xA3, 0x11));
        assert!(!is_peek_mod_vk(0x41, 0x12));

        assert_eq!(peek_restore_vk("Escape"), 0x1B);
        assert_eq!(peek_restore_vk("F1"), 0x70);
        assert_eq!(peek_restore_vk("F12"), 0x7B);
        assert_eq!(peek_restore_vk("Backtick"), 0xC0);
        assert_eq!(peek_restore_vk("Bogus"), 0x1B);
    }

    /// 写入 → 读取 → 删除的完整回路；无论结果如何都恢复原状态，不留残留。
    #[test]
    fn autostart_roundtrip() {
        let before = autostart_enabled();
        let wrote = set_autostart(true);
        let seen = autostart_enabled();
        let removed = set_autostart(false);
        let gone = !autostart_enabled();
        if before {
            let _ = set_autostart(true);
        }
        assert!(wrote, "写入 Run 项失败");
        assert!(seen, "写入后读取不到 Run 项");
        assert!(removed, "删除 Run 项失败");
        assert!(gone, "删除后 Run 项仍存在");
    }

    /// 任务栏图标联动的核心判定：只有「既未置顶、也未锁定」的便签才占任务栏按钮。
    #[test]
    fn taskbar_button_only_when_neither_topmost_nor_locked() {
        assert!(!is_toolwindow(false, false), "普通便签应占任务栏按钮");
        assert!(is_toolwindow(false, true), "仅置顶便签不应占任务栏按钮");
        assert!(is_toolwindow(true, false), "仅锁定便签不应占任务栏按钮");
        assert!(is_toolwindow(true, true), "置顶且锁定不应占任务栏按钮");
    }

    /// 对偶验证：所有便签都置顶或锁定时，没有一张占任务栏，图标收起到托盘。
    #[test]
    fn all_pinned_or_locked_means_no_taskbar_button() {
        let pinned_notes = [(true, false), (false, true), (true, true)];
        assert!(
            pinned_notes
                .iter()
                .all(|&(locked, topmost)| is_toolwindow(locked, topmost)),
            "所有便签都置顶/锁定时不应有任何一张占任务栏"
        );
        // 只要有一张普通便签，任务栏就应出现软件图标。
        assert!(!is_toolwindow(false, false), "存在普通便签时任务栏应显示图标");
    }

    #[test]
    fn double_click_respects_system_time_and_distance() {
        let t0 = std::time::Instant::now();
        let dist = double_click_dist();
        let near = [100.0 + dist[0] * 0.5, 200.0 + dist[1] * 0.5];
        let far = [100.0 + dist[0] + 20.0, 200.0];
        assert!(is_double_click(
            Some((t0, [100.0, 200.0])),
            t0 + std::time::Duration::from_millis(150),
            near,
        ));
        assert!(!is_double_click(
            Some((t0, [100.0, 200.0])),
            t0 + std::time::Duration::from_millis(double_click_time_ms() + 200),
            near,
        ));
        assert!(!is_double_click(
            Some((t0, [100.0, 200.0])),
            t0 + std::time::Duration::from_millis(100),
            far,
        ));
        assert!(!is_double_click(None, t0, near));
    }
}
