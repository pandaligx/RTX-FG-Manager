# OptiScaler 简体中文菜单

当前简中版对应上游 [v0.10.19](https://github.com/ShyVortex/OptiScaler-NR-PreSR-MFG/releases/tag/v0.10.19)（`6355cda724e04d88fba7b977e6b30d5b3c49e38a`）。中文资源编入主 DLL，八个加载入口共用同一份构建。Wine / Proton 的 `[DLSSG] LinuxCuModuleBridge` 沿用上游默认值 `auto`。

RTX 20 / 30 用户可以在预设中开启「DLSS 多帧生成解锁」。外部模式默认使用游戏的插件，由游戏控制倍率。如果旧插件限制了倍率，可以在兼容的 DX12 游戏中试用[内部模式](https://github.com/ShyVortex/OptiScaler-NR-PreSR-MFG/blob/v0.10.19/docs/DLSS-FRAME-GENERATION.md)。请先开启 Windows 硬件加速 GPU 调度，应用后重启游戏，从 2X 开始测试。倍率上限和实际输出倍率分开设置。

内部模式在游戏启动时自动选择输入和输出，保留原预设。切回外部模式或关闭解锁后，重启游戏即可恢复原输入和输出。如果自定义输入没有产生帧，按 Insert，在菜单中选「改用超分辨率输入」，保存并重启游戏。Vulkan 游戏请使用外部模式。不要同时开启 XeMFG 或其他帧生成补丁。

0.10.18 会在最终画面尺寸变化时重新判断神经渲染是否可用。切换窗口或分辨率后，请查看菜单中当前的输入、输出尺寸和等待原因。仅加载了运行库不能证明帧生成或神经渲染正在运行。

使用游戏请求的 XeMFG 倍率时，游戏请求也受最大插帧数限制。自动上限为 3 张中间帧，即最高 4X。手动指定 OptiScaler 倍率的逻辑保持不变。

按 Insert，在「编辑轮次」中可给第二轮及以后单独设置分辨率与超分，或在所有轮次同分辨率时复用首轮计算结果。默认沿用首轮尺寸、关闭复用。复用需要 DX12 路径和上游已确认的 NR 运行库。选择「重复应用上次变化」的轮次不会运行模型。XeMFG 因其他帧生成选项未启用时，菜单会说明原因。

在游戏里按 Insert 打开「神经渲染预设与校准」。命名预设保存在 `nr-presets/<名称>.ini`，卸载保留。载入预设不会切换神经渲染开关。校准要求 DX12，取消会恢复原值，提前停止可保留当前最佳值。管理器只分享支持的参数，不读取或上传该目录。

Windows 的 RTX 20、30 系可另选 SR/RR 加速。单独使用 `tools/package_optiscaler_accel.py` 打包，保持原有文件层次。扩展不替换游戏的原生 DLSS 文件。

## 构建

1. 在上游标签的源码根目录应用 `optiscaler-0.10.19.patch`。将本目录的 `MenuZh.h` 复制到 `OptiScaler/menu/`。
2. 使用 Python、fonttools 4.60.1 和 Noto Sans CJK SC Regular 运行 `python build_menu.py <NotoSansCJKsc-Regular.otf> <上游源码>/OptiScaler/menu`。生成器校验字体摘要、翻译字形和格式参数，生成字典和字体子集。
3. 使用 Visual Studio 2022、MSVC 14.44，在还原该版本的子模块后构建 OptiScaler 的 Release x64 目标。编译中文源码时使用 `/utf-8`。交付前保留编译原件以便核对签名后的 PE 内容。

## 验证

用同一份生成后的菜单资源编译并运行本目录的控件测试。检查中文字体、按钮标识、勾选、滑块与带数值的提示，再在上游源码目录运行 `nr_finished_resize_unit`、`nr_finished_compose_unit`、`nr_finished_size_unit`、`xell_game_context_limit_unit` 和 `xemfg_game_max_frames_unit`。签名后重新比对代码和文件摘要。

### MFG Unlocker 配套宿主

MFG 的 ASI 使用 [dashdogy/OptiScaler](https://github.com/dashdogy/OptiScaler) 的配套版本。三个版本显示的 DLL 文件版本相同，构建、插件接口和设置目录各有差异，请按 MFG 发行版本配对。上面的 OptiScaler-NR 是另一套独立方案。

| MFG Unlocker | OptiScaler 源码标签 | 游戏内语言文件 |
| --- | --- | --- |
| 1.7.3 | `mfgunlocker-v1.7.2` | `RTX40MFG-UI.ini` |
| 1.8.0 | `mfgunlocker-v1.8.0` | `MFG-Unlocker/RTX40MFG-UI.ini` |
| 1.8.1 | `mfgunlocker-v1.8.1` | `MFG-Unlocker/RTX40MFG-UI.ini` |
| 1.8.2 | `mfgunlocker-v1.8.2` | `MFG-Unlocker/RTX40MFG-UI.ini` |

1. 准备表中对应的干净源码和子模块。在本目录执行 `python patch_mfg_host.py <OptiScaler 源码> 1.8.2`，第二个参数填写表中第一列。脚本会核对提交并适配普通和现代主题。
2. 执行 `python build_menu.py <字体> <OptiScaler 源码>/OptiScaler/menu --mfg-catalog <同版本 MFG 源码>/source/native/locale/zh-CN.po`。所有编译单元统一定义 `MFG_MENU_RUNTIME_LANGUAGE`，使用 UTF-8 编译 Release x64。使用同一批 ImGui 和字体对象链接运行 `verify_mfg_menu.cpp`。
3. 签名并验证宿主后，按版本打包。
   - **1.8.2** 使用 20261227 的 nightly 模板和该版本的宿主。执行 `python tools/package_mfg_180.py <原件目录> <已签双语宿主> <上游宿主> <nightly 目录> <源码目录> <输出目录> --version 1.8.2`。双语宿主已包含在完整包中。更新翻译后要重新验证控件和主文件，复核构建身份后再打包。
   - **1.7.3、1.8.0、1.8.1** 执行 `python tools/package_mfg_menu.py <DLL> <输出目录> <清单路径> <MFG 许可文件> --version 1.8.1`。选择对应的 `rust/assets/mfg-optiscaler-menu.json`、`mfg-optiscaler-menu-180.json` 或 `mfg-optiscaler-menu-181.json`。ZIP 仅含菜单宿主和许可。签名原件和 ZIP 都不写入公开源码。
4. 在游戏中按 Insert，打开 MFG Unlocker 或菜单设置，检查中英文切换。语言立即保存到表中对应的 `[Overlay] Language`。首次进入按地区初始化，未收录的文本沿用英文。

1.8.x 保留配套的配置模板。自动安装的 OptiScaler 使用 `OptiScaler/streamline`，游戏没有原生输入时按上游说明选用随 MFG 提供的 2.14.1 入口。插件模式的可选帧生成组件由现有运行库包提供，默认关闭。独立模式不使用这项选配。

`verify_menu.cpp` 链接同一次构建的 ImGui、ImGui FreeType 对象和 FreeType 库。它会渲染中文字形、点击复选框、调整滑块，检查隐藏控件 ID 和含格式参数的文本。这项测试在独立进程中执行；游戏里的 Insert 菜单需要另外验证。

`tools/package_optiscaler_nr.py` 生成双站分发的中文补丁 ZIP。六份私有 Streamline DLL 复用两站已有的 `encore-added-fg-2.14.16-971b5212c874.zip`。管理器校验每份文件的摘要，并在 Windows 上验证原件的发行者签名。

## 来源

通用翻译采用 GPL-3.0 中文词表，项目在 `overlay.tsv` 中补充此版本的神经渲染等文案。字体子集沿用 SIL Open Font License；两份许可随补丁包附带。[翻译来源](https://github.com/A-XIANGQAQ/OptiScaler-DLSS5-MFG-RTX40/tree/v10.0.0-pre2) · [Noto CJK](https://github.com/notofonts/noto-cjk)
