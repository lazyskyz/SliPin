# User Guide

**Slip it. Pin it.**

SliPin is a portable desktop sticky-note app for Windows 11 x64. Run the single `SliPin.exe` directly—no installation required. All data is stored next to the executable, so you can carry the whole folder on a USB drive.

## 1. Getting started

- On first launch, SliPin creates one marigold note automatically, horizontally centered and positioned 61.8% down from the top of the screen, with a default font size of 18.
- **Click the note to start editing**; the caret moves to the end automatically. Moving the pointer away saves your changes and returns to an uncluttered note surface.
- On hover or while editing, a top toolbar appears (last modified, delete, settings, always on top, pin to desktop, hide content, close) along with a bottom formatting bar (H1/H2, bold, italic, font & size, color, checkbox, list, reminder, new note).
- Right-click a note at any time to open the full context menu. Even an empty note enters edit mode with a single click.

## 2. Working with notes

- **New note**: press the global hotkey `Ctrl+Alt+N` from any application, or choose **New Note** from the context or tray menu.
- **Move and resize**: drag the blank strip at the top of the note to move it; drag any edge or corner to resize. Both gestures work in display and edit modes.
- **One body per note**: each note has a single Markdown body. Use **Rename Note…** in the right-click menu to change its title; the `+` button in the bottom bar creates a new note.
- **Colors and styling**: right-click **Note Color** or press `Alt+C` to cycle through eight presets—eight equal-width swatches in two rows: top Marigold `#FBC641`, Tan `#B9956A`, Butter Yellow `#FFE8A3`, Teal `#2E8B84`; bottom Cobalt `#00489B`, Burgundy `#A62B43`, Mist Blue `#C6E1F4`, Lilac `#DED5F2`. **Note Settings…** in the gear menu shows all eight at the same size and font size and offers three coordinated text colors—pure black `#000000` (default), Indigo Ink `#23395B` (cool dark ink), and Ivory Ink `#FFF6E8` (warm light ink)—plus custom RGB. **Default** ink follows the paper tone (pure black on light paper, pure white `#FFFFFF` on dark Cobalt and Burgundy for legibility). Font, font size, paper color, opacity, width and height, and aspect-ratio lock are saved independently for each note.
- **Show or hide content**: the slashed-eye button or `Ctrl+/` hides the text while keeping the note on screen; edit the note to restore it.
- **Inline `@time` reminders (one unified system, per item)**: add `@HH:MM` (today, or tomorrow if that time has already passed), `@MM-DD HH:MM`, or `@YYYY-MM-DD HH:MM` anywhere in a line—typically at the end, for example `- [ ] Send the report @18:30`. You can set multiple reminders per note; when one is due, the popup shows that exact line. Checking the item off (`- [x]`) or deleting the `@time` marker stops its reminder. The context menu displays the next reminder and the total count.
- **Bell and Reminder List**: click the bottom-bar bell to open the **Reminder List**—a fixed 300 px wide vertical panel whose height adapts to its contents, docked 12 px beside the triggering note and automatically avoiding all visible notes (right → left → down → up). It gathers every inline `@time` reminder across all notes in due-time order. Choose **Jump** to open the exact note and line; choose **Clear** to remove that line's marker. At the bottom of the list you can quickly set **In 5 minutes / In 30 minutes / In 1 hour / Custom…** (or clear the reminder) for the line where your caret was. `Ctrl+Shift+R` also opens the reminder list and quick actions. Legacy reminders are automatically migrated to a `- [ ] Reminder @time` line on first load.
- **Search Notes**: press `Ctrl+F` or use the search box in **Note Settings…** to find text across the titles and bodies of all notes.
- **Note Workspaces**: the tray **Note Workspaces** menu holds four workspace snapshots for switching between entire sets of notes. Use **Add to Note Workspace** in the context menu to manage which notes belong to a workspace.
- **Deleting and the Recycle Bin (7-day buffer)**: the toolbar trash button requires **clicking again within 3 seconds** to guard against stray clicks; **Delete This Note** in the context menu and `Ctrl+Shift+Del` move the note to the Recycle Bin in a single step. The note moves with its position, color, font size, pinned/topmost state, and body intact. A brief **Moved to Trash · View** toast appears, and the tray **Trash (N)** menu opens it at any time. Each entry fits on one row (checkbox, title, deletion time, days left); check one or more entries and use the single **Restore** / **Delete Permanently** button pair for individual or batch actions, plus **Select All** and **Empty Trash**. Expired entries are purged on startup and every 2 hours while running.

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
- **Data files**: `slipin.yaml` (note metadata), `settings.yaml` (global settings), `hotkeys.yaml` (shortcut bindings), `scenes.yaml` (workspaces), `slips/*.md` (plain Markdown note bodies), and `trash/` (`<id>.md` body + `<id>.yaml` metadata and deletion timestamp).
- **Moving to another PC**: copy the entire folder (include `trash/` to keep the Recycle Bin). To uninstall, delete the executable and those data files; if autostart is enabled, also remove the `SliPin` entry from the registry's `Run` key.
- **Single instance**: launching SliPin again wakes the running instance instead of opening a second copy.
- **Start with Windows**: available only in the system tray's context menu; writes to `HKCU\...\Run` for the current user.

## 6. Troubleshooting

- **A pinned note is buried under other windows?** Double-tap Alt (or your configured peek key) to raise it temporarily, then press Esc to return it; alternatively, choose **Show All Notes** in the tray.
- **A shortcut does nothing?** Screen-capture tools such as DingTalk can intercept `Ctrl+Shift+F`, `Ctrl+Shift+R`, or `Ctrl+Shift+Del`. Rebind those actions in **Shortcut Settings** or disable the other app's hotkeys.
- **Chinese characters show as boxes?** A Chinese system font is required (Microsoft YaHei is loaded from `C:\Windows\Fonts`). Install any Chinese font on stripped-down systems.
