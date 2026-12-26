# 在设置里更新

Alpha 7 可在「设置 → 软件更新」手动检查更新。Alpha 8 默认在启动约 10 秒后检查一次，运行时每 6 小时再检查。检查失败后约 15 分钟重试，移动系统挂起应用期间不保证定时运行。关闭自动检查后可随时手动检查。检查请求只访问 GitHub 上的公开文件，不需要交易服务器或登录凭据。

发现新版后，设置入口会显示「有更新」。更新卡片显示版本、说明和安装包大小。自动下载默认关闭，开启后可能使用移动数据。可在下载过程中取消。已下载的安装包下次查新时会重新校验，验证通过可直接安装。检查或下载不会自动重启应用。

安装前请先完成本地账号配对或交易权交接，暂停自动策略、结束交易操作并断开远程控制。点击安装并确认后，程序先创建本地模拟账本快照。重启时本地挂单和风控会暂时停止，交易所订单仍可能成交。重新打开后请核对账户、持仓和策略状态。

- Windows x64 使用「安装并重启」。安装版和免安装版都更新原目录里的 okx-native.exe，免安装版不会新增注册表项。
- Linux x64 使用「安装并重启」。程序目录需可写，系统需具备 tar 和 xz。新程序无法启动时会尝试恢复旧程序。
- Android 8 及以上会匹配当前应用的 ARM 架构。首次安装可能需在系统中允许本应用安装更新，授权后回到设置再点安装。系统会要求确认。旧测试包的签名与发布签名不同，无法直接覆盖时请先保留旧应用并备份数据。本地模拟快照不包含所有凭据，请勿直接卸载。
- iOS 点击「分享 IPA 自签」，保存到文件或交给自签工具，沿用自己的签名和应用标识。程序无法替你完成签名。

应用只接受内置公钥能验证的版本清单，按版本号比较，拒绝降级。只从固定仓库的 HTTPS 地址下载，核对文件长度和 SHA-256，安装时重新核对。校验失败时请重新检查或下载。

## 无需重启的行情筛选

Alpha 8 的「行情」页在交易所行情分组右侧提供排序按钮。点开后可在「快捷筛选」里选看涨幅、跌幅、波动和成交额榜单。可与搜索、自选及行情分组叠加。点「清除筛选」或重新选择普通排序可恢复常规列表。预测市场不使用这些筛选。热更新后如果有筛选被替换，当前快捷筛选会清空。

应用查新时会独立获取签名的行情筛选清单。校验成功且版本递增才会替换，已校验的清单会保存在本机以供离线启动。更新失败时沿用原筛选。数据仅决定可选榜单如何筛选和排列，不会选中交易对、写入订单、修改权限或运行脚本。新增原生逻辑或改变交易流程需要重新发布安装包。

### 维护快捷筛选

修改 `updates/market-views.json` 并递增 `revision`。每条规则包含中、英、日、韩四种名称，以及 `rank`、可选的非负整数 `threshold` 和 1 至 100 的 `limit`。最多 8 个筛选，允许的排名依据为 `gainers`、`decliners`、`movers` 和 `turnover`。涨跌幅阈值以百分数表示，成交额阈值沿用数据源的计价单位。只保留严格超过阈值的项目。新增名称请使用目标版本已包含的字形。

在签名电脑的仓库根目录运行以下命令，验证通过后将源清单、签名清单和变更记录一起提交到 main。客户端下次检查时会应用新清单。回退规则也需使用递增版本号。

```powershell
.\scripts\native-release.ps1 -Task Features
cargo test --manifest-path native/Cargo.toml --locked --lib updates::features
```

## 维护发布通道

1. 在 main 更新 Cargo.toml 和 Cargo.lock 版本，同时递增 Android 版本号、版本代码和 iOS 构建号。构建、验证 Windows 的安装与免安装包、Linux 压缩包、两个 Android APK 和未签名 IPA。把六个带版本号的文件放进同一发布目录。
2. 正式 Android 包在维护者电脑上重新签名。CI 的临时测试签名不能用作覆盖更新。运行下方命令时使用 Windows PowerShell、Node、Java 和 Android SDK 的 apksigner.jar。
3. 用本机发布密钥签署清单。发布目录中的 SHA256SUMS.txt 和六个包上传到仓库 Release，标签应为 v 加上 Cargo 版本号。先从公开链接回读这六个文件并核对校验值，然后才把签过名的 native.json 复制到仓库 updates/native.json 并提交 main。未完成公开验证时保留上一个清单。
4. 在 native 目录执行 `cargo test --locked --lib verify_live_release_without_installing -- --ignored`，验证在线清单与当前平台包。该测试只下载并校验，不运行安装包。

```powershell
$dir = 'native\output\alpha8'
.\scripts\native-release.ps1 -Task Android -Artifacts $dir -JavaHome $env:JAVA_HOME -ApkSigner "$env:ANDROID_HOME\build-tools\36.0.0\lib\apksigner.jar"
.\scripts\native-release.ps1 -Task Index -Artifacts $dir -Notes '新增本地账号与同步、快捷筛选和自动查新。'
```

### 发布工具

在 Windows 上用 Node 22 以上版本运行 `scripts/publish-native.cjs`。先确认要发布的完整提交号属于 `origin/main`，六个包均来自该提交，发布说明已保存为 UTF-8 文本。脚本读取 Git Credential Manager 已有的 GitHub 授权，发布时不会上传私钥、签名资料、调试日志或整个目录。

```powershell
$commit = git rev-parse HEAD
node scripts/publish-native.cjs verify $dir $commit
node scripts/publish-native.cjs stage $dir $commit .\release-notes.md
# 检查草稿与四端验证结果，确认准备公开发布后执行
node scripts/publish-native.cjs publish $dir $commit
```

`verify` 只核对本地签名、版本及文件摘要。`stage` 创建预发布草稿，只上传六个安装文件及 SHA256SUMS.txt。上传中断时可重跑同一命令，已有文件必须与签名清单匹配。不会替换已公开版本。

`publish` 检查对应提交的跨平台工作流成功后，公开预发布版并保留原稳定版。脚本逐一回读公开文件，通过全部校验后才将签名清单写入工作区。若发布已成功但回读中断，用 `node scripts/publish-native.cjs public $dir $commit` 重试。最后按仓库约定核对、记录并推送 `updates/native.json`，执行在线验证。已发布的原生功能均需对应更高版本号，单独更新快捷筛选时无需走安装包流程。

维护者应妥善保管 Windows 用户配置及本机 %LOCALAPPDATA%\OKXNativePublisher 下的签名资料。更新清单私钥和 Android 密钥库密码由当前 Windows 用户的 DPAPI 保护。只提交公钥和签过名的清单，任何私密材料都不得随安装包、源码或构建日志发布。切换电脑前需要安全迁移密钥。更换密钥会影响已安装客户端的后续升级。
