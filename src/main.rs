// 声明 Windows GUI 子系统：链接为 WINDOWS_GUI（而非 WINDOWS_CUI），
// 启动时系统不再分配黑色控制台窗口，也就不会出现「关掉 cmd 连便签一起退出」。
// 仅 Windows 生效，不影响其它平台的条件编译。
#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

//! SliPin —— Windows 11 x64 便携桌面便签（Rust + egui）。
//!
//! 入口只做四件事：单实例检查 → 加载便携数据 → 建托盘 → 启动 eframe。
//! 所有业务逻辑在 `app.rs`，所有原生 API 在 `platform/win32.rs`。

mod app;
mod holiday;
mod i18n;
mod note;
mod platform;
mod reminder;
mod scene;
mod sound;
mod store;
mod ui;
mod update;

use eframe::egui;
use std::sync::Arc;
use tray_icon::{Icon, TrayIconBuilder};

/// 32×32 RGBA 原创图标（明黄便签 + 松石青/蓝色/紫色叠层 + 红色回形针），由 resources/make_icons.py 生成。
const TRAY_RGBA: &[u8] = include_bytes!("../resources/tray32.rgba");

fn main() {
    // 0) 自动更新 helper 模式：绕过单实例互斥量，不加载用户数据、不建托盘。
    if let Some(pid) = update::parse_apply_update_arg() {
        std::process::exit(update::apply_pending_update(pid));
    }

    // 1) 单实例：重复启动不新建窗口，唤醒已运行实例并前置。
    let single = platform::win32::init_single_instance();
    if single.already_running {
        platform::win32::wake_existing();
        return;
    }

    // 2) 便携数据（exe 同目录）。
    let store = store::Store::new();
    // 损坏配置先改名备份，避免随后的任何保存覆盖原件；备份名在界面一次性提示。
    let config_recovery_notice = store.recover_corrupt_configs();
    let lang = i18n::Lang::from_code(&store.load_defaults().language);
    i18n::set(lang);
    let notes = store.load();
    // 节假日表：首次启动生成官方预置，之后尊重用户编辑，变更时热加载。
    holiday::init(&store.dir);
    let mut scenes = store.load_scenes();
    scenes.ensure_groups(crate::scene::MAX_SCENE_GROUPS);
    // 启动清理：剔除指向已删除便签的失效场景项，避免菜单显示「未设置」却残留旧 id。
    if scenes.prune_missing(&notes) {
        store.save_scenes(&scenes);
    }

    // 3) 窗口图标 / 托盘图标（同一份原创像素）。
    let icon = Arc::new(egui::IconData {
        rgba: TRAY_RGBA.to_vec(),
        width: 32,
        height: 32,
    });
    let tray_icon = match Icon::from_rgba(TRAY_RGBA.to_vec(), 32, 32) {
        Ok(i) => i,
        Err(e) => {
            eprintln!("托盘图标生成失败: {e}");
            return;
        }
    };

    // 4) 托盘（Windows 后端自带隐藏消息窗口 + 消息泵，主线程创建即可）。
    let autostart = platform::win32::autostart_enabled();
    let (menu, autostart_item) = app::build_tray_menu(autostart, &scenes, &notes, store.load_trash().len());
    let tray = match TrayIconBuilder::new()
        .with_icon(tray_icon)
        .with_tooltip(i18n::t("SliPin - 桌面便签"))
        .with_menu(Box::new(menu))
        // 左键专用于「显示全部并前置」，不弹托盘菜单；右键才弹菜单。
        .with_menu_on_left_click(false)
        .build()
    {
        Ok(t) => t,
        Err(e) => {
            eprintln!("系统托盘创建失败: {e}");
            return;
        }
    };

    // 5) 桌面图标层（锁定态便签的 owner，Win+D 免疫的关键）。
    let defview = platform::win32::find_defview();

    // 5b) 全局热键 Ctrl+Alt+N 新建便签；Ctrl+Alt+1~5 打开便签场景；
    //     双击指定修饰键临时提起已钉便签、退回键恢复桌面（默认 Alt / Esc，可改绑）。
    let keybindings = store.load_keybindings();
    platform::win32::set_peek_config(
        &keybindings.peek.double_key,
        keybindings.peek.window_ms,
        &keybindings.peek.restore_key,
    );
    let (hotkey_new, hotkey_show_all) = platform::win32::install_hotkeys();
    let scene_hotkeys = platform::win32::install_scene_hotkeys();
    let peek_events = platform::win32::install_peek_hook();

    // 6) 启动 eframe（glow/OpenGL，系统自带 opengl32.dll，无额外运行时）。
    let options = eframe::NativeOptions {
        viewport: app::hub_builder(&icon),
        renderer: eframe::Renderer::Glow,
        run_and_return: true,
        persist_window: false,
        // 开启系统字体回退：中文主字体 msyh 不含部分符号字形时，让系统补位，避免渲染成方框。
        system_font_fallback: true,
        ..Default::default()
    };

    let result = eframe::run_native(
        "SliPin",
        options,
        Box::new(move |cc| {
            Ok(Box::new(app::StickyApp::new(
                cc,
                store,
                notes,
                scenes,
                icon,
                single.wake_event,
                defview,
                tray,
                hotkey_new,
                hotkey_show_all,
                scene_hotkeys,
                peek_events,
                autostart_item,
                autostart,
                config_recovery_notice,
            )) as Box<dyn eframe::App>)
        }),
    );

    if let Err(err) = result {
        eprintln!("SliPin 启动失败: {err}");
    }
}
