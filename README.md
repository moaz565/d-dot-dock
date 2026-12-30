# D-Dot Dock (`d-dot-dock`)

A lightweight, native Win32 app-launcher dock for Windows 11 written in Rust.
No Electron, WebView, .NET, service, driver, or resident helper process.

## Download

Download the latest **`d-dot-dock.exe`** directly from the [GitHub Releases](https://github.com/moaz565/d-dot-dock/releases/latest) page and run it — no Rust toolchain or installer required.

## Features

- **Native click-through architecture:** One `WS_EX_LAYERED | WS_EX_TRANSPARENT` visual window renders premultiplied BGRA icons, cached soft shadows, separators, and high-contrast running indicators via `UpdateLayeredWindow` (reusing a cached GDI DIB surface). Tiny `alpha = 1/255` hit-target windows sit strictly over each icon so gaps, shadows, indicators, and empty space pass clicks and scroll events straight through to underlying apps.
- **Four edges:** Switch between Bottom, Top, Left, and Right at runtime from the tray (**Position**) or **Settings**. Automatically respects per-monitor DPI v2, work area, and auto-hide taskbar reveal strips.
- **Overflow protection:** Shrinks icons down to 28 DIP before showing an overflow (`...`) menu so pins are never discarded.
- **Pin types & management:** Supports local `.exe`, `.lnk` (preserving arguments & working dir), files, folders, Store/MSIX packaged apps (`shell:AppsFolder` picker loaded on demand only), and **draggable separators** (horizontal on Left/Right docks, vertical on Top/Bottom docks). Includes Edit, Remove, Undo last removal, Lock, drag-to-reorder (`Esc` cancels, dragging off never deletes), and OLE drag & drop (Settings Add drop zone, temporary gap-drop overlay during active drags, **Open with** document drops, and PNG/ICO/TIF icon replacement stored locally).
- **Smooth effects & refresh-rate pacing:** Continuous cursor-tracked raised-cosine wave magnification with anchor-free neighbor spreading, separate Hover (`None` / `Magnify` / `Swing`), Click (`None` / `Bounce`), and Launch (`None` / `Bounce`) effects. Honors Windows reduced-animation preference (`SPI_GETCLIENTAREAANIMATION`). Driven by a wakeable `DwmFlush` helper thread that sleeps completely (0% CPU) once motion settles.
- **No hover popup clutter:** Hovering magnifies cleanly with a standard arrow cursor and no black tooltip label box.
- **Windows integration:**
  - Running indicators (matched by `AppUserModelID` first, then resolved `.exe` path, plus Windows 11 redirect stubs like `notepad.exe`/`calc.exe`; excludes `DWMWA_CLOAKED` windows, hidden helpers, desktop, and self).
  - Smart left-click (launch / focus / multi-window menu) and middle-click launch-again.
  - Visibility modes: `Always`, `Auto-hide` (passive `RIDEV_INPUTSINK` Raw Input only while hidden), and `Dodge` (event-driven via `SetWinEventHook`).
  - Fullscreen suppression (`SHQueryUserNotificationState` + monitor-bounds check; distinguishes maximized windows from fullscreen, preserves prior state during Alt+Tab/Task View, and restores immediately on desktop/taskbar via 3-finger swipe down or `Win+D`).
  - Configurable global hotkey (`Ctrl+Alt+Space` default) with conflict detection (leaves existing app registrations untouched).
  - `TaskbarCreated` tray icon recovery.
  - Opt-in **Start at sign-in** via **Task Scheduler XML** (`DDotDock_AutoStart`): current user only, `InteractiveToken`, `LeastPrivilege`, runs on battery and never stops on battery, no execution time limit (`PT0S`), no logon delay (`PT0S`), no duplicate instances (`IgnoreNew`), and full executable path in `<Command>` (handles spaces properly). Works from a standard non-admin session.
  - Clear Win32 `MessageBoxW` error dialogs if startup fails or a hotkey conflicts.

## Build & Run

Requires Rust stable (`x86_64-pc-windows-msvc`) and Visual Studio Build Tools (C++ workload + Windows SDK):

```powershell
cargo test
cargo build --release
.\target\release\d-dot-dock.exe
```

Optional CLI flags:
- `--settings` — open Settings on launch
- `--hidden` — start hidden with Raw Input reveal enabled
- `--seed-fixture` — seed the 20-pin benchmark fixture if `settings.toml` does not exist yet
- `--bench-startup` — write `startup_to_first_present_ms` to `%TEMP%\d-dot-dock-bench.txt`

## Settings Controls

Right-click the tray icon → **Settings** (tool window style — hidden from taskbar and Alt+Tab, accepts keyboard focus normally, closing it leaves the dock running):
- **Pins:** Add File / Folder / App / Separator, drop shortcuts directly onto the pins list, Edit (label, target/AUMID, arguments, work dir, custom icon), Move Up / Down, Remove, Undo Remove.
- **Appearance & Effects:** Edge, Hover / Click / Launch effects, Icon DIP, Gap, Edge gap (per docked edge), **Dot color** picker, Zoom, **Anim ms**, **Reveal ms**, **Hide ms**, **Global Hotkey** (enable checkbox, modifier preset, key name: `Space`, `Tab`, `` ` ``, `A`–`Z`, `0`–`9`, `F1`–`F12`).
- **System:** Lock items, **Start at sign-in** (queried and updated off the UI thread so Settings opens immediately), Mode (`Always` / `Auto-hide` / `Dodge`), Open Settings Folder.

## Configuration Reference

Settings live at `%APPDATA%\D-Dot Dock\settings.toml` (written atomically with `.toml.bak` backup; corrupt files are preserved; newer unknown `schema_version` files are never overwritten).

| Key | Default | Description |
|---|---|---|
| `schema_version` | `1` | Schema version (do not downgrade) |
| `edge` | `"bottom"` | `"bottom"`, `"top"`, `"left"`, `"right"` |
| `icon_dip` | `48.0` | Base icon size in DIP (`24.0`–`96.0`) |
| `gap_dip` | `8.0` | Gap between icons in DIP (`0.0`–`32.0`) |
| `edge_margin_dip` | `0.0` | Space between dock and docked edge in DIP (`0.0`–`64.0`) |
| `indicator_color` | `"#FFFFFF"` | Hex RGB color for the running-app indicator dot |
| `max_zoom` | `1.4` | Peak hover magnification (`1.0`–`2.2`) |
| `anim_speed_ms` | `160` | Transition feel (`60`–`600`) |
| `hover_effect` | `"magnify"` | `"none"`, `"magnify"`, `"swing"` |
| `click_effect` | `"bounce"` | `"none"`, `"bounce"` |
| `launch_effect` | `"bounce"` | `"none"`, `"bounce"` |
| `visibility_mode` | `"always"` | `"always"`, `"auto_hide"`, `"dodge"` |
| `reveal_dwell_ms` | `250` | Hidden-edge dwell before reveal (`50`–`2000`) |
| `hide_delay_ms` | `600` | Hide delay (`100`–`5000`) |
| `locked` | `false` | Blocks add/edit/reorder/remove; launching still works |
| `hotkey_enabled` | `true` | Enables global show/hide hotkey |
| `hotkey_vk` | `32` | Virtual-key code (`0x20` = Space) |
| `hotkey_mods` | `16387` | `MOD_CONTROL \| MOD_ALT \| MOD_NOREPEAT` |

Icon cache (disposable): `%LOCALAPPDATA%\D-Dot Dock\cache\`
Custom replacement icons: `%APPDATA%\D-Dot Dock\icons\`

## Known Matching Limits

- **Launcher / stub processes** (apps whose shortcut launches a separate binary) may not match the running window's resolved executable path if no `AppUserModelID` is present.
- **Browser profiles / PWAs** sharing the same browser executable group under that executable unless they expose distinct `AppUserModelID`s.
- **Ordinary documents and folders** are intentionally not marked as running just because their default handler app is open.
- **Packaged (MSIX/Store) apps** match strictly by `AppUserModelID` and activate via `IApplicationActivationManager`.
- **Elevated (Administrator) windows:** A standard-user dock cannot activate/focus elevated windows due to UIPI.

## Clean Removal

1. Right-click the tray icon → **Exit**.
2. If you enabled **Start at sign-in**, disable it in Settings first (or run `schtasks /Delete /TN DDotDock_AutoStart /F`).
3. Delete:
   - `%APPDATA%\D-Dot Dock\` (settings & custom icons)
   - `%LOCALAPPDATA%\D-Dot Dock\` (disposable icon cache)
   - The `d-dot-dock.exe` executable / repo folder.

## License

Licensed under the [MIT License](LICENSE).
