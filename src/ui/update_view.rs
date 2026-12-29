//! 自动更新界面与后台工作器。
//!
//! 界面画在独立对话框视口内（与关于/使用说明共用），版本检查与下载在后台线程执行，
//! 结果经 `mpsc::channel` 回到 `StickyApp::logic` 轮询，不阻塞 UI 帧。

use crate::ui::{dialog_title_frame, dialog_window_frame};
use crate::update::ReleaseInfo;
use eframe::egui;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

const AUTO_CHECK_INTERVAL: Duration = Duration::from_secs(24 * 3600);
const SNOOZE_DURATION: Duration = Duration::from_secs(3600);
const NOTICE_AUTO_HIDE: Duration = Duration::from_secs(6);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdatePhase {
    Idle,
    /// bool = 是否手动触发；自动检查全程静默，不弹任何窗口。
    Checking(bool),
    Available(ReleaseInfo),
    Downloading(ReleaseInfo),
}

#[derive(Clone)]
pub struct UpdateDialogState {
    pub phase: UpdatePhase,
    pub auto_check: bool,
    pub skipped_version: String,
    /// 一次性提示（文本、是否错误、显示时刻）。
    pub notice: Option<(String, bool, Instant)>,
}

impl UpdateDialogState {
    pub fn new(auto_check: bool, skipped_version: String) -> Self {
        Self {
            phase: UpdatePhase::Idle,
            auto_check,
            skipped_version,
            notice: None,
        }
    }

    pub fn is_open(&self) -> bool {
        self.notice.is_some()
            || matches!(
                self.phase,
                UpdatePhase::Checking(true)
                    | UpdatePhase::Available(_)
                    | UpdatePhase::Downloading(_)
            )
    }
}

/// 界面按钮产生的动作，交回 `StickyApp` 处理。
#[derive(Clone, Debug)]
pub enum UpdateAction {
    Download(ReleaseInfo),
    CancelDownload,
    SetAutoCheck(bool),
    SkipVersion(String),
    Snooze,
    DismissNotice,
}

#[derive(Debug)]
pub enum CoreAction {
    RestartNow,
}

enum Msg {
    Checked(Result<ReleaseInfo, String>, bool),
    /// u64 = 下载代次；取消后旧代次结果必须丢弃，不能触发重启。
    Staged(Result<PathBuf, String>, u64),
}

pub struct UpdateWorker {
    pub dialog: UpdateDialogState,
    last_check: Instant,
    suppress_until: Option<Instant>,
    rx: Option<Receiver<Msg>>,
    tx: Option<Sender<Msg>>,
    download_gen: u64,
}

impl UpdateWorker {
    pub fn new(auto_check: bool, skipped_version: String) -> Self {
        Self {
            // 首次启动约 5 秒后做一次自动检查，避开托盘/窗口初始化。
            last_check: Instant::now() - (AUTO_CHECK_INTERVAL - Duration::from_secs(5)),
            dialog: UpdateDialogState::new(auto_check, skipped_version),
            suppress_until: None,
            rx: None,
            tx: None,
            download_gen: 0,
        }
    }

    fn sender(&mut self) -> Sender<Msg> {
        if self.tx.is_none() || self.rx.is_none() {
            let (tx, rx) = mpsc::channel();
            self.tx = Some(tx);
            self.rx = Some(rx);
        }
        self.tx.clone().unwrap()
    }

    pub fn start_check(&mut self, manual: bool) {
        if self.dialog.phase != UpdatePhase::Idle {
            return;
        }
        self.last_check = Instant::now();
        self.dialog.phase = UpdatePhase::Checking(manual);
        self.dialog.notice = None;
        let tx = self.sender();
        let base = crate::update::update_base();
        std::thread::spawn(move || {
            let r = crate::update::check_latest(&base).map_err(|e| e.to_string());
            let _ = tx.send(Msg::Checked(r, manual));
        });
    }

    pub fn start_download(&mut self, release: ReleaseInfo) {
        self.download_gen += 1;
        let gen = self.download_gen;
        self.dialog.phase = UpdatePhase::Downloading(release.clone());
        self.dialog.notice = None;
        let tx = self.sender();
        std::thread::spawn(move || {
            let r = std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(|d| d.to_path_buf()))
                .ok_or_else(|| "无法定位程序目录".to_owned())
                .and_then(|dir| {
                    crate::update::download_and_stage(&release, &dir, gen)
                        .map_err(|e| e.to_string())
                });
            let _ = tx.send(Msg::Staged(r, gen));
        });
    }

    /// 取消下载：递增代次使在途结果失效，并立即清理本代次的暂存文件。
    pub fn cancel_download(&mut self) {
        if let Some(dir) = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf())) {
            crate::update::cleanup_staged(&dir, self.download_gen);
        }
        self.download_gen += 1;
        self.dialog.phase = UpdatePhase::Idle;
    }

    pub fn snooze(&mut self) {
        self.dialog.phase = UpdatePhase::Idle;
        self.suppress_until = Some(Instant::now() + SNOOZE_DURATION);
        self.last_check = Instant::now();
    }

    /// 每帧轮询：驱动自动检查、接收后台结果，返回需主程序执行的动作。
    pub fn poll(&mut self) -> Option<CoreAction> {
        let mut core = None;
        if let Some(rx) = &self.rx {
            while let Ok(msg) = rx.try_recv() {
                match msg {
                    Msg::Checked(Ok(release), manual) => {
                        let newer = crate::update::is_newer(env!("CARGO_PKG_VERSION"), &release.version);
                        let skipped = self.dialog.skipped_version == release.version;
                        if newer && !skipped {
                            self.dialog.phase = UpdatePhase::Available(release);
                        } else {
                            self.dialog.phase = UpdatePhase::Idle;
                            if manual {
                                let text = if newer && skipped {
                                    crate::i18n::fmt("已跳过此版本 {}", &[&release.version])
                                } else {
                                    crate::i18n::t("已是最新版本").to_owned()
                                };
                                self.dialog.notice = Some((text, false, Instant::now()));
                            }
                        }
                    }
                    Msg::Checked(Err(err), manual) => {
                        self.dialog.phase = UpdatePhase::Idle;
                        if manual {
                            self.dialog.notice = Some((
                                format!(
                                    "{}：{err}",
                                    crate::i18n::t("检查更新失败，请稍后重试或手动下载")
                                ),
                                true,
                                Instant::now(),
                            ));
                        }
                    }
                    Msg::Staged(result, gen) => {
                        let cancelled = gen != self.download_gen
                            || !matches!(self.dialog.phase, UpdatePhase::Downloading(_));
                        if cancelled {
                            if let Ok(next) = result {
                                let _ = std::fs::remove_file(&next);
                            }
                            continue;
                        }
                        self.dialog.phase = UpdatePhase::Idle;
                        match result {
                            Ok(_) => {
                                self.dialog.notice = Some((
                                    crate::i18n::t("更新程序已启动，SliPin 即将重启").to_owned(),
                                    false,
                                    Instant::now(),
                                ));
                                core = Some(CoreAction::RestartNow);
                            }
                            Err(err) => {
                                self.dialog.notice = Some((
                                    crate::i18n::fmt("下载失败：{}", &[&err]),
                                    true,
                                    Instant::now(),
                                ));
                            }
                        }
                    }
                }
            }
        }
        let suppressed = self.suppress_until.map(|t| Instant::now() < t).unwrap_or(false);
        if self.dialog.auto_check
            && self.dialog.phase == UpdatePhase::Idle
            && !suppressed
            && self.last_check.elapsed() >= AUTO_CHECK_INTERVAL
        {
            self.start_check(false);
        }
        core
    }
}

/// 在独立对话框视口内渲染更新相关窗口；返回界面动作。
pub fn show(vctx: &egui::Context, st: &mut UpdateDialogState) -> Vec<UpdateAction> {
    let mut actions = Vec::new();
    let mut notice_open = st.notice.is_some();
    if let Some((_, is_error, at)) = &st.notice {
        if !is_error && at.elapsed() >= NOTICE_AUTO_HIDE {
            notice_open = false;
            actions.push(UpdateAction::DismissNotice);
        }
    }
    if notice_open {
        let (text, is_error, _) = st.notice.clone().unwrap();
        let title = crate::i18n::t(if is_error { "更新失败" } else { "检查更新" });
        let mut open = true;
        egui::Window::new(title)
            .resizable(false)
            .collapsible(false)
            .frame(dialog_window_frame(vctx))
            .title_frame(dialog_title_frame(vctx))
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .default_width(380.0)
            .max_width(420.0)
            .open(&mut open)
            .show(vctx, |w| {
                w.vertical(|w| {
                    w.add_space(6.0);
                    w.label(text);
                    w.add_space(8.0);
                    if w.button(crate::i18n::t("知道了")).clicked() {
                        actions.push(UpdateAction::DismissNotice);
                    }
                });
            });
        if !open {
            actions.push(UpdateAction::DismissNotice);
        }
    }

    let phase = st.phase.clone();
    match phase {
        UpdatePhase::Idle | UpdatePhase::Checking(false) => {}
        UpdatePhase::Checking(true) => {
            egui::Window::new(crate::i18n::t("正在检查更新…"))
                .resizable(false)
                .collapsible(false)
                .frame(dialog_window_frame(vctx))
                .title_frame(dialog_title_frame(vctx))
                .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                .default_width(260.0)
                .show(vctx, |w| {
                    w.add_space(10.0);
                    w.centered_and_justified(|w| {
                        w.label(crate::i18n::t("正在检查更新…"));
                    });
                    w.add_space(10.0);
                });
        }
        UpdatePhase::Downloading(_) => {
            egui::Window::new(crate::i18n::t("正在下载更新…"))
                .resizable(false)
                .collapsible(false)
                .frame(dialog_window_frame(vctx))
                .title_frame(dialog_title_frame(vctx))
                .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                .default_width(300.0)
                .show(vctx, |w| {
                    w.add_space(10.0);
                    w.label(crate::i18n::t("正在下载更新…"));
                    w.add_space(8.0);
                    w.label(crate::i18n::t(
                        "自动更新不会改动你的便签与设置；旧版备份为 SliPin.exe.bak",
                    ));
                    w.add_space(8.0);
                    if w.button(crate::i18n::t("取消")).clicked() {
                        actions.push(UpdateAction::CancelDownload);
                    }
                });
        }
        UpdatePhase::Available(release) => {
            let mut auto_check = st.auto_check;
            egui::Window::new(crate::i18n::t("发现新版本"))
                .resizable(false)
                .collapsible(false)
                .frame(dialog_window_frame(vctx))
                .title_frame(dialog_title_frame(vctx))
                .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                .default_size([440.0, 360.0])
                .show(vctx, |w| {
                    w.vertical(|w| {
                        w.add_space(4.0);
                        w.label(crate::i18n::fmt(
                            "当前版本 {}",
                            &[&env!("CARGO_PKG_VERSION")],
                        ));
                        w.label(
                            egui::RichText::new(crate::i18n::fmt(
                                "新版本 {}",
                                &[&release.version],
                            ))
                            .strong(),
                        );
                        w.add_space(6.0);
                        w.separator();
                        w.label(crate::i18n::t("更新内容"));
                        let notes: String = release.notes.chars().take(1200).collect();
                        egui::ScrollArea::vertical()
                            .max_height(120.0)
                            .show(w, |w| w.label(notes));
                        w.separator();
                        if w.checkbox(
                            &mut auto_check,
                            crate::i18n::t("自动检查更新"),
                        )
                        .changed()
                        {
                            actions.push(UpdateAction::SetAutoCheck(auto_check));
                        }
                        w.label(
                            egui::RichText::new(crate::i18n::t(
                                "自动更新不会改动你的便签与设置；旧版备份为 SliPin.exe.bak",
                            ))
                            .small(),
                        );
                        w.add_space(6.0);
                        w.horizontal(|w| {
                            if w.button(crate::i18n::t("立即更新")).clicked() {
                                actions.push(UpdateAction::Download(release.clone()));
                            }
                            if w.button(crate::i18n::t("稍后")).clicked() {
                                actions.push(UpdateAction::Snooze);
                            }
                            if w.button(crate::i18n::t("跳过此版本")).clicked() {
                                actions.push(UpdateAction::SkipVersion(release.version.clone()));
                            }
                        });
                    });
                });
        }
    }
    actions
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancel_download_discards_stale_staged_result() {
        let mut worker = UpdateWorker::new(false, String::new());
        let tx = worker.sender();
        worker.download_gen += 1;
        let gen = worker.download_gen;
        worker.dialog.phase = UpdatePhase::Downloading(ReleaseInfo {
            version: "9.9.9".into(),
            notes: String::new(),
            html_url: String::new(),
            zip_name: String::new(),
            zip_url: String::new(),
            checksums_url: String::new(),
        });
        worker.cancel_download();
        let dir = std::env::temp_dir();
        let (_tmp, next) = crate::update::staged_paths(&dir, gen);
        std::fs::write(&next, b"stale").unwrap();
        tx.send(Msg::Staged(Ok(next.clone()), gen)).unwrap();
        assert!(worker.poll().is_none(), "已取消的下载不能触发重启");
        assert!(!next.exists(), "已取消的下载结果应清理本代次 .next");
        assert_eq!(worker.dialog.phase, UpdatePhase::Idle);
        assert!(worker.dialog.notice.is_none());
        let _ = std::fs::remove_file(dir.join(format!("SliPin.exe.next.{gen}.tmp")));
    }
}
