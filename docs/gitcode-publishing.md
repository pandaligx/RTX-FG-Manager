# GitCode 国内源与发布顺序

GitHub 为主仓库，GitCode 为国内下载源，Gitee 保留过渡版与旧更新清单。所有客户端来源失败均可回退 GitHub；旧下载缓存不因迁移而失效。

OptiScaler 0.9.97 从所选线路下载中文补丁，并复用已有的 Streamline 2.14.16 配套包。DLSS 神经渲染可另行勾选，默认关闭。

- GitCode 主仓库：`gcw_qWIjmve7/RTX-FG-Manager`
- GitCode 补丁库：`gcw_qWIjmve7/RTX-FG-Manager-payloads`
- 4.3.1 完整包元数据：`cloud/bundles/catalog.json` 与不可变版本索引。4.3.0 的 `cloud/v3/catalog.json` 和更早的 `cloud/catalog.json` 保留供旧客户端使用。
- 国内元数据走 GitCode 官方匿名 raw API；无需把访问令牌放进客户端。

GitHub Actions 使用 `mirror-gitcode.yml`。维护者在 GitHub 仓库 Actions Secrets 设置 `GITCODE_TOKEN`，设置有效期，仅开启“项目”和“Repository”读写。GitCode 经典令牌不能限定单个仓库；脚本另外固定目标为上述两个仓库。凭据不写入源码、日志或客户端。工作流只接受主仓库已审核的公开源码，检查新增提交中的文件白名单，快进推送，不强推、不删除远端历史。源码、文档和资源单向从 GitHub 同步。

## 仅更新云端补丁

已发布的管理器能直接使用新补丁时，先上传补丁 ZIP 和不可变索引，核对两站下载文件。再把 `cloud/bundles/catalog.json` 和引用的新 `cloud/bundles/indexes/bundles-*.json` 一起推到 `main`，可以同时更新根目录 Markdown 和 `docs/`。保留旧版客户端所需的补丁和版本条件。

这类提交只做兼容性、下载地址、文件大小和 SHA-256 检查，并同步 GitCode。无需手动打包、创建管理器版本或跳过 CI。若同时修改内置清单 `rust/cloud-catalog.json`、程序代码、依赖或打包脚本，仍会完整构建 Windows 和 Linux。拉取请求的检查保持不变。

## 发布管理器

1. `build_scheme_bundles.py --baseline <原展开清单> --output <新目录>` 将已审核本地资源合并为每方案一个完整 ZIP，保留原文件字节。0.4.0 包含所有组件；客户端只提取所选入口。`build_v430_resources.py` 仅用于历史 4.3.0 格式维护。
2. GitHub、GitCode 使用固定 `payloads` 标签，标题为 **Resources (not a manager update)**。用 `gitcode_publish.py assets --payloads --tag payloads --folder <资源目录>` 同步 GitCode。不要为每个组件或帮助版本创建新发行。附件名包含内容摘要，同名不同内容不可覆盖；上传后核对分发文件。Gitee 已停止新版本发布，保留历史资源。
3. 资源齐全后提交 schema 3 清单和索引。源码镜像在提升清单前核对其新国内资源引用，历史 Gitee 包保留原地址。4.3.1 已移除客户端帮助窗口；`cloud/help.json` 和旧帮助 ZIP 仅保留供旧客户端兼容，当前说明在中英文 README。
4. 将验收后的发行源码一次推到 `main`，Windows 和 Linux 各构建一次。用该提交的 Linux 构建产物，核对提交、摘要、离线启动及更新回滚测试。版本标签指向同一提交，不再触发打包。手动构建保留给重试或专项测试。
5. 从本机把用户签名的 `RTXManager.exe` 和已核验的 AppImage 上传到 GitHub、GitCode。自动化只同步小附件，等待本机上传的两个文件可下载并核对大小和 SHA-256。仅文件暂时不存在时重试，两个文件共用 10 分钟等待时间。摘要不符立即停止。
6. 两站附件核验通过后，一次提交双语下载说明、更新日志和更新清单。仅修改根目录 Markdown、`docs/` 和下面三个清单时，主分支只执行发布检查和 GitCode 同步，不再编译。若同批改动包含源码或构建输入，仍执行完整构建。拉取请求的检查不变。

保留 [Windows 过渡通道](client-updates.md) `update.json` 指向 4.3.21，新版 Windows 和 Linux 分别使用 `update-v2.json`、`update-linux.json`。缺少附件时保持旧清单，签名后的 Windows 程序不得重建。

`gitcode_publish.py` 从环境变量读取发布凭据，拒绝带凭据的 URL，上传授权不跨重定向传递。自动化仍需首次配置凭据；工作流文件存在不等同于已成功运行。

已由本机完成匿名回下载的不可变补丁与帮助资源，可以通过维护者控制的 Actions 仓库变量 `RTXFG_RESOURCE_RECEIPTS` 复用回执。回执绑定元数据 SHA256、完整资源 URL、字节数与摘要，有效期七天；仅含公开分发信息。必须从实际成功的下载记录生成，不接受 PR 提供的回执。未命中、过期或摘要变化仍执行下载核验；EXE 和客户端更新清单不能使用此资源缓存。

单包测速只反映该时段和网络，不代表所有国内用户，也不代表 Cloudflare 社区速度。资源发布完整性检查不会加载 DLL，更不是游戏兼容或 GPU 性能测试。
