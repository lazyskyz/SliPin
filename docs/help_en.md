# User Guide

**Slip it. Pin it.**

SliPin is a portable desktop sticky-note app for Windows 11 x64. Run the single `SliPin.exe` directly—no installation required. All data is stored next to the executable, so you can carry the whole folder on a USB drive.

## 1. Getting started

- On first launch, SliPin creates one yellow note automatically, horizontally centered and positioned 61.8% down from the top of the screen, with a default font size of 18.
- **Click the note to start editing**; the caret moves to the end automatically. Moving the pointer away saves your changes and returns to an uncluttered note surface.
- On hover or while editing, a top toolbar appears (last modified, delete, settings, always on top, pin to desktop, hide content, close) along with a bottom formatting bar (H1/H2, bold, italic, font & size, color, checkbox, list, reminder, new page).
- Right-click a note at any time to open the full context menu. Even an empty note enters edit mode with a single click.

## 2. Working with notes

- **New note**: press the global hotkey `Ctrl+Alt+N` from any application, or choose **New Note** from the context or tray menu.
- **Move and resize**: drag the blank strip at the top of the note to move it; drag any edge or corner to resize. Both gestures work in display and edit modes.
- **Pages**: right-click **Pages** to create, switch, rename, or close pages. Each page stores its own Markdown content. The `+` button in the bottom bar is equivalent to **New Page**.
- **Colors and styling**: right-click **Note Color** to choose from Yellow `#FCE174`, Green `#B4E8C6`, Blue `#B0DBFA`, and Red `#FBC6B8`; body text defaults to pure black `#000000`. **Note Settings…** in the gear menu controls the font, font size, text color, paper color, opacity, width and height, and aspect-ratio lock, saved independently for each note.
- **Show or hide content**: the slashed-eye button or `Ctrl+/` hides the text while keeping the note on screen; edit the note to restore it.
- **Inline `@time` reminders (one unified system, per item)**: add `@HH:MM` (today, or tomorrow if that time has already passed), `@MM-DD HH:MM`, or `@YYYY-MM-DD HH:MM` anywhere in a line—typically at the end, for example `- [ ] Send the report @18:30`. You can set multiple reminders per note and per page; when one is due, the popup shows that exact line. Checking the item off (`- [x]`) or deleting the `@time` marker stops its reminder. The context menu displays the next reminder and the total count.
- **Bell shortcut**: place the caret on the line you want to be reminded about, then click the bottom-bar bell or press `Ctrl+Shift+R`. **In 5 minutes / In 30 minutes / In 1 hour** appends the corresponding `@time` to that line; **Custom…** opens the calendar and hour/minute picker for any future date and time. The top row of the menu shows the current line's existing reminder and remaining time—click it to clear. Legacy page-level reminders are automatically migrated to a `- [ ] Reminder @time` line on first load.
- **Search Notes**: press `Ctrl+F` or use the search box in **Note Settings…** to find text across the titles and bodies of all notes and pages.
- **Note Workspaces**: the tray **Note Workspaces** menu holds four workspace snapshots for switching between entire sets of notes. Use **Add to Note Workspace** in the context menu to manage which notes belong to a workspace.

## 3. Pinning to the desktop and peeking

- **Pin to Desktop** (`Ctrl+L`): attaches the note to the desktop layer and removes it from the taskbar. **Win+D will not hide it**, while ordinary windows still cover it normally.
- **Always on Top** (`Ctrl+T`): mutually exclusive with pinning; keeps the note above all other windows.
- **Temporary peek (double-tap a modifier)**: by default, press **Alt** twice within 350 ms to temporarily raise all pinned notes for a quick look—without stealing focus or writing to disk. Press **Esc** to send them back to their exact desktop Z-order and coordinates, even if you moved them while they were raised.
- To change the behavior, go to **Shortcut Settings → Peek at Pinned Notes** and configure the double-tap key (Alt / Ctrl / Shift / Win), the interval (150–1500 ms), and the restore key (Esc / F1–F12 / `` ` ``, etc.). Changes take effect immediately and persist across restarts.

## 4. Keyboard shortcuts

**Shortcut Settings…** in the gear menu lets you rebind 14 note actions plus the three peek settings. Defaults:

| Action | Shortcut |
|---|---|
| New note (global) | `Ctrl+Alt+N` |
| Edit / Finish editing | `Ctrl+E` / `Ctrl+S` |
| Hide to tray / Show all / Hide all | `Ctrl+H` / `Ctrl+Shift+S` / `Ctrl+Shift+H` |
| Delete note / Exit program | `Ctrl+Shift+Del` / `Ctrl+Q` |
| Pin to Desktop / Always on Top | `Ctrl+L` / `Ctrl+T` |
| Cycle note color / Hide content | `Alt+C` / `Ctrl+/` |
| Search Notes / Remind current line | `Ctrl+F` / `Ctrl+Shift+R` |

**Fixed standard shortcuts**: `Ctrl+B` bold, `Ctrl+I` italic, `Ctrl+Shift+X` strikethrough, `Ctrl+Alt+1/2/0` heading 1, heading 2, and clear heading, `Ctrl+M` clear formatting, `Alt+X` task list, `Ctrl+Shift+L` bullet list, `Ctrl+K` insert link, `Ctrl+Shift+F` font & size. These always use their defaults.

**Text zoom (Windows Notepad behavior)**: available in both display and edit modes. `Ctrl+wheel` zooms by ±10% per notch; `Ctrl+=` / `Ctrl+Numpad +` zooms in, `Ctrl+-` / `Ctrl+Numpad -` zooms out, and `Ctrl+0` / `Ctrl+Numpad 0` resets to 100%. The range is 10%–500%. Only the on-screen text is scaled—the window size and the saved font size remain unchanged.

## 5. Language and data

- **Language**: choose **Language** in the gear menu to switch between Simplified Chinese and English instantly. The choice is saved to `settings.yaml`.
- **Data files**: `slipin.yaml` (note metadata), `settings.yaml` (global settings), `hotkeys.yaml` (shortcut bindings), `scenes.yaml` (workspaces), and `slips/*.md` (plain Markdown note bodies).
- **Moving to another PC**: copy the entire folder. To uninstall, delete the executable and those data files; if autostart is enabled, also remove the `SliPin` entry from the registry's `Run` key.
- **Single instance**: launching SliPin again wakes the running instance instead of opening a second copy.
- **Start with Windows**: available only in the system tray's context menu; writes to `HKCU\...\Run` for the current user.

## 6. Troubleshooting

- **A pinned note is buried under other windows?** Double-tap Alt (or your configured peek key) to raise it temporarily, then press Esc to return it; alternatively, choose **Show All Notes** in the tray.
- **A shortcut does nothing?** Screen-capture tools such as DingTalk can intercept `Ctrl+Shift+F`, `Ctrl+Shift+R`, or `Ctrl+Shift+Del`. Rebind those actions in **Shortcut Settings** or disable the other app's hotkeys.
- **Chinese characters show as boxes?** A Chinese system font is required (Microsoft YaHei is loaded from `C:\Windows\Fonts`). Install any Chinese font on stripped-down systems.
