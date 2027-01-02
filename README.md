# MateChimi Installer

Clean-slate, update-safe installer and launcher suite built exclusively for [MateChimi](https://github.com/Tenshou170/MateChimi) (**UM:PD**), featuring a **Material Design 3** GUI (`egui-material3`) and **AGPL-3.0-only** licensing.

Drops legacy **Cellar (`apphelp.dll`)**, **DotLocal (`DevOverrideEnable`)**, and **FunnyHoney (`bsdiff` EXE patching)** completely in favor of in-house implementations designed for **Windows**, **Linux (Wine/Proton)**, and **macOS (Wine/CrossOver)**.

## Workspace Layout

| Crate | Output | Role |
|---|---|---|
| `crates/installer` | `hachimi_installer.exe` | Material Design 3 GUI + headless CLI (compatible with MateChimi's self-updater) |
| `crates/launcher` | `matechimi_launcher.exe` | Suspended-process early-bird APC injector for JP Steam & DMM launchers |
| `crates/payload` | `matechimi_payload.dll` | Unified in-process loader setting `SetDllDirectoryW` and loading `plugins/*.dll` |
| `crates/dmm-bridge` | `matechimi_dmm_bridge.dll` | DMM Game Player / Fast Launcher hook (`CreateProcessW` APC + 6-API `X.old` mask) |

## Client Modes

| Client | Default Mode | Optional Mode |
|---|---|---|
| **Global Steam (`3224770`)** | Direct proxy (`cri_mana_vpx.dll`) | — |
| **TW / KOMOE** | Direct proxy (`cri_mana_vpx.dll`) | — |
| **JP Steam (`3564400`)** | Runtime (`launcher` + `payload`, zero game files modified) | — |
| **JP DMM** | Runtime (`dmm-bridge` + `payload`, zero game files modified) | Static unpack (`Senbei` + `X.old` mask) |

Proxy installs preserve any pre-existing non-MateChimi root
`cri_mana_vpx.dll` and existing `steam_appid.txt` as `.matechimi.bak`
sidecars and restore them during uninstall. The DMM Fast Launcher detector
also checks its standard `%APPDATA%\DMMGamePlayerFastLauncher` install
location.

## Building

```sh
# Cross-check / build for Windows from Linux
cargo xwin build --target x86_64-pc-windows-msvc --workspace --release

# Unit tests (cross-compiled for Windows)
cargo xwin test --target x86_64-pc-windows-msvc -p hachimi_installer --no-run
```

To embed offline payloads, place `hachimi.dll` (and optionally `matechimi_launcher.exe`, `matechimi_payload.dll`, `matechimi_dmm_bridge.dll`) in the repo root and build with `--features compress_bin`.

The GUI's **Verify** action checks installed files and configuration, and
compares the installed mod DLL's product version with the latest release (or
the embedded version when offline). It reports DLLs that are outdated or whose
version cannot be read. The CLI compares against its embedded version when
available. Rerun **Install / Repair** to restore missing runtime files, update
an outdated DLL, or regenerate launch configuration. The CLI supports the
same check with
`hachimi_installer.exe verify --install-dir <game-dir> [--external-dir <dir>]`.
For a DMM install outside the detected locations, provide
`--dmm-launcher <path-to-exe>` during installation or select the executable in
the GUI. On Wine/Proton, generated DMM wrappers honor an existing `WINEPREFIX`,
otherwise use `${STEAM_COMPAT_DATA_PATH}/pfx` when available, and finally fall
back to `~/.wine`; set `WINE` to override the Wine executable.

## License

Licensed under **AGPL-3.0-only** — see [LICENSE](LICENSE) and [NOTICE](NOTICE).
