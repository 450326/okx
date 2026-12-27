# OKX AI Agent 软件更新

2.5.1 为本地构建。默认交付目录是项目内的 `native/output/agent-<版本号>/`。推送 main 会验证编译与测试，默认跳过安装包上传。只有本次明确获准临时回传时，才手动运行 Native mobile 并勾选 `transfer_packages`。回传后核对构建提交、文件摘要与 Android 签名，将安装包和校验清单放入版本目录，再删除该次临时包。公开发行和更改签名更新源需要单独授权。

「设置 → 软件更新」分别显示客户端版本和当前内容版本。当前预发布客户端为 [2.4.1（第 13 版）](https://github.com/450326/okx/releases/tag/v2.4.1)。签名内容包仍为 2.1.0，两个版本号独立显示。

| 当前安装的客户端 | 升级方法 |
| --- | --- |
| 2.1.0 至 2.4.0 | 在「设置 → 软件更新」点「检查更新」，找到 2.4.1 后下载，校验通过后按平台确认安装 |
| Alpha 7 或 Alpha 8 | 在应用内先升级至 [2.1.0 过渡版](https://github.com/450326/okx/releases/tag/v2.1.0)，重新打开后再检查一次升级到 2.4.1 |
| 尚无更新入口 | 在 [GitHub 发布页](https://github.com/450326/okx/releases/tag/v2.4.1) 下载对应安装包和 SHA256SUMS.txt |

自动检查默认开启。应用启动约 10 秒后首次检查，运行时每 6 小时检查一次。失败后约 15 分钟重试。移动系统挂起应用期间不保证定时运行。关闭自动检查后可随时手动检查。检查只访问 GitHub 上的公开文件，不需要登录或部署交易服务器。

发现新版后，设置入口会显示「有更新」。更新卡片显示版本、说明和安装包大小。自动下载默认关闭，开启后可能使用移动数据。可在下载过程中取消。已下载的安装包下次查新时会重新校验，验证通过可直接安装。检查或下载不会自动重启应用。

安装前请先完成本地账号配对或交易权交接，暂停自动策略、结束交易操作并断开远程控制。点击安装并确认后，程序先创建本地模拟账本快照。重启时本地挂单和风控会暂时停止，交易所订单仍可能成交。重新打开后请核对账户、持仓和策略状态。

- Windows x64 使用「安装并重启」。安装版和免安装版都更新原目录里的 okx-native.exe，免安装版不会新增注册表项。
- Linux x64 使用「安装并重启」。程序目录需可写，系统需具备 tar 和 xz。新程序无法启动时会尝试恢复旧程序。
- Android 8 及以上会匹配当前应用的 ARM 架构。首次安装可能需在系统中允许本应用安装更新，授权后回到设置再点安装。系统会要求确认。旧测试包的签名与发布签名不同，无法直接覆盖时请先保留旧应用并备份数据。本地模拟快照不包含所有凭据，请勿直接卸载。
- iOS 点击「分享 IPA 自签」，保存到文件或交给自签工具，沿用自己的签名和应用标识。程序无法替你完成签名。

应用只接受内置公钥能验证的版本清单，按版本号比较，拒绝降级。只从固定仓库的 HTTPS 地址下载，核对文件长度和 SHA-256，安装时重新核对。校验失败时请重新检查或下载。

## 内容热更新

| 入口 | 更新后可用的内容 | 何时生效 |
| --- | --- | --- |
| 行情 | 主流币列表、别名搜索、板块分组、涨跌幅和成交额等快捷筛选 | 更新列表与搜索结果，筛选定义变化时清除相关选择 |
| 交易 → 指标 | 指标组合和参数 | 点选后套用，已保存的图表参数不随下载改变 |
| 相关新闻 | 按标题和摘要匹配的分类词 | 只过滤当前显示的新闻，保留原新闻源和供 AI 读取的数据 |
| AI 分析 | 四语分析模板、各服务商可选模型名称 | 查看后由用户填入草稿，保存、发送及授权仍需独立操作 |
| 设置 | 强调色、使用帮助 | 可选择强调色，涨跌色与风险警告保持固定 |
| 各页面 | 搜索提示、筛选标题、指标与分析等指定文案 | 按当前语言刷新，不接受交易按钮或确认提示覆盖 |

内容以单个签名包更新。客户端使用内置公钥核对签名，检查格式、语言数量、数值范围、内容长度及版本，写入本机成功后整体切换。无法下载或校验失败时沿用当前内容。重启时重新验证本机缓存，无有效缓存时使用随应用打包的内容。热更新不会执行外部脚本、修改服务地址、替换密钥、启动策略或代替用户下单。

## 永久版本规则

`updates/versions.json` 记录实际规划顺序。以最后一版为起点，只把选中的一位加 1，其余两位原样保留。

| 更新级别 | 从 2.3.4 出发 | 规划命令 |
| --- | --- | --- |
| 小更新，通常只更新内容 | 2.3.5 | `node scripts/native-version.cjs next small hot` |
| 普通客户端更新 | 2.4.4 | `node scripts/native-version.cjs next normal app` |
| 重大更新或重构 | 3.3.4 | `node scripts/native-version.cjs next major app` |

需要重新编译的小修复可以用 `next small app`。例如先从 2.3.4 更新内容到 2.3.5，下一次普通客户端更新就是 2.4.5。版本序号从更名前的 8 次公开发布接续，2.1.0 为第 9 版，每个新版本计一次。热更新只改变内容版本与项目序号。Android versionCode、iOS CFBundleVersion 仅在新增安装包版本时各增 1。重跑构建、验证或补传同一版都不执行 `next`。

在 Windows 上执行下列命令前，从仓库根目录运行 `. .\scripts\native-env.ps1`。当前会话使用项目内的 `build/okx-native` 存放开发数据库、构建缓存、安装工具和临时文件。Windows x64 GNU 工具链使用随 Rust 提供的链接器，支持包含中文的项目路径。安装包放在 `native/output` 对应版本目录。

如果 Windows PowerShell 默认禁止加载本地脚本，确认本仓库脚本来源可信后，在项目根目录运行以下命令。它会打开一个已加载项目环境的会话，退出后执行策略恢复原状。

```powershell
powershell.exe -NoProfile -ExecutionPolicy RemoteSigned -NoExit -Command ". .\scripts\native-env.ps1"
```

### 维护热更新内容

1. 编辑 `updates/content.json` 或 `updates/market-views.json`。沿用已有字段，四种语言顺序为中文、英文、日文、韩文。新增文案需使用已安装字体包含的字形。模型名称仅作为输入建议，是否可用由用户的服务商和账号决定。
2. 修改完成后从仓库根目录执行下方命令。工具会写入版本记录，并在筛选变化时同步旧版筛选修订号。不要手动修改 `revision`。内容签名只在保管密钥的 Windows 电脑完成。
3. 完成测试且确认交付后，一并提交版本记录、源文件、签名文件和变更记录。签名清单推到公开 main 后客户端即可读取。需要恢复旧内容时复用旧数据并规划新的递增版本。

```powershell
node scripts/native-version.cjs next small hot
.\scripts\native-release.ps1 -Task Catalog
node scripts/native-version.cjs check
node --test scripts/native-version.test.cjs
cargo test --manifest-path native/Cargo.toml --locked --lib --test core
```

`updates/catalog.json` 包含全部内容和筛选，签名后的文件上限 32 KiB。`updates/features.json` 为旧客户端保留独立的签名筛选格式。只发布内容时不动安装包清单。

## 维护安装包

1. 使用对应等级的 `next … app` 规划新版本。若同时修改内容，执行 `-Task Catalog`。已规划的版本只运行校验及构建命令。
2. 构建和验证 Windows 安装版、Windows 免安装版、Linux x64、两个 Android 架构及 iOS 未签名 IPA。新文件统一使用 `OKX-AI-Agent-<版本>-<平台>`，保留原可执行文件名和应用标识。将六个文件放入同一目录。CI 的 Android 临时签名仅限测试。
3. 公开发行前在维护者电脑重新签署 Android 包和安装清单，检查本地文件与签名。以下命令中的路径按实际版本调整。

```powershell
$dir = 'native\output\agent-2.1.0'
.\scripts\native-release.ps1 -Task Android -Artifacts $dir -JavaHome $env:JAVA_HOME -ApkSigner "$env:ANDROID_HOME\build-tools\36.0.0\lib\apksigner.jar"
.\scripts\native-release.ps1 -Task Index -Artifacts $dir -Notes '增加签名内容更新。'
$commit = git rev-parse HEAD
node scripts/publish-native.cjs verify $dir $commit
```

仅在需要公开交付时运行 `stage` 和 `publish`。发布工具使用 Git Credential Manager 已有的 GitHub 授权。它只读取清单指定的安装文件和校验文件。若公开后下载验证中断，用 `public` 重试回读，不重复发布。

若本机反复超时，可以在 GitHub Actions 手动运行「Verify public native downloads」。选择 main，填写不带 v 的产品版本和本地已验证的 SHA256SUMS.txt 文件的 SHA-256。可用下方命令取得该摘要。

```powershell
(Get-FileHash -Algorithm SHA256 -LiteralPath (Join-Path $dir 'SHA256SUMS.txt')).Hash
```

该任务没有仓库写入权限，不使用登录凭据，先比对校验文件，再逐个下载和校验安装包。确认任务版本、校验文件摘要和每个附件均匹配后，再将本地已签名的 native.json 原样复制到对应更新清单，提交到 main。若摘要不一致，请停止切换并查明原因。

切换更新清单后，再运行一次该任务并勾选 `check_updater`。任务会在 Windows、Linux 的临时环境中核对并启动原版 2.1.0，使用独立的测试账本启用自动下载，将应用实际下载的文件与前一步验证的安装包比对。不会安装更新或使用个人账户。

```powershell
node scripts/publish-native.cjs stage $dir $commit .\release-notes.md
node scripts/publish-native.cjs publish $dir $commit
```

2.1.0 是改名过渡版。旧程序按固定名称查找文件，发布脚本会用相同字节额外提供五个 `OKX-Native-` 兼容下载名，无需重复编译。Windows 免安装版通过安装程序升级。匿名回读全部文件并验证通过后，首次同时提交 `updates/native.json` 和 `updates/agent.json`。此后旧清单停在过渡版，新版使用 `updates/agent.json`，后续发布只提供新名称。正式切换后可用 `cargo test --manifest-path native/Cargo.toml --locked --lib verify_live -- --ignored` 验证公开通道。

维护者应妥善保管 Windows 用户配置及本项目受限目录 `build/private/OKXNativePublisher` 下的签名资料。该目录已被 Git 忽略，清理构建缓存时必须保留并单独离线备份，避免在仓库中执行会清除被忽略文件的命令。更新清单私钥和 Android 密钥库密码由当前 Windows 用户的 DPAPI 保护。只提交公钥和签过名的清单，任何私密材料都不得随安装包、源码或构建日志发布。切换电脑前需要安全迁移密钥。更换密钥会影响已安装客户端的后续升级。
