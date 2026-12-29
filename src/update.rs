//! 自动更新：GitHub Releases 版本检查、SHA-256 校验、zip 提取与单 exe 双模式替换。
//!
//! 设计要点：
//! - HTTP 直接走系统 WinHTTP（自带 TLS 与证书库），不引入 reqwest/rustls，保持便携单文件。
//! - JSON 复用已有的 `serde_yaml`（YAML 1.2 兼容 JSON），不另引 serde_json。
//! - 更新绝不触碰用户数据（slipin.yaml / settings.yaml / slips/ 等），只替换 exe，
//!   旧版留 `SliPin.exe.bak` 供手动回退。
//! - 运行中的 exe 无法覆盖自身：主进程把新版落盘为 `SliPin.exe.next.<gen>` 后退出，
//!   由 `SliPin.exe --apply-update <pid>` 启动的第二份实例等待锁释放后完成替换并重启。

use std::fmt;
use std::io::Read;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

#[cfg(windows)]
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError};
#[cfg(windows)]
use windows_sys::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable,
    WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
    WinHttpSetTimeouts, WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, WINHTTP_FLAG_SECURE,
    WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
};
#[cfg(windows)]
use windows_sys::Win32::Storage::FileSystem::{
    MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
};
#[cfg(windows)]
use windows_sys::Win32::System::Threading::{
    CreateProcessW, OpenProcess, PROCESS_SYNCHRONIZE, STARTUPINFOW,
};

/// 默认发布清单端点；可用环境变量 `SLIPIN_UPDATE_BASE` 覆盖为本地测试服务。
pub const DEFAULT_UPDATE_BASE: &str = "https://api.github.com/repos/lazyskyz/SliPin/releases";
pub const UPDATE_BASE_ENV: &str = "SLIPIN_UPDATE_BASE";
const EXE_NAME: &str = "SliPin.exe";
const NEXT_NAME: &str = "SliPin.exe.next";
const NEXT_PREFIX: &str = "SliPin.exe.next.";
const NEXT_TMP_SUFFIX: &str = ".tmp";
const BAK_NAME: &str = "SliPin.exe.bak";
const USER_AGENT: &str = concat!("SliPin/", env!("CARGO_PKG_VERSION"));
/// 下载/检查超时（毫秒）；自动检查失败静默，不阻塞 UI。
const API_TIMEOUT_MS: i32 = 5000;
const DOWNLOAD_TIMEOUT_MS: i32 = 60000;
const MAX_JSON_BYTES: usize = 2 * 1024 * 1024;
const MAX_ZIP_BYTES: usize = 64 * 1024 * 1024;
/// 程序退出后 helper 等待文件锁的最长毫秒数。
const WAIT_EXIT_MS: u32 = 30_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleaseInfo {
    pub version: String,
    pub notes: String,
    pub html_url: String,
    pub zip_name: String,
    pub zip_url: String,
    pub checksums_url: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateError {
    Http(String),
    BadResponse(String),
    MissingAsset(String),
    ChecksumMismatch,
    BadZip(String),
    Io(String),
}

impl fmt::Display for UpdateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Http(s) => write!(f, "网络请求失败：{s}"),
            Self::BadResponse(s) => write!(f, "版本信息无效：{s}"),
            Self::MissingAsset(s) => write!(f, "发布包缺少 {s}"),
            Self::ChecksumMismatch => write!(f, "下载文件校验失败（SHA-256 不匹配）"),
            Self::BadZip(s) => write!(f, "压缩包无效：{s}"),
            Self::Io(s) => write!(f, "文件操作失败：{s}"),
        }
    }
}

impl std::error::Error for UpdateError {}

/// 识别 `--apply-update <pid>` 启动参数。
pub fn parse_apply_update_arg() -> Option<u32> {
    let mut args = std::env::args_os();
    args.next()?;
    let flag = args.next()?;
    if flag != "--apply-update" {
        return None;
    }
    args.next()?.to_str()?.parse::<u32>().ok()
}

/// 取当前生效的发布清单端点（支持测试环境覆盖）。
pub fn update_base() -> String {
    std::env::var(UPDATE_BASE_ENV)
        .ok()
        .map(|s| s.trim().trim_end_matches('/').to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_UPDATE_BASE.to_owned())
}

/// 解析三段式版本号 `v?MAJOR.MINOR.PATCH`；不合法返回 None。
pub fn parse_version(s: &str) -> Option<(u32, u32, u32)> {
    let s = s.trim().trim_start_matches(['v', 'V']);
    let mut parts = s.split('.');
    let major = parts.next()?.parse::<u32>().ok()?;
    let minor = parts.next()?.parse::<u32>().ok()?;
    let patch = parts.next()?.parse::<u32>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

/// 仅当 latest 严格高于 current 时返回 true。
pub fn is_newer(current: &str, latest: &str) -> bool {
    match (parse_version(current), parse_version(latest)) {
        (Some(c), Some(l)) => l > c,
        _ => false,
    }
}

/// 从 GitHub Releases JSON（兼容 `serde_yaml::Value` 解析）提取发布信息。
/// 预发布版本直接忽略；必须同时存在 `<版本>-win64.zip` 与 `checksums.txt` 两个资产。
pub fn parse_release_json(json: &str) -> Result<ReleaseInfo, UpdateError> {
    let val: serde_yaml::Value =
        serde_yaml::from_str(json).map_err(|e| UpdateError::BadResponse(e.to_string()))?;
    if val
        .get("prerelease")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
    {
        return Err(UpdateError::BadResponse("预发布版本不参与自动更新".into()));
    }
    let tag = val
        .get("tag_name")
        .and_then(|v| v.as_str())
        .ok_or_else(|| UpdateError::BadResponse("缺少 tag_name".into()))?;
    let version = tag.trim().trim_start_matches(['v', 'V']).to_owned();
    if parse_version(&version).is_none() {
        return Err(UpdateError::BadResponse(format!("非法版本号 {tag}")));
    }
    let zip_name = format!("SliPin-{version}-win64.zip");
    let mut zip_url = None;
    let mut checksums_url = None;
    if let Some(assets) = val.get("assets").and_then(|v| v.as_sequence()) {
        for a in assets {
            let name = a.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let url = a
                .get("browser_download_url")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if url.is_empty() {
                continue;
            }
            if name == zip_name {
                zip_url = Some(url.to_owned());
            } else if name == "checksums.txt" {
                checksums_url = Some(url.to_owned());
            }
        }
    }
    let zip_url = zip_url.ok_or_else(|| UpdateError::MissingAsset(zip_name.clone()))?;
    let checksums_url =
        checksums_url.ok_or_else(|| UpdateError::MissingAsset("checksums.txt".into()))?;
    Ok(ReleaseInfo {
        version,
        notes: val
            .get("body")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_owned(),
        html_url: val
            .get("html_url")
            .and_then(|v| v.as_str())
            .unwrap_or("https://github.com/lazyskyz/SliPin/releases")
            .to_owned(),
        zip_name,
        zip_url,
        checksums_url,
    })
}

/// 从 `checksums.txt` 解析指定文件名的 SHA-256（兼容 `sha256  file` 与 `*file` 前缀）。
pub fn parse_checksums(text: &str, filename: &str) -> Option<String> {
    for line in text.lines() {
        let line = line.trim_start();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut it = line.split_whitespace();
        let Some(hash) = it.next() else { continue };
        if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            continue;
        }
        for token in it {
            let name = token.trim_start_matches('*');
            if name == filename || Path::new(name).file_name().and_then(|s| s.to_str()) == Some(filename) {
                return Some(hash.to_ascii_lowercase());
            }
        }
    }
    None
}

/// 请求发布清单端点，返回最新版本信息（含资产下载链接）。
pub fn check_latest(base: &str) -> Result<ReleaseInfo, UpdateError> {
    let url = format!("{}/latest", base.trim_end_matches('/'));
    let bytes = http_get(&url, API_TIMEOUT_MS, MAX_JSON_BYTES)?;
    let json = String::from_utf8(bytes).map_err(|e| UpdateError::BadResponse(e.to_string()))?;
    parse_release_json(&json)
}

/// 第 gen 次下载的临时/暂存路径，按代次隔离，避免取消后立刻重下互相覆盖。
pub fn staged_paths(dir: &Path, gen: u64) -> (PathBuf, PathBuf) {
    (
        dir.join(format!("{NEXT_PREFIX}{gen}{NEXT_TMP_SUFFIX}")),
        dir.join(format!("{NEXT_PREFIX}{gen}")),
    )
}

/// 清理某次下载已落盘的临时与暂存文件。
pub fn cleanup_staged(dir: &Path, gen: u64) {
    let (tmp, next) = staged_paths(dir, gen);
    let _ = std::fs::remove_file(tmp);
    let _ = std::fs::remove_file(next);
}

/// 删除除 keep_gen 之外的编号暂存文件，以及旧版固定名 `SliPin.exe.next`。
pub fn cleanup_stale_staged(dir: &Path, keep_gen: u64) {
    let _ = std::fs::remove_file(dir.join(NEXT_NAME));
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else { continue };
            let Some(rest) = name.strip_prefix(NEXT_PREFIX) else { continue };
            let num = rest.strip_suffix(NEXT_TMP_SUFFIX).unwrap_or(rest);
            if num.parse::<u64>().is_ok_and(|g| g != keep_gen) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
}

/// 按编号从大到小挑出最近一次有效的 staged PE 文件。
pub fn pick_latest_staged(dir: &Path) -> Option<(u64, PathBuf)> {
    let mut cands: Vec<(u64, PathBuf)> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else { continue };
            let Some(num) = name.strip_prefix(NEXT_PREFIX) else { continue };
            if num.ends_with(NEXT_TMP_SUFFIX) {
                continue;
            }
            let Ok(gen) = num.parse::<u64>() else { continue };
            let path = entry.path();
            let valid = std::fs::read(&path)
                .map(|b| b.len() >= 1024 && b.starts_with(b"MZ"))
                .unwrap_or(false);
            if valid {
                cands.push((gen, path));
            }
        }
    }
    cands.sort_by(|a, b| b.0.cmp(&a.0));
    cands.into_iter().next()
}

/// 下载 zip、校验 SHA-256，并把其中 `SliPin.exe` 原子落盘为 `SliPin.exe.next.<gen>`。
pub fn download_and_stage(release: &ReleaseInfo, dir: &Path, gen: u64) -> Result<PathBuf, UpdateError> {
    let sum_bytes = http_get(&release.checksums_url, API_TIMEOUT_MS, 64 * 1024)?;
    let sums = String::from_utf8(sum_bytes).map_err(|e| UpdateError::BadResponse(e.to_string()))?;
    let expected = parse_checksums(&sums, &release.zip_name)
        .ok_or_else(|| UpdateError::MissingAsset(format!("{} 的校验和", release.zip_name)))?;
    let zip = http_get(&release.zip_url, DOWNLOAD_TIMEOUT_MS, MAX_ZIP_BYTES)?;
    let actual = hex_sha256(&zip);
    if actual != expected {
        return Err(UpdateError::ChecksumMismatch);
    }
    let (tmp, next) = staged_paths(dir, gen);
    extract_exe_from_zip(&zip, &tmp)?;
    std::fs::rename(&tmp, &next).map_err(|e| UpdateError::Io(e.to_string()))?;
    Ok(next)
}

#[cfg(windows)]
fn hex_sha256(data: &[u8]) -> String {
    let digest = Sha256::digest(data);
    let mut s = String::with_capacity(64);
    for b in digest {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

#[cfg(not(windows))]
fn hex_sha256(data: &[u8]) -> String {
    let _ = Sha256::digest(data);
    String::new()
}

/// 极简 ZIP 解析：从中央目录找 `SliPin.exe`（stored 或 deflate），验证 SHA 由调用方负责。
/// 只接受大于 1KB 且以 `MZ` 开头的 PE 文件，避免把损坏包落盘。
pub fn extract_exe_from_zip(zip: &[u8], out: &Path) -> Result<(), UpdateError> {
    let eocd = find_eocd(zip).ok_or_else(|| UpdateError::BadZip("找不到中央目录".into()))?;
    let count = u16::from_le_bytes([zip[eocd + 10], zip[eocd + 11]]) as usize;
    let mut cd = u32::from_le_bytes([zip[eocd + 16], zip[eocd + 17], zip[eocd + 18], zip[eocd + 19]])
        as usize;
    for _ in 0..count {
        if cd + 46 > zip.len() || &zip[cd..cd + 4] != b"PK\x01\x02" {
            return Err(UpdateError::BadZip("中央目录损坏".into()));
        }
        let method = u16::from_le_bytes([zip[cd + 10], zip[cd + 11]]);
        let comp_size =
            u32::from_le_bytes([zip[cd + 20], zip[cd + 21], zip[cd + 22], zip[cd + 23]]) as usize;
        let uncomp_size =
            u32::from_le_bytes([zip[cd + 24], zip[cd + 25], zip[cd + 26], zip[cd + 27]]) as usize;
        let name_len = u16::from_le_bytes([zip[cd + 28], zip[cd + 29]]) as usize;
        let extra_len = u16::from_le_bytes([zip[cd + 30], zip[cd + 31]]) as usize;
        let comment_len = u16::from_le_bytes([zip[cd + 32], zip[cd + 33]]) as usize;
        let local_off =
            u32::from_le_bytes([zip[cd + 42], zip[cd + 43], zip[cd + 44], zip[cd + 45]]) as usize;
        let name_end = cd + 46 + name_len;
        if name_end > zip.len() {
            return Err(UpdateError::BadZip("文件名越界".into()));
        }
        if &zip[cd + 46..name_end] == EXE_NAME.as_bytes() {
            let data = inflate_local_entry(zip, local_off, method, comp_size, uncomp_size)?;
            if data.len() < 1024 || !data.starts_with(b"MZ") {
                return Err(UpdateError::BadZip("SliPin.exe 不是有效的 PE 文件".into()));
            }
            std::fs::write(out, &data).map_err(|e| UpdateError::Io(e.to_string()))?;
            return Ok(());
        }
        cd = name_end + extra_len + comment_len;
    }
    Err(UpdateError::BadZip("压缩包内没有 SliPin.exe".into()))
}

fn find_eocd(zip: &[u8]) -> Option<usize> {
    let start = zip.len().saturating_sub(22 + 65535);
    for i in (start..zip.len().saturating_sub(21)).rev() {
        if &zip[i..i + 4] == b"PK\x05\x06" {
            let comment_len = u16::from_le_bytes([zip[i + 20], zip[i + 21]]) as usize;
            if i + 22 + comment_len == zip.len() {
                return Some(i);
            }
        }
    }
    None
}

fn inflate_local_entry(
    zip: &[u8],
    local_off: usize,
    method: u16,
    comp_size: usize,
    uncomp_size: usize,
) -> Result<Vec<u8>, UpdateError> {
    if local_off + 30 > zip.len() || &zip[local_off..local_off + 4] != b"PK\x03\x04" {
        return Err(UpdateError::BadZip("本地文件头损坏".into()));
    }
    let name_len = u16::from_le_bytes([zip[local_off + 26], zip[local_off + 27]]) as usize;
    let extra_len = u16::from_le_bytes([zip[local_off + 28], zip[local_off + 29]]) as usize;
    let start = local_off + 30 + name_len + extra_len;
    let end = start
        .checked_add(comp_size)
        .ok_or_else(|| UpdateError::BadZip("长度溢出".into()))?;
    if end > zip.len() {
        return Err(UpdateError::BadZip("数据区越界".into()));
    }
    let raw = &zip[start..end];
    match method {
        0 => Ok(raw.to_vec()),
        8 => {
            let mut dec = flate2::read::DeflateDecoder::new(raw);
            let mut out = Vec::with_capacity(uncomp_size.min(MAX_ZIP_BYTES));
            dec.by_ref()
                .take((MAX_ZIP_BYTES + 1) as u64)
                .read_to_end(&mut out)
                .map_err(|e| UpdateError::BadZip(e.to_string()))?;
            if out.len() > MAX_ZIP_BYTES || out.len() != uncomp_size {
                return Err(UpdateError::BadZip("解压长度不符".into()));
            }
            Ok(out)
        }
        other => Err(UpdateError::BadZip(format!("不支持的压缩方法 {other}"))),
    }
}

/// 拆出 URL 的 (是否 HTTPS、主机、端口、路径+查询)。
pub(crate) fn parse_url(url: &str) -> Result<(bool, String, u16, String), UpdateError> {
    let (scheme, rest) = url
        .split_once("://")
        .ok_or_else(|| UpdateError::Http(format!("非法 URL：{url}")))?;
    let secure = match scheme {
        "https" => true,
        "http" => false,
        _ => return Err(UpdateError::Http(format!("不支持的协议：{scheme}"))),
    };
    let (authority, path) = rest
        .split_once('/')
        .ok_or_else(|| UpdateError::Http(format!("URL 缺少路径：{url}")))?;
    let (host, port) = if let Some((h, p)) = authority.rsplit_once(':') {
        let port = p
            .parse::<u16>()
            .map_err(|_| UpdateError::Http(format!("非法端口：{p}")))?;
        (h, port)
    } else {
        (authority, if secure { 443 } else { 80 })
    };
    if host.is_empty() {
        return Err(UpdateError::Http(format!("URL 缺少主机：{url}")));
    }
    Ok((secure, host.to_owned(), port, format!("/{path}")))
}

#[cfg(windows)]
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
fn http_get(url: &str, timeout_ms: i32, max_bytes: usize) -> Result<Vec<u8>, UpdateError> {
    use std::ffi::c_void;
    use std::ptr;

    let (secure, host, port, path) = parse_url(url)?;
    unsafe {
        let agent = wide(USER_AGENT);
        let session = WinHttpOpen(
            agent.as_ptr(),
            WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
            ptr::null(),
            ptr::null(),
            0,
        );
        if session.is_null() {
            return Err(UpdateError::Http("WinHttpOpen 失败".into()));
        }
        WinHttpSetTimeouts(session, 3000, timeout_ms, timeout_ms, timeout_ms);
        let host_w = wide(&host);
        let connect = WinHttpConnect(session, host_w.as_ptr(), port, 0);
        if connect.is_null() {
            WinHttpCloseHandle(session);
            return Err(UpdateError::Http(format!("无法连接 {host}:{port}")));
        }
        let method = wide("GET");
        let path_w = wide(&path);
        let flags = if secure { WINHTTP_FLAG_SECURE } else { 0 };
        let request = WinHttpOpenRequest(
            connect,
            method.as_ptr(),
            path_w.as_ptr(),
            ptr::null(),
            ptr::null(),
            ptr::null(),
            flags,
        );
        if request.is_null() {
            WinHttpCloseHandle(connect);
            WinHttpCloseHandle(session);
            return Err(UpdateError::Http("WinHttpOpenRequest 失败".into()));
        }
        let result = (|| {
            // User-Agent 头：GitHub API 强制要求，且便于服务端识别客户端版本。
            let headers: Vec<u16> = "User-Agent: "
                .encode_utf16()
                .chain(USER_AGENT.encode_utf16())
                .chain("\r\nAccept: application/vnd.github+json\r\n".encode_utf16())
                .chain(std::iter::once(0))
                .collect();
            if WinHttpSendRequest(
                request,
                headers.as_ptr(),
                (headers.len() - 1) as u32,
                ptr::null(),
                0,
                0,
                0,
            ) == 0
            {
                return Err(UpdateError::Http("WinHttpSendRequest 失败".into()));
            }
            if WinHttpReceiveResponse(request, ptr::null_mut()) == 0 {
                return Err(UpdateError::Http("WinHttpReceiveResponse 失败".into()));
            }
            let mut status: u32 = 0;
            let mut buf_len = std::mem::size_of::<u32>() as u32;
            if WinHttpQueryHeaders(
                request,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                ptr::null(),
                &mut status as *mut u32 as *mut c_void,
                &mut buf_len,
                ptr::null_mut(),
            ) == 0
                || !(200..300).contains(&status)
            {
                return Err(UpdateError::Http(format!("HTTP 状态码 {status}")));
            }
            let mut out: Vec<u8> = Vec::new();
            loop {
                let mut avail: u32 = 0;
                if WinHttpQueryDataAvailable(request, &mut avail) == 0 {
                    return Err(UpdateError::Http("WinHttpQueryDataAvailable 失败".into()));
                }
                if avail == 0 {
                    break;
                }
                let want = (avail as usize).min(65536);
                let room = max_bytes.saturating_sub(out.len());
                if room == 0 {
                    return Err(UpdateError::Http("响应体超过大小上限".into()));
                }
                let take = want.min(room);
                let mut chunk = vec![0u8; take];
                let mut got: u32 = 0;
                if WinHttpReadData(
                    request,
                    chunk.as_mut_ptr() as *mut c_void,
                    take as u32,
                    &mut got,
                ) == 0
                {
                    return Err(UpdateError::Http("WinHttpReadData 失败".into()));
                }
                if got == 0 {
                    break;
                }
                out.extend_from_slice(&chunk[..got as usize]);
            }
            Ok(out)
        })();
        WinHttpCloseHandle(request);
        WinHttpCloseHandle(connect);
        WinHttpCloseHandle(session);
        result
    }
}

#[cfg(not(windows))]
fn http_get(url: &str, _timeout_ms: i32, _max_bytes: usize) -> Result<Vec<u8>, UpdateError> {
    Err(UpdateError::Http(format!("当前平台不支持 WinHTTP：{url}")))
}

#[cfg(windows)]
fn win_move(from: &Path, to: &Path) -> bool {
    unsafe {
        let a = wide(&from.to_string_lossy());
        let b = wide(&to.to_string_lossy());
        MoveFileExW(
            a.as_ptr(),
            b.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        ) != 0
    }
}

fn update_log(dir: &Path, msg: &str) {
    let _ = std::fs::write(dir.join("update.log"), format!("{msg}\n"));
}

/// 等待主进程真正退出以释放 exe 文件锁。
#[cfg(windows)]
fn wait_for_parent(parent_pid: u32, timeout_ms: u32) {
    if parent_pid == 0 {
        return;
    }
    unsafe {
        let h = OpenProcess(PROCESS_SYNCHRONIZE, 0, parent_pid);
        if !h.is_null() {
            windows_sys::Win32::System::Threading::WaitForSingleObject(h, timeout_ms);
            CloseHandle(h);
        }
    }
}

/// `--apply-update <pid>` 入口：由主程序在退出前启动，返回进程退出码。
/// 不使用单实例互斥量、不加载用户数据、不创建托盘窗口。
pub fn apply_pending_update(parent_pid: u32) -> i32 {
    let exe_path = match std::env::current_exe() {
        Ok(p) => p,
        Err(_) => return 10,
    };
    let dir = match exe_path.parent() {
        Some(d) => d.to_path_buf(),
        None => return 10,
    };
    let exe = dir.join(EXE_NAME);
    let bak = dir.join(BAK_NAME);
    // 取编号最大的有效 staged 文件；已取消的旧代次只删自己那份，不会干扰它。
    let Some((chosen_gen, next)) = pick_latest_staged(&dir) else {
        update_log(&dir, "更新中止：SliPin.exe.next.* 不存在或不是有效的 PE 文件");
        return 11;
    };

    #[cfg(windows)]
    wait_for_parent(parent_pid, WAIT_EXIT_MS);

    #[cfg(windows)]
    {
        let _ = std::fs::remove_file(&bak);
        if !win_move(&exe, &bak) {
            let err = unsafe { GetLastError() };
            update_log(
                &dir,
                &format!("更新中止：无法备份旧版（GetLastError={err}）。请确认目录可写，或手动用 {BAK_NAME} 恢复"),
            );
            return 12;
        }
        if !win_move(&next, &exe) {
            let err = unsafe { GetLastError() };
            let _ = win_move(&bak, &exe);
            update_log(
                &dir,
                &format!("更新中止：无法写入新版（GetLastError={err}），已还原旧版"),
            );
            return 13;
        }
        unsafe {
            let exe_w = wide(&exe.to_string_lossy());
            let mut cmd = exe_w.clone();
            cmd.pop();
            cmd.push(0);
            let mut si: STARTUPINFOW = std::mem::zeroed();
            si.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
            let mut pi: std::mem::MaybeUninit<
                windows_sys::Win32::System::Threading::PROCESS_INFORMATION,
            > = std::mem::MaybeUninit::zeroed();
            let ok = CreateProcessW(
                exe_w.as_ptr(),
                cmd.as_mut_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                0,
                0,
                std::ptr::null(),
                std::ptr::null(),
                &si,
                pi.as_mut_ptr(),
            );
            if ok == 0 {
                let err = GetLastError();
                update_log(&dir, &format!("新版已就位，但重启失败（GetLastError={err}），请手动运行 SliPin.exe"));
                return 14;
            }
            let pi = pi.assume_init();
            CloseHandle(pi.hProcess);
            CloseHandle(pi.hThread);
        }
        cleanup_stale_staged(&dir, chosen_gen);
        let _ = std::fs::remove_file(&dir.join("update.log"));
        return 0;
    }

    #[cfg(not(windows))]
    {
        let _ = (parent_pid, &exe, &bak, chosen_gen);
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn staged_paths_are_isolated_per_generation() {
        let dir = std::env::temp_dir();
        let (tmp1, next1) = staged_paths(&dir, 1);
        let (tmp2, next2) = staged_paths(&dir, 2);
        assert_ne!(tmp1, tmp2);
        assert_ne!(next1, next2);
        assert_ne!(tmp1, next1);
    }

    #[test]
    fn pick_latest_staged_prefers_highest_valid_pe() {
        let dir = std::env::temp_dir().join(format!("slipin_stage_test_{}", crate::store::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut pe = vec![0u8; 1024];
        pe[0] = b'M';
        pe[1] = b'Z';
        let (_, next2) = staged_paths(&dir, 2);
        std::fs::write(&next2, &pe).unwrap();
        let (_, next5) = staged_paths(&dir, 5);
        std::fs::write(&next5, &pe).unwrap();
        let (tmp9, _) = staged_paths(&dir, 9);
        std::fs::write(&tmp9, &pe).unwrap();
        assert_eq!(pick_latest_staged(&dir), Some((5, next5.clone())));
        cleanup_stale_staged(&dir, 5);
        assert!(next5.exists());
        assert!(!next2.exists());
        assert!(!tmp9.exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn version_compare_handles_three_digits_and_prefix() {
        assert_eq!(parse_version("v1.1.0"), Some((1, 1, 0)));
        assert_eq!(parse_version("1.10.2"), Some((1, 10, 2)));
        assert_eq!(parse_version("1.2"), None);
        assert_eq!(parse_version("v1.2.0-rc1"), None);
        assert!(!is_newer("1.1.0", "1.1.0"));
        assert!(is_newer("1.1.0", "1.2.0"));
        assert!(is_newer("1.9.0", "1.10.0"));
        assert!(!is_newer("1.10.0", "1.9.0"));
        assert!(!is_newer("1.1.0", "bad"));
    }

    #[test]
    fn parse_release_json_reads_assets_and_ignores_prerelease() {
        let json = r#"{
          "tag_name": "v1.2.0",
          "prerelease": false,
          "body": "修复若干问题",
          "html_url": "https://github.com/lazyskyz/SliPin/releases/tag/v1.2.0",
          "assets": [
            {"name": "SliPin-1.2.0-win64.zip", "browser_download_url": "https://example.test/zip"},
            {"name": "checksums.txt", "browser_download_url": "https://example.test/sums"}
          ]
        }"#;
        let r = parse_release_json(json).unwrap();
        assert_eq!(r.version, "1.2.0");
        assert_eq!(r.zip_url, "https://example.test/zip");
        assert_eq!(r.checksums_url, "https://example.test/sums");
        assert!(parse_release_json(&json.replace("\"prerelease\": false", "\"prerelease\": true")).is_err());
        assert!(parse_release_json(&json.replace("\"tag_name\": \"v1.2.0\"", "\"tag_name\": \"nope\"")).is_err());
    }

    #[test]
    fn parse_checksums_matches_basename_and_binary_prefix() {
        let text = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef  SliPin-1.2.0-win64.zip\nabc  SliPin-1.1.0-win64.zip\n";
        assert_eq!(
            parse_checksums(text, "SliPin-1.2.0-win64.zip").as_deref(),
            Some("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef")
        );
        assert_eq!(
            parse_checksums(
                "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef *SliPin-1.2.0-win64.zip\n",
                "SliPin-1.2.0-win64.zip"
            )
            .as_deref(),
            Some("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef")
        );
    }

    #[test]
    fn parse_checksums_skips_blank_and_comment_lines() {
        let text = "\n  # checksums\n\n0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef  SliPin-1.2.0-win64.zip\n";
        assert_eq!(
            parse_checksums(text, "SliPin-1.2.0-win64.zip").as_deref(),
            Some("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef")
        );
    }

    #[test]
    fn parse_url_supports_http_and_https() {
        assert_eq!(
            parse_url("https://api.github.com/repos/a/b/releases/latest").unwrap(),
            (true, "api.github.com".into(), 443, "/repos/a/b/releases/latest".into())
        );
        assert_eq!(
            parse_url("http://127.0.0.1:8765/latest").unwrap(),
            (false, "127.0.0.1".into(), 8765, "/latest".into())
        );
        assert!(parse_url("ftp://x/y").is_err());
    }
}

