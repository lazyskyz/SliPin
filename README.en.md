# SliPin

> Slip it. Pin it.

[简体中文](README.md) | **English**

A portable desktop sticky-note app for Windows 11 x64, built in Rust with `egui`/`eframe`. No installation, single executable, portable data next to the app, and notes can be pinned to the desktop so Win+D does not hide them. Current version **1.1.1**.

## Download and run

1. Download `SliPin-1.1.1-win64.zip` from [Releases](https://github.com/lazyskyz/SliPin/releases) and unzip it.
2. Double-click `SliPin.exe`. No installer and no VC++ runtime required. SliPin checks for updates automatically every 24 hours (or use **Check for Updates** in the **About SliPin** window); updates replace only the executable and never touch your notes or settings.
3. For full instructions, open the built-in **User Guide…** in the gear menu—it follows the interface language (Chinese / English).

Data is stored next to `SliPin.exe`, so copying the whole folder moves SliPin to another PC. On first launch, one blank marigold note is created automatically.

## Features at a glance

**Notes and editing**
- Multiple independent note windows, eight paper colors with coordinated inks, rounded borderless corners, resize from any edge or corner.
- Leave the note to autosave and return to a clean paper surface; hover reveals the toolbar; click to edit. Standard Markdown renders live while editing.
- Per-note font, size, text color, paper color, and opacity; checklists, ordered-list renumbering, note search, and `Ctrl+wheel` text zoom.
- Deleted notes go to a Recycle Bin with a 7-day buffer, supporting batch restore or permanent delete.

**Desktop and tray**
- Right-click **Pin to Desktop**: Win+D leaves pinned notes visible and they stay out of Alt+Tab; unpinning restores normal window behavior.
- Tray menu: New Note, Show/Hide All, Open Notes, Trash, and Start with Windows. Single instance—launching again just wakes the existing notes.
- Off-screen windows are pulled back automatically; position, size, color, text, and pinned state are restored on restart.

**Reminders**
- Type `@18:30` or `@12-27 18:30` inline, or use the bottom bell button. The **Reminder List** gathers all upcoming reminders across notes, with filters and jump-to-line (`Ctrl+Shift+Y` opens the current line's reminder picker—choose **Reminder List…** to open it).
- Due reminders use an in-app popup with **Got it** and **Snooze** (0–60 minutes, default 9; 0 disables snooze). A reminder sound can be selected.
- Acknowledged reminders never reappear after a restart; reminders missed while SliPin was closed are merged into one catch-up popup on next launch.

**Workspaces and shortcuts**
- `Ctrl+Alt+1`–`5` toggle note workspace groups, with an option to hide other notes; `Ctrl+Alt+N` creates a note globally.
- Shortcuts are rebindable in **Shortcut Settings**. By default, double-tapping Alt briefly raises pinned notes for a quick look and `Esc` restores them to the desktop.

## Portable data

| File / folder | Purpose |
|---|---|
| `slipin.yaml` | Note metadata (position, size, color, pinned state, ...) |
| `settings.yaml` | Global settings (language, font size, reminder sound and snooze duration, ...) |
| `hotkeys.yaml` / `scenes.yaml` | Shortcut bindings / workspace snapshots |
| `reminders.yaml` | Acknowledged, snoozed, and missed-reminder state |
| `holidays.yaml` | Public holidays and make-up workdays (bundled 2026/2027 official schedule, editable in **Holidays**) |
| `slips/` / `trash/` | Plain Markdown note bodies / Recycle Bin (7-day buffer) |

To uninstall, delete `SliPin.exe` and the files above (plus the `SliPin` registry `Run` entry if autostart was enabled). Legacy data layouts are migrated automatically without data loss.

## Known limitations

- Targets Windows 11 x64 only; no 32-bit or cross-platform builds.
- Pinned notes sit on the desktop layer and do not appear in Alt+Tab. To edit them, use the context menu or choose **Show All** in the tray to bring them forward.
- Autostart applies only to the current user. On stripped-down systems without a Chinese font, Chinese text may show as tofu boxes—install any Chinese font to resolve.
- Screenshot tools such as DingTalk may grab `Ctrl+Shift+Y` or `Ctrl+Shift+Del`; rebind them in **Shortcut Settings** or disable the conflicting hotkeys. Editing-format keys such as `Ctrl+Shift+F` are fixed and cannot be rebound.

## More documentation

- Built-in **User Guide**: gear menu → **User Guide…** / **使用说明…**
- For contributors: [Dependencies, structure, and build guide](docs/DEVELOPMENT.en.md) · [Local verification and release records](docs/QA.en.md)

## Author and license

- Author: **lazyskyz** ([GitHub](https://github.com/lazyskyz))
- Repository: <https://github.com/lazyskyz/SliPin>
- License: [MIT](LICENSE) · Copyright (c) 2026 lazyskyz
