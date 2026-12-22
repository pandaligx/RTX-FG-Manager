# OptiScaler 简体中文菜单

当前简中版对应上游 [v0.10.17](https://github.com/ShyVortex/OptiScaler-NR-PreSR-MFG/releases/tag/v0.10.17)（`8761858eef73577b77a3bd9c1f7e691568374921`）。中文资源编入主 DLL，八个加载入口共用同一份构建。Wine / Proton 的 `[DLSSG] LinuxCuModuleBridge` 沿用上游默认值 `auto`。

使用游戏请求的 XeMFG 倍率时，游戏请求也受最大插帧数限制。自动上限为 3 张中间帧，即最高 4X。手动指定 OptiScaler 倍率的逻辑保持不变。

按 Insert，在「编辑轮次」中可给第二轮及以后单独设置分辨率与超分，或在所有轮次同分辨率时复用首轮计算结果。默认沿用首轮尺寸、关闭复用。复用需要 DX12 路径和上游已确认的 NR 运行库。选择「重复应用上次变化」的轮次不会运行模型。XeMFG 因其他帧生成选项未启用时，菜单会说明原因。

在游戏里按 Insert 打开「神经渲染预设与校准」。命名预设保存在 `nr-presets/<名称>.ini`，卸载保留。载入预设不会切换神经渲染开关。校准要求 DX12，取消会恢复原值，提前停止可保留当前最佳值。管理器只分享支持的参数，不读取或上传该目录。

Windows 的 RTX 20、30 系可另选 SR/RR 加速。单独使用 `tools/package_optiscaler_accel.py` 打包，保持原有文件层次。扩展不替换游戏的原生 DLSS 文件。

## 构建

1. 在上游标签的源码根目录应用 `optiscaler-0.10.17.patch`。将本目录的 `MenuZh.h` 复制到 `OptiScaler/menu/`。
2. 使用 Python、fonttools 4.60.1 和 Noto Sans CJK SC Regular 运行 `python build_menu.py <NotoSansCJKsc-Regular.otf> <上游源码>/OptiScaler/menu`。生成器校验字体摘要、翻译字形和格式参数，生成字典和字体子集。
3. 使用 Visual Studio 2022、MSVC 14.44，在还原该版本的子模块后构建 OptiScaler 的 Release x64 目标。编译中文源码时使用 `/utf-8`。交付前保留编译原件以便核对签名后的 PE 内容。

## 验证

### MFG Unlocker 配套宿主

MFG Unlocker 1.7.3 使用 dashdogy/OptiScaler 的 `mfgunlocker-v1.7.2` 标签及其子模块。应用 `mfg-1.7.3-host.patch`，将 `MenuZh.h` 复制到 `OptiScaler/menu/`，为这一宿主的所有编译单元定义 `MFG_MENU_RUNTIME_LANGUAGE`。在上一步字体生成命令后加上 `--mfg-catalog <MFG-Unlocker-v1.7.3>/native/locale/zh-CN.po`。按 Release x64 编译后，使用游戏目录中 `RTX40MFG-UI.ini` 的 `[Overlay] Language` 切换菜单语言。

MFG Unlocker 1.8.0 的自动配套使用 [dashdogy/OptiScaler 1.8.0](https://github.com/dashdogy/OptiScaler/releases/tag/mfgunlocker-v1.8.0) 及 nightly-20261219 的配置模板。11 个运行库与先前的包逐个校验相同，继续复用。MFG 菜单语言在 `MFG-Unlocker/RTX40MFG-UI.ini` 中保存。配套主文件使用已签名的上游构建，不应用 1.7.3 的汉化补丁。上方 0.10.17 简中版是独立方案。

签名宿主后，用 `tools/package_mfg_menu.py` 生成菜单 ZIP 和摘要。配套 Streamline 使用管理器现有的 NVIDIA 运行库包，安装到宿主的 `OptiScaler/streamline/`。

`verify_menu.cpp` 链接同一次构建的 ImGui、ImGui FreeType 对象和 FreeType 库。它会渲染中文字形、点击复选框、调整滑块，检查隐藏控件 ID 和含格式参数的文本。这项测试在独立进程中执行；游戏里的 Insert 菜单需要另外验证。

`tools/package_optiscaler_nr.py` 生成双站分发的中文补丁 ZIP。六份私有 Streamline DLL 复用两站已有的 `encore-added-fg-2.14.16-971b5212c874.zip`。管理器校验每份文件的摘要，并在 Windows 上验证原件的发行者签名。

## 来源

通用翻译采用 GPL-3.0 中文词表，项目在 `overlay.tsv` 中补充此版本的神经渲染等文案。字体子集沿用 SIL Open Font License；两份许可随补丁包附带。[翻译来源](https://github.com/A-XIANGQAQ/OptiScaler-DLSS5-MFG-RTX40/tree/v10.0.0-pre2) · [Noto CJK](https://github.com/notofonts/noto-cjk)
