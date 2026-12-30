<div align="center">

# RTX-FG-Manager

<img src="docs/brand-banner.webp" alt="RTX-FG-Manager — Your games. Your settings." width="100%">

**English** · [简体中文](README.zh-CN.md)

**Your games. Your settings. One place to manage frame generation.**

<a href="https://github.com/pandaligx/RTX-FG-Manager/releases/latest"><img alt="Latest release" src="https://img.shields.io/github/v/release/pandaligx/RTX-FG-Manager?style=flat-square&color=78b93c"></a>
<img alt="Windows 10 / 11 x64" src="https://img.shields.io/badge/Windows-10%20%2F%2011%20x64-0078D6?style=flat-square">
<a href="BUILDING.md#linux-appimage-experimental--实验性"><img alt="Linux experimental" src="https://img.shields.io/badge/Linux-experimental-FCC624?style=flat-square&logo=linux&logoColor=black"></a>
<img alt="Rust + GPUI" src="https://img.shields.io/badge/Rust%20%2B%20GPUI-native_UI-8A5A44?style=flat-square&logo=rust&logoColor=white">
<a href="LICENSE"><img alt="Manager license MIT" src="https://img.shields.io/badge/Manager-MIT-blue?style=flat-square"></a>
<a href="https://github.com/pandaligx/RTX-FG-Manager/stargazers"><img alt="GitHub stars" src="https://img.shields.io/github/stars/pandaligx/RTX-FG-Manager?style=flat-square"></a>

<a href="docs/download-stats.json"><img alt="Total downloads" src="docs/downloads-total.svg"></a>

[Download](#download) · [Interface tour](#interface-tour) · [Patch guide](#choose-a-patch) · [Changelog](CHANGELOG.md) · [中文文档](README.zh-CN.md)

<a href="https://github.com/pandaligx/RTX-FG-Manager/releases/download/v4.3.67/RTXManager.exe"><img src="docs/download-en.svg" alt="Download Windows x64" width="232" height="64"></a>
<a href="https://github.com/pandaligx/RTX-FG-Manager/releases/download/v4.3.67/RTXManager-4.3.67-x86_64.AppImage"><img src="docs/download-linux-en.svg" alt="Download Linux x86_64 AppImage (experimental)" width="232" height="64"></a>

</div>

---

**RTX-FG-Manager** is a portable tool maintained by **小南瓜**. Select a game to install a frame-generation patch, adjust its settings, see what other players use, or restore the game's original files.

[![Windows 4.3.49 game library in English. The Witcher 3 is selected, with the GPU, patch scheme, DLL entries and install action on the right.](docs/screenshot-home.webp)](docs/screenshot-home.webp)

## Download

**Version 4.3.67** · Windows 10 / 11 x64 · Linux x86_64 (experimental)

| Source | Windows x64 | Linux x86_64 | Release notes |
| :--- | :--- | :--- | :--- |
| **GitCode** | [RTXManager.exe](https://gitcode.com/gcw_qWIjmve7/RTX-FG-Manager/releases/download/v4.3.67/RTXManager.exe) | [AppImage](https://gitcode.com/gcw_qWIjmve7/RTX-FG-Manager/releases/download/v4.3.67/RTXManager-4.3.67-x86_64.AppImage) | [v4.3.67](https://gitcode.com/gcw_qWIjmve7/RTX-FG-Manager/releases/v4.3.67) |
| **GitHub** | [RTXManager.exe](https://github.com/pandaligx/RTX-FG-Manager/releases/download/v4.3.67/RTXManager.exe) | [AppImage](https://github.com/pandaligx/RTX-FG-Manager/releases/download/v4.3.67/RTXManager-4.3.67-x86_64.AppImage) | [v4.3.67](https://github.com/pandaligx/RTX-FG-Manager/releases/tag/v4.3.67) |

On Windows, download **`RTXManager.exe`** and run it. No separate Python, Rust or CUDA Toolkit installation is needed. Patch files download when selected; a verified complete cache can be reused offline. The release includes the signed executable and checksums.

### Linux (experimental)

Download **`RTXManager-4.3.67-x86_64.AppImage`** above. No compilation is needed. It requires x86_64, glibc 2.35 or newer (built on Ubuntu 22.04), system graphics drivers and desktop libraries. Run these commands in the download directory to make the AppImage executable and launch the manager.

```sh
chmod +x RTXManager-4.3.67-x86_64.AppImage
./RTXManager-4.3.67-x86_64.AppImage --wine-prefix "/path/to/prefix"
```

Replace `/path/to/prefix` with the game's Wine prefix directory. Steam Proton normally uses `steamapps/compatdata/<AppID>/pfx`. Add the game's Windows EXE once the manager opens. This build does not support native Linux ELF games. Configure Proton launch options manually. The AppImage includes the XKB keyboard libraries. Verify the download with its [SHA-256 checksum](https://github.com/pandaligx/RTX-FG-Manager/releases/download/v4.3.67/SHA256SUMS-linux.txt). See the [Linux instructions](BUILDING.md#linux-appimage-experimental--实验性) for dependencies, running without FUSE and source builds.

AppImage has its own automatic update channel. Windows-only GPU scheduling, driver modification, EXE self-updates, DPAPI login storage and process-handle repair are unavailable on Linux. The GPU guide below primarily describes upstream Windows support, not verified Wine / Proton compatibility.

## Interface tour

**Start in the game library.** Choose **Scan** or use **Add game** to select the game's executable. For Unreal Engine games, it is often in `Binaries/Win64`. Selecting a row sets the **Current game** for installation and removal on the right. Use the library's batch actions for checked games. The screenshot shows the DX12 folder for *The Witcher 3*.

**Choose a patch.** Select a scheme, version and DLL entry, then choose **Install and apply**. The manager remembers each game’s selection, so other games can stay on an earlier version. Select the GPU icon next to a scheme to check hardware support.

### Adjust a game's presets

Open the gear at the end of a game row to see its multiplier and advanced settings. The patch offers **4X (recommended)** in this example. The game can still choose a lower multiplier. After installing the matching patch, choose **Apply to current game** to save your edits.

[![The Witcher 3 preset window with the recommended 4X multiplier and advanced parameters](docs/preset-en.webp)](docs/preset-en.webp)

### Inspect and restore runtimes

Open **DLSS / XeSS runtimes** on the right. The arrow runs from the game's installed version to the selected version. Here, the Streamline plugins can go from **2.14.1** to **2.14.16**. **Back up and update** keeps the original files for **Restore original**.

[![The Witcher 3 runtimes showing installed and recommended versions, file locations and the restore action](docs/runtimes-en.webp)](docs/runtimes-en.webp)

### Use a setup shared by another player

Open **Cloud builds** in the sidebar and search by a game's localized title, original title or executable name. Select a game to compare popular setups, patches and GPU families. The last refresh time appears at the bottom right.

Open **Setups shared by other players** in the right sidebar. Sort by likes, last update or downloads. Gold, silver and bronze borders mark the first three results in the current order. Select a setup title to check the GPU, patch and changed settings. Use the arrow next to **Install and apply** to choose what to install.

[![Windows walkthrough of The Witcher 3 shared setups, from the game library to the list and a player's version and preset comparison](docs/player-plan-install-en.webp)](docs/player-plan-install-en.webp)

The author shared version 0.4.1 in this example. Open the full setup and check the version above **Install & Apply**. The author’s version is selected by default. If you switch, review the settings and runtimes first. Sign in by email only when sharing or voting.

Select your avatar in the lower left and choose **Link profiles** to add a Bilibili, Douyin or HeyBox profile. Saved links appear on your existing and future setups and follow your account across devices. Clear a link and save to remove it. Each setup can have its own video tutorial.

When linking for the first time, choose **Import from my posts** if your public setups contain a consistent profile link. Review the link before you save it. Links you removed stay unlinked.

When sharing, clear **Include the game icon (thumbnail only)** to skip the icon. The icon upload contains a 64 × 64 thumbnail without the install path. The list prefers your local icon and shows a gamepad if neither a local nor a shared icon is available.

**Appearance, downloads and recovery.** Open **Settings** in the sidebar to change the font size, theme, animations or download source. On first launch, the manager prefers GitCode in mainland China and GitHub elsewhere. Removing a library entry, clearing the download cache and uninstalling a game patch each have a different effect. See [Update, remove and recover](#update-remove-and-recover).

## 4.3.67 highlights

- **RTX Encore 2.8.0** adds MWSR Quality, SGSR and DLSS-G quick warm-up. Upgrades keep your existing image settings.
- **OptiScaler NR 0.10.19** updates the Simplified Chinese menu and optional acceleration pack. RTX 20 and 30 series users can choose internal multi-frame generation. See the setup guide below.
- **Player presets** can now include the new settings. Switching games quickly keeps the correct preset in view. Fixed an occasional redraw issue when reopening windows.

[Upgrading from 4.3.6? See the cumulative changes and full changelog →](CHANGELOG.md)

## Choose a patch

| Scheme | What to know | Settings / menu |
| :--- | :--- | :--- |
| **Dlssg_for_sm86 · 0.4.3-bugfix2** | Complete bundle with XeSS 2X–4X; fresh installs default to `Optimized=1`, preset A and SR off. | Manager / INI |
| **Earlier Dlssg_for_sm86 releases** | Choose 0.4.3, 0.4.2, 0.4.1 or 0.4.0. Uninstall the current patch first when prompted. | Manager / INI |
| **Pumpkin** | Formerly the Delta Force profile. Choose 0.4.3 R1, 0.4.2 R3, 0.4.1 R2 or 0.3.5. Defaults to 4X. | Manager / INI |
| **Dlssg_for_sm86-MFG-version · 0.4.5 · DX12** | Preset C, kernel mode 2 and 4X by default. Choose one of six entries. Upgrades keep `version.dll` if previously selected, otherwise the first selected entry. | Manager / INI |
| **MFG Unlock (RenoDX) 64-bit** | Starting with 4.3.63, 2.1.1 is the default and 2.0.0 remains available. Choose one entry. Try `dxgi.dll` for DX12 or `d3d12.dll` for Miles Morales. For XeMFG, install XeSS FG and XeLL when prompted and restart the game. | **Ctrl+Home** menu, **Shift+F10** FPS |
| **MFG Unlock (RenoDX) 32-bit** | Experimental in 4.3.63. Only for DX9 / DX11 games without anti-cheat. Choose the game's graphics API to install DXVK and the separate 64-bit helper. Turn off in-game MSAA before using DLAA. | **Ctrl+Home** menu, **Shift+F10** FPS |
| **MFG Unlocker 1.8.2** | Choose either a standalone DLL or plugin mode with automatic installation of the matching OptiScaler build. | **Backspace** for standalone, **Insert** for plugin mode |
| **Earlier MFG Unlocker releases** | Versions 1.8.1, 1.8.0 and 1.7.3 include matching bilingual menus. Plugin mode in 1.7.2 and earlier requires an existing compatible OptiScaler installation. | **Backspace** or **Insert** |
| **RTX Encore · 2.8.0** | SR/RR/FG, DLSSNR, Smooth Motion and XeSS/XeFG. Games without native DLSS can also try MWSR or SGSR (SDR only). | **Insert** by default |
| **ANR FG · V.B20** | Includes OptiScaler and 23 model programs for different GPUs and output formats, including Blackwell and scRGB HDR. Choose one entry. Default cap is 6X. | **Insert (Ins)** or manager settings |
| **OptiScaler-NR-PreSR-MFG · 0.10.19** | Choose one entry point. Adjust neural rendering, the model and frame generation in the manager’s presets. | **Insert** opens the Simplified Chinese in-game menu |

GPU detection provides information, not an installation gate. Each upstream patch still has its own hardware, driver, graphics API and game requirements. A selectable scheme does not guarantee compatibility.

[32-bit game guide](https://github.com/mavismmg/MFGAdaUnlock-RenoDx/blob/2.1.1/docs/32-bit-games.md) · The game executable determines which edition to use. The 32-bit edition requires Vulkan support. Upstream tested a few games on an RTX 4070 SUPER. If text shimmers, try turning off **Subpixel jitter** in the preset settings.

### GPU family support

| Scheme | RTX 20 · Turing | RTX 30 · Ampere | RTX 40 · Ada | RTX 50 · Blackwell |
| :--- | :--- | :--- | :--- | :--- |
| Dlssg_for_sm86 · 0.4.3-bugfix2 | Supported | Supported | Supported | Supported |
| Pumpkin 0.4.3 R1 | Supported | Supported | Supported | Supported |
| MFG Unlock (RenoDX) 64-bit | Supported | Supported | Supported | Supported |
| MFG Unlocker 1.8.2 | Supported | Supported | Supported | Supported |
| RTX Encore · 2.8.0 | Supported | Supported | Supported | Supported |
| ANR FG · V.B20 | Supported | Supported | Supported | Supported |
| OptiScaler-NR-PreSR-MFG · 0.10.19 | Supported | Supported | Supported | Supported |

[RenoDX Standalone](https://github.com/mavismmg/MFGAdaUnlock-RenoDx/releases/tag/2.1.1) and MFG Unlocker are separate projects. Choose one per game. NVIDIA DLSS-G is experimental on RTX 20 and 30. RTX 50 keeps native frame generation. For games without DLSS, add the components offered during installation. XeMFG (CUDA) provides frame generation only.

Pipo 0.4.5 is based on 0.4.3-bugfix2. The author tested an RTX 3070. See the original project for other GPUs. If you have the older Vulkan build, choose **Uninstall and restore** before switching to DX12. [sm86-11 release](https://github.com/pipotoufikxyz-lgtm/dlssg_for_sm86-MFG-version/releases/tag/sm86-11)

See [Dlssg_for_sm86](https://github.com/sdli1995/dlssg_for_sm86), [Pipo fork](https://github.com/pipotoufikxyz-lgtm/dlssg_for_sm86-MFG-version), [MFG-Unlocker](https://github.com/dashdogy/MFG-Unlocker), [Encore compatibility](https://github.com/SilyNoMeta/rtx-encore/blob/main/docs/COMPATIBILITY.md). Availability of specific features depends on the driver, runtime and game.

DLSS Multi Frame Generation in MFG 1.8.2 is experimental on RTX 20 and 30 cards. You can also try MFG in 64-bit DX11, DX12 or Vulkan games without native DLSS. Vulkan games keep their own upscaling settings. If the menu does not appear, try `winmm.dll`. In standalone mode, the manager adds Streamline 2.14.1 in a separate folder when needed and preserves the game’s native DLSS files. Compatible AMD and Intel GPUs can use XeMFG. See the [guide for games without native DLSS](https://github.com/dashdogy/MFG-Unlocker/blob/v1.8.2/docs/scene-feed.md).

Stock Dlssg_for_sm86 0.4.3 targets DX12 and its XeSS engine needs an NVIDIA GPU with CUDA. **Pumpkin** is the new name for the custom Delta Force DX12/Vulkan profile. Versions 0.4.3 R1, 0.4.2 R3 and 0.4.1 R2 support up to 6X with DLSS and 4X with XeSS. Version 0.3.5 tops out at 4X.

RTX Encore requires a GeForce RTX GPU. Check the scheme's own requirements for workstation cards or other CMP models.

**ANR FG supports NVIDIA, AMD and Intel GPUs:**

| Vendor | GPUs listed by upstream |
| :--- | :--- |
| NVIDIA | GeForce RTX 20 / 30 / 40 / 50, GTX 16 |
| AMD | Radeon RX 5000 / 6000 / 7000 / 9000, Steam Deck |
| Intel | Arc A / B |

Source: [ANR documentation](https://github.com/apex-compute/ANR). ANR FG generates frames; it is separate from DLSS Neural Rendering and does not enable NVIDIA DLSS on AMD / Intel GPUs. Upstream game requirements still apply.

### First launch and switching patches

Start the game and enable frame generation in its graphics settings if available. For patches with their own menu, use the shortcut in the table above. If a setting asks for a restart, exit and reopen the game.

Close the game before installing, updating or removing a patch. For a supported upgrade within the same scheme, choose **Install and apply**. When switching schemes, remove the old one first. If a file with the same name already exists and the manager cannot identify it, installation stops and shows the conflicting path.

<details>
<summary><b>DLL names, ASI and OptiScaler</b></summary>

- Some schemes permit multiple DLL entries; RenoDX and ANR each permit one. Loading multiple copies can conflict; this is a choice, not a compatibility guarantee. ASI/plugin mode remains exclusive with standalone DLL mode.
- Encore's `version.dll`, `winmm.dll`, `dxgi.dll`, `dinput8.dll` and `rtx-encore.asi` use their corresponding upstream files. Other supported names use the main DLL. Renaming identical bytes preserves that file's signature; it does not sign separately built proxies or add graphics API support.
- For Bink loading, preserve the original as `binkw64Hooked.dll` or `bink2w64Hooked.dll` beside the patch. The manager does not automatically rename or delete the game's originals.
- MFG 1.8.2 defaults to `version.dll` in standalone mode. Choosing `MFGUnlocker.asi` puts the plugin in `OptiScaler/plugins`. The filename selector then applies to the matching OptiScaler host, which defaults to `dxgi.dll` on a fresh install. Select `dbghelp.dll` here if the game needs it. Plugin only keeps an existing compatible OptiScaler 10 host and its own menu. This setup does not require the separate OptiScaler-NR project below. See the [upstream setup guide](https://github.com/dashdogy/MFG-Unlocker/blob/v1.8.2/docs/optiscaler.md).
- Press **Insert → MFG Unlocker** to choose English or Simplified Chinese. For compatible DX11 / DX12 games on RTX, the bundled MFG 1.8.x plugin setup checks for the DLSS Super Resolution runtime (`nvngx_dlss.dll`) and its Streamline plugin (`sl.dlss.dll`). The manager installs only missing files under `OptiScaler/streamline` and leaves game files intact. You no longer need to copy `MFGUnlock-Streamline`.
- Choose **Save Settings** in the game and exit before opening presets or sharing. A share can include the ASI host filename, frame generation output, multiplier and quality. Recipients keep their own menu language, shortcuts and UI scale. If the menu reports an idle upscaler, check the game's anti-aliasing setting. In Genshin Impact, try SMAA.
- In [OptiScaler 0.10.19](https://github.com/ShyVortex/OptiScaler-NR-PreSR-MFG/releases/tag/v0.10.19), press **Insert** to save Neural Rendering presets or calibrate settings in DX12 games. Personal presets in `nr-presets` stay on your PC when you share a setup or remove the patch.
- Pass borrowing requires a DX12 rendering path and a compatible NR runtime. Leave the resolution options for later passes on Auto and disable reapplying the previous change for the pass you want to configure.
- On an RTX 20 or 30 series GPU, enable the DLSS multi-frame generation unlock in **Preset settings**, leave GPU detection on automatic, select internal mode and restart the game. External mode is the default. Raising the limit alone does not change the output multiplier. Start at 2X. Results depend on the inputs the game provides. [Frame generation guide](https://github.com/ShyVortex/OptiScaler-NR-PreSR-MFG/blob/v0.10.19/docs/DLSS-FRAME-GENERATION.md)
- On Windows with an RTX 20/30 GPU, select **Accelerate DLSS Super Resolution and Ray Reconstruction** during installation if needed. Skip it for frame generation alone. Ray Reconstruction acceleration requires driver 580 or newer. Press **Insert**, choose a mode, save and restart the game.

</details>

<details>
<summary><b>Encore 2.8.0 components and existing settings</b></summary>

Select components in **DLSS / XeSS runtimes** and enable features in **Preset settings**. Encore can experimentally add features to games without native DLSS / FG. These features are off by default. The manager backs up the original files when replacing supported components.

**Ray Reconstruction Performance** is available on RTX 30 GPUs. Enable Ray Reconstruction in the game, then choose **F (RR2)** under Preset settings → Image quality. The optimization defaults to on with a compatible 310.9.16.0 runtime. Restart the game after changing the switch.

When adding frame generation to a game, you can set motion estimation resolution from 33% to 100%. The default is 100%. The experimental Smooth Motion low-latency option is off by default. SGSR requires SDR.

MWSR needs no additional runtime. Use a lower game window resolution with the same aspect ratio as the display. Existing engine choices, JSONC comments and menu settings survive upgrades. [Encore settings](https://github.com/SilyNoMeta/rtx-encore/blob/v2.8.0/docs/SETTINGS.md) · [Games without DLSS](https://github.com/SilyNoMeta/rtx-encore/blob/v2.8.0/docs/GAMES-WITHOUT-DLSS.md)

</details>

<details>
<summary><b>How do I use ANR FG?</b></summary>

1. Close the game and remove the previous FG patch. For an existing OptiScaler installation, restore it first or follow upstream's addon instructions; the manager does not merge the two installations.
2. Select **ANR FG V.B20**. Normally choose `dxgi.dll` for DX12 or `winmm.dll` for Vulkan. Select one entry and install.
3. Enable **DLSS Frame Generation / NVIDIA Frame Generation** in the game; ANR handles that path. Press **Insert (Ins)** to open its menu. The default cap is 6X; the actual multiplier depends on the game.

Windows requires Microsoft Visual C++ 2015–2022 x64. Linux / Proton also needs a per-game DLL override such as `dxgi=n,b` or `winmm=n,b`. Keep the full package's models; copying the DLL alone is not enough.

</details>

## Update, remove and recover

Manage **Automatic updates** in **Settings**. This is on by default and respects an earlier opt-out. After the download passes verification, **Update ready** opens with the release notes. **Restart now** restarts only the manager. Choose **Restart later** to finish installing from Settings when convenient.

| Action | Effect |
| :--- | :--- |
| **Update manager** | Updates the app. Does not automatically replace game patches. |
| **Install and apply** | Installs or upgrades the selected supported patch; preserves managed configuration where supported. |
| **Remove patch** | Removes the patch's files and recognized game logs, then restores eligible originals and settings. |
| **Remove games** | Removes the selected library entries. Installed patches stay in place. |
| **Clear cache** | Removes downloaded cache data only. Does not uninstall the patch. |

Cleanup includes dlssg frame-time/NGX logs, MFG game-specific temporary logs, Encore session/exception/performance logs, recognized crash dumps, and owned ANR settings and logs. Unknown files, manual captures and other games/plugins are retained. Files in use or unfinished restoration can be retried. In MFG plugin mode, OptiScaler settings are restored only if the manager changed them and they have not since been edited.

Resources use one complete ZIP per scheme in [Resources (not a manager update)](https://github.com/pandaligx/RTX-FG-Manager/releases/tag/payloads). The 0.4.3 and ANR bundles include their required components; only the selected loaders and paired files are installed. Resources are distributed through GitCode/GitHub, with optional runtimes managed separately.

## Frequently asked questions

<details>
<summary><b>Which scheme or DLL is right for my game?</b></summary>

Use the relevant upstream game's compatibility notes and the game's actual API. The filename controls how the game loads the patch; it does not turn a DX12 feature into Vulkan support. Keep one patch family at a time. If a file already belongs to another mod, choose an appropriate supported alternative or resolve the conflict first.

</details>

<details>
<summary><b>Will a fresh installation reuse my previous settings?</b></summary>

Upgrading an installed patch preserves settings. A complete uninstall followed by a fresh installation uses current defaults. Standard 0.4.3 defaults to `Optimized=1`, DLSS 4X, preset A and SR off. You can also restore defaults in Preset parameters.

</details>

<details>
<summary><b>Downloads or update checks fail — what next?</b></summary>

Retry with GitHub as the source if GitCode is unavailable, or use the release links above. A valid cached catalog/package remains usable when the network fails. Do not substitute an incomplete archive. When reporting an issue, include the app version, source and error text; avoid posting personal paths or crash dumps publicly.

</details>

<details>
<summary><b>Does signing or a passing manager test prove game compatibility?</b></summary>

No. Signing identifies a publisher; file, configuration and UI tests do not establish GPU performance, game compatibility or anti-cheat acceptance. Follow the game's modding rules.

</details>

## Build and contribute

The manager is **MIT licensed**. See [Building](BUILDING.md), [Cloud maintenance](docs/cloud-publishing.md) and [GitCode distribution](docs/gitcode-publishing.md). Game DLLs retain their own licenses; NVIDIA SDK headers and private patch research are not part of the public source.

Bug reports: [GitHub Issues](https://github.com/pandaligx/RTX-FG-Manager/issues). Include the manager version, patch/version, selected entry, GPU/driver and reproducible steps. Avoid attaching game copies, credentials or personal logs.

## Credits

Thanks to [sdli1995 / dlssg_for_sm86](https://github.com/sdli1995/dlssg_for_sm86), [pipotoufikxyz-lgtm / MFG](https://github.com/pipotoufikxyz-lgtm/dlssg_for_sm86-MFG-version), [mavismmg / MFG Unlock (RenoDX)](https://github.com/mavismmg/MFGAdaUnlock-RenoDx), [dashdogy / MFG-Unlocker](https://github.com/dashdogy/MFG-Unlocker), [SilyNoMeta / RTX Encore](https://github.com/SilyNoMeta/rtx-encore), [apex-compute / ANR](https://github.com/apex-compute/ANR), [GPUI](https://gpui.rs/), [GPUI Kit](https://github.com/longbridge/gpui-kit), [GPUI Fast](https://github.com/longbridge/gpui-fast) and [reqwest](https://github.com/seanmonstar/reqwest) / [Tokio](https://github.com/tokio-rs/tokio). See [Third-party notices](THIRD_PARTY_NOTICES.txt).

Thanks to [@PuerJJJ](https://github.com/PuerJJJ) for faster library scans and additional detection tests in [PR #27](https://github.com/pandaligx/RTX-FG-Manager/pull/27).

### Community credits

| Platform | Contributors |
| --- | --- |
| <img src="rust/assets/profile-bilibili.svg" width="18" height="18" alt=""> Bilibili | [大大大怪将军阁下](https://space.bilibili.com/608531525), [云外逸声](https://space.bilibili.com/256887068), [坏坏的帅帅啊](https://space.bilibili.com/296225145), [qwe91290880](https://space.bilibili.com/2181676) |
| <img src="rust/assets/profile-heybox.svg" width="18" height="18" alt=""> HeyBox | [落日无序的米莉安](https://www.xiaoheihe.cn/bbs/user_profile_share?user_id=c7cf681e8605&h_src=heyboxapp) (tutorials), [ISHOW操作](https://www.xiaoheihe.cn/bbs/user_profile_share?user_id=da8a6b53a57b&h_src=heyboxapp) |
| <img src="rust/assets/profile-douyin.svg" width="18" height="18" alt=""> Douyin | [Tamako](https://v.douyin.com/6uPhwo0QQPg/) |

Thanks to everyone who contributes compatibility feedback. This project is not affiliated with NVIDIA, game publishers or the upstream projects.

---

<div align="center">

**RTX-FG-Manager · by 小南瓜**  
[Website](https://lgxng.cn/) · [Bilibili](https://b23.tv/5mHCHFn) · [GitHub](https://github.com/pandaligx/RTX-FG-Manager) · [GitCode](https://gitcode.com/gcw_qWIjmve7/RTX-FG-Manager) · [Gitee](https://gitee.com/pandaligx/RTX-FG-Manager)

</div>
