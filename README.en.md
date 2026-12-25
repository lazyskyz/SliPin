# SliPin

> Slip it. Pin it.

[简体中文](README.md) | **English**

A portable desktop sticky-note app for Windows 11 x64, built in Rust with `egui`/`eframe`. **No installation**—just run the single `SliPin.exe`.

Current version: **1.1.0**. The version in `Cargo.toml` is the single source of truth, propagated at build time to the executable's Windows `VERSIONINFO` resource and the **About SliPin** dialog. A built-in bilingual **User Guide** (gear menu → **User Guide…** / **使用说明…**) switches with the interface language. This README is aimed at developers; for end-user instructions, see the built-in guide.

---

## Features

| # | Feature | Details |
|---|---|---|
| 1 | Multiple notes | Create, drag, resize, and delete notes; each note is its own native window |
| 2 | **Pin to Desktop · Win+D immune** | Pinned notes are owned by the desktop's `SHELLDLL_DefView`, marked `WS_EX_TOOLWINDOW`, and kept at the bottom of the Z-order; **Win+D does not hide them**, and unpinning restores ordinary window behavior |
| 3 | **Eight-color paper palette + three coordinated inks** | Eight equal-width swatches in two rows: top Marigold `#FBC641`, Tan `#B9956A`, Butter Yellow `#FFE8A3`, Teal `#2E8B84`; bottom Cobalt `#00489B`, Burgundy `#A62B43`, Mist Blue `#C6E1F4`, Lilac `#DED5F2`. Three coordinated text colors—pure black `#000000` (default), Indigo Ink `#23395B` (cool dark ink for light paper, 7.3–9.6:1; 5.1:1 on Teal with pure black), and Ivory Ink `#FFF6E8` (warm light ink for dark paper, 8.2:1 on Cobalt and 6.4:1 on Burgundy). Cobalt and Burgundy automatically default to pure white `#FFFFFF` text. The format bar and border are derived by darkening each paper tone by 6% / 15%, plus a custom color picker |
| 4 | **Better Stickies-style editor** | The paper begins 3 px below the top edge with rounded corners; the top 30 px is reserved blank space on the paper (empty in display mode) that reveals a vector toolbar on hover/edit (last modified, delete, settings, always on top, pin to desktop, hide content, close), paired with a bottom format bar in a matching muted tone derived from the paper color (H1/H2, bold, italic, font & size, color, checkbox, list, reminder, `+`). The entire paper area is editable—no tab strip, no divider line; every button is functional |
| 4b | **Note Settings panel** | Opened from the gear menu: font, font size, text color, paper color, opacity, width/height, aspect-ratio lock, and note search; saved per note |
| 4c | **Toggle content visibility** | The slashed-eye button in the top toolbar hides or shows the text while keeping the paper; you can still edit to restore it |
| 5 | **Three states driven naturally by the mouse** | Pointer leaves → save and return to display mode (plain yellow paper, editor releases keyboard focus); pointer enters → hover state (top toolbar and corner handles); click the yellow paper → edit state (caret at the end). The context menu is always available |
| 6 | Window size and initial placement | Default **413 × 333** and font size **18**. With only the executable present and no configuration, the first note is centered horizontally and placed 61.8% down from the top of the screen. Resize from any edge or corner; dimensions persist per note. Collapsing has been removed |
| 7 | Hide / restore from tray | Tray menu: New Note / Show All / Hide All / Note Workspaces / Open Notes / Trash (N) / Start with Windows / Exit; left-clicking the tray icon shows all notes |
| 8 | **Single instance** | `CreateMutexW` prevents duplicate launches; starting a second copy wakes the running instance and brings its notes forward |
| 9 | **Ordered-list renumbering** | On save, only existing numbered Markdown lists are renumbered (supports indentation, `1.` / `1)`, and skips code fences); plain lines are never auto-numbered |
| 10 | **Markdown** | Standard Markdown bodies; **live in-place formatting while editing** (markers dimmed, headings/bold/italic/strikethrough/highlight/inline code/lists applied immediately without caret drift) and lightweight rendering in display mode |
| 11 | **Multi-size icon** | Generated from the supplied yellow sticky-note artwork (red paperclip / layered green & red sheets / folded bottom-right corner) by `resources/make_icons.py` using only the Python standard library: strips the dotted white background, crops to the subject, and box-scales into 16/24/32/48/64/128/256 BMP frames in `app.ico`. The executable and tray icons share this source |
| 12 | Borderless window | No system title bar and no decorative pushpin; rounded paper corners reveal the desktop through a transparent viewport. Pinned state is expressed through native window styles |
| 13 | Always on top | Toggle from the context menu (mutually exclusive with pinning; pinning takes precedence) |
| 14 | DPI awareness / autostart | Manifest declares PerMonitorV2; HKCU Run autostart is available only from the system tray context menu |
| 15 | Debounced autosave | Changes are written to disk 700 ms after the last edit; position, size, color, text, and pinned state are restored on restart |
| 16 | **Single body per note** | Each note maps to one Markdown body (`slips/<id>.md`), with its title editable via **Rename Note…** in the context menu; no multi-page tabs or tab strip |
| 17 | **Checklists** | The bottom ☑ button inserts `- [ ]`; display mode renders ☐/☑ and strikes through completed items |
| 18 | **Unified inline reminders + Reminder List** | Click the bottom 🔔 button to open the **Reminder List**—a fixed 300 px wide vertical panel whose height adapts to the number of entries, docked 12 px beside the triggering note and automatically avoiding all visible notes (right → left → down → up). It gathers every inline `@time` reminder across all notes in due-time order; **Jump** opens the exact note and line, while **Clear** removes that line's marker. The bottom of the list offers quick actions for the line where your caret was: **In 5 minutes / In 30 minutes / In 1 hour / Custom…** (calendar + hour/minute controls) or clearing the current line. `Ctrl+Shift+R` opens the same list. You can also type `@HH:MM` / `@MM-DD HH:MM` / `@YYYY-MM-DD HH:MM` directly (e.g. `- [ ] Send the report @18:30`). Each line reminds independently and the popup shows that exact line; checking it off (`- [x]`) cancels it. The context menu shows the next reminder and total count; legacy reminders are migrated to inline to-do lines automatically. |
| 19 | **Note search** | Opened from the Note Settings panel; searches titles and bodies across all notes |
| 20 | **Text zoom (Windows Notepad rules)** | In both display and edit modes: `Ctrl+wheel` steps ±10% per notch; `Ctrl+=` / `Ctrl+Numpad +` zooms in, `Ctrl+-` / `Ctrl+Numpad -` zooms out, `Ctrl+0` / `Ctrl+Numpad 0` resets to 100%. Range 10%–500%. Only on-screen text is scaled—the window size and saved font size are untouched |
| 21 | **Ctrl+Alt+N to create** | Global hotkey that creates a note from any application |
| 22 | Click to edit / drag to resize | Click the yellow paper to edit (caret at the end); drag any of the four edges or corners to resize in both display and edit modes (a small folded corner hints at the bottom right) |
| 23 | **Font and size** | The bottom `Aa` menu selects a system font and size (8/10/12/14/16/18/20/24/28/32/40); the settings panel offers the same controls. Fonts are loaded on demand, saved per note, and Western families automatically fall back to a Chinese-capable font for CJK glyphs |
| 24 | **Off-screen window recovery** | Coordinates saved outside the screen are clamped back into view on startup and written back; abnormal coordinates are filtered each frame; a window moved off-screen at runtime is silently pulled back within 400 ms |
| 25 | **B / I apply to the selection** | With text selected, **B** and **I** wrap the selection in `**` / `*` instead of appending to the end; with no selection, placeholder text is inserted and selected so typing replaces it |
| 26 | **Double-tap modifier to peek (rebindable)** | By default, press **Alt** twice within 350 ms to temporarily raise all pinned notes for a quick look (without stealing focus or writing to disk); press **Esc** to return them to their exact desktop Z-order and coordinates, even if they were moved while raised. Under **Shortcut Settings → Peek at Pinned Notes**, you can change the tap key (Alt / Ctrl / Shift / Win), the interval (150–1500 ms), and the restore key (Esc / F1–F12 / `` ` ``, etc.). Changes are written to the `peek` section of `hotkeys.yaml`, take effect immediately, and persist across restarts |
| 27 | **Built-in bilingual User Guide** | Available from **User Guide…** in the gear menu and from the **About SliPin** dialog. `docs/help_zh-cn.md` and `docs/help_en.md` are embedded at compile time via `include_str!`, keeping the executable truly single-file and portable; the guide follows the interface language instantly |
| 28 | **Recycle Bin with 7-day buffer** | The toolbar trash button requires two clicks within 3 seconds; **Delete This Note** in the context menu and `Ctrl+Shift+Del` move the note to `trash/` in one step instead of erasing it. Open **Trash (N)** from the tray menu or the transient **Moved to Trash · View** toast. Each entry occupies one row with a checkbox, title, deletion time, and days remaining; a single set of **Restore** / **Delete Permanently** buttons handles single or batch selections, alongside Select All and Empty Trash. Restoring reinstates position, color, font size, pinned/topmost state, and body. Expired entries (7 days) are purged on startup and every 2 hours while running |

### Portable data layout

Data lives next to `SliPin.exe`, so moving to another computer is as simple as copying the folder. To uninstall, delete the executable plus `slipin.yaml`, `settings.yaml`, `hotkeys.yaml`, `slips/`, and `trash/` (and remove the `SliPin` registry `Run` entry if autostart was enabled).

```
SliPin/
├── SliPin.exe            # Single file, ~5 MB
├── slipin.yaml           # Note metadata (position, size, color, pin, topmost, ...)
├── settings.yaml         # Global settings (UI language, fonts, ...)
├── hotkeys.yaml          # Shortcut bindings
├── scenes.yaml           # Workspace snapshots
├── slips/
│   └── nXXXX.md           # Plain Markdown note body (one file per note)
└── trash/                 # Recycle bin: 7-day buffer, then auto-purged
    ├── nXXXX.md           # Deleted note body
    └── nXXXX.yaml         # Full metadata + deleted_at (Unix seconds)
```

Legacy `index.yaml` / `notes/` / `stickys/` / `desktopsticky.yaml` layouts and multi-page `nXXXX_tN.md` files are migrated automatically on startup to `slipin.yaml` / `slips/` without data loss.

---

## Dependencies

| Crate | Version | Purpose |
|---|---|---|
| `eframe` | 0.38 | Windowing, event loop, multiple viewports; `glow` + `default_fonts` only, excluding the wgpu stack |
| `egui` | 0.38 | Immediate-mode UI, context menus, `TextEdit`, `LayoutJob` |
| `tray-icon` | 0.28 | System tray (bundles `muda` 0.22 menus) |
| `pulldown-cmark` | 0.13 | Markdown parsing (the parser behind mdBook) |
| `serde` / `serde_yaml` | 1 / 0.9 | `slipin.yaml` metadata serialization |
| `windows-sys` | 0.61 | Official minimal Win32 bindings (single instance, desktop owner, styles, registry) |
| `embed-resource` | 3 | Embeds the icon and manifest at build time |

No `tokio`, no RNG, no bundled fonts, no theming libraries. Chinese fonts are loaded at runtime from `C:\Windows\Fonts`; no font files are redistributed.

---

## Project structure

```
SliPin/
├── Cargo.toml               # Dependencies and release size optimization
├── Cargo.lock               # Locked dependency versions
├── .cargo/config.toml       # target = x86_64-pc-windows-gnu + static CRT
├── build.rs                 # Embeds app.rc and generates VERSIONINFO
├── app.rc                   # Icon + DPI manifest resource script
├── LICENSE                  # MIT License
├── resources/
│   ├── icon_source.png      # Supplied icon artwork (1536x1536)
│   ├── app.ico              # Multi-size Windows icon (16..256, BMP frames)
│   ├── app.manifest         # PerMonitorV2 + Windows 10/11 compatibility
│   ├── tray32.rgba          # 32x32 RGBA pixel data (compile-time embedded)
│   └── make_icons.py        # Icon generator (stdlib only, reproducible)
├── docs/
│   ├── help_zh-cn.md        # Built-in Simplified Chinese User Guide (include_str!)
│   └── help_en.md           # Built-in English User Guide (include_str!)
├── src/
│   ├── main.rs              # Single instance, storage, tray, eframe bootstrap
│   ├── app.rs               # eframe::App: viewport scheduling, tray commands, guards, autosave
│   ├── note.rs              # Note / NoteColor / Mode
│   ├── reminder.rs          # Inline @time parsing, caret-line marker writing and per-line due-time calculation
│   ├── store.rs             # slipin.yaml + slips/*.md, legacy migration, list renumbering, unit tests
│   ├── scene.rs             # Workspace snapshots
│   ├── i18n.rs              # Simplified Chinese / English UI strings
│   ├── ui/
│   │   ├── mod.rs           # NoteAction enum
│   │   ├── note_view.rs     # Paper / pushpin / drag / state dispatch / context menu
│   │   ├── editor_view.rs   # Better Stickies-style editor (toolbar / editor / format bar)
│   │   ├── settings_view.rs # Note Settings panel (font / size / color / paper / dimensions)
│   │   ├── hotkeys.rs       # Rebindable shortcuts and peek settings
│   │   ├── scene_view.rs    # Workspace management
│   │   ├── reminder_view.rs # Custom reminder date-time picker (calendar + hour/minute)
│   │   ├── trash_view.rs   # Recycle Bin window (one row per entry + batch restore/purge)
│   │   ├── fonts.rs         # Windows font registry (loaded on demand as egui font families)
│   │   ├── help_view.rs     # Built-in bilingual guide viewport (reuses markdown.rs)
│   │   ├── icons.rs         # Vector icons drawn with Painter, without font glyphs
│   │   ├── icon_paths.rs    # Shared vector paths
│   │   ├── menu.rs          # Context menu
│   │   ├── markdown.rs      # Markdown → LayoutJob rendering
│   │   ├── rich_edit.rs     # In-place rich editing
│   │   │                    # (selection-aware formatting, CJK/IME handling)
│   │   └── table_edit.rs    # Markdown table editing
│   └── platform/
│       ├── mod.rs
│       └── win32.rs         # All unsafe Win32 wrappers + registry round-trip tests
├── README.md                # Chinese documentation
├── README.en.md             # English documentation
└── LICENSE                  # MIT
```

---

## Development setup

| Item | Requirement |
|---|---|
| OS | Windows 11 x64 |
| Rust | `rustup update stable` (verified with rustc / cargo 1.100.1; dependencies require ≥ 1.95) |
| Target | `rustup target add x86_64-pc-windows-gnu` |
| C toolchain | MSYS2 `mingw-w64-x86_64-gcc` + `windres` (`C:\msys64\mingw64\bin` on `PATH`) |
| Runtime | None. `glow` uses the system `opengl32.dll`; with a static CRT the executable depends only on Windows system DLLs and needs no VC++ runtime |

> If `rustc`/`cargo` are not on the default `PATH`, run `export PATH="$HOME/.cargo/bin:/c/msys64/mingw64/bin:$PATH"` in Git Bash first (see below). `.cargo/config.toml` already pins the target and `-C target-feature=+crt-static`; the source tree contains no machine-specific absolute paths.

---

## Build, package, and run

```bash
# Enter the project
cd SliPin

# Make the toolchain available (Git Bash / MSYS2)
export PATH="$HOME/.cargo/bin:/c/msys64/mingw64/bin:$PATH"

# Development build / run
cargo build
cargo run

# Unit tests (Markdown renumbering, legacy migration, registry autostart, ...)
cargo test --target x86_64-pc-windows-gnu

# Release build (LTO + opt-level=z + strip + panic=abort + static CRT)
cargo build --release --target x86_64-pc-windows-gnu

# Package: a single file, no installer
mkdir -p dist
cp target/x86_64-pc-windows-gnu/release/SliPin.exe dist/

# Verify dependencies: only system DLLs, no VCRUNTIME / MSVCP
objdump -p dist/SliPin.exe | grep "DLL Name"
```

**Running**: double-click `SliPin.exe`. On first launch it creates one default marigold note; `slipin.yaml` and `slips/*.md` are written next to the executable and autosaved. Right-click a note for its actions, and use the tray icon to restore hidden notes.

---

## How Win+D immunity works

Earlier approaches polled for minimized windows and restored them after the fact—visible flicker and unreliable behavior. This version uses **root-cause immunity with a non-intrusive safety net**:

1. In pinned mode, the window's owner is set to the desktop's `SHELLDLL_DefView` (`SetWindowLongPtrW(GWLP_HWNDPARENT, defview)`). Show Desktop only acts on ordinary application windows listed in the taskbar, not on desktop-owned windows.
2. `WS_EX_TOOLWINDOW` removes the window from the taskbar and Alt+Tab; `WindowLevel::AlwaysOnBottom` keeps it at the bottom of the Z-order (**not TOPMOST**), so normal windows cover it as expected without interfering with other software.
3. A low-frequency 400 ms guard only performs **idempotent style synchronization**; it silently restores with `SW_SHOWNOACTIVATE` and re-lowers the window only if it was actually hidden or minimized. In the normal state it issues no `SetWindowPos` calls at all—**no flicker, no focus stealing**.
4. `SetParent` is deliberately avoided: in testing it turned the note into a child of the desktop, breaking rendering and input.

> Key correction: do **not** call `with_taskbar(false)` for all notes. On Windows, winit implements this via `ITaskbarList::DeleteTab`, and Show Desktop only minimizes windows in the taskbar list—so doing it globally would make **unpinned** notes immune as well, defeating the purpose of unpinning. Only pinned notes are removed from the taskbar.

---

## Verification (local test results)

| Check | Result |
|---|---|
| Release build | `cargo build --release --target x86_64-pc-windows-gnu` passes with zero warnings |
| Unit tests | 106/106 passed (Markdown renumbering, legacy layout migration, shortcut and double-tap gesture rebinding, fixed-key defaults, `Ctrl+Shift+Del` hit under Windows Shift clearing, 7-day trash countdown, registry autostart round-trip, first-run position and font size, numpad zoom aliases, embedded bilingual guide integrity, inline `@time` parsing and day rollover, custom date-time conversion and picker rendering, etc.) |
| Executable | 5,455,872 B, MD5 `dfcbd17a29c9d7f8b312ede9411b5c6d`; `.rsrc` contains 7 icon sizes (16..256), the `PerMonitorV2` manifest, and `VERSIONINFO` 1.1.0; imports only system DLLs, no VCRUNTIME/MSVCP |
| Embedded guide and version | Simplified Chinese and English **User Guide** verified on screen (scrolling, tables, shortcuts, wrapping); `Cargo.toml` = 1.1.0 as the single source of truth, matching both the executable's FileVersion/ProductVersion and the **About SliPin** dialog |
| First run (executable only, no config) | Creates one note automatically, centered horizontally and at 61.8% vertically; default font size 18 (measured center `(960.5, 667.5)` vs. target `(960, 667.44)`); empty-state hint `(Empty note · Click to edit)` |
| Text zoom | `Ctrl+wheel` / `Ctrl+=` / `Ctrl++` (including numpad `+`) / `Ctrl+-` (including numpad `-`) step ±10%, `Ctrl+0` (including numpad `0`) resets to 100%, range 10%–500%; verified in both display and edit modes with window dimensions unchanged |
| Note Settings layout | 10/10 passed: four-character CJK labels justified character-by-character with 12 px gap; 18 px gap between the Custom swatch and Red; font name and size aligned; preset and custom swatches borderless; pushpin cap enlarged 1.35×; numpad zoom aliases active |
| Full functional and shortcut regression | 35/35 in Chinese; 9/9 in English (first-run position/size, bilingual menus, editing, zoom); double-tap Alt peek + drag + Esc restore of coordinates and Z-order passed |
| Shortcut menu cleanup | 14 conventional standard shortcuts (11 formatting + 3 Notepad zoom) are fixed to their defaults and hidden from Shortcut Settings; stale rebindings in old configs are ignored; the menu retains 14 rebindable actions plus the three peek settings |
| Double-tap gesture rebinding | 15/15 passed: default Alt + 350 ms + Esc; UI rebinding to Shift / 500 ms / F12 persists across restarts; Alt double-tap stops working, Shift double-tap raises, interval boundary checks, F12 restores; **Reset to Defaults** applies immediately without restart |
| Single instance | Second launch exits immediately (exit 0), process count remains 1, no new window, original window is awakened |
| Pinned + Win+D | Other windows (WorkBuddy / Chrome) minimize; pinned note stays `IsWindowVisible=true`, `IsIconic=false`, owner=DefView, `WS_EX_TOOLWINDOW` active |
| Unpinned + Win+D | Note minimizes along with other windows, behaving like a regular window |
| Persistence | `slipin.yaml` + `slips/*.md` generated automatically, note bodies are standard Markdown with continuous numbering |
| Tray | `tray_icon_app` hidden window present, tray menu functional |

---

## Known limitations

- Targets Windows 11 x64 only; no 32-bit or cross-platform builds.
- Pinned notes sit on the desktop layer and do not appear in Alt+Tab. To edit them, use the context menu or choose **Show All Notes** in the tray to bring them forward.
- Autostart writes to `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` and applies only to the current user.
- Chinese fonts are loaded from `C:\Windows\Fonts`; on stripped-down systems without a Chinese font, the bundled fallback may render Chinese as tofu boxes—install any Chinese font to resolve.
- Screenshot or screen-recording tools such as DingTalk may grab global shortcuts like `Ctrl+Shift+F`, `Ctrl+Shift+R`, or `Ctrl+Shift+Del`. Rebind those actions in **Shortcut Settings** or disable the other application's hotkeys.

---

## Author and license

- Author: **lazyskyz** ([GitHub](https://github.com/lazyskyz))
- Repository: <https://github.com/lazyskyz/SliPin>
- License: [MIT](LICENSE) · Copyright (c) 2026 lazyskyz
