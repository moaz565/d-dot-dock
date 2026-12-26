# Personal Windows 11 dock: coding agent brief (final)

Build an original, lightweight Windows 11 app-launcher dock in Rust for one user on one monitor. It shows pinned apps as icons, appears in the notification area (system tray), and never appears in the taskbar or Alt+Tab. Winstep Nexus Dock is an interaction reference only. Do not copy its code, skins, icons, sounds or other assets, and do not depend on it.

Priorities, in order:
1. Never interfere with Windows input, the taskbar, or other apps' clicks.
2. Reliable launching of pinned items.
3. Fast sign-in, low memory, near-zero idle CPU.
4. Smooth, native-refresh animation.
5. Convenience features.

This brief is saved in the project folder. Reread it at the start of every stage.

## Stage 0: plan, then STOP

Plan only. Inspect the existing project and Git status read-only. If you have Windows access, check Rust stable, Cargo, the MSVC target, C++ build tools, Windows SDK and Git, without changing anything. Otherwise give me the exact checks to run.

Ask before installing anything, including profiling tools. List every proposed crate with its purpose and download size for approval. Never elevate automatically.

Return:
- environment findings
- architecture and thread ownership
- proposed file tree
- risks, tests and a performance measurement plan
- only the questions that materially affect the design
- an explanation of how you will prove cross-process click-through and hidden-dock reveal without idle polling
- requirements listed separately from proposed defaults

Do not create files, install, build, commit or change system settings until I approve.

## Architecture and boundaries

- Rust stable with native Win32 through the `windows` crate. Use the MSVC target that matches my PC. Native Win32 settings controls. Release GUI executable with no console window.
- No Electron, Tauri, WebView, .NET, Windows service, driver, or resident helper process. Keep dependencies minimal and commit `Cargo.lock`.
- Start with CPU rendering into a per-pixel layered window (`UpdateLayeredWindow`), with no Direct3D device. Measure memory, CPU and frame times during magnification. Use GPU rendering only if this can't stay smooth, and ask me first.
- `UpdateLayeredWindow` needs premultiplied BGRA pixels. Avoid dark fringes and halos around icons and shadows.
- Click-through rules:
  - Visible but faint pixels (such as shadows) still catch clicks in a layered window unless the window is click-through.
  - `HTTRANSPARENT` is insufficient across processes.
  - Do not forward synthetic clicks.
  - Do not make the whole dock unclickable.
  - Proposed approach to prove first: one layered, click-through window (`WS_EX_LAYERED | WS_EX_TRANSPARENT`) draws all visuals, and small nearly invisible windows over the icons receive input and drops. Compare with a single per-pixel layered window. Show that nothing visible is clipped.
- Run as a standard user. No app-initiated network traffic, telemetry, update checks or remote assets. No drive scans or installed-app enumeration at startup. Apps the user launches are outside this boundary.
- One instance per interactive user session. A second launch shows Settings or the dock and then exits.
- Event-driven message loop. Use shell and window notifications with coalesced updates. No permanent frame loop, periodic process scans, global input hooks or busy waiting. Short-lived timers only for pending interactions or recovery.
- Release native resources and handle renderer or device loss.

## Presentation and input

- The dock can sit centered on the top, bottom, left or right edge of the monitor. The edge is switchable at runtime from the tray and Settings.
- Stay inside the current monitor work area, including peak animation and shadows. Never hide, resize, replace or modify the Windows taskbar. Never reserve desktop space that changes the taskbar. Respect taskbar auto-hide and its reveal area.
- An auto-hide taskbar does not shrink the work area. Detect it with `SHAppBarMessage` and keep the dock and its reveal zone off the taskbar's reveal strip.
- Recalculate layout on work-area, DPI, display configuration and resume events. Use per-monitor DPI awareness V2 and logical sizes.
- Visuals: icons only. Fully transparent background, no panel, border or blur. Soft cached shadows. Running marks must be legible on both black and white backgrounds. Delayed tooltips with labels, no permanent labels.
- Stay above normal windows when visible. Hover and reveal never steal keyboard focus. Settings accepts focus normally.
- Only icon hit shapes respond to the mouse. Gaps, shadows, indicators and empty space pass clicks and scroll input through to windows in other processes. Verify during animation and at rest. When hidden, there is no invisible input-blocking strip.
- Notification-area icon menu: Settings, Add item, Show/Hide, Lock items, Exit.
- The dock, its helper windows and the Settings window have no taskbar button and no Alt+Tab entry (tool-window style). Proposed default for Settings; confirm if you want it to appear in the taskbar.
- Restore the tray icon if Explorer starts late or restarts (listen for the TaskbarCreated message). Exit removes the tray icon, hotkeys and resources. Closing Settings does not exit the dock.
- If there are no pins on first run, open Settings with an Add action. Adding must always be possible from the tray when unlocked.
- If pins exceed the available span, shrink icons to an agreed minimum, then use an overflow menu. Never discard pins.

## Pins and launching

- Pinned items only by default. Supported pin types: local `.exe`, `.lnk`, files, folders, and installed packaged (Store/MSIX) apps.
- Pickers: file and folder pickers, plus a separate installed-app picker loaded on demand only.
- Packaged apps: use shell identities and activation, never hardcoded install paths.
- Preserve original shortcut semantics, including arguments and working folder.
- Load high-resolution icons (up to 256 px, for example through `IShellItemImageFactory`) and scale down, so magnified icons stay sharp. Decode replacement images with Windows Imaging Component.
- Open files and folders with their default handler. Handle spaces, Unicode, moved targets and missing icons.
- Never assemble a shell command string from dropped paths. Use shell APIs with explicit parameters.
- Right-click menu: Open, Launch again (where supported), Edit, Remove from dock.
- Edit: label, target, optional icon, and for direct executables, arguments and working directory.
- Icon replacement: dragging a PNG, ICO or TIF onto a pin replaces its icon (proposed). The replacement is stored as a local copy.
- Removing deletes only the pin, never the file or target. Undo the last removal.
- Lock blocks adding, editing, reordering and removal. It does not block launching or opening documents.
- Reorder by dragging a pin, with an insertion preview. Escape cancels. Dragging a pin off the dock never deletes it.
- Incoming Explorer drops use native OLE drag and drop. Provide an explicit Add drop zone in Settings, plus temporary insertion targets during a compatible drag over the dock. Normal gaps remain click-through. If detecting an incoming drag conflicts with click-through, demonstrate the conflict and ask before changing the interaction.
- Freeze magnification during an incoming drag so targets do not move.
- Once a drag enters an icon, temporarily expand a drop area over the gaps, so files can be inserted between pins. Remove it on drag leave or drop. Gaps are click-through at all other times. Prove this in stage 1.
- A document dropped directly on a compatible app opens with that app, even if the app is running. Distinguish "Open with" from "Pin" before release. Reject unsupported drops visibly.
- Never move, delete or silently execute dropped programs. Document privilege and packaged-app limits.
- Running indicator: shows when a matching, eligible user window exists, including minimized windows. A background process alone does not count. Use initial enumeration plus window events. Match by reliable app identity and resolved executable path, never by title alone. Exclude hidden helpers, the desktop and the dock itself.
- Ignore cloaked windows (`DWMWA_CLOAKED`). Match by Windows app ID (AppUserModelID) first, then by resolved executable path.
- Document ambiguous cases such as launcher processes and browser profiles. Do not mark ordinary documents as running just because their handler is open.
- Left click:
  - launches the app if it is closed
  - restores or focuses the one matching window
  - shows a compact native window menu when there are several matches
  - leaves an already foreground window active
- Middle click requests another instance where the app supports it.
- Respect Windows foreground restrictions. Avoid double-launching during a pending activation.

## Effects and visibility

- Separate effect groups, each individually configurable and each allowed to be off:
  - Hover: none, magnify, swing
  - Launch: none, bounce while the app starts (until its window appears or a timeout)
  - Click: none, bounce
- Adjustable icon size, spacing, animation speed and magnification.
- Proposed defaults: 48 DIP icons, 8 DIP gaps, 1.4× peak zoom, 160 ms hover transition, bounce on click.
- Animate icons inward toward the dock center on each edge. Keep the hovered target stable so it does not jitter.
- Honor the Windows reduced-animation preference.
- Cache icons at the sizes needed. No disk reads, icon extraction or device creation per frame.
- Pace animation to the monitor's refresh rate (for example with a high-resolution waitable timer or `DwmFlush`), not `WM_TIMER`. Stop it completely once motion settles.
- Reflections and water effects: not in v1. Possible later addition, only after performance is measured.
- Visibility modes:
  - always visible
  - hide after the pointer leaves
  - dodge: hide when an eligible window overlaps the resting dock bounds
- Avoid flicker with stable bounds and hysteresis. Ignore the dock's own windows and the desktop. Keep the dock open during menus, pointer interaction and drags. Allow temporary reveal over overlapping windows.
- Proposed reveal dwell: 250 ms. Proposed hide delay: 600 ms. Both adjustable.
- Reveal appears at the dock span along the work-area boundary, without crossing or covering the taskbar.
- Provide a hotkey-only reveal.
- For hidden-dock reveal, evaluate Raw Input (`RegisterRawInputDevices` with `RIDEV_INPUTSINK`). Register it only while the dock is hidden. This is not a global hook. Report CPU use while the mouse moves.
- Explain how dodge detection and reveal work without polling and without intercepting clicks. If constraints conflict, present alternatives for approval.
- Fullscreen: when a foreground app is fullscreen (including borderless games and video), hide the dock, suppress activation and stop unnecessary updates. Detect this from shell notification state (for example `SHQueryUserNotificationState`) and window events, not polling. Do not confuse maximized windows with fullscreen. Restore the prior state on exit.
- `SHQueryUserNotificationState` sends no notifications. Call it from window event callbacks, and also compare the foreground window's bounds with the monitor bounds.
- Manual Hide suppresses the dwell reveal until the user explicitly shows the dock (tray or hotkey). Ordinary auto-hide still allows dwell reveal.
- Global hotkey via `RegisterHotKey`, configurable. If the hotkey is already taken, show a conflict message. Do not override another app's registration.

## Persistence and sign-in

- Settings file: versioned TOML at `%APPDATA%\PersonalDock\settings.toml`. Persist ordered pins, app identities and preferences. Validate all values.
- Write safely: write a temporary file in the same directory, flush it, then replace the original. Keep a known-good backup.
- If the file is corrupt, preserve the original, recover from the backup or fall back to safe defaults, and notify me.
- Never overwrite a settings file with an unknown, newer schema version.
- Icon cache: bounded and disposable, under `%LOCALAPPDATA%`.
- Apply settings without restart. Provide "Open settings folder".
- Start at sign-in: opt-in, initially off. Prefer a current-user Task Scheduler logon trigger that runs in the interactive session, with least privilege, no configured delay, no duplicate registrations, and working on battery. Use a stable executable path, not a temporary build location.
- Verify registration and removal. If Task Scheduler is denied, offer a per-user Startup shortcut, with approval.
- Do not silently change methods. Do not modify unrelated startup entries.
- Do not wait for Explorer or the tray before drawing usable pins.

## Performance contract

Measure optimized release builds outside the debugger on my Windows PC. Record hardware, OS build, DPI, refresh rate, build flags, power mode and measurement methods. Test with 20 representative local pins and a saved configuration, with Settings closed. Keep profiling opt-in.

If you cannot run Windows tests, mark them unverified and provide reproducible steps. Never invent results.

| Target | How to verify |
|---|---|
| Memory at or below Nexus on this PC (about 6 MB in Task Manager); must stay under 15 MB | Compare both apps with the same pins and similar effects after 60 s idle, using Task Manager's Memory and Commit size columns. Also report peak during animation and after repeated Settings opens. No working-set trimming tricks. |
| Under 300 ms from process start to usable dock | From OS process creation to first presented, clickable frame with recognizable saved icons (not placeholders). Label any proxy timing. Report the first uncached run and the median and range of 10 warm starts. Separately measure sign-in to process start and sign-in to usable dock on real logons. |
| Near-zero idle CPU | Report CPU-time delta over 60 seconds, visible idle and hidden idle, normalized to one core. Verify there are no continuous redraws, frame timers or polling. |
| Native-refresh animation | Report actual refresh rate, frame budget, observed frame times and missed frames during hover sweeps and clicks. Distinguish frames submitted from frames presented. Test all four edges. |

If a target is missed, report measured values, the likely bottleneck, and the smallest proposed fix. Ask before relaxing a target, removing functionality or adding dependencies.

## Implementation stages (after plan approval)

1. **Prove the risky parts.** A transparent, interactive dock with test pins. Launching. Cross-process click-through over an unrelated app. Tray and Exit. Single instance. No focus theft, and no taskbar or Alt+Tab presence. Include the 20-pin benchmark fixture, baseline release metrics, and proof of non-blocking hidden reveal. Stop if input fails.
2. **Manage pins.** Native settings, persistence and recovery, pickers, shortcut and packaged-app activation, reorder, lock, edit, undo, icon replacement, drag and drop, and Open with. Test empty state, corrupt settings, missing targets and Unicode paths.
3. **Layout and motion.** Four edges, DPI and work-area changes, overflow, shadows, effects and tuning. Test fast pointer sweeps, animated gaps, and taskbar clearance at peak scale.
4. **Windows integration.** Running indicators, multi-window behavior, visibility modes, fullscreen, hotkey, sign-in and recovery. Test maximized versus fullscreen, Explorer restart, resume, hotkey conflicts and disabling start-at-sign-in. Repeat the benchmarks. Deliver the release executable, README, config reference and clean removal instructions.

After each stage:
- format the code, run Cargo check, Clippy, automated tests and a release build
- unit-test layout, state transitions, matching and recovery where practical
- report commands run, actual results, unresolved issues, and a short manual Windows checklist with expected outcomes
- commit only your scoped changes to local Git, and only after checks pass
- stop and wait for my explicit OK before the next stage

Never reset my edits. Never push. Never commit binaries or personal settings. Ask before creating a repository.

Track requirements and verification status. Do not silently omit or add features.

## Scope

In scope for v1: everything above.

Deferred (ask before adding): internal commands (lock, sleep, empty Recycle Bin, screenshot, show desktop), minimize-to-dock, keyboard navigation inside the dock, live icon reflections, settings import and export, invisible spacers, delete animation, local diagnostic log.

Out of scope: multiple monitors, multiple docks, shelves, grid stacks, drawers, taskbar replacement or modification, widgets and modules (clock, recycler, meters, weather, email), folder pop-ups, themes and skins, live window thumbnails, alarms and scheduler, cloud sync, auto-updater, plugins.
