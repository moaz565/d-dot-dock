# Personal Windows 11 Dock (`nexus-dock`)

A lightweight, native Win32 app-launcher dock for Windows 11 written in Rust.
No Electron, WebView, .NET, service, driver, or resident helper process.

## Features

- **Native click-through architecture:** One `WS_EX_LAYERED | WS_EX_TRANSPARENT` visual window renders premultiplied BGRA icons, cached soft shadows, and high-contrast running indicators via `UpdateLayeredWindow`. Tiny `alpha = 1/255` hit-target windows sit strictly over each icon so gaps, shadows, indicators, and empty space always pass clicks and scroll events straight through to underlying apps.
- **Four edges:** Switch between Bottom, Top, Left, and Right at runtime from the tray (**Position**) or **Settings**. Automatically respects per-monitor DPI v2, work area, and auto-hide taskbar reveal strips.
- **Overflow protection:** Shrinks icons down to 28 DIP before showing an overflow (`...`) menu so pins are never discarded.
- **Pin types & management:** Supports local `.exe`, `.lnk` (preserving arguments & working dir), files, folders, and Store/MSIX packaged apps (`shell:AppsFolder` picker loaded on demand only). Includes Edit, Remove, Undo last removal, Lock, drag-to-reorder (`Esc` cancels, dragging off never deletes), and OLE drag & drop (Settings Add drop zone, temporary gap-drop overlay during active drags, **Open with** document drops, and PNG/ICO/TIF icon replacement stored locally).
- **Effects & refresh-rate pacing:** Separate Hover (`None` / `Magnify` / `Swing`), Click (`None` / `Bounce`), and Launch (`None` / `Bounce`) effects. Honors Windows reduced-animation preference (`SPI_GETCLIENTAREAANIMATION`). Driven by a wakeable `DwmFlush` helper thread that sleeps completely (0% CPU) once motion settles.
- **Delayed tooltips:** Native popup tooltip appears after 420 ms hover without stealing keyboard focus.
- **Windows integration:** Running indicators (matched by AppUserModelID then resolved `.exe` path; excludes `DWMWA_CLOAKED` windows, hidden helpers, desktop, and self), smart left-click (launch / focus / multi-window menu), middle-click launch-again, visibility modes (`Always`, `Auto-hide` via passive `RIDEV_INPUTSINK` Raw Input while hidden, `Dodge` via `SetWinEventHook`), fullscreen suppression (`SHQueryUserNotificationState` + monitor-bounds check), configurable global hotkey (`Ctrl+Alt+Space` default), `TaskbarCreated` tray recovery, and opt-in Task Scheduler start at sign-in (off by default).

## Build & Run

Requires Rust stable (`x86_64-pc-windows-msvc`) and Visual Studio Build Tools (C++ workload + Windows SDK):

```powershell
cargo test
cargo build --release
.\target\release\nexus-dock.exe
```

Optional flags:
- `--settings` — open Settings on launch
- `--hidden` — start hidden with Raw Input reveal enabled
- `--seed-fixture` — seed the 20-pin benchmark fixture if `settings.toml` does not exist yet
- `--bench-startup` — write `startup_to_first_present_ms` to `%TEMP%\personal-dock-bench.txt`

## Configuration Reference

Settings live at `%APPDATA%\PersonalDock\settings.toml` (written atomically with `.toml.bak` backup; corrupt files are preserved; newer unknown `schema_version` files are never overwritten).

| Key | Default | Description |
|---|---|---|
| `schema_version` | `1` | Schema version (do not downgrade) |
| `edge` | `"bottom"` | `"bottom"`, `"top"`, `"left"`, `"right"` |
| `icon_dip` | `48.0` | Base icon size in DIP (`24.0`–`96.0`) |
| `gap_dip` | `8.0` | Gap between icons in DIP (`0.0`–`32.0`) |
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

Icon cache (disposable): `%LOCALAPPDATA%\PersonalDock\cache\`
Custom replacement icons: `%APPDATA%\PersonalDock\icons\`

## Known Matching Limits

- **Launcher / stub processes** (apps whose shortcut launches a separate binary) may not match the running window's resolved executable path if no `AppUserModelID` is present.
- **Browser profiles / PWAs** sharing the same browser executable group under that executable unless they expose distinct `AppUserModelID`s.
- **Ordinary documents and folders** are intentionally not marked as running just because their default handler app is open.
- **Packaged (MSIX/Store) apps** match strictly by `AppUserModelID` and activate via `IApplicationActivationManager`.
- **Elevated (Administrator) windows:** A standard-user dock cannot activate/focus elevated windows due to UIPI.

## Clean Removal

1. Right-click the tray icon → **Exit**.
2. If you enabled **Start at sign-in**, disable it in Settings first (or run `schtasks /Delete /TN PersonalDock_AutoStart /F`).
3. Delete:
   - `%APPDATA%\PersonalDock\` (settings & custom icons)
   - `%LOCALAPPDATA%\PersonalDock\` (disposable icon cache)
   - The `nexus-dock.exe` executable / repo folder.
