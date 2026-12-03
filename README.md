<div align="center">

# RTX-FG-Manager

<img src="docs/brand-banner.png" alt="RTX-FG-Manager — Your games. Your settings." width="100%">

**English** · [简体中文](README.zh-CN.md)

**Your games. Your settings. One place to manage frame generation.**

<a href="https://github.com/pandaligx/RTX-FG-Manager/releases/latest"><img alt="Latest release" src="https://img.shields.io/github/v/release/pandaligx/RTX-FG-Manager?style=flat-square&color=78b93c"></a>
<img alt="Windows 10 / 11 x64" src="https://img.shields.io/badge/Windows-10%20%2F%2011%20x64-0078D6?style=flat-square">
<a href="BUILDING.md#linux-appimage-experimental--实验性"><img alt="Linux experimental" src="https://img.shields.io/badge/Linux-experimental-FCC624?style=flat-square&logo=linux&logoColor=black"></a>
<img alt="Rust + GPUI" src="https://img.shields.io/badge/Rust%20%2B%20GPUI-native_UI-8A5A44?style=flat-square&logo=rust&logoColor=white">
<a href="LICENSE"><img alt="Manager license MIT" src="https://img.shields.io/badge/Manager-MIT-blue?style=flat-square"></a>
<a href="https://github.com/pandaligx/RTX-FG-Manager/stargazers"><img alt="GitHub stars" src="https://img.shields.io/github/stars/pandaligx/RTX-FG-Manager?style=flat-square"></a>

<a href="docs/download-stats.json"><img alt="Total downloads" src="docs/downloads-total.svg"></a>

[Download](#download) · [Patch guide](#choose-a-patch) · [Changelog](CHANGELOG.md) · [中文文档](README.zh-CN.md)

<a href="https://github.com/pandaligx/RTX-FG-Manager/releases/download/v4.3.48/RTXManager.exe"><img src="docs/download-en.svg" alt="Download Windows x64" width="232" height="64"></a>
<a href="https://github.com/pandaligx/RTX-FG-Manager/releases/download/v4.3.48/RTXManager-4.3.48-3-x86_64.AppImage"><img src="docs/download-linux-en.svg" alt="Download Linux x86_64 AppImage (experimental)" width="232" height="64"></a>

</div>

---

> **4.3.48 · Portable Windows x64 / experimental Linux x86_64. Choose the EXE or AppImage for your system. The manager and its patches have separate release versions.**

![RTX-FG-Manager game library](docs/screenshot-home.png)

<p align="center"><sub>User-provided English interface screenshot</sub></p>

![Installing a player-shared setup from the game library](docs/player-plan-install.gif)

## One library. Multiple patch choices.

**RTX-FG-Manager** is a portable Windows utility by **小南瓜** for installing, configuring, upgrading and removing supported frame-generation patches. A native Rust / GPUI interface keeps the game library in the center and the selected game's hardware, patch and actions together on the right. Windows is the supported release platform; the experimental Linux port manages Windows games running under Wine / Proton.

| Manage | Customize | Recover |
| :--- | :--- | :--- |
| Scan or add games; individual and batch operations | A single configuration per game; supported DLL entry selection | Restore original files when removing a patch; roll back failed installs |
| One complete download per scheme, reused from cache | Collapsible navigation, resizable inspector, 12–18 font sizes | Preserve unknown files, original Bink components and unrelated plugins |
| First launch uses the system region: GitCode for mainland China, GitHub elsewhere. Change the source in Settings | Light/dark themes, 38 color schemes, five interface languages | No automatic replacement of game patches when the manager updates |

## Download

**Version 4.3.48** · Windows 10 / 11 x64 · Linux x86_64 (experimental)

| Source | Download | Purpose |
| :--- | :--- | :--- |
| **GitCode** | [Open 4.3.48 release](https://gitcode.com/gcw_qWIjmve7/RTX-FG-Manager/releases/v4.3.48) | Default domestic source |
| **GitHub** | [Open 4.3.48 release](https://github.com/pandaligx/RTX-FG-Manager/releases/tag/v4.3.48) | Primary project and fallback |
| **Linux · GitCode** | [Download AppImage](https://gitcode.com/gcw_qWIjmve7/RTX-FG-Manager/releases/download/v4.3.48/RTXManager-4.3.48-3-x86_64.AppImage) | Linux x86_64 domestic mirror |
| **Linux · GitHub** | [Download AppImage](https://github.com/pandaligx/RTX-FG-Manager/releases/download/v4.3.48/RTXManager-4.3.48-3-x86_64.AppImage) | Linux x86_64 download |

On Windows, download **`RTXManager.exe`** and run it. No separate Python, Rust or CUDA Toolkit installation is needed. Patch files download when selected; a verified complete cache can be reused offline. The release includes the signed executable and checksums.

### Linux (experimental)

Download **`RTXManager-4.3.48-3-x86_64.AppImage`** above; no compilation is needed. It requires x86_64, glibc 2.35 or newer (built on Ubuntu 22.04), system graphics drivers and desktop libraries. Make it executable, then launch:

```sh
chmod +x RTXManager-4.3.48-3-x86_64.AppImage
./RTXManager-4.3.48-3-x86_64.AppImage --wine-prefix "/path/to/prefix"
```

Replace the prefix with the game's actual Wine directory; Steam Proton normally uses `steamapps/compatdata/<AppID>/pfx`. Add the game's Windows EXE. Native Linux ELF games and automatic Proton launch configuration are outside this port's scope. This revision includes the XKB keyboard libraries. Verify the download with its [SHA-256 checksum](https://github.com/pandaligx/RTX-FG-Manager/releases/download/v4.3.48/RTXManager-4.3.48-3-x86_64.AppImage.sha256). See the [Linux instructions](BUILDING.md#linux-appimage-experimental--实验性) for dependencies, running without FUSE and source builds.

AppImage has its own automatic update channel. Windows-only GPU scheduling, driver modification, EXE self-updates, DPAPI login storage and process-handle repair are unavailable on Linux. The GPU guide below primarily describes upstream Windows support, not verified Wine / Proton compatibility.

## 4.3.48 highlights

- RTX Encore 2.5.2 recognizes NVIDIA driver 621.47 for Smooth Motion and fixes Neural Rendering in No Man's Sky when using Vulkan with ReShade 6.8.
- OptiScaler 0.9.98 keeps the Simplified Chinese menu. It warns when hardware-accelerated GPU scheduling prevents DLSS frame generation and can free VRAM under memory pressure after Neural Rendering is turned off. The upstream release also fixes DLSS frame generation in some RTX 20/30 games under Proton.
- If the connection drops briefly while you share a new setup, the manager can retry the same submission without creating a duplicate.

[Full changelog →](CHANGELOG.md)

## Choose a patch

| Scheme | What to know | Settings / menu |
| :--- | :--- | :--- |
| **Dlssg_for_sm86 · 0.4.2** | Complete bundle with XeSS 2X–4X; fresh installs default to `Optimized=1`, preset A and SR off. | Manager / INI |
| **Dlssg_for_sm86 · 0.4.2 · 额外支持三角洲专用 · DX12/Vulkan** | Delta Force uses private Streamline 2.14.16. Miles Morales on Steam reads the multiplier from the INI. DLSS defaults to 4X and supports up to 6X. XeSS supports up to 4X. Restart after changing resolution with Vulkan XeSS. | Manager / INI |
| **Dlssg_for_sm86 · 0.3.5 · 额外支持三角洲专用 · DX12/Vulkan** | Retained custom route with additional Delta Force support. Choose according to the actual game's requirements. | Manager / INI |
| **Dlssg_for_sm86-MFG-version · 0.4.2 · DX12** | sm86-10 replaces the older Vulkan entry. Defaults to preset C, kernel mode 2 and 4X. You can select multiple entry DLLs. | Manager / INI |
| **MFG-Unlocker · 1.7.2** | Choose one DLL for standalone installation. Games with OptiScaler 10 can also use plugin mode. Uninstalling restores the original host. | **Backspace** in standalone mode, OptiScaler menu in plugin mode |
| **MFG-Unlocker · 1.6.1** | Compatibility fallback; XeMFG requires the existing OptiScaler plugin route. | **Backspace** standalone; OptiScaler menu in plugin mode |
| **RTX Encore · 2.5.2** | SR/RR/FG, DLSSNR, Smooth Motion and XeSS/XeFG. Games without native DLSS can also use MWSR spatial upscaling. | **Insert** by default |
| **ANR FG · V.B20** | Includes OptiScaler and 23 model programs for different GPUs and output formats, including Blackwell and scRGB HDR. Choose one entry. Default cap is 6X. | **Insert (Ins)** or manager settings |
| **OptiScaler-NR-PreSR-MFG · 0.9.98** | Choose one entry point. Adjust neural rendering, the model and frame generation in the manager’s presets. | **Insert** opens the Simplified Chinese in-game menu |

GPU detection provides information, not an installation gate. Each upstream patch still has its own hardware, driver, graphics API and game requirements. A selectable scheme does not guarantee compatibility.

### GPU family support

| Scheme | RTX 20 · Turing | RTX 30 · Ampere | RTX 40 · Ada | RTX 50 · Blackwell |
| :--- | :--- | :--- | :--- | :--- |
| Dlssg_for_sm86 · 0.4.2 | Supported | Supported | Supported | Supported |
| 0.4.2 · Extra Delta Force support · DX12/Vulkan | Supported | Supported | Supported | Supported |
| 0.3.5 · Extra Delta Force support · DX12/Vulkan | Supported | Supported | Supported | Not supported |
| MFG-Unlocker · 1.7.2 / 1.6.1 | Supported | Supported | Supported | Supported |
| RTX Encore · 2.5.2 | Supported | Supported | Supported | Supported |
| ANR FG · V.B20 | Supported | Supported | Supported | Supported |
| OptiScaler-NR-PreSR-MFG · 0.9.98 | Supported | Supported | Supported | Supported |

The Pipo author tested the DX12 build on an RTX 3070. RTX 20 support is unconfirmed. If a game has the older Pipo Vulkan build, use **Uninstall and restore** before switching it to DX12. [sm86-10 release](https://github.com/pipotoufikxyz-lgtm/dlssg_for_sm86-MFG-version/releases/tag/sm86-10)

Sources: [Dlssg_for_sm86](https://github.com/sdli1995/dlssg_for_sm86), [Pipo fork](https://github.com/pipotoufikxyz-lgtm/dlssg_for_sm86-MFG-version), [MFG-Unlocker](https://github.com/dashdogy/MFG-Unlocker), [Encore compatibility](https://github.com/SilyNoMeta/rtx-encore/blob/main/docs/COMPATIBILITY.md). “Not supported” means outside the documented support scope of the distributed scheme. Experimental features and driver/runtime requirements still apply; this is not a guarantee for every game. Delta Force packages are custom adaptations.

MFG's DLSS mode requires native Streamline DLSS Frame Generation. Preset C needs 310.9.16, and RTX 20 needs a compatible 310.9 runtime. In eligible DX12 games, 1.7.2 can use the game's DLSS Frame Generation switch for fixed-multiplier XeMFG. The standalone XeMFG path supports eligible NVIDIA, AMD and Intel GPUs with the required Intel runtime and driver. [Upstream XeMFG guide](https://github.com/dashdogy/MFG-Unlocker/blob/v1.7.2/docs/xemfg.md)

Dlssg_for_sm86's XeSS engine uses its own CUDA backend, not a general-purpose Intel XeSS DLL; it does not add AMD / Intel support. Standard 0.4.2 targets DX12; the custom Delta Force and Vulkan packages are separate choices. Encore does not support GTX, AMD or Intel GPUs. Workstation, CMP and unlisted models have no explicit upstream guarantee; changing a GPU name cannot change its hardware capabilities.

**ANR FG supports NVIDIA, AMD and Intel GPUs:**

| Vendor | GPUs listed by upstream |
| :--- | :--- |
| NVIDIA | GeForce RTX 20 / 30 / 40 / 50, GTX 16 |
| AMD | Radeon RX 5000 / 6000 / 7000 / 9000, Steam Deck |
| Intel | Arc A / B |

Source: [ANR documentation](https://github.com/apex-compute/ANR). ANR FG generates frames; it is separate from DLSS Neural Rendering and does not enable NVIDIA DLSS on AMD / Intel GPUs. Upstream game requirements still apply.

### Start in three steps

1. **Exit the game.** Scan your library or add the actual rendering EXE. Unreal games often use `Binaries/Win64`, rather than the launcher.
2. **Select the game and patch.** Choose the intended DLL entry, review **Preset parameters**, then use **Install and apply**. Start with a single suitable entry unless your setup specifically needs more.
3. **Launch and check.** Enable the game's supported frame-generation path. Use the menu key above when available; restart the game for settings marked as requiring restart.

Close the game before configuration changes or removal. Upgrade a managed supported installation with **Install and apply**; changing patch families generally requires removing the old patch first. Unknown collisions stop deployment instead of silently replacing files.

<details>
<summary><b>DLL names, ASI and OptiScaler</b></summary>

- Some schemes permit multiple DLL entries; ANR permits only one. Loading multiple copies can conflict; this is a choice, not a compatibility guarantee. ASI/plugin mode remains exclusive with standalone DLL mode.
- Encore's `version.dll`, `winmm.dll`, `dxgi.dll`, `dinput8.dll` and `rtx-encore.asi` use their corresponding upstream files. Other supported names use the main DLL. Renaming identical bytes preserves that file's signature; it does not sign separately built proxies or add graphics API support.
- For Bink loading, preserve the original as `binkw64Hooked.dll` or `bink2w64Hooked.dll` beside the patch. The manager does not automatically rename or delete the game's originals.
- MFG plugin mode requires an already installed OptiScaler 10 and its supported `OptiScaler/plugins` directory. The manager does not install OptiScaler or automatically discover custom plugin paths.

</details>

<details>
<summary><b>Encore 2.5.2 components and existing settings</b></summary>

Select components in **DLSS / XeSS runtimes** and enable features in **Preset parameters**. Encore can experimentally add features to games without native DLSS / FG; these are not enabled for you by default. Added DLSS-G / Streamline and Intel components follow the installation's requirements; owned originals are backed up and restored.

MWSR needs no additional runtime. Use a lower game window resolution with the same aspect ratio as the display. Existing engine choices, JSONC comments and menu settings survive upgrades. [Encore settings](https://github.com/SilyNoMeta/rtx-encore/blob/v2.5.2/docs/SETTINGS.md) · [Games without DLSS](https://github.com/SilyNoMeta/rtx-encore/blob/v2.5.2/docs/GAMES-WITHOUT-DLSS.md)

</details>

<details>
<summary><b>How do I use ANR FG?</b></summary>

1. Close the game and remove the previous FG patch. For an existing OptiScaler installation, restore it first or follow upstream's addon instructions; the manager does not merge the two installations.
2. Select **ANR FG V.B20**. Normally choose `dxgi.dll` for DX12 or `winmm.dll` for Vulkan. Select one entry and install.
3. Enable **DLSS Frame Generation / NVIDIA Frame Generation** in the game; ANR handles that path. Press **Insert (Ins)** to open its menu. The default cap is 6X; the actual multiplier depends on the game.

Windows requires Microsoft Visual C++ 2015–2022 x64. Linux / Proton also needs a per-game DLL override such as `dxgi=n,b` or `winmm=n,b`. Keep the full package's models; copying the DLL alone is not enough.

</details>

## Update, remove and recover

| Action | Effect |
| :--- | :--- |
| **Update manager** | Updates the app. Does not automatically replace game patches. |
| **Install and apply** | Installs or upgrades the selected supported patch; preserves managed configuration where supported. |
| **Uninstall patch** | Removes owned patch components, managed state and recognized game-specific logs; restores eligible originals/settings. |
| **Remove game** | Removes the library entry only. Does not uninstall the patch. |
| **Clear cache** | Removes downloaded cache data only. Does not uninstall the patch. |

Cleanup includes dlssg frame-time/NGX logs, MFG game-specific temporary logs, Encore session/exception/performance logs, recognized crash dumps, and owned ANR settings and logs. Unknown files, manual captures and other games/plugins are retained. Files in use or unfinished restoration can be retried. In MFG plugin mode, OptiScaler settings are restored only if the manager changed them and they have not since been edited.

Resources use one complete ZIP per scheme in [Resources (not a manager update)](https://github.com/pandaligx/RTX-FG-Manager/releases/tag/payloads). The 0.4.2 and ANR bundles include their required components; only the selected loaders and paired files are installed. Resources are distributed through GitCode/GitHub, with optional runtimes managed separately.

## Frequently asked questions

<details>
<summary><b>Which scheme or DLL is right for my game?</b></summary>

Use the relevant upstream game's compatibility notes and the game's actual API. The filename controls how the game loads the patch; it does not turn a DX12 feature into Vulkan support. Keep one patch family at a time. If a file already belongs to another mod, choose an appropriate supported alternative or resolve the conflict first.

</details>

<details>
<summary><b>Will a fresh installation reuse my previous settings?</b></summary>

Upgrading an installed patch preserves settings. A complete uninstall followed by a fresh installation uses current defaults. Standard 0.4.2 defaults to `Optimized=1`, DLSS 4X, preset A and SR off. You can also restore defaults in Preset parameters.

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

Thanks to [sdli1995 / dlssg_for_sm86](https://github.com/sdli1995/dlssg_for_sm86), [pipotoufikxyz-lgtm / MFG](https://github.com/pipotoufikxyz-lgtm/dlssg_for_sm86-MFG-version), [dashdogy / MFG-Unlocker](https://github.com/dashdogy/MFG-Unlocker), [SilyNoMeta / RTX Encore](https://github.com/SilyNoMeta/rtx-encore), [apex-compute / ANR](https://github.com/apex-compute/ANR), [GPUI](https://gpui.rs/), [GPUI Kit](https://github.com/longbridge/gpui-kit), [GPUI Fast](https://github.com/longbridge/gpui-fast) and [reqwest](https://github.com/seanmonstar/reqwest) / [Tokio](https://github.com/tokio-rs/tokio). See [Third-party notices](THIRD_PARTY_NOTICES.txt).

### Community credits

| Platform | Contributors |
| --- | --- |
| <img src="rust/assets/profile-bilibili.svg" width="18" height="18" alt=""> Bilibili | [大大大怪将军阁下](https://space.bilibili.com/608531525), [云外逸声](https://space.bilibili.com/256887068), [坏坏的帅帅啊](https://space.bilibili.com/296225145) |
| <img src="rust/assets/profile-heybox.svg" width="18" height="18" alt=""> HeyBox | [落日无序的米莉安](https://www.xiaoheihe.cn/bbs/user_profile_share?user_id=c7cf681e8605&h_src=heyboxapp) (tutorials), [ISHOW操作](https://www.xiaoheihe.cn/bbs/user_profile_share?user_id=da8a6b53a57b&h_src=heyboxapp) |
| <img src="rust/assets/profile-douyin.svg" width="18" height="18" alt=""> Douyin | [Tamako](https://v.douyin.com/6uPhwo0QQPg/) |

Thanks to everyone who contributes compatibility feedback. This project is not affiliated with NVIDIA, game publishers or the upstream projects.

---

<div align="center">

**RTX-FG-Manager · by 小南瓜**  
[Website](https://lgxng.cn/) · [Bilibili](https://b23.tv/5mHCHFn) · [GitHub](https://github.com/pandaligx/RTX-FG-Manager) · [GitCode](https://gitcode.com/gcw_qWIjmve7/RTX-FG-Manager) · [Gitee](https://gitee.com/pandaligx/RTX-FG-Manager)

</div>
