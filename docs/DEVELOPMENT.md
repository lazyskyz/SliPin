# SliPin 开发说明（简体中文）

[返回 README](../README.md) | [English](DEVELOPMENT.en.md)

面向开发者与维护者：完整功能实现口径、依赖选型、文件结构、构建命令与 Win+D 免疫原理。
普通用户请看程序内置「使用说明」（齿轮菜单 → 使用说明…）或 [README](../README.md)。

---
## 一、功能实现对照（详细口径）

| # | 功能 | 说明 |
|---|---|---|
| 1 | 多便签 | 新建 / 拖动 / 缩放 / 删除，每张便签一个独立原生窗口 |
| 2 | **锁定到桌面 · Win+D 免疫** | 锁定态便签 owner 挂到桌面 `SHELLDLL_DefView` + `WS_EX_TOOLWINDOW` + Z 序贴底；按 Win+D 不缩小隐藏，解除锁定后恢复普通窗口行为 |
| 3 | **八色便签纸 + 三色配套墨色** | 八色等宽两行：上排 明黄 `#FBC641` / 驼棕 `#B9956A` / 藕粉 `#F0C9CF` / 黑板绿 `#274C43`；下排 钴蓝 `#00489B` / 酒红 `#A62B43` / 蓝色 `#C6E1F4` / 紫色 `#DED5F2`；配套三色字体：纯黑 `#000000`（默认）、靛墨蓝 `#23395B`（冷调深墨，适合浅纸 7.3–9.6:1）、象牙白 `#FFF6E8`（暖调浅墨，适合钴蓝 8.2:1、酒红 6.4:1 与黑板绿 8.9:1）；钴蓝与酒红深纸默认自动改用纯白 `#FFFFFF` 字，黑板绿默认改用粉笔白 `#E6E4D8`（7.48:1）；格式栏与边框按纸面压暗 6% / 15% 派生；黑板绿成套绑定系统「楷体」（`simkai`；用户手动改过字体/字色则不覆盖）；新建便签默认行间距 1.25× |
| 4 | **Better Stickies 风格编辑窗体** | 纸面从窗口上沿 3px 起、四角圆角；顶部 30px 是纸面自带的工具条留白（展示态空着），悬停/编辑态浮出矢量图标工具条（修改时间/删/齿轮设置/置顶/图钉/眼睛斜线/关闭）+ 底部格式栏（随纸面压暗一档的柔和同色系，标题级别下拉/列表下拉/B/I/删除线/链接/插入表格/清除格式/铃铛/+），整块纸面都是编辑区、无标签栏无横线；按钮全部真功能 |
| 4b | **便签设置面板** | 齿轮打开：字体、字号、文本颜色、背景颜色、不透明度、宽高、锁定纵横比、搜索便签中心；按便签保存 |
| 4c | **正文可见切换** | 顶部眼睛斜线按钮切换正文显示/隐藏（纸面仍在），隐藏后仍可编辑恢复 |
| 5 | **三态由鼠标自然驱动** | 鼠标离开→保存并回展示态（零 UI 纯黄纸面，编辑框同时释放键盘焦点）；进入→悬停态（纸面顶部留白浮出工具条 + 四角圆弧折线）；点一下黄块→编辑态（光标即激活在末尾）；右键菜单始终可用 |
| 6 | 窗口尺寸与首次位置 | 新建便签默认 **413×333**（照原型）、默认字号 **18**、默认颜色 **明黄**；只有 exe 无任何配置时，首张便签中心定位在屏幕水平中点、垂直自上而下 0.618 处；四边四角拖动缩放，尺寸按便签持久化。已取消折叠功能 |
| 7 | 隐藏 / 托盘恢复 | 托盘菜单：新建便签 / 显示全部 / 全部隐藏 / 便签场景（含管理场景） / 打开便签 / 回收站 (N) / 开机自动启动 / 退出；左键托盘 = 显示全部 |
| 8 | **单实例** | `CreateMutexW` 防多开；重复启动不新建窗口，通过命名事件唤醒原实例并把窗口前置 |
| 9 | **有序列表编号规范化** | 保存时只重排已有编号的 Markdown 有序列表（支持缩进层级、`1.` / `1)`、跳过代码围栏），不会给普通行自动编号 |
| 10 | **Markdown** | 正文标准 Markdown；**编辑态原地即时呈现**（标记符淡化，标题/粗体/斜体/删除线/高亮/行内代码/列表即时生效，光标不错位），展示态轻量渲染 |
| 11 | **多尺寸图标** | 明黄便签 + 红色回形针 + 松石青 / 蓝色 / 紫色叠层（四角圆角、无折角）的图标素材，`resources/make_icons.py` 纯标准库抠掉网点白底、按主体裁方、盒式缩放成 16/24/32/48/64/128/256 的 BMP 帧 ICO；exe 图标与托盘图标同源 |
| 12 | 无装饰窗体 | 无系统标题栏，纸面四角圆角由透明视口露出桌面；锁定态靠原生窗口样式体现 |
| 13 | 窗口置顶 | 右键可切换置顶（与锁定互斥，锁定优先） |
| 14 | DPI / 开机自启 | manifest 声明 PerMonitorV2；仅系统托盘右键菜单可开关 HKCU Run 自启 |
| 15 | 防抖自动保存 | 改动后 700ms 落盘，重启恢复位置 / 尺寸 / 颜色 / 文字 / 锁定态 |
| 16 | **单份正文** | 一张便签对应一份 Markdown 正文（`slips/<id>.md`），右键「重命名便签…」可改标题；无多页、无标签栏 |
| 17 | **复选框列表** | 底栏「列表 ▾ → ⭕ 任务列表」插入 `- [ ]`（独立 ☑ 按钮已移除，勾选等价给整行加删除线），展示态渲染 ☐/☑ |
| 18 | **统一行内提醒 + 提醒清单** | 点底栏 🔔 打开「提醒清单」，固定宽 300px 竖长条、高度随条目数自适应，贴靠触发便签外侧 12px 并自动避让所有可见便签（右 → 左 → 下 → 上），跨所有便签按到期时间集中列出全部行内 `@时间` 提醒，点「跳转」定位到对应便签/行、点「清除」移除标记；清单底部可为光标所在行快捷设「5 分钟后 / 1 小时后 / 明日此刻 / 后日此刻 / 下周此刻（+7 天同星期几，按一刻钟（15 分钟）向下取整，如 19:46 → 19:45、19:27 → 19:15）/ 自定义…」（月历 + 时/分），点预设写入后进入编辑态并选中两位分钟便于直接改分，亦可清除本行。`Ctrl+Shift+Y` 打开当前行的提醒快捷菜单（含「提醒清单…」），再点「提醒清单…」进入；也可手写 `@HH:MM` / `@MM-DD HH:MM` / `@YYYY-MM-DD HH:MM`（如 `- [ ] 交报表 @18:30`）。每条独立到期、弹窗显示该行原文，勾选 `- [x]` 即取消；右键显示最近一条及总数；旧版提醒自动迁移为行内待办；清单底部可切换**提醒声音**（静音 / 清脆单音 / 双音叮咚 / 柔和三连音）并试听，默认静音，到期弹窗同时按所选音色播放，纯内存 PCM 合成、不依赖系统声音方案，设置写入 `settings.yaml` 的 `reminder_sound`。清单支持「全部 / 仅隐藏 / 今天剩余时间内」筛选（默认口径 `soon_mode: end_of_today`，清单仍默认选中「全部」；双击该按钮打开就地浮层，可在「时长 1～24 小时、步长 1」与「截止时刻 12:00 前 / 18:00 前 / 今天剩余（已过顺延次日）」间切换，± / 输入小时数调整，Enter 或点击外部生效并写入 `settings.yaml` 的 `soon_mode` 与 `soon_window_minutes`，Esc 仅取消编辑不关清单；编辑中仅在内存实时预览），隐藏便签来源标「（隐藏）」、已确认条目标弱色「已提醒」；到期弹自绘窗口，可点「知道了」或「稍后提醒（N 分钟）」（清单底部设 0～60 分钟，默认 9；0 = 关闭且该项变弱色，可多次顺延，设置写入 `settings.yaml` 的 `snooze_minutes`）。已确认接收的提醒持久化于 `reminders.yaml`，重启不再重复弹；程序关闭期间漏掉的提醒、已到重响时刻的稍后提醒与未确认就关闭的弹窗在下次启动合并为一个「错过的提醒」窗口补弹一次（`@HH:MM` 跨多天关机只补最近一次） |
| 19 | **便签中心搜索** | 齿轮设置面板打开，按标题或正文搜索所有便签 |
| 20 | **文字缩放（Windows 记事本规则）** | 展示态/编辑态均可：Ctrl+滚轮每格 ±10%，Ctrl+`=` / Ctrl+小键盘`+` 放大、Ctrl+`-` / Ctrl+小键盘`-` 缩小同样 ±10%，Ctrl+`0` / Ctrl+小键盘`0` 恢复 100%；范围 10%～500%。只改文字显示，不改窗体大小、不改便签存档字号 |
| 21 | **Ctrl+Alt+N 新建** | 全局热键，任意应用中按下即新建便签 |
| 22 | 点击进编辑 / 拖动缩放 | 点一下黄块进编辑态（光标落末尾）；**四边 + 四角**拖动改变窗口尺寸，展示态与编辑态都支持（四角以圆弧折线提示） |
| 23 | **字体 / 字号** | 齿轮「便签设置…」中选系统字体与字号下拉（8/10/12/14/16/18/20/24/28/32/40），底栏不再常驻 `Aa` 按钮；字体按需加载、按便签持久化，西文字体自动补中文兜底 |
| 24 | **窗口位置自愈** | 存档坐标跑到屏幕外时启动即拉回可见区并写回存档；每帧过滤异常坐标回写；运行中窗口被摆到屏幕外时 400ms 内静默拉回 |
| 25 | **B / I 作用于选区** | 选中文字点「B」「I」用 `**` / `*` 包住选区（不再追加到末尾）；无选区时在光标处插入占位文字并保持选中，直接打字即可替换 |
| 26 | **双击修饰键临时看便签（可改绑）** | 默认 350ms 内连按两次 Alt，把所有已钉在桌面的便签临时提到顶层看一眼（不抢焦点、不写存档）；按 Esc 退回桌面原底层位置与原坐标，即使提起期间拖动过也能还原。临时提起期间右键菜单的钉住行改显示「退回桌面」（不显示快捷键、不改钉住存档）；在「快捷键设置 → 临时提起便签」中可改：双击提起键（Alt / Ctrl / Shift / Win）、双击间隔（150～1500ms）、退回桌面键（Esc / F1～F12 / ` 等），写入 `hotkeys.yaml` 的 `peek` 段，改后即时生效、重启保留 |
| 27 | **内置双语使用说明** | 由齿轮菜单「使用说明…」/ `User Guide…` 打开（「关于 SliPin」窗口仅展示版本与署名）；`docs/help_zh-cn.md`、`docs/help_en.md` 编译期内嵌，单文件便携，随语言切换即时生效 |
| 28 | **回收站 + 7 天缓冲** | 顶部工具栏垃圾桶需 3 秒内连点两次确认；右键菜单「删除此便签」与 `Ctrl+Shift+Del` 单次触发即移入 `trash/` 而非立即销毁；托盘「回收站 (N)」与删除后「已移到回收站 · 查看」提示均可打开回收站窗口，每条一行显示标题 / 删除时间 / 剩余天数，复选框支持单个或批量还原、彻底删除，另有全选与清空；还原完整恢复位置/颜色/字号/锁定/置顶与正文；启动时与运行中每 2 小时扫描一次，7 天前条目自动彻底删除 |

### 数据位置（便携）

数据与 `exe` 同目录；迁移到新电脑可直接复制整个目录。卸载 = 删除 `exe` + `slipin.yaml` + `settings.yaml` + `hotkeys.yaml` + `scenes.yaml` + `reminders.yaml` + `slips/` + `trash/`（若开启自启，再删注册表 `SliPin` Run 项）。

```
SliPin/
├── SliPin.exe            # 单文件，约 5 MB
├── slipin.yaml           # 便签元数据（位置/尺寸/颜色/钉住/置顶等）
├── settings.yaml         # 全局设置（如字体字号、语言）
├── hotkeys.yaml          # 快捷键绑定
├── scenes.yaml           # 便签工作区快照
├── reminders.yaml        # 提醒已确认 / 稍后提醒 / 漏弹心跳状态
├── slips/
│   └── nXXXX.md           # 便签正文（纯 Markdown，一张便签一份）
└── trash/                 # 回收站：7 天缓冲，到期自动彻底删除
    ├── nXXXX.md           # 被删便签正文
    └── nXXXX.yaml         # 完整元数据 + deleted_at（Unix 秒）
```

旧版 `index.yaml` / `notes/` / `stickys/` / `desktopsticky.yaml` 以及多页存档 `nXXXX_tN.md` 会在启动时自动迁移到 `slipin.yaml` / `slips/`，不丢数据。

---

## 二、依赖选型

| crate | 版本 | 用途 |
|---|---|---|
| `eframe` | 0.38 | 窗口 / 事件循环 / 多视口；只启 `glow` + `default_fonts`，避免 wgpu 全家桶 |
| `egui` | 0.38 | UI 绘制、右键菜单、TextEdit、LayoutJob |
| `tray-icon` | 0.28 | 系统托盘（内部自带 `muda` 0.22 菜单） |
| `pulldown-cmark` | 0.13 | Markdown 解析（mdBook 同款） |
| `serde` / `serde_yaml` | 1 / 0.9 | `slipin.yaml` 元数据 |
| `windows-sys` | 0.61 | 微软官方精简 Win32 绑定（单实例 / 桌面 owner / 样式 / 注册表 / WinHTTP / MoveFileExW） |
| `sha2` / `flate2` | 0.10 / 1 | 自动更新的 SHA-256 校验与 zip 内 exe 的 deflate 解压（纯 Rust，仅 `miniz_oxide` 后端） |
| `embed-resource` | 3 | 构建期把 ico + manifest 编进 exe |

不引入 `tokio`、随机数、字体打包、任何美化库。中文字体运行时从 `C:\Windows\Fonts` 加载，不打包字体文件。

---

## 三、文件结构

```
SliPin/
├── Cargo.toml              # 依赖 + release 体积优化
├── Cargo.lock              # 锁定版本
├── .cargo/config.toml      # target = x86_64-pc-windows-gnu + 静态 CRT
├── build.rs                # windres 嵌入 app.rc
├── app.rc                  # 图标 + DPI manifest 资源脚本
├── resources/
│   ├── icon_source.png     # 用户提供的图标原图 (1536x1536)
│   ├── app.ico             # 多尺寸图标 (16..256，BMP 帧)
│   ├── app.manifest        # PerMonitorV2 + Win10/11 兼容声明
│   ├── tray32.rgba         # 32x32 RGBA 运行时图标
│   ├── preview_*.png       # 16/32/48/256 预览
│   └── make_icons.py       # 图标生成脚本（纯标准库，可重跑）
├── docs/
│   ├── help_zh-cn.md       # 程序内置简体中文使用说明（include_str! 内嵌）
│   ├── help_en.md          # 程序内置英文使用说明（include_str! 内嵌）
│   ├── DEVELOPMENT.md      # 开发说明（简体中文）
│   ├── DEVELOPMENT.en.md   # 开发说明（English）
│   ├── QA.md               # 验收记录与发布追溯（简体中文）
│   └── QA.en.md            # 验收记录与发布追溯（English）
├── src/
│   ├── main.rs             # --apply-update 分流 / 单实例 / 数据 / 托盘 / 启动 eframe
│   ├── update.rs           # WinHTTP 版本检查、SHA-256 校验、zip 提取、helper 替换
│   ├── app.rs              # eframe::App：多视口调度、托盘命令、守护、防抖保存
│   ├── note.rs             # Note / NoteColor / Mode
│   ├── reminder.rs         # 行内 @时间 解析、逐条到期、漏弹判定与 reminders.yaml 状态
│   ├── sound.rs            # 纯内存 PCM 提醒音色合成（静音 / 单音 / 双音 / 三连音）
│   ├── store.rs            # slipin.yaml + slips/*.md、旧布局迁移、有序列表重编号、单元测试
│   ├── ui/
│   │   ├── mod.rs          # NoteAction 动作枚举
│   │   ├── note_view.rs    # 色纸 / 图钉 / 拖动 / 三态分发 / 右键菜单
│   │   ├── editor_view.rs  # Better Stickies 风格编辑态（工具条/编辑区/格式栏）
│   │   ├── settings_view.rs # 笔记设置面板（字体/字号/颜色/背景/尺寸）
│   │   ├── reminder_view.rs # 提醒清单（筛选/已提醒/声音/稍后提醒）与自定义日期时间选择器
│   │   ├── reminder_popup.rs # 自绘到期提醒弹窗与启动漏弹汇总窗口
│   │   ├── trash_view.rs   # 回收站窗口（一行一条 + 复选批量还原/彻底删除）
│   │   ├── fonts.rs        # Windows 字体注册表（按需加载为 egui 命名字体族）
│   │   ├── help_view.rs    # 内置双语使用说明视口（复用 markdown.rs 渲染）
│   │   ├── icons.rs        # 矢量图标（Painter 手绘，不依赖字体字形）
│   │   ├── menu.rs         # 右键菜单
│   │   └── markdown.rs     # Markdown → LayoutJob 渲染
│   └── platform/
│       ├── mod.rs
│       └── win32.rs        # 所有 unsafe Win32 封装 + 注册表单测
├── dist/                   # release 交付目录
├── README.md
└── README.en.md
```

---

## 四、开发环境准备

| 项 | 要求 |
|---|---|
| OS | Windows 11 x64 |
| Rust | `rustup update stable`（本项目 rustc 1.100.1 / cargo 1.100.1 验证通过；依赖要求 ≥ 1.95） |
| 工具链 | `rustup target add x86_64-pc-windows-gnu` |
| C 工具链 | MSYS2 `mingw-w64-x86_64-gcc` + `windres`（`C:\msys64\mingw64\bin` 加入 PATH） |
| 运行时 | 无。glow 用系统 `opengl32.dll`；静态 CRT 后只依赖 Windows 系统 DLL，不需要 VC++ 运行库 |

> 若 `rustc/cargo` 不在默认 PATH，Git Bash 下可先执行 `export PATH="$HOME/.cargo/bin:/c/msys64/mingw64/bin:$PATH"`（见下方命令）。
> `.cargo/config.toml` 已固定 target 与 `-C target-feature=+crt-static`，无需每次手写 `--target`；源码包不含任何本机绝对路径。

---

## 五、编译 / 打包 / 运行命令

```bash
# 进入工程
cd SliPin

# 让工具链可用（Git Bash / MSYS2）
export PATH="$HOME/.cargo/bin:/c/msys64/mingw64/bin:$PATH"

# 开发编译 / 调试运行
cargo build
cargo run

# 单元测试（143 项：Markdown 重编号 / 行内提醒 / 快捷键与场景 / 回收站 / 注册表自启等）
cargo test --target x86_64-pc-windows-gnu

# Release 编译（LTO + opt-level=z + strip + panic=abort + 静态 CRT）
cargo build --release --target x86_64-pc-windows-gnu

# Release 打包：单文件，无安装程序
mkdir -p dist
cp target/x86_64-pc-windows-gnu/release/SliPin.exe dist/

# 依赖检查：应只剩系统 DLL，无 VCRUNTIME / MSVCP
objdump -p dist/SliPin.exe | grep "DLL Name"

# 发布前脱敏检查：不得含构建机绝对路径 / 用户名（验收 .cargo/config.toml 的 --remap-path-prefix）
python check_release_exe.py dist/SliPin.exe
```

**发布前检查**：`cargo test`、`objdump` 依赖检查和 `check_release_exe.py` 脱敏检查全部通过后，才可生成 `SliPin-<版本>-win64.zip` 与 `checksums.txt`；zip 只放 exe 与中英 README、LICENSE，绝不放用户数据。

**运行说明**：双击与数据同目录的 `SliPin.exe` 即用。首次启动生成一张默认明黄空白便签（标题为「无标题」）；数据 `slipin.yaml` 与 `slips/*.md` 写在 exe 同目录并自动保存。右键便签操作，托盘图标可恢复被隐藏的便签。

---

## 六、Win+D 免疫原理

旧版用「定时检测 + 恢复最小化」对抗 Win+D，属于事后补救，会闪且不稳。本版用**根因免疫 + 非侵入兜底**：

1. 锁定态把窗口 owner 设为桌面 `SHELLDLL_DefView`（`SetWindowLongPtrW(GWLP_HWNDPARENT, defview)`）。Show Desktop 只处理任务栏列表里的普通应用窗口，桌面 owner 窗口不进入该列表。
2. `WS_EX_TOOLWINDOW` 摘除任务栏 / Alt+Tab 归属；`WindowLevel::AlwaysOnBottom` 让 Z 序贴底（**非 TOPMOST**），普通窗口可正常盖住它，不干扰其它软件。
3. 400ms 低频守护只做**幂等样式同步**；仅当窗口确实被隐藏/最小化时才用 `SW_SHOWNOACTIVATE` 静默恢复并贴回底层。正常状态不下发任何 `SetWindowPos`，因此**无屏幕频闪、不抢焦点**。
4. 明确不用 `SetParent`（实测会变成桌面子窗口导致不渲染、不收输入）。

> 关键修正：不能给所有便签设 `with_taskbar(false)`。winit 在 Windows 用 `ITaskbarList::DeleteTab` 实现，而 Show Desktop 只最小化任务栏列表里的窗口，那样会让**未锁定**便签也免疫，解除锁定就失去意义。本工程只有锁定态才摘除任务栏。

---

## 七、自动更新机制与发布契约

- **发布契约**：GitHub Release 的 `tag_name` 必须与 `Cargo.toml` 版本对应（如 `v1.1.0`）；每个 Release 必须同时附上 `SliPin-<版本>-win64.zip` 与 `checksums.txt`（每行 `<sha256>  <文件名>`），`prerelease` 不参与自动更新。
- **检查与下载**：`src/update.rs` 用系统 `WinHTTP` 请求 `https://api.github.com/repos/lazyskyz/SliPin/releases/latest`（带 `User-Agent`），复用 `serde_yaml::Value` 解析 JSON；默认 24 小时自动检查一次（开关与「跳过此版本」存于 `settings.yaml` 的 `auto_check_update` / `skipped_version`），网络失败静默、仅手动检查时提示。zip 下载后按 `checksums.txt` 校验 SHA-256，再从中央目录只提取 `SliPin.exe`（stored / deflate，校验 PE `MZ` 头）落盘为 `SliPin.exe.next`。
- **单 exe 双模式替换**：主进程保存便签、设置与提醒状态后，以 `SliPin.exe --apply-update <pid>` 启动同一 exe 的第二份实例并立即退出；该参数在 `main()` 最前分流，跳过单实例互斥量、数据加载与托盘。helper 等待主进程退出释放文件锁，把旧 exe 备份为 `SliPin.exe.bak`、把 `.next` 改名为 `SliPin.exe`，再拉起新版；失败时尝试还原并写 `update.log`，下次启动弹一次性提示。
- **数据安全**：整个流程只替换 exe，绝不写 `slipin.yaml`、`settings.yaml`、`hotkeys.yaml`、`scenes.yaml`、`reminders.yaml`、`slips/`、`trash/`。目录不可写时必须给出明确提示，不静默失败。
- **本地演练**：设置环境变量 `SLIPIN_UPDATE_BASE` 指向本地 HTTP 服务的 releases 端点（默认 `https://api.github.com/repos/lazyskyz/SliPin/releases`），即可用假清单、假 zip 与假 `checksums.txt` 在隔离目录完整演练，不打真实网络也不碰正式数据。
