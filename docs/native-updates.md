# 在设置里更新

从 Alpha 7 开始，进入「设置 → 软件更新」，点击「检查更新」。有新版时会显示目标版本、更新说明和当前平台的下载大小。点击「下载更新」后可以切到其他页面，也可以取消下载。应用只在主动检查或下载时连接更新服务。无需交易服务器、API Key 或 GitHub 账号。

更新前先暂停自动策略、结束交易操作并断开远程控制。点击安装并确认后，程序先创建本地模拟账本快照。重启时本地挂单和风控会暂时停止，交易所订单仍可能成交。重新打开后请核对账户、持仓和策略状态。

- Windows x64 使用「安装并重启」。安装版和免安装版都更新原目录里的 okx-native.exe，免安装版不会新增注册表项。
- Linux x64 使用「安装并重启」。程序目录需可写，系统需具备 tar 和 xz。新程序无法启动时会尝试恢复旧程序。
- Android 8 及以上会匹配当前应用的 ARM 架构。首次安装可能需在系统中允许本应用安装更新，授权后回到设置再点安装。系统会要求确认。旧测试包的签名与发布签名不同，无法直接覆盖时请先保留旧应用并备份数据。本地模拟快照不包含所有凭据，请勿直接卸载。
- iOS 点击「分享 IPA 自签」，保存到文件或交给自签工具，沿用自己的签名和应用标识。程序无法替你完成签名。

应用只接受内置公钥能验证的版本清单，按版本号比较，拒绝降级。只从固定仓库的 HTTPS 地址下载，核对文件长度和 SHA-256，安装时重新核对。校验失败时请重新检查或下载。

## 维护发布通道

1. 在 main 更新 Cargo.toml 和 Cargo.lock 版本，同时递增 Android 版本号、版本代码和 iOS 构建号。构建、验证 Windows 的安装与免安装包、Linux 压缩包、两个 Android APK 和未签名 IPA。把六个带版本号的文件放进同一发布目录。
2. 正式 Android 包在维护者电脑上重新签名。CI 的临时测试签名不能用作覆盖更新。运行下方命令时使用 Windows PowerShell、Node、Java 和 Android SDK 的 apksigner.jar。
3. 用本机发布密钥签署清单。发布目录中的 SHA256SUMS.txt 和六个包上传到仓库 Release，标签应为 v 加上 Cargo 版本号。先从公开链接回读这六个文件并核对校验值，然后才把签过名的 native.json 复制到仓库 updates/native.json 并提交 main。未完成公开验证时保留上一个清单。
4. 在 native 目录执行 `cargo test --locked --lib verify_live_release_without_installing -- --ignored`，验证在线清单与当前平台包。该测试只下载并校验，不运行安装包。

```powershell
$dir = 'native\output\alpha7'
.\scripts\native-release.ps1 -Task Android -Artifacts $dir -JavaHome $env:JAVA_HOME -ApkSigner "$env:ANDROID_HOME\build-tools\36.0.0\lib\apksigner.jar"
.\scripts\native-release.ps1 -Task Index -Artifacts $dir -Notes '设置新增应用内更新。'
```

维护者应妥善保管 Windows 用户配置及本机 %LOCALAPPDATA%\OKXNativePublisher 下的签名资料。更新清单私钥和 Android 密钥库密码由当前 Windows 用户的 DPAPI 保护。只提交公钥和签过名的清单，任何私密材料都不得随安装包、源码或构建日志发布。切换电脑前需要安全迁移密钥。更换密钥会影响已安装客户端的后续升级。
