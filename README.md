# Better Alt+Tab

A clearer window switcher for Windows 11, written in Rust. It runs in the background and replaces the system Alt+Tab:
your apps sit in a bar at the bottom, and live previews of the selected app's windows appear in a panel above it.

The app's own interface (tray menu, labels) is currently in Polish only.

## Getting started

1. Download the zip from the [latest release](https://github.com/Adamki333/better-alt-tab/releases/latest).
2. Unpack it somewhere permanent and open `LepszyAltTab.exe`.
3. A two-window icon appears next to the clock. Right-click it for settings.

The program is not code-signed, so Windows may show a SmartScreen warning.

To start it with Windows, tick **Uruchamiaj razem z Windows** in the tray menu. If you move the file, tick it again.

## Keys

Hold **Alt** and use:

| Key | Action |
|---|---|
| Tab / Shift+Tab, ← → | next / previous app |
| `` ` `` (above Tab), ↑ ↓ | next / previous window of the selected app |
| letters | search by window title and app name; Polish accents are optional |
| 1–9 | jump straight to the app with that number |
| Delete | close the selected window |
| Esc | cancel |

Releasing Alt switches to the selected window. A quick Alt+Tab returns to the previous app without showing the list,
and a quick Alt+`` ` `` returns to the previous window of the same app.
With the mouse: click to select, middle-click or ✕ to close a window.

## Appearance and rustyfiles

Both panels are drawn with HyperGlass, the same glass as the dock in [rustyfiles](https://github.com/gelenmedya/rustyfiles)
(a copy of its `rf-glass` library, in `vendor/rf-glass`). If the glass cannot run, a plain dark or light background is used.

If rustyfiles is installed, the switcher also follows its theme, colours, font, text size and glass settings, read from
`%LOCALAPPDATA%\rustyfiles-addons\look.json`. Changes show up the next time you press Alt+Tab. With the "Solid" material
the panels have no glass. Without rustyfiles, the Windows theme and accent colour are used.

Keep rustyfiles' own Alt+Tab switcher (`shell_own_switcher`) turned off, because both react to the same keys.

## Limitations

- While a program running as administrator is in front, Windows does not pass keys to the switcher, so the regular Alt+Tab appears.
- Only windows on the current virtual desktop are listed.
- Minimized windows show a large icon instead of a preview.
- The light theme and monitors with different scaling have not been tested in practice yet.

## Uninstalling

Untick the startup option, choose **Zakończ** (Quit) in the tray menu and delete the folder.
Settings are stored in the registry under `HKCU\Software\LepszyAltTab`.

## Building

You need the `x86_64-pc-windows-gnu` version of Rust. Neither Visual Studio nor MinGW is required.

```powershell
./build.ps1 -Test
```

Always build with `build.ps1`. Plain `cargo build` uses a linker that produces a program that crashes on start
(explained in `tools/dlltool.rs`).

| File | Contents |
|---|---|
| `src/hook.rs` | keyboard hook |
| `src/winlist.rs` | window list, order, names, search |
| `src/app.rs` | switching logic |
| `src/layout.rs` | size and position of everything on screen |
| `src/render.rs` | drawing |
| `src/icons.rs` | loading icons in the background |
| `src/tray.rs`, `src/settings.rs` | menu, settings, appearance (including rustyfiles) |
| `vendor/rf-glass` | the glass from rustyfiles |

## License

MIT, Copyright (c) 2026 Adam Kluczyński. See `LICENSE`.
The glass in `vendor/rf-glass` comes from rustyfiles and has its own MIT license (Özer Güzel).
