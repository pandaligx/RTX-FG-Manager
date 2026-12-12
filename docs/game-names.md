# 游戏名称 / Game names

中文界面优先使用本机中文名、平台记录和已核实的游戏规则。没有平台编号的客户端也能通过安装目录、产品信息和主程序名匹配中文名。右侧“改名”可选择候选、输入自定义名称或恢复自动识别。手动名称始终优先，无法确认时保留原名。

The Chinese interface checks local names, store records and reviewed game rules. Standalone games can also match a Chinese title using the install folder, product metadata and executable name. **Rename** lets you select a candidate, enter a custom name or restore automatic naming. Manual names take priority. Uncertain matches keep the original title.

游戏库工具栏左侧依次是全选和搜索。点击放大镜，在底部悬浮框中输入中文名、英文名或程序名，按 Esc 或点 × 收起。搜索时全选只影响当前结果，其他游戏已勾选的状态会保留。

The first two toolbar icons are **Select all** and **Search**. Click the magnifying glass to search by Chinese title, English title or executable in the floating field at the bottom. Press Esc or click × to close it. Selecting all affects only visible results and keeps earlier selections outside the filter.

## 读取范围 / Local evidence

| 来源 / Source | 读取内容 / Evidence |
|---|---|
| Steam | `appmanifest_*.acf`：核对 App ID、安装目录、标题；区分同一合集中的独立子游戏。 |
| Epic | `.item` 与 `LauncherInstalled.dat`：安装位置、namespace/item、名称和启动目标；过滤明确的 DLC。namespace/item 不猜成商店网址 slug。 |
| EA | 安装注册表与 `__Installer/installerdata.xml`：content ID、原名和已有中文标题。 |
| GOG / Ubisoft | GOG `.info` 与注册表，Ubisoft `Launcher/Installs` 和卸载记录：ID、目录、目标及可用名称。 |
| Xbox | `MicrosoftGame.config`：StoreId、声明的游戏目标和显示名称。读取身份不绕过受保护 EXE 的权限。 |
| Battle.net | 本地 `Agent/product.db`、`.build.info`：产品 ID 和安装路径；多产品冲突时不猜测。 |
| WeGame / 米哈游 / 独立客户端 | 可用安装注册表、Rail 目录标记、游戏配置与 Unity 元数据。主程序名必须再结合目录、文件或产品证据；包含绝区零、燕云十六声、终末地、永劫无间、三角洲行动、云顶之弈等规则。 |
| 方块 / 杉果 / 其他 | 使用通用卸载注册表、本机中文快捷方式和产品元数据；本版没有宣称支持其所有专有安装数据库。购买后经 Steam 安装的游戏按 Steam 记录识别。 |

读取到平台 ID **不等于**名称库已有该 ID 的中文映射。EA、Ubisoft、Epic 等记录可能只提供英文；缺少已核实映射时仍使用本机中文证据、组合规则或手动改名。本版不承诺所有平台、地区、版本和游戏的自动覆盖。

注册表图标或无参数快捷方式指向启动器时，管理器还会核对项目目录和游戏程序的关系。遇到 `Client-Win64-Shipping.exe` 这类通用名称，单凭文件名无法判断游戏。识别只用于显示和搜索，不改主程序、部署目标、平台编号或玩家方案归类。

Registry entries and shortcuts without arguments can identify a game-specific launcher when the directory and executable also agree. A generic file name such as `Client-Win64-Shipping.exe` alone cannot identify a game. Display matches never change installation paths, deployment targets, store IDs or recommendation groups. The manager does not run shortcuts or upload local paths.

## 名称库与独立更新 / Catalog and updates

- 内置 7,100 多条 [Wikidata CC0](https://www.wikidata.org/wiki/Wikidata:Data_access) 记录，覆盖商店版和独立发行的 Windows 游戏，保留 Q ID。收录游戏名不代表游戏支持 DLSS。
- 离线可用；启动读取缓存，每天最多自动尝试一次更新，设置中也可手动更新。GitCode 优先、GitHub 回退，并尊重用户线路选择。只请求公共名称库，不提交游戏列表、硬件、用户名或目录。
- 平台名称库与独立游戏名称表分别更新。客户端会校验文件摘要、大小、版本、格式和身份冲突。独立名称表只有中英文名称和 Q ID，不能指定安装路径、执行脚本或创建平台关联。
- GitHub Actions 每周自动刷新公开名称数据，并在同一流程同步 GitCode。无变化不提交；数据明显缺失、大批重命名或映射冲突时停止，保留旧库。人工审核的特殊规则和译名修正保留，不由网络文本自动生成。

The bundled CC0 catalog works offline. Clients check at most daily and retain the last valid cache on failure. GitHub's weekly workflow refreshes public names and explicitly mirrors to GitCode, since token-created commits do not trigger another push workflow. Curated rules remain reviewed source data. No-change runs create no new revision; incomplete feeds and suspicious bulk changes are rejected. Special launcher formats and new local identification rules can still require maintenance; there is no promise of a universal self-learning translation service.

## 维护与参考 / Maintenance and references

`.github/workflows/update-game-names.yml` 先运行 `tools/build_game_names.py` 的 `--fetch`，再运行 `--windows-labels --fetch` 补充缺少商店编号的 Windows 游戏。旧版沿用 `cloud/game-names.json`。新版通过 `cloud/game-names-v3.json` 校验两份数据，只下载有变化的文件。发布时同时提交清单和 `cloud/names/` 中新增的文件，保留旧文件。人工核实的译名和规则在 `tools/game-name-overrides.json` 中维护。

The weekly job builds the store catalog first, then adds display-only Windows titles with `--windows-labels --fetch`. Older clients keep using the original manifest. The new manifest references both immutable files so clients can fetch just the changed data.

本机读取格式参考：[Windows 卸载记录](https://learn.microsoft.com/en-us/windows/win32/msi/uninstall-registry-key)、[Windows Shell Links](https://learn.microsoft.com/en-us/windows/win32/shell/links)、[Playnite 启动器适配器](https://github.com/JosefNemec/PlayniteExtensions/tree/master/source/Libraries)、[Lutris EA 适配器](https://github.com/lutris/lutris/blob/master/lutris/services/ea_app.py)。本项目自行实现必要的有界读取，不接入这些软件的账户或私人服务。
