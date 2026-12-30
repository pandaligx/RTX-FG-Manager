<div align="center">

# RTX-FG-Manager

<img src="docs/brand-banner.webp" alt="RTX-FG-Manager — Your games. Your settings." width="100%">

**简体中文** · [English](README.md)

**游戏、补丁、参数，集中管理。**

<a href="https://github.com/pandaligx/RTX-FG-Manager/releases/latest"><img alt="Latest release" src="https://img.shields.io/github/v/release/pandaligx/RTX-FG-Manager?style=flat-square&color=78b93c"></a>
<img alt="Windows 10 / 11 x64" src="https://img.shields.io/badge/Windows-10%20%2F%2011%20x64-0078D6?style=flat-square">
<a href="BUILDING.md#linux-appimage-experimental--实验性"><img alt="Linux experimental" src="https://img.shields.io/badge/Linux-experimental-FCC624?style=flat-square&logo=linux&logoColor=black"></a>
<img alt="Rust + GPUI" src="https://img.shields.io/badge/Rust%20%2B%20GPUI-native_UI-8A5A44?style=flat-square&logo=rust&logoColor=white">
<a href="LICENSE"><img alt="Manager license MIT" src="https://img.shields.io/badge/Manager-MIT-blue?style=flat-square"></a>
<a href="https://github.com/pandaligx/RTX-FG-Manager/stargazers"><img alt="GitHub stars" src="https://img.shields.io/github/stars/pandaligx/RTX-FG-Manager?style=flat-square"></a>

<a href="docs/download-stats.json"><img alt="总下载量" src="docs/downloads-total.svg"></a>

[下载软件](#下载) · [界面导览](#界面导览) · [选择方案](#方案怎么选) · [更新日志](CHANGELOG.zh-CN.md) · [English](README.md)

<a href="https://gitcode.com/gcw_qWIjmve7/RTX-FG-Manager/releases/download/v4.3.67/RTXManager.exe"><img src="docs/download-zh.svg" alt="下载 Windows x64 版" width="232" height="64"></a>
<a href="https://gitcode.com/gcw_qWIjmve7/RTX-FG-Manager/releases/download/v4.3.67/RTXManager-4.3.67-x86_64.AppImage"><img src="docs/download-linux-zh.svg" alt="下载 Linux x86_64 AppImage（实验性）" width="232" height="64"></a>

</div>

---

**RTX-FG-Manager** 是小南瓜维护的便携工具。选中游戏，就能在同一处安装帧生成补丁、调整参数、查看其他玩家的设置，或恢复游戏原文件。

[![Windows 4.3.49 中文游戏库。已选中《巫师 3》，右栏显示显卡、适配方案、DLL 入口和安装按钮。](docs/screenshot-home-zh.webp)](docs/screenshot-home-zh.webp)

## 下载

**版本 4.3.67** · Windows 10 / 11 x64 · Linux x86_64（实验性）

| 下载源 | Windows x64 | Linux x86_64 | 发行说明 |
| :--- | :--- | :--- | :--- |
| **GitCode（国内）** | [RTXManager.exe](https://gitcode.com/gcw_qWIjmve7/RTX-FG-Manager/releases/download/v4.3.67/RTXManager.exe) | [AppImage](https://gitcode.com/gcw_qWIjmve7/RTX-FG-Manager/releases/download/v4.3.67/RTXManager-4.3.67-x86_64.AppImage) | [v4.3.67](https://gitcode.com/gcw_qWIjmve7/RTX-FG-Manager/releases/v4.3.67) |
| **GitHub** | [RTXManager.exe](https://github.com/pandaligx/RTX-FG-Manager/releases/download/v4.3.67/RTXManager.exe) | [AppImage](https://github.com/pandaligx/RTX-FG-Manager/releases/download/v4.3.67/RTXManager-4.3.67-x86_64.AppImage) | [v4.3.67](https://github.com/pandaligx/RTX-FG-Manager/releases/tag/v4.3.67) |

Windows 用户下载 **`RTXManager.exe`** 后运行，无需另装 Python、Rust 或 CUDA Toolkit。补丁按需下载，完整且校验通过的缓存可离线复用；发行附件提供签名 EXE 与校验摘要。

### Linux（实验性）

下载上方 **`RTXManager-4.3.67-x86_64.AppImage`** 即可，无需自行编译。要求 x86_64、glibc 2.35 或更新版本（构建基线 Ubuntu 22.04），以及系统图形驱动和桌面运行库。在下载目录运行以下命令，授予执行权限并启动管理器。

```sh
chmod +x RTXManager-4.3.67-x86_64.AppImage
./RTXManager-4.3.67-x86_64.AppImage --wine-prefix "/path/to/prefix"
```

把 `/path/to/prefix` 换成这款游戏的 Wine 前缀目录。Steam Proton 通常使用 `steamapps/compatdata/<AppID>/pfx`。启动后，添加游戏的 Windows EXE。暂不支持原生 Linux ELF 游戏。Proton 启动参数需要自行配置。AppImage 已内置 XKB 键盘库，可用[配套 SHA-256 校验文件](https://gitcode.com/gcw_qWIjmve7/RTX-FG-Manager/releases/download/v4.3.67/SHA256SUMS-linux.txt)核对下载。依赖、免 FUSE 启动和源码构建见[Linux 说明](BUILDING.md#linux-appimage-experimental--实验性)。

AppImage 支持独立自动更新。Windows 专属的 GPU 调度、驱动修改、EXE 自动更新、DPAPI 登录存储及进程占用修复不适用于 Linux。下方显卡支持范围主要面向 Windows，不能直接视为 Wine / Proton 游戏兼容性保证。

## 界面导览

**从游戏库开始。** 点 **扫描**，也可以用 **添加游戏** 指定游戏主程序。虚幻引擎游戏的主程序通常在 `Binaries/Win64`。选中一行后，右侧的 **当前游戏** 就是这次安装或卸载的目标。勾选多款游戏时，使用游戏库里的批量操作。上图选中的是《巫师 3》的 DX12 目录。

**选择补丁。** 在游戏右侧先选 **适配方案**，再选版本和 DLL 入口，点 **安装并应用**。每款游戏会记住自己的选择，其他游戏可以继续用旧版。点方案旁的显卡图标可查看支持范围。

### 调整当前游戏的预设

点游戏行末的齿轮，查看这款游戏的倍率和高级参数。图中的 **4X（推荐）** 是补丁提供的选项，游戏仍可选用较低倍率。装好对应补丁后，点 **应用参数到当前游戏** 写入更改。

[![《巫师 3》的预设参数，含 4X 推荐倍率及展开的高级参数](docs/preset-zh.webp)](docs/preset-zh.webp)

### 查看和恢复运行库

点右栏的 **DLSS / XeSS 运行库**。箭头左边是游戏里的版本，右边是准备使用的版本。例如图中 Streamline 可从 **2.14.1** 更新到 **2.14.16**。**备份并更新** 会保留原文件，需要回退时点 **恢复原件**。

[![《巫师 3》的运行库，显示现有版本、推荐版本、文件位置和恢复原件按钮](docs/runtimes-zh.webp)](docs/runtimes-zh.webp)

### 参考其他玩家的方案

在左侧打开 **云端方案**，用中文名、原名或程序名搜索游戏。点进游戏可以查看热门方案，比较补丁和显卡分布。右下角显示上次刷新时间。

右栏的 **其他玩家分享的方案** 支持按点赞、更新时间或下载量排序。当前排序的前三名用金、银、铜色边框标出。点击卡片标题查看完整方案，核对显卡、补丁版本和参数，再点 **安装并应用** 旁的箭头选择要安装的内容。

[![《巫师 3》实机演示，从游戏库打开玩家方案列表，再查看作者使用的版本和修改过的参数](docs/player-plan-install.webp)](docs/player-plan-install.webp)

图中作者分享的版本是 0.4.1。打开 **查看完整方案**，可以在“安装并应用”上方确认补丁版本。默认沿用作者的选择，切换版本后请先核对参数和运行库。浏览公开方案无需登录，分享或投票时再用邮箱登录。

登录后点左下角头像，选择 **关联平台**，粘贴哔哩哔哩、抖音或小黑盒的个人主页并保存。新旧方案都会显示对应图标，换电脑用同一邮箱登录也会保留。清空链接并保存即可取消关联。视频教程可为每个方案单独填写。

首次关联时，如果旧方案里的主页链接一致，可点 **从我的分享导入**，核对后再点 **保存**。手动取消过关联的账号不会自动恢复旧链接。

分享时可以取消勾选 **附带游戏图标，仅分享缩略图**。图标只上传 64 × 64 的缩略图，不包含安装路径。榜单优先用本机图标，找不到本机或玩家提供的图标时显示手柄。

**外观、下载与恢复。** 在左侧 **设置** 里调整字号、主题、动效或下载来源。首次使用时，中国大陆优先 GitCode，其他地区优先 GitHub。移除游戏库条目、清理下载缓存和卸载游戏补丁是三个单独的操作，具体影响见[更新、卸载与恢复](#更新卸载与恢复)。

## 4.3.67 更新亮点

- **RTX Encore 2.8.0** 增加 MWSR 质量、SGSR 和 DLSS-G 快速预热。升级时会保留已有画质设置。
- **OptiScaler NR 0.10.19** 更新简体中文菜单和可选加速包。RTX 20、30 系可选择内部多帧生成模式。设置方法见下方说明。
- **玩家分享与界面** 支持分享新参数。快速切换游戏时，预设与当前游戏保持一致。修复重新显示窗口时偶尔不刷新的问题。

[从 4.3.6 升级？查看累计变化与完整更新日志 →](CHANGELOG.zh-CN.md)

## 方案怎么选

| 方案 | 主要说明 | 参数 / 菜单 |
| :--- | :--- | :--- |
| **Dlssg_for_sm86 · 0.4.3-bugfix2** | 完整组件包，含 XeSS 2X–4X；新安装默认 `Optimized=1`、预设 A、SR 关闭。 | 管理器 / INI |
| **Dlssg_for_sm86 旧版** | 可选 0.4.3、0.4.2、0.4.1 和 0.4.0。跨版本切换时，按提示先卸载旧补丁。 | 管理器 / INI |
| **小南瓜方案** | 原三角洲专用版，默认 4X。可选 0.4.3 R1、0.4.2 R3、0.4.1 R2、0.3.5。 | 管理器 / INI |
| **Dlssg_for_sm86-MFG-version · 0.4.5 · DX12** | 默认预设 C、内核模式 2、4X。六个入口只选一个，默认 `version.dll`。旧版多入口升级时优先保留原来选过的 `version.dll`，否则保留首个已选入口。 | 管理器 / INI |
| **MFG Unlock (RenoDX) 64 位** | 4.3.63 起默认 2.1.1，可选 2.0.0。只选一个入口。DX12 游戏先试 `dxgi.dll`，《迈尔斯》用 `d3d12.dll`。切换为 XeMFG 时按提示配齐 XeSS FG 和 XeLL，再重启游戏。 | **Ctrl+Home** 菜单，**Shift+F10** 帧率 |
| **MFG Unlock (RenoDX) 32 位** | 4.3.63 新增，实验性。仅适用于无反作弊的 DX9 / DX11 游戏。选择游戏实际使用的接口后，管理器会配齐 DXVK 和独立的 64 位辅助程序。使用 DLAA 时请先关掉游戏内的 MSAA。 | **Ctrl+Home** 菜单，**Shift+F10** 帧率 |
| **MFG Unlocker 1.8.2** | 选独立 DLL，或用插件模式自动安装配套的 OptiScaler。两种方式选其一。 | 独立模式 **Backspace**，插件模式 **Insert** |
| **MFG Unlocker 旧版** | 1.8.1、1.8.0 和 1.7.3 可自动配套双语菜单。1.7.2 及更早版本的插件模式需要已有兼容的 OptiScaler。 | **Backspace** 或 **Insert** |
| **RTX Encore · 2.8.0** | 提供 SR/RR/FG、DLSSNR、Smooth Motion、XeSS/XeFG。无原生 DLSS 的游戏还可试用 MWSR 或 SGSR（仅限 SDR）。 | 默认 **Insert** |
| **ANR FG · V.B20** | 包含 OptiScaler 和 23 个模型程序，支持 scRGB HDR 和 Blackwell 显卡。选一个入口，默认最高 6X。 | **Insert（Ins）** 或管理器预设 |
| **OptiScaler-NR-PreSR-MFG · 0.10.19** | 安装时选一个入口。神经渲染、模型和帧生成可在管理器的中文预设里调整。 | 游戏内按 **Insert** 打开简体中文菜单 |

显卡检测仅供参考，不限制方案安装。各补丁仍受上游硬件、驱动、图形 API 和游戏要求约束，能选择不等于必定兼容。

[32 位游戏说明](https://github.com/mavismmg/MFGAdaUnlock-RenoDx/blob/2.1.1/docs/32-bit-games.md) · 这里的位数指游戏主程序。32 位方案需要支持 Vulkan 的显卡和驱动。上游已在 RTX 4070 SUPER 上测试过部分游戏。若文字边缘闪烁，可在预设参数中关闭「亚像素抖动」。

### 各方案的显卡支持范围

| 方案 | RTX 20 · Turing | RTX 30 · Ampere | RTX 40 · Ada | RTX 50 · Blackwell |
| :--- | :--- | :--- | :--- | :--- |
| Dlssg_for_sm86 · 0.4.3-bugfix2 | 支持 | 支持 | 支持 | 支持 |
| 小南瓜方案 0.4.3 R1 | 支持 | 支持 | 支持 | 支持 |
| MFG Unlock (RenoDX) 64 位 | 支持 | 支持 | 支持 | 支持 |
| MFG Unlocker 1.8.2 | 支持 | 支持 | 支持 | 支持 |
| RTX Encore · 2.8.0 | 支持 | 支持 | 支持 | 支持 |
| ANR FG · V.B20 | 支持 | 支持 | 支持 | 支持 |
| OptiScaler-NR-PreSR-MFG · 0.10.19 | 支持 | 支持 | 支持 | 支持 |

[RenoDX 独立版](https://github.com/mavismmg/MFGAdaUnlock-RenoDx/releases/tag/2.1.1) 与下方的 MFG Unlocker 是两个独立项目，同一款游戏只选一种。RTX 20 / 30 的 NVIDIA DLSS-G 属于实验功能，RTX 50 保留原生帧生成。没有原生 DLSS 的游戏可按安装提示添加组件。XeMFG (CUDA) 只提供帧生成。

Pipo 0.4.5 基于原版 0.4.3-bugfix2。作者在 RTX 3070 上测试，其他显卡可参考原版功能表。游戏已装旧版 Vulkan 方案时，先点「卸载并恢复」，再切换到 DX12。[sm86-11 发布说明](https://github.com/pipotoufikxyz-lgtm/dlssg_for_sm86-MFG-version/releases/tag/sm86-11)

参考 [Dlssg_for_sm86](https://github.com/sdli1995/dlssg_for_sm86)、[Pipo 分支](https://github.com/pipotoufikxyz-lgtm/dlssg_for_sm86-MFG-version)、[MFG-Unlocker](https://github.com/dashdogy/MFG-Unlocker)、[Encore 兼容性](https://github.com/SilyNoMeta/rtx-encore/blob/main/docs/COMPATIBILITY.md)。表中列出各方案支持的显卡系列，具体功能还取决于驱动、运行库和游戏。

MFG 1.8.2 在 RTX 20 / 30 上的 DLSS 多帧生成仍属实验功能。没有原生 DLSS 的 64 位 DX11、DX12 或 Vulkan 游戏也可尝试。Vulkan 游戏沿用游戏内的超分设置。如果菜单没有出现，可尝试选择 `winmm.dll`。使用独立 DLL 时，管理器会按需在单独目录安装 Streamline 2.14.1，保留游戏原有的 DLSS 文件。兼容 XeSS 的 AMD 和 Intel 显卡可以使用 XeMFG。参见[无原生 DLSS 游戏说明](https://github.com/dashdogy/MFG-Unlocker/blob/v1.8.2/docs/scene-feed.md)。

原版 Dlssg_for_sm86 0.4.3 使用 DX12，XeSS 引擎需要支持 CUDA 的 NVIDIA 显卡。原三角洲专用版现名为 **小南瓜方案**，支持 DX12 和 Vulkan。0.4.3 R1、0.4.2 R3、0.4.1 R2 的 DLSS 最高 6X，XeSS 最高 4X。0.3.5 最高 4X。

RTX Encore 需要 GeForce RTX 显卡。使用专业卡或其他 CMP 型号时，请查看所选方案的硬件要求。

**ANR FG 同时支持 N 卡、A 卡和 I 卡：**

| 厂商 | 上游列出的显卡 |
| :--- | :--- |
| NVIDIA | GeForce RTX 20 / 30 / 40 / 50、GTX 16 |
| AMD | Radeon RX 5000 / 6000 / 7000 / 9000、Steam Deck |
| Intel | Arc A / B |

来源：[ANR 上游说明](https://github.com/apex-compute/ANR)。ANR FG 是帧生成功能，不等于 DLSS 神经渲染，也不会给 AMD / Intel 显卡添加 NVIDIA DLSS。具体游戏仍须满足上游要求。

### 首次启动与切换补丁

启动游戏后，如果画面设置里有帧生成选项，将其打开。补丁自带菜单时，可用上表中的快捷键打开。参数旁标有「需重启」时，退出并重新打开游戏即可生效。

安装、更新或卸载前请退出游戏。升级同一方案时，支持直接更新的补丁可点 **安装并应用**。换用其他方案时，先卸载旧补丁。如果遇到来源不明的同名文件，管理器会停止安装并显示冲突路径。

<details>
<summary><b>DLL 名称、ASI 与 OptiScaler 的区别</b></summary>

- 部分方案支持多选 DLL，RenoDX 和 ANR 每次只能选一个入口。多个入口可能重复加载并产生冲突；开放选择不代表已验证所有组合。ASI / 插件模式仍与独立 DLL 模式互斥。
- Encore 的 `version.dll`、`winmm.dll`、`dxgi.dll`、`dinput8.dll` 与 `rtx-encore.asi` 使用上游对应文件，其他受支持名称使用主 DLL。原字节重命名保留原签名，不会替单独编译的代理签名，也不会增加图形 API 支持。
- 使用 Bink 入口时，原文件应保留在补丁旁并命名为 `binkw64Hooked.dll` 或 `bink2w64Hooked.dll`。管理器不会自动改名或删除游戏原件。
- MFG 1.8.2 独立安装默认用 `version.dll`。选 `MFGUnlocker.asi` 时，管理器会将插件装至 `OptiScaler/plugins`，文件名选项对应配套的 OptiScaler 主文件，新安装默认 `dxgi.dll`。游戏需要 `dbghelp.dll` 时请在插件模式选择它。已有兼容的 OptiScaler 10 时可选「只安装插件」，这样会保留它原来的菜单。该组合无需另装下方的 OptiScaler-NR。查看[上游搭配说明](https://github.com/dashdogy/MFG-Unlocker/blob/v1.8.2/docs/optiscaler.md)。
- 按 **Insert → MFG Unlocker** 可切换简体中文或英语。RTX 显卡运行兼容的 DX11 / DX12 游戏时，配套的 MFG 1.8.x 插件会检查 DLSS 超分辨率运行库 `nvngx_dlss.dll` 和 Streamline 插件 `sl.dlss.dll`。管理器只将缺失的文件安装到 `OptiScaler/streamline`，保留游戏原件。无需手动复制 `MFGUnlock-Streamline`。
- 在游戏内点「保存设置」并退出游戏，再打开管理器的「预设参数」或「分享」。分享包含加载入口、帧生成输出、倍率和画质。接收方保留自己的语言、快捷键和界面缩放。若菜单显示超分组件已加载但未使用，可检查游戏内的抗锯齿设置，例如在《原神》中选择 SMAA。
- 在 [OptiScaler 0.10.19](https://github.com/ShyVortex/OptiScaler-NR-PreSR-MFG/releases/tag/v0.10.19) 中按 **Insert** 打开简中菜单，可保存神经渲染预设，在 DX12 游戏中还可校准参数。个人预设保存在 `nr-presets` 目录，分享时不会上传，卸载时会保留。
- 复用首轮计算要求 DX12 渲染路径和兼容的神经渲染运行库。各轮分辨率设为自动，关闭该轮的“重复上次变化”，再选择复用方式。
- RTX 20 / 30 系如果想让补丁控制倍率，请在「预设参数」中打开 DLSS 多帧生成解锁，显卡系列保留自动，选择内部模式并重启游戏。默认使用外部模式。提高上限后还需选择实际输出倍率。建议从 2X 开始，效果取决于游戏提供的画面数据。[帧生成说明](https://github.com/ShyVortex/OptiScaler-NR-PreSR-MFG/blob/v0.10.19/docs/DLSS-FRAME-GENERATION.md)
- Windows 下使用 RTX 20 / 30 系列时，可在安装时勾选 **DLSS 超分辨率与光线重建加速**。只用帧生成可跳过。光线重建加速需要 580 或更高版本驱动。安装后按 **Insert** 选择模式，保存设置并重启游戏。

</details>

<details>
<summary><b>Encore 2.8.0 的组件选择与配置保留</b></summary>

在 **DLSS / XeSS 运行库** 中按需选择组件，在 **预设参数** 中启用功能。若游戏没有原生 DLSS / 帧生成，可选择 Encore 的对应实验功能；默认不替用户启用。额外 DLSS-G / Streamline 与 Intel 组件按安装条件部署，已有组件按归属备份和恢复。

**光线重建性能优化**适用于 RTX 30 系列。先在游戏中启用光线重建，再到管理器「预设参数 → 画质」选择 **F（RR2）**。使用兼容的 310.9.16.0 文件时，此优化默认开启。更改开关后请重启游戏。

为游戏补充帧生成时，可将运动估计分辨率设为 33%～100%，默认 100%。如需尝试平滑动态低延迟，请手动打开该实验选项。SGSR 仅适用于 SDR。

MWSR 无需额外运行库。请在游戏中选择较低的窗口分辨率，宽高比与屏幕一致。升级会保留已选引擎、JSONC 注释及菜单设置。[Encore 参数文档](https://github.com/SilyNoMeta/rtx-encore/blob/v2.8.0/docs/SETTINGS.zh-CN.md) · [无原生 DLSS 游戏说明](https://github.com/SilyNoMeta/rtx-encore/blob/v2.8.0/docs/GAMES-WITHOUT-DLSS.zh-CN.md)

</details>

<details>
<summary><b>ANR FG 怎么用？</b></summary>

1. 退出游戏，卸载此前安装的其他插帧补丁。已有 OptiScaler 的游戏请先恢复原安装，或按上游说明使用 addon；管理器不会自动合并它们。
2. 选择 **ANR FG V.B20**。DX12 通常用 `dxgi.dll`，Vulkan 用 `winmm.dll`。选一个入口后点击安装。
3. 游戏内开启 **DLSS 帧生成 / NVIDIA 帧生成**，由 ANR 替换处理。按 **Insert（Ins）** 打开菜单。默认倍率上限为 6X，实际倍率取决于游戏。

Windows 需要 Microsoft Visual C++ 2015–2022 x64 运行库。Linux / Proton 还需为该游戏设置相应 DLL override，例如 `dxgi=n,b` 或 `winmm=n,b`。完整包必须保留模型文件，不要只复制 DLL。

</details>

## 更新、卸载与恢复

在 **设置 → 软件更新** 中管理 **自动更新**。默认开启，之前已关闭的会保持关闭。后台下载并校验完成后，会自动弹出 **更新已就绪** 和更新日志。选 **立即重启** 只重启管理器，选 **稍后重启** 可回到设置继续安装。

| 操作 | 实际影响 |
| :--- | :--- |
| **更新管理器** | 更新软件，不自动替换游戏中的补丁。 |
| **安装并应用** | 安装或升级所选受支持补丁，按适配规则保留配置。 |
| **卸载补丁** | 清理所属补丁组件、状态及已识别的游戏专属日志，并恢复符合条件的原件/设置。 |
| **移除游戏** | 只移除游戏库条目，不卸载补丁。 |
| **清理缓存** | 只清理下载缓存，不卸载补丁。 |

卸载覆盖 dlssg 帧时间/NGX 日志、MFG 对应该游戏的临时日志、Encore 会话/异常/性能日志、ANR 配置和专属日志，以及符合上游命名规则的崩溃转储。未知文件、手动抓取和其他游戏/插件保留；占用文件或未完成恢复可重试。MFG 插件模式的 OptiScaler 配置只恢复管理器修改、且之后未被用户再次改动的字段。

每个方案一个完整 ZIP，统一放在 [Resources (not a manager update)](https://github.com/pandaligx/RTX-FG-Manager/releases/tag/payloads)。0.4.3 和 ANR 均提供完整包，只部署所选入口及其配套组件。资源由 GitCode / GitHub 分发，可选运行库单独管理。

## 常见问题

<details>
<summary><b>不清楚游戏应该选择什么方案、什么 DLL？</b></summary>

先查看对应上游的游戏兼容说明，确认游戏实际使用的图形 API。DLL 名称决定加载方式，不会把 DX12 功能变成 Vulkan 支持。同一游戏保持一个补丁家族；如果入口文件已属于其他模组，选择合适的受支持入口或先解决冲突。

</details>

<details>
<summary><b>重新安装后会保留上次的参数吗？</b></summary>

升级已有补丁会保留参数；完整卸载后重新安装会使用当前方案的默认值。原版 0.4.3 默认为 `Optimized=1`、DLSS 4X、预设 A、SR 关闭；也可在预设参数中恢复默认。

</details>

<details>
<summary><b>清单下载或检测更新失败怎么办？</b></summary>

GitCode 暂时不可用时，切换 GitHub 来源重试，或从上方发行页手动下载。联网失败可继续使用有效清单和完整缓存，不要用未完成的压缩包替换资源。反馈时提供软件版本、下载源和错误文字，避免公开个人路径或崩溃转储。

</details>

<details>
<summary><b>已签名、测试通过，是否代表游戏一定有效？</b></summary>

不代表。签名标识发布者；文件、配置和界面测试不能替代 GPU 性能、游戏兼容性或反作弊验收。请遵守游戏的模组规则。

</details>

## 构建与参与

管理器采用 **MIT 许可证**。参阅 [构建说明](BUILDING.md)、[云端维护](docs/cloud-publishing.md) 和 [GitCode 分发](docs/gitcode-publishing.md)。游戏 DLL 保留各自许可；公开源码不包含 NVIDIA SDK 头文件或私有补丁研究。

问题反馈：[GitHub Issues](https://github.com/pandaligx/RTX-FG-Manager/issues)。请附管理器版本、方案/版本、入口、显卡/驱动和复现步骤，不要附游戏副本、凭据或个人日志。

## 致谢

感谢 [sdli1995 / dlssg_for_sm86](https://github.com/sdli1995/dlssg_for_sm86)、[pipotoufikxyz-lgtm / MFG](https://github.com/pipotoufikxyz-lgtm/dlssg_for_sm86-MFG-version)、[mavismmg / MFG Unlock (RenoDX)](https://github.com/mavismmg/MFGAdaUnlock-RenoDx)、[dashdogy / MFG-Unlocker](https://github.com/dashdogy/MFG-Unlocker)、[SilyNoMeta / RTX Encore](https://github.com/SilyNoMeta/rtx-encore)、[apex-compute / ANR](https://github.com/apex-compute/ANR)、[GPUI](https://gpui.rs/)、[GPUI Kit](https://github.com/longbridge/gpui-kit)、[GPUI Fast](https://github.com/longbridge/gpui-fast) 与 [reqwest](https://github.com/seanmonstar/reqwest) / [Tokio](https://github.com/tokio-rs/tokio)。详见 [第三方说明](THIRD_PARTY_NOTICES.txt)。

感谢 [@PuerJJJ](https://github.com/PuerJJJ) 在 [PR #27](https://github.com/pandaligx/RTX-FG-Manager/pull/27) 中优化游戏库扫描并补充识别测试。

### 玩家致谢

| 平台 | 玩家 |
| --- | --- |
| <img src="rust/assets/profile-bilibili.svg" width="18" height="18" alt=""> 哔哩哔哩 | [大大大怪将军阁下](https://space.bilibili.com/608531525)、[云外逸声](https://space.bilibili.com/256887068)、[坏坏的帅帅啊](https://space.bilibili.com/296225145)、[qwe91290880](https://space.bilibili.com/2181676) |
| <img src="rust/assets/profile-heybox.svg" width="18" height="18" alt=""> 小黑盒 | [落日无序的米莉安](https://www.xiaoheihe.cn/bbs/user_profile_share?user_id=c7cf681e8605&h_src=heyboxapp)（分享与教程）、[ISHOW操作](https://www.xiaoheihe.cn/bbs/user_profile_share?user_id=da8a6b53a57b&h_src=heyboxapp) |
| <img src="rust/assets/profile-douyin.svg" width="18" height="18" alt=""> 抖音 | [Tamako](https://v.douyin.com/6uPhwo0QQPg/) |

感谢所有提供兼容性反馈的玩家。本项目与 NVIDIA、游戏厂商及上游项目无官方隶属关系。

---

<div align="center">

**RTX-FG-Manager · by 小南瓜**  
[个人网站](https://lgxng.cn/) · [哔哩哔哩](https://b23.tv/5mHCHFn) · [GitHub](https://github.com/pandaligx/RTX-FG-Manager) · [GitCode](https://gitcode.com/gcw_qWIjmve7/RTX-FG-Manager) · [Gitee](https://gitee.com/pandaligx/RTX-FG-Manager)

</div>
