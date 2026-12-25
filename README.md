# SliPin

> Slip it. Pin it.

**简体中文** | [English](README.en.md)

Windows 11 x64 便携桌面便签。Rust + egui/eframe 实现，**无需安装**，编译出的 `exe` 直接双击运行。

当前版本：**1.1.0**（SemVer：`Cargo.toml` 为唯一真源，构建时同步写入 exe 版本资源与「关于 SliPin」窗口）。程序内置中英双语「使用说明」（齿轮菜单 → 使用说明… / `User Guide…`），随界面语言切换；本 README 面向 GitHub 开发者，含编译方式、设计原理与本机验收记录。

---

## 一、功能清单

| # | 功能 | 说明 |
|---|---|---|
| 1 | 多便签 | 新建 / 拖动 / 缩放 / 删除，每张便签一个独立原生窗口 |
| 2 | **锁定到桌面 · Win+D 免疫** | 锁定态便签 owner 挂到桌面 `SHELLDLL_DefView` + `WS_EX_TOOLWINDOW` + Z 序贴底；按 Win+D 不缩小隐藏，解除锁定后恢复普通窗口行为 |
| 3 | **八色便签纸 + 三色配套墨色** | 八色等宽两行：上排 明黄 `#FBC641` / 驼棕 `#B9956A` / 黄色 `#FFE8A3` / 松石青 `#2E8B84`；下排 钴蓝 `#00489B` / 酒红 `#A62B43` / 蓝色 `#C6E1F4` / 紫色 `#DED5F2`；配套三色字体：纯黑 `#000000`（默认）、靛墨蓝 `#23395B`（冷调深墨，适合浅纸 7.3–9.6:1；松石青上纯黑 5.1:1）、象牙白 `#FFF6E8`（暖调浅墨，适合钴蓝 8.2:1 与酒红 6.4:1）；钴蓝与酒红深纸默认自动改用纯白 `#FFFFFF` 字；格式栏与边框按纸面压暗 6% / 15% 派生 |
| 4 | **Better Stickies 风格编辑窗体** | 纸面从窗口上沿 3px 起、四角圆角；顶部 30px 是纸面自带的工具条留白（展示态空着），悬停/编辑态浮出矢量图标工具条（修改时间/删/齿轮设置/置顶/图钉/眼睛斜线/关闭）+ 底部格式栏（随纸面压暗一档的柔和同色系，H1/H2/B/I/Aa/调色盘/复选框/列表/铃铛/+），整块纸面都是编辑区、无标签栏无横线；按钮全部真功能 |
| 4b | **便签设置面板** | 齿轮打开：字体、字号、文本颜色、背景颜色、不透明度、宽高、锁定纵横比、搜索便签中心；按便签保存 |
| 4c | **正文可见切换** | 顶部眼睛斜线按钮切换正文显示/隐藏（纸面仍在），隐藏后仍可编辑恢复 |
| 5 | **三态由鼠标自然驱动** | 鼠标离开→保存并回展示态（零 UI 纯黄纸面，编辑框同时释放键盘焦点）；进入→悬停态（纸面顶部留白浮出工具条 + 四角直角标）；点一下黄块→编辑态（光标即激活在末尾）；右键菜单始终可用 |
| 6 | 窗口尺寸与首次位置 | 新建便签默认 **413×333**（照原型）、默认字号 **18**、默认颜色 **明黄**；只有 exe 无任何配置时，首张便签中心定位在屏幕水平中点、垂直自上而下 0.618 处；四边四角拖动缩放，尺寸按便签持久化。已取消折叠功能 |
| 7 | 隐藏 / 托盘恢复 | 托盘菜单：新建便签 / 显示全部 / 全部隐藏 / 便签场景（含管理场景） / 打开便签 / 回收站 (N) / 开机自动启动 / 退出；左键托盘 = 显示全部 |
| 8 | **单实例** | `CreateMutexW` 防多开；重复启动不新建窗口，通过命名事件唤醒原实例并把窗口前置 |
| 9 | **有序列表编号规范化** | 保存时只重排已有编号的 Markdown 有序列表（支持缩进层级、`1.` / `1)`、跳过代码围栏），不会给普通行自动编号 |
| 10 | **Markdown** | 正文标准 Markdown；**编辑态原地即时呈现**（标记符淡化，标题/粗体/斜体/删除线/高亮/行内代码/列表即时生效，光标不错位），展示态轻量渲染 |
| 11 | **多尺寸图标** | 用户提供的黄色便签素材（红色回形针 / 绿红叠层 / 右下折角），`resources/make_icons.py` 纯标准库抠掉网点白底、按主体裁方、盒式缩放成 16/24/32/48/64/128/256 的 BMP 帧 ICO；exe 图标与托盘图标同源 |
| 12 | 无装饰窗体 | 无系统标题栏、无图钉装饰，纸面四角圆角由透明视口露出桌面；锁定态靠原生窗口样式体现 |
| 13 | 窗口置顶 | 右键可切换置顶（与锁定互斥，锁定优先） |
| 14 | DPI / 开机自启 | manifest 声明 PerMonitorV2；仅系统托盘右键菜单可开关 HKCU Run 自启 |
| 15 | 防抖自动保存 | 改动后 700ms 落盘，重启恢复位置 / 尺寸 / 颜色 / 文字 / 锁定态 |
| 16 | **单份正文** | 一张便签对应一份 Markdown 正文（`slips/<id>.md`），右键「重命名便签…」可改标题；无多页、无标签栏 |
| 17 | **复选框列表** | 底栏 ☑ 插入 `- [ ]`，展示态渲染 ☐/☑，勾选整行带删除线 |
| 18 | **统一行内提醒 + 提醒清单** | 点底栏 🔔 打开「提醒清单」，固定宽 300px 竖长条、高度随条目数自适应，贴靠触发便签外侧 12px 并自动避让所有可见便签（右 → 左 → 下 → 上），跨所有便签按到期时间集中列出全部行内 `@时间` 提醒，点「跳转」定位到对应便签/行、点「清除」移除标记；清单底部可为光标所在行快捷设 5/30/60 分钟或「自定义…」（月历 + 时/分）、清除本行。`Ctrl+Shift+R` 同样可进入；也可手写 `@HH:MM` / `@MM-DD HH:MM` / `@YYYY-MM-DD HH:MM`（如 `- [ ] 交报表 @18:30`）。每条独立到期、弹窗显示该行原文，勾选 `- [x]` 即取消；右键显示最近一条及总数；旧版提醒自动迁移为行内待办 |
| 19 | **便签中心搜索** | 齿轮设置面板打开，按标题或正文搜索所有便签 |
| 20 | **文字缩放（Windows 记事本规则）** | 展示态/编辑态均可：Ctrl+滚轮每格 ±10%，Ctrl+`=` / Ctrl+小键盘`+` 放大、Ctrl+`-` / Ctrl+小键盘`-` 缩小同样 ±10%，Ctrl+`0` / Ctrl+小键盘`0` 恢复 100%；范围 10%～500%。只改文字显示，不改窗体大小、不改便签存档字号 |
| 21 | **Ctrl+Alt+N 新建** | 全局热键，任意应用中按下即新建便签 |
| 22 | 点击进编辑 / 拖动缩放 | 点一下黄块进编辑态（光标落末尾）；**四边 + 四角**拖动改变窗口尺寸，展示态与编辑态都支持（右下角有小折角提示） |
| 23 | **字体 / 字号** | 底栏 `Aa` 菜单选系统字体与字号下拉（8/10/12/14/16/18/20/24/28/32/40），设置面板同样可改；字体按需加载、按便签持久化，西文字体自动补中文兜底 |
| 24 | **窗口位置自愈** | 存档坐标跑到屏幕外时启动即拉回可见区并写回存档；每帧过滤异常坐标回写；运行中窗口被摆到屏幕外时 400ms 内静默拉回 |
| 25 | **B / I 作用于选区** | 选中文字点「B」「I」用 `**` / `*` 包住选区（不再追加到末尾）；无选区时在光标处插入占位文字并保持选中，直接打字即可替换 |
| 26 | **双击修饰键临时看便签（可改绑）** | 默认 350ms 内连按两次 Alt，把所有已钉在桌面的便签临时提到顶层看一眼（不抢焦点、不写存档）；按 Esc 退回桌面原底层位置与原坐标，即使提起期间拖动过也能还原。在「快捷键设置 → 临时提起便签」中可改：双击提起键（Alt / Ctrl / Shift / Win）、双击间隔（150～1500ms）、退回桌面键（Esc / F1～F12 / ` 等），写入 `hotkeys.yaml` 的 `peek` 段，改后即时生效、重启保留 |
| 27 | **内置双语使用说明** | 齿轮菜单「使用说明…」/ `User Guide…` 与「关于 SliPin」窗口按钮均可打开；`docs/help_zh-cn.md`、`docs/help_en.md` 编译期内嵌，单文件便携，随语言切换即时生效 |
| 28 | **回收站 + 7 天缓冲** | 顶部工具栏垃圾桶需 3 秒内连点两次确认；右键菜单「删除此便签」与 `Ctrl+Shift+Del` 单次触发即移入 `trash/` 而非立即销毁；托盘「回收站 (N)」与删除后「已移到回收站 · 查看」提示均可打开回收站窗口，每条一行显示标题 / 删除时间 / 剩余天数，复选框支持单个或批量还原、彻底删除，另有全选与清空；还原完整恢复位置/颜色/字号/锁定/置顶与正文；启动时与运行中每 2 小时扫描一次，7 天前条目自动彻底删除 |

### 数据位置（便携）

数据与 `exe` 同目录；迁移到新电脑可直接复制整个目录。卸载 = 删除 `exe` + `slipin.yaml` + `settings.yaml` + `hotkeys.yaml` + `slips/` + `trash/`（若开启自启，再删注册表 `SliPin` Run 项）。

```
SliPin/
├── SliPin.exe            # 单文件，约 5 MB
├── slipin.yaml           # 便签元数据（位置/尺寸/颜色/钉住/置顶等）
├── settings.yaml         # 全局设置（如字体字号、语言）
├── hotkeys.yaml          # 快捷键绑定
├── scenes.yaml           # 便签工作区快照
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
| `windows-sys` | 0.61 | 微软官方精简 Win32 绑定（单实例 / 桌面 owner / 样式 / 注册表） |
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
│   └── help_en.md          # 程序内置英文使用说明（include_str! 内嵌）
├── src/
│   ├── main.rs             # 单实例 / 数据 / 托盘 / 启动 eframe
│   ├── app.rs              # eframe::App：多视口调度、托盘命令、守护、防抖保存
│   ├── note.rs             # Note / NoteColor / Mode
│   ├── reminder.rs         # 行内 @时间 标记解析、光标行写入与逐条到期计算
│   ├── store.rs            # slipin.yaml + slips/*.md、旧布局迁移、有序列表重编号、单元测试
│   ├── ui/
│   │   ├── mod.rs          # NoteAction 动作枚举
│   │   ├── note_view.rs    # 色纸 / 图钉 / 拖动 / 三态分发 / 右键菜单
│   │   ├── editor_view.rs  # Better Stickies 风格编辑态（工具条/编辑区/格式栏）
│   │   ├── settings_view.rs # 笔记设置面板（字体/字号/颜色/背景/尺寸）
│   │   ├── reminder_view.rs # 自定义提醒日期时间选择器（月历 + 时/分）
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
└── README.md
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

# 单元测试（Markdown 重编号 + 注册表自启回路）
cargo test --target x86_64-pc-windows-gnu

# Release 编译（LTO + opt-level=z + strip + panic=abort + 静态 CRT）
cargo build --release --target x86_64-pc-windows-gnu

# Release 打包：单文件，无安装程序
mkdir -p dist
cp target/x86_64-pc-windows-gnu/release/SliPin.exe dist/

# 依赖检查：应只剩系统 DLL，无 VCRUNTIME / MSVCP
objdump -p dist/SliPin.exe | grep "DLL Name"
```

**运行说明**：双击 `dist/SliPin.exe` 即用。首次启动生成一张默认明黄便签；数据 `slipin.yaml` 与 `slips/*.md` 写在 exe 同目录并自动保存。右键便签操作，托盘图标可恢复被隐藏的便签。

---

## 六、Win+D 免疫原理

旧版用「定时检测 + 恢复最小化」对抗 Win+D，属于事后补救，会闪且不稳。本版用**根因免疫 + 非侵入兜底**：

1. 锁定态把窗口 owner 设为桌面 `SHELLDLL_DefView`（`SetWindowLongPtrW(GWLP_HWNDPARENT, defview)`）。Show Desktop 只处理任务栏列表里的普通应用窗口，桌面 owner 窗口不进入该列表。
2. `WS_EX_TOOLWINDOW` 摘除任务栏 / Alt+Tab 归属；`WindowLevel::AlwaysOnBottom` 让 Z 序贴底（**非 TOPMOST**），普通窗口可正常盖住它，不干扰其它软件。
3. 400ms 低频守护只做**幂等样式同步**；仅当窗口确实被隐藏/最小化时才用 `SW_SHOWNOACTIVATE` 静默恢复并贴回底层。正常状态不下发任何 `SetWindowPos`，因此**无屏幕频闪、不抢焦点**。
4. 明确不用 `SetParent`（实测会变成桌面子窗口导致不渲染、不收输入）。

> 关键修正：不能给所有便签设 `with_taskbar(false)`。winit 在 Windows 用 `ITaskbarList::DeleteTab` 实现，而 Show Desktop 只最小化任务栏列表里的窗口，那样会让**未锁定**便签也免疫，解除锁定就失去意义。本工程只有锁定态才摘除任务栏。

---

## 七、验收记录（本机实测）

| 项 | 结果 |
|---|---|
| 编译 | `cargo build --release --target x86_64-pc-windows-gnu` 通过，零警告 |
| 单元测试 | 106/106 通过（Markdown 重编号 / 旧布局迁移 / 快捷键与双击手势配置重绑定 / 固定键位忽略旧改绑 / `Ctrl+Shift+Del` 在 Windows 清 Shift 下的命中 / 回收站 7 天倒计时 / 注册表自启回路 / 首次位置与字号 / 小键盘放大别名 / 内置双语说明完整性 / 行内 `@时间` 解析与顺延 / 自定义日期时间转换与选择器渲染等） |
| exe | 5,455,872 B，MD5 `dfcbd17a29c9d7f8b312ede9411b5c6d`；`.rsrc` 内含 7 档尺寸图标（16..256）、`PerMonitorV2` manifest 与 `VERSIONINFO` 1.1.0；DLL 仅系统 DLL，无 VCRUNTIME/MSVCP |
| 内置使用说明与版本号 | 齿轮菜单「使用说明…」/ `User Guide…` 中英双语实机截图核对通过（滚动/表格/快捷键/换行正常）；`Cargo.toml` = 1.1.0 单一真源，exe 属性 FileVersion/ProductVersion 与「关于 SliPin」窗口均显示 1.1.0 |
| 首次启动（仅 exe 无配置） | 自动新建 1 张便签，中心落在屏幕水平中点、垂直 0.618；默认字号 18（实测中心 `(960.5, 667.5)`，目标 `(960, 667.44)`）；空态提示「（空便签 · 单击编辑）」/ `(Empty note · Click to edit)` |
| 文字缩放 | Ctrl+滚轮 / Ctrl+`=` / Ctrl+`+`（含小键盘 `+`） / Ctrl+`-`（含小键盘 `-`）每格 ±10%，Ctrl+`0`（含小键盘 `0`）恢复 100%，10%～500%；展示态/编辑态均实测通过，窗体尺寸全程不变 |
| 便签设置面板布局专项 | 10/10 通过：中文标签列 4 字自然宽逐字分散对齐 + 12px 间距；「自定义」色块与「红色」间距 18px；字体名称与字号数值统一左对齐，字体下拉框与字号 -/+ 收窄至 150px 且右缘齐平；预设与自定义色块均无黑边、图钉顶帽放大 1.35 倍；Ctrl+小键盘 +/-/0 与 Ctrl+= 生效且窗体不变 |
| 全功能与快捷键回归 | 中文态 35/35 通过；英文态 9/9 通过（含首次位置/字号、双语菜单、编辑、缩放）；双击 Alt 提起 + 拖动后 Esc 还原坐标与 Z 序通过 |
| 快捷键菜单精简 | 14 项常识性标准键位（编辑格式 11 项 + 记事本缩放 3 项）固定走默认绑定、不在「快捷键设置」列出，旧配置中残留的改绑值自动忽略；菜单保留 14 项可改绑动作 + 临时提起三项；便签设置窗口改 `auto_sized()`，右上角 × 距右边缘 8px 与其它菜单一致 |
| 双击手势改绑专项 | 15/15 通过：默认 Alt+350ms+Esc；UI 改绑 Shift/500ms/F12 写盘并重启保留；双击 Alt 失效、双击 Shift 提起、500ms 间隔上下界判定、F12 退回；UI「恢复默认」不重启即时生效；中英双语设置窗口文案正常 |
| 单实例 | 第二次启动 0 秒退出（exit 0），进程数仍为 1，未新建窗口，原窗口被唤醒 |
| 锁定态 Win+D | 其它窗口（WorkBuddy / Chrome）被最小化；锁定便签 `IsWindowVisible=true`、`IsIconic=false`，owner=DefView，`WS_EX_TOOLWINDOW` 生效 |
| 解锁态 Win+D | 便签随其它窗口一起最小化，行为恢复普通窗口 |
| 展示态截图 | 亮黄纸面 / 中文正常 / Markdown 标题与 1,2,3 列表 / 右上红色图钉 / 默认零按钮零工具栏 |
| 持久化 | `slipin.yaml` + `slips/*.md` 自动生成，正文为标准 Markdown、编号连续 |
| 托盘 | `tray_icon_app` 隐藏窗口存在，托盘菜单可用 |

---

## 八、已知限制

- 面向 Windows 11 x64，不做 32 位 / 跨平台兼容分支。
- 锁定态便签为「桌面层」窗口，不进入 Alt+Tab；需要编辑请用右键菜单，或从托盘「显示全部」前置后操作。
- 开机自启写入 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`，仅对当前用户生效。
- 中文字体取自系统 `C:\Windows\Fonts`；极端精简系统若无中文字体会回退到内置字体（中文可能显示方框），此时安装任意中文字体即可。
- 若系统中同时运行钉钉 / 其它截图录屏工具，其全局热键可能抢占 `Ctrl+Shift+F`、`Ctrl+Shift+R`、`Ctrl+Shift+Del`；可在「快捷键设置」中改绑，或关闭第三方软件的截屏热键。

---

## 九、作者与许可

- 作者 / Author：**lazyskyz**（[GitHub 主页](https://github.com/lazyskyz)）
- 项目仓库：<https://github.com/lazyskyz/SliPin>
- 开源许可：[MIT](LICENSE) · Copyright (c) 2026 lazyskyz
