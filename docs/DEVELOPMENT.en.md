# SliPin Development Guide (English)

[Back to README](../README.en.md) | [简体中文](DEVELOPMENT.md)

For contributors and maintainers: full feature implementation details, dependencies, project structure, build commands, and how Win+D immunity works.
End users should see the built-in **User Guide** (gear menu → **User Guide…**) or [README](../README.en.md).

---
## Feature Implementation Reference

| # | Feature | Details |
|---|---|---|
| 1 | Multiple notes | Create, drag, resize, and delete notes; each note is its own native window |
| 2 | **Pin to Desktop · Win+D immune** | Pinned notes are owned by the desktop's `SHELLDLL_DefView`, marked `WS_EX_TOOLWINDOW`, and kept at the bottom of the Z-order; **Win+D does not hide them**, and unpinning restores ordinary window behavior |
| 3 | **Eight-color paper palette + three coordinated inks** | Eight equal-width swatches in two rows: top Marigold `#FBC641`, Tan `#B9956A`, Lotus Pink `#F0C9CF`, Chalkboard Green `#274C43`; bottom Cobalt `#00489B`, Burgundy `#A62B43`, Mist Blue `#C6E1F4`, Lilac `#DED5F2`. Three coordinated text colors—pure black `#000000` (default), Indigo Ink `#23395B` (cool dark ink for light paper, 7.3–9.6:1), and Ivory Ink `#FFF6E8` (warm light ink for dark paper, 8.2:1 on Cobalt, 6.4:1 on Burgundy, 8.9:1 on Chalkboard Green). Cobalt and Burgundy automatically default to pure white `#FFFFFF` text, while Chalkboard Green defaults to Chalk White `#E6E4D8` (7.48:1). The format bar and border are derived by darkening each paper tone by 6% / 15%, plus a custom color picker. Chalkboard Green bundles system KaiTi (`simkai`; manual font/text-color changes are preserved). New notes default to 1.25× line spacing |
| 4 | **Better Stickies-style editor** | The paper begins 3 px below the top edge with rounded corners; the top 30 px is reserved blank space on the paper (empty in display mode) that reveals a vector toolbar on hover/edit (last modified, delete, settings, always on top, pin to desktop, hide content, close), paired with a bottom format bar in a matching muted tone derived from the paper color (heading-level dropdown, list dropdown, bold, italic, strikethrough, link, insert table, clear formatting, bell, `+`). The entire paper area is editable—no tab strip, no divider line; every button is functional |
| 4b | **Note Settings panel** | Opened from the gear menu: font, font size, text color, paper color, opacity, width/height, aspect-ratio lock, and note search; saved per note |
| 4c | **Toggle content visibility** | The slashed-eye button in the top toolbar hides or shows the text while keeping the paper; you can still edit to restore it |
| 5 | **Three states driven naturally by the mouse** | Pointer leaves → save and return to display mode (plain yellow paper, editor releases keyboard focus); pointer enters → hover state (top toolbar and rounded corner arcs); click the yellow paper → edit state (caret at the end). The context menu is always available |
| 6 | Window size and initial placement | Default **413 × 333** and font size **18**. With only the executable present and no configuration, the first note is centered horizontally and placed 61.8% down from the top of the screen. Resize from any edge or corner; dimensions persist per note. Collapsing has been removed |
| 7 | Hide / restore from tray | Tray menu: New Note / Show All / Hide All / Note Workspaces / Open Notes / Trash (N) / Start with Windows / Exit; left-clicking the tray icon shows all notes |
| 8 | **Single instance** | `CreateMutexW` prevents duplicate launches; starting a second copy wakes the running instance and brings its notes forward |
| 9 | **Ordered-list renumbering** | On save, only existing numbered Markdown lists are renumbered (supports indentation, `1.` / `1)`, and skips code fences); plain lines are never auto-numbered |
| 10 | **Markdown** | Standard Markdown bodies; **live in-place formatting while editing** (markers dimmed, headings/bold/italic/strikethrough/highlight/inline code/lists applied immediately without caret drift) and lightweight rendering in display mode |
| 11 | **Multi-size icon** | Generated from the sticky-note artwork (marigold paper with a red paperclip over Teal / Blue / Lilac sheets, rounded corners and no folded corner) by `resources/make_icons.py` using only the Python standard library: strips the dotted white background, crops to the subject, and box-scales into 16/24/32/48/64/128/256 BMP frames in `app.ico`. The executable and tray icons share this source |
| 12 | Borderless window | No system title bar; rounded paper corners reveal the desktop through a transparent viewport. Pinned state is expressed through native window styles |
| 13 | Always on top | Toggle from the context menu (mutually exclusive with pinning; pinning takes precedence) |
| 14 | DPI awareness / autostart | Manifest declares PerMonitorV2; HKCU Run autostart is available only from the system tray context menu |
| 15 | Debounced autosave | Changes are written to disk 700 ms after the last edit; position, size, color, text, and pinned state are restored on restart |
| 16 | **Single body per note** | Each note maps to one Markdown body (`slips/<id>.md`), with its title editable via **Rename Note…** in the context menu; no multi-page tabs or tab strip |
| 17 | **Checklists** | The bottom **List ▾ → Task List** menu inserts `- [ ]` (the standalone ☑ button was removed; strikethrough marks an item done); display mode renders ☐/☑ and strikes through completed items |
| 18 | **Unified inline reminders + Reminder List** | Click the bottom 🔔 button to open the **Reminder List**—a fixed 300 px wide vertical panel whose height adapts to the number of entries, docked 12 px beside the triggering note and automatically avoiding all visible notes (right → left → down → up). It gathers every inline `@time` reminder across all notes in due-time order; **Jump** opens the exact note and line, while **Clear** removes that line's marker. The bottom of the list offers quick actions for the line where your caret was: **In 5 minutes / In 1 hour / Same time tomorrow / Same time in 2 days / Same time next week (+7 days, same weekday, rounded down to the quarter hour (15 min), e.g. 19:46 → 19:45, 19:27 → 19:15) / Custom…** (calendar + hour/minute controls) or clearing the current line; presets enter edit mode with the two minute digits selected so the minutes can be typed directly. `Ctrl+Shift+Y` opens the current line's reminder picker, from which **Reminder List…** opens the same list. You can also type `@HH:MM` / `@MM-DD HH:MM` / `@YYYY-MM-DD HH:MM` directly (e.g. `- [ ] Send the report @18:30`). Each line reminds independently and the popup shows that exact line; checking it off (`- [x]`) cancels it. The context menu shows the next reminder and total count; legacy reminders are migrated to inline to-do lines automatically. At the bottom of the list you can also pick a **reminder sound** (Silent / Crisp Tone / Two-Tone Chime / Soft Arpeggio) and preview it; the default is Silent. When a reminder fires, the popup plays the selected sound—synthesized in memory as PCM so it needs no external audio files and does not depend on the system sound scheme. The choice is stored as `reminder_sound` in `settings.yaml`. The list adds **All / Hidden Only / Rest of today** filters (default cutoff `soon_mode: end_of_today`; the list still opens on **All**). Double-clicking that button opens an in-place popover to switch between a duration of 1–24 h (step 1, ± / typing the hour count) and fixed daily cutoffs **Before 12:00 / Before 18:00 / Rest of today** (rolling to the next day once passed); **Enter** or clicking outside applies and saves `soon_mode` and `soon_window_minutes` in `settings.yaml`, **Esc** cancels the edit without closing the list; edits preview in memory while editing, a `(hidden)` origin tag, and a faint `Notified` tag on acknowledged entries. Due reminders use an in-app popup with **Got it** and **Snooze (N min)**; **Snooze (min)** at the bottom of the list accepts 0–60 minutes (default 9), where **0 disables snooze** and dims the setting row; the value is saved as `snooze_minutes` in `settings.yaml`. Snoozing can repeat until acknowledged or cleared. Acknowledged reminders are recorded in `reminders.yaml` and never reappear after a restart; reminders missed while the app was closed (including `@HH:MM`), snoozed reminders whose ring time passed, and unacknowledged popups are merged into one **Missed Reminders** popup on next launch and shown once (for `@HH:MM` across multi-day shutdowns, only the most recent occurrence is caught up). |
| 19 | **Note search** | Opened from the Note Settings panel; searches titles and bodies across all notes |
| 20 | **Text zoom (Windows Notepad rules)** | In both display and edit modes: `Ctrl+wheel` steps ±10% per notch; `Ctrl+=` / `Ctrl+Numpad +` zooms in, `Ctrl+-` / `Ctrl+Numpad -` zooms out, `Ctrl+0` / `Ctrl+Numpad 0` resets to 100%. Range 10%–500%. Only on-screen text is scaled—the window size and saved font size are untouched |
| 21 | **Ctrl+Alt+N to create** | Global hotkey that creates a note from any application |
| 22 | Click to edit / drag to resize | Click the yellow paper to edit (caret at the end); drag any of the four edges or corners to resize in both display and edit modes (rounded corner arcs mark the corners) |
| 23 | **Font and size** | **Note Settings…** in the gear menu selects a system font and size (8/10/12/14/16/18/20/24/28/32/40); the bottom bar no longer has a persistent `Aa` button. Fonts are loaded on demand, saved per note, and Western families automatically fall back to a Chinese-capable font for CJK glyphs |
| 24 | **Off-screen window recovery** | Coordinates saved outside the screen are clamped back into view on startup and written back; abnormal coordinates are filtered each frame; a window moved off-screen at runtime is silently pulled back within 400 ms |
| 25 | **B / I apply to the selection** | With text selected, **B** and **I** wrap the selection in `**` / `*` instead of appending to the end; with no selection, placeholder text is inserted and selected so typing replaces it |
| 26 | **Double-tap modifier to peek (rebindable)** | By default, press **Alt** twice within 350 ms to temporarily raise all pinned notes for a quick look (without stealing focus or writing to disk); press **Esc** to return them to their exact desktop Z-order and coordinates, even if they were moved while raised. Under **Shortcut Settings → Peek at Pinned Notes**, you can change the tap key (Alt / Ctrl / Shift / Win), the interval (150–1500 ms), and the restore key (Esc / F1–F12 / `` ` ``, etc.). While raised, the pin row in the context menu becomes **Return to Desktop** (no shortcut shown; the pinned state is unchanged). Changes are written to the `peek` section of `hotkeys.yaml`, take effect immediately, and persist across restarts |
| 27 | **Built-in bilingual User Guide** | Available from **User Guide…** in the gear menu (the **About SliPin** dialog shows version and attribution only). `docs/help_zh-cn.md` and `docs/help_en.md` are embedded at compile time via `include_str!`, keeping the executable truly single-file and portable; the guide follows the interface language instantly |
| 28 | **Recycle Bin with 7-day buffer** | The toolbar trash button requires two clicks within 3 seconds; **Delete This Note** in the context menu and `Ctrl+Shift+Del` move the note to `trash/` in one step instead of erasing it. Open **Trash (N)** from the tray menu or the transient **Moved to Trash · View** toast. Each entry occupies one row with a checkbox, title, deletion time, and days remaining; a single set of **Restore** / **Delete Permanently** buttons handles single or batch selections, alongside Select All and Empty Trash. Restoring reinstates position, color, font size, pinned/topmost state, and body. Expired entries (7 days) are purged on startup and every 2 hours while running |

### Portable data layout

Data lives next to `SliPin.exe`, so moving to another computer is as simple as copying the folder. To uninstall, delete the executable plus `slipin.yaml`, `settings.yaml`, `hotkeys.yaml`, `scenes.yaml`, `reminders.yaml`, `slips/`, and `trash/` (and remove the `SliPin` registry `Run` entry if autostart was enabled).

```
SliPin/
├── SliPin.exe            # Single file, ~5 MB
├── slipin.yaml           # Note metadata (position, size, color, pin, topmost, ...)
├── settings.yaml         # Global settings (UI language, fonts, ...)
├── hotkeys.yaml          # Shortcut bindings
├── scenes.yaml           # Workspace snapshots
├── reminders.yaml        # Acknowledged / snoozed / missed-reminder heartbeat state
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
│   ├── help_en.md           # Built-in English User Guide (include_str!)
│   ├── DEVELOPMENT.md       # Development guide (Simplified Chinese)
│   ├── DEVELOPMENT.en.md    # Development guide (English)
│   ├── QA.md                # Verification & release records (Simplified Chinese)
│   └── QA.en.md             # Verification & release records (English)
├── src/
│   ├── main.rs              # --apply-update dispatch, single instance, storage, tray, eframe bootstrap
│   ├── update.rs            # WinHTTP release check, SHA-256 verify, zip extraction, helper replacement
│   ├── app.rs               # eframe::App: viewport scheduling, tray commands, guards, autosave
│   ├── note.rs              # Note / NoteColor / Mode
│   ├── reminder.rs          # Inline @time parsing, per-line due time, missed-reminder detection, reminders.yaml state
│   ├── sound.rs             # In-memory PCM reminder tones (silent / single / two-tone / arpeggio)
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
│   │   ├── reminder_view.rs # Reminder List (filters / notified / sound / snooze) + custom date-time picker
│   │   ├── reminder_popup.rs # In-app due popup and startup missed-reminder summary window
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

# Unit tests (143 tests: Markdown renumbering, inline reminders, hotkeys & workspaces, Recycle Bin, registry autostart, ...)
cargo test --target x86_64-pc-windows-gnu

# Release build (LTO + opt-level=z + strip + panic=abort + static CRT)
cargo build --release --target x86_64-pc-windows-gnu

# Package: a single file, no installer
mkdir -p dist
cp target/x86_64-pc-windows-gnu/release/SliPin.exe dist/

# Verify dependencies: only system DLLs, no VCRUNTIME / MSVCP
objdump -p dist/SliPin.exe | grep "DLL Name"

# Pre-release privacy check: no build-machine absolute paths or usernames (verifies --remap-path-prefix in .cargo/config.toml)
python check_release_exe.py dist/SliPin.exe
```

**Pre-release checks**: `cargo test`, the `objdump` dependency check, and `check_release_exe.py` must all pass before creating `SliPin-<version>-win64.zip` and `checksums.txt`. The zip contains only the exe, both READMEs, and LICENSE—never user data.

**Running**: double-click `SliPin.exe` in the portable folder. On first launch it creates one blank marigold note with the default "Untitled" title; `slipin.yaml` and `slips/*.md` are written next to the executable and autosaved. Right-click a note for its actions, and use the tray icon to restore hidden notes.

---

## How Win+D immunity works

Earlier approaches polled for minimized windows and restored them after the fact—visible flicker and unreliable behavior. This version uses **root-cause immunity with a non-intrusive safety net**:

1. In pinned mode, the window's owner is set to the desktop's `SHELLDLL_DefView` (`SetWindowLongPtrW(GWLP_HWNDPARENT, defview)`). Show Desktop only acts on ordinary application windows listed in the taskbar, not on desktop-owned windows.
2. `WS_EX_TOOLWINDOW` removes the window from the taskbar and Alt+Tab; `WindowLevel::AlwaysOnBottom` keeps it at the bottom of the Z-order (**not TOPMOST**), so normal windows cover it as expected without interfering with other software.
3. A low-frequency 400 ms guard only performs **idempotent style synchronization**; it silently restores with `SW_SHOWNOACTIVATE` and re-lowers the window only if it was actually hidden or minimized. In the normal state it issues no `SetWindowPos` calls at all—**no flicker, no focus stealing**.
4. `SetParent` is deliberately avoided: in testing it turned the note into a child of the desktop, breaking rendering and input.

> Key correction: do **not** call `with_taskbar(false)` for all notes. On Windows, winit implements this via `ITaskbarList::DeleteTab`, and Show Desktop only minimizes windows in the taskbar list—so doing it globally would make **unpinned** notes immune as well, defeating the purpose of unpinning. Only pinned notes are removed from the taskbar.

---

## Automatic updates and release contract

- **Release contract**: each GitHub Release `tag_name` must match `Cargo.toml` (e.g. `v1.1.0`) and attach both `SliPin-<version>-win64.zip` and `checksums.txt` (one `<sha256>  <filename>` per line). Prereleases are ignored.
- **Check and download**: `src/update.rs` calls `https://api.github.com/repos/lazyskyz/SliPin/releases/latest` through system WinHTTP (with `User-Agent`) and parses JSON with the existing `serde_yaml::Value`. By default it checks every 24 hours; the switch and skipped version live in `settings.yaml` as `auto_check_update` and `skipped_version`. Network errors are silent for automatic checks and reported only for manual checks. The zip is verified against `checksums.txt` (SHA-256), and only `SliPin.exe` is extracted from the central directory (stored/deflate, PE `MZ` header verified) to `SliPin.exe.next`.
- **Single-exe dual-mode replacement**: after saving notes, settings, and reminder state, the app launches `SliPin.exe --apply-update <pid>` and exits immediately. That argument is dispatched at the very top of `main()`—bypassing the single-instance mutex, data loading, and tray setup. The helper waits for the parent to release the exe lock, backs up the old binary as `SliPin.exe.bak`, renames `.next` to `SliPin.exe`, and relaunches SliPin. On failure it attempts to restore the backup and writes `update.log` for a one-time notice on next start.
- **Data safety**: only the executable is replaced; `slipin.yaml`, `settings.yaml`, `hotkeys.yaml`, `scenes.yaml`, `reminders.yaml`, `slips/`, and `trash/` are never touched. Read-only folders produce an explicit error instead of silent failure.
- **Local rehearsal**: set `SLIPIN_UPDATE_BASE` to a local HTTP server's releases endpoint (default `https://api.github.com/repos/lazyskyz/SliPin/releases`) to rehearse with mock manifests, zips, and checksums in an isolated directory—no real network calls and no risk to live data.
