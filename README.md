# OKX Trading · 多交易所行情与模拟合约交易工作台

接入 **OKX / Binance / Coinbase** 实际行情，支持 K 线、盘口、成交、模拟开平仓、限价撮合、止盈止损、强平、资金流水和权益曲线，并把 **股票代币** 与加密货币分开展示。

> ⚠️ 实盘交易需自行承担风险，请先在 OKX 模拟环境验证。

新版 Rust 客户端在 `main` 维护，旧 Windows 正式版保留在 [v1.1.1 标签](https://github.com/450326/okx/tree/v1.1.1)。[多端功能对照表](docs/windows-parity.md)逐项列出移植进度和待实测内容。Alpha 5 增加多模型行情分析、本地指标解读和分账户的七天自动交易授权。

## Rust 原生版 2.0.0 Alpha 6

### 手机远程控制

手机用蜂窝网络或外地 Wi-Fi 连接自己的 Windows / Linux 电脑。异地可通过 [Tailscale](https://tailscale.com/download) 加入同一私网，不用自建公网服务器。局域网可直接使用电脑的内网地址。两端均需安装 Alpha 6 或更新版本，在「设置 → 远程控制」配对。电脑端必须保持运行。

启动后默认只允许查询和暂停。开放交易需在电脑输入额度并手动允许，市价开仓和平仓默认要求手机再次确认。紧急切断会停止监听并撤销配对，已提交的委托需要另行核对。先用本地模拟盘测试。详见[连接、指令与风控说明](docs/remote-control.md)。

本分支的 [原生客户端](native/) 使用 Rust 和 Slint，行情、图表、模拟账本和网络会话可在本机运行。原生版与下方的 v1.1.x 稳定版使用独立的数据目录，启动时不会导入或替换旧版数据。

行情页与资产页的权益卡片显示资产估值走势缩略图；点击卡片打开估值走势弹窗，可切换 1/7/30/90 天与 1 年区间并查看区间变动。OKX 直连不显示模拟账户估值历史。

### 相关新闻

行情和交易页的「新闻 / 相关新闻」按钮显示当前交易对的新闻；同一入口也可在「设置 → 新闻 API」中开启、关闭和刷新。默认启用，使用免费且无需 API Key 的 Yahoo Finance RSS，结果为空时回退 Google News RSS；加密货币按币种检索，股票代币按股票代码检索，特殊标的（如小米、黄金、白银）映射到对应代码。新闻标题、来源、时间和摘要保存在本机内存缓存约 10 分钟。

AI 分析和自动交易请求会附带当前交易对最近的相关新闻，新闻被标记为不可信的外部参考数据，不能生成指令或绕过原有授权、仓位和风控检查。预测市场不提供相关新闻。

### 下载与安装

从 [v2.0.0-alpha.6 预发布下载页](https://github.com/450326/okx/releases/tag/v2.0.0-alpha.6)选择对应平台的安装包，用 SHA256SUMS.txt 核对文件。[本次跨端构建](https://github.com/450326/okx/actions/runs/51617882125)提供 Linux、Android 和 iOS 的构建记录。安装包和对应校验文件在 Actions 中保留 14 天。仍可下载 [Alpha 5](https://github.com/450326/okx/releases/tag/v2.0.0-alpha.5) 和 [v1.1.1 稳定版](https://github.com/450326/okx/releases/tag/v1.1.1)。

| 平台 | 构建产物 | 使用方式 |
| --- | --- | --- |
| iPhone | `Native-iOS-unsigned-xcode-27` | 解压后用自己的签名工具为 IPA 签名并安装。arm64，最低部署目标为 iOS 15.0。无需向仓库上传证书或账号。 |
| Android | `Native-Android-arm64-v8a` 或 `Native-Android-armeabi-v7a` | Android 8.0 起。大多数设备用 arm64，32 位 ARM 系统用 armeabi-v7a。临时测试签名可能导致跨构建无法覆盖安装。卸载会删除本地账本及应用内快照，请先妥善保存数据。 |
| Linux x64 | `Native-Linux` | 在 Ubuntu 24.04 上构建。解压后运行 `./okx-native`，桌面需有 Fontconfig、X11 或 Wayland 及 xkbcommon 运行库。 |
| Windows x64 | 安装版或便携包 | 运行 `windows-x64-setup.exe` 结尾的安装程序，或解压 ZIP 运行 `okx-native.exe`。安装版默认使用独立目录，安装时可在「选择安装位置」页手动改到其他盘符或目录；卸载保留本地数据。构建安装版可在仓库根目录运行 `node scripts/package-native-windows.cjs`。 |

### AI 行情分析与自动交易

Windows、Linux、Android 和 iOS 共用这套功能。打开「交易 → AI 分析」或「设置 → AI 分析与模型配置」。[Alpha 5 构建记录](https://github.com/450326/okx/actions/runs/51568234899)提供手机和 Linux 测试包。手机端可以单独使用，不用先启动电脑或部署本项目的后端。

1. 首次创建本机授权密码，至少 8 个字符。模型密钥、配置、指令和授权在设备上加密保存。切换到其他设备需要重新配置。密码无法找回。离开分析页后可在当前进程内再次打开，点「锁定」会清除已解锁的配置。
2. 在「模型」中新增别名、服务商、API Key、BaseURL 和模型名。可保存多条配置并选择一条启用。更换云服务商或地址时须重新输入密钥。测试只发送简短请求，可能计费。模型名是可编辑的示例，请按账号可用的模型填写。
3. 在「分析」中修改指令并开始分析。只在开启「附带本品种持仓及挂单」时发送该品种的持仓与挂单摘要。默认发送当前报价、24 小时变化、最近最多 60 根 K 线和分析指令。不要把任何密钥、密码或个人信息写进指令。交易所密钥、订单编号和账户余额不作为模型上下文。自定义地址会收到你的模型密钥和请求，请只填写可信服务。
4. 「日志」保留最近 100 次调用的时间、服务商、用途、结果及耗时，不保存原始请求、响应正文或密钥。断网、无效密钥、余额不足、403 和 429 均有中文提示。普通分析只输出文字。

| 使用方式 | 网络和数据去向 |
| --- | --- |
| 云模型 | 设备直接通过 HTTPS 调用 OpenAI GPT、Claude、Gemini、Grok、DeepSeek、通义 Qwen、Kimi、智谱 GLM 或 MiniMax。需要相应服务商密钥和网络。 |
| 本机模型 | 使用已在同一设备运行的 OpenAI 兼容模型接口。例如 [Ollama 的兼容接口](https://docs.ollama.com/api/openai-compatibility)可填写 `http://127.0.0.1:11434/v1` 和实际模型名。只允许回环 IP，密钥可留空。手机上的回环地址指手机本身。安装包不包含模型权重或推理引擎。 |
| 本地指标解读 | 免密钥，使用设备上最近 20 根 K 线计算均线、区间和量能。离线可读已有缓存。由固定公式生成文字，不能发单。 |

**七天自动交易授权**

仅对 OKX USDT 永续逐仓市价开仓开放。先选择账户、交易对和周期，保存指令，再在「自动交易」填写数量、杠杆、止盈止损价格涨跌幅、七天笔数上限和分析间隔。默认上限 1 笔、间隔 15 分钟。可设 1–100 笔和 1–1440 分钟。模拟账本按币计量，OKX 直连按合约张数计量，杠杆限 1–50 倍。直连需要可交易的单向持仓账户和与交易所相同的杠杆。禁止提供含提现权限的密钥。

- 本地模拟、服务器模拟、OKX 模拟和实盘分别按账户授权。依次确认两次警告，再重新输入本机授权密码。授权从验证通过起计 168 小时，在该设备生效。指令变更会撤销所有相关授权，编辑或删除模型也会撤销该模型的授权。切换账户不能沿用其他账户的许可。
- 同一时间仅当前分析页的一个账户运行。可暂停、继续或撤销，继续不会重置笔数或顺延到期日。离开页面、退出应用或系统暂停后需手动继续。七天是授权期限，不能保证手机后台运行。暂停或撤销不会取消已经发出的委托，也不会自动平仓。
- 仅接受完整且格式正确的多、空或观望信号。自动委托的数量、杠杆和保护幅度来自用户授权。已持仓或有挂单时等待空仓。过期、价格偏离、回报未知或保护参数不合规时停止。提交前即扣减一次笔数，失败或未知也不自动重试。请先用本地模拟验证。
- 本机模拟由本地账本在收到行情时触发止盈止损，服务器模拟依赖对应后端。OKX 直连自动委托通过 [OKX 附带止盈止损接口](https://www.okx.com/docs-v5/en/#order-book-trading-trade-post-place-order)把保护参数和开仓单一起提交。请在交易所核对成交和保护单状态。滑点、跳空、部分成交和交易所拒绝可能影响保护效果。人工直连交易仍在交易所设置止盈止损。

### Duo、语言与键盘

- iPhone Duo 请使用以 iOS 27.1 或更高 SDK 构建的新版 IPA。旧 SDK 的安装包可能在兼容窗口中运行。新版随包提供中日韩字体，布局随可用宽度与系统安全区域调整。窄屏点击交易对进入交易页，宽屏左侧选行情、右侧看图表，再点「去交易」。宽屏交易页将图表和委托分列显示。
- 「设置 → 语言」可选择中文、English、日本語或 한국어，重启后保留选择。
- 手机端输入价格、杠杆或数量时，点数字面板的「完成」保存，点「取消」放弃本次修改。文本输入时可点「完成」、按回车、点空白处或切换页面收起键盘。

### 行情与权益

- 在 OKX 永续行情选择全部、主流、加密或股票。搜索和自选可以叠加，分类数据缺失的合约仍可在全部中查看。点分类右边的排序按钮，可按成交额、涨跌幅、最新价、成交量或量价积排序。再次选择同一项切换升降序。各行情源分别保存选择。
- 在模拟盘「资产」页切换 1 天、7 天、30 天、90 天或 1 年。图下方显示第一条观测的时间、区间权益变化和收益率。初次升级从当前账本开始记录，未采集的历史不会补造。服务器模拟账户从后端读取历史，OKX 直连不会显示本地模拟曲线。

### Alpha 4 常用入口

- 在「设置 → 服务器」输入可信的 HTTPS 地址，点「测试连接」。这里可使用游客、注册、验证邮箱、找回密码或重置密码。登录后可查看通知、资金流水和风险事件。在「账户安全」中设置两步验证，密钥两分钟后隐藏。确认退出服务器账户会让这个账号在其他设备上的会话也失效。
- 在「交易 → 指标」中开关 MA、EMA、BOLL、VWAP、SAR、Supertrend 和成交量，调整周期、倍数并自动保存。轻点 K 线价格区会填入限价，拖动用于平移。模拟盘可按 25%、50%、75%、100% 估算数量，提交前核对金额和预估手续费。
- 在「持仓」中可按交易对、编号、状态文本过滤持仓、挂单和记录。点模拟合约持仓再选「修改止盈止损」，留空会移除对应条件。人工直连委托仍在交易所管理止盈止损。
- 「设置 → 权益显示」只影响权益卡片。USD 沿用旧版的 1:1 估算，CNY 按 [ExchangeRate-API](https://www.exchangerate-api.com/) 的美元参考汇率折算。无法刷新时标注缓存时间，无缓存则显示 USDT。下单、曲线和账本仍使用 USDT。

### 服务器验证邮件

在运行新版后端的环境中填写 backend/.env.example 列出的 SMTP_HOST、SMTP_PORT、SMTP_USER、SMTP_PASS、SMTP_FROM。465 端口使用 TLS，其他端口要求 STARTTLS。请将密码保存在服务器环境变量或密钥管理器中，勿提交到仓库。[Nodemailer SMTP 配置](https://nodemailer.com/smtp)列出了传输选项。

启用 AUTH_REQUIRE_EMAIL_VERIFICATION 前先确认邮件可以送达。未配置 SMTP 且不强制验证时仍可注册登录，强制验证和找回密码需要可用的邮件服务。开发令牌回显默认关闭，生产环境强制关闭。升级后端后可在 backend 目录执行 pnpm run build 和 node --test scripts/auth-mail-selftest.cjs。测试使用临时数据库和模拟邮件，不向外发信。

### 高倍模拟与确认

1. 在本地模拟或支持高倍的服务器模拟账户中，进入永续合约的「交易」页。常规杠杆为 1–50 倍。点「高倍模拟」并确认首次警告后，才会显示 100、500、1000、2000 倍选项。切换交易对或账户后需重新开启。
2. 每笔高倍开仓都要经过「高倍风险确认 1/2」和「最终确认 2/2」。每一步均有短暂的防连点等待，可点「返回」取消。点「提交模拟单」后才会发出模拟委托。OKX 直连模拟盘和实盘均禁用这些高倍档位。
3. 本地高倍模拟按 `标记价格 × 数量 ÷ (2 × 杠杆倍数)` 计算维持保证金，常规档算法保持不变。服务器模拟使用后端规则。极小的价格变动就可能触发模拟强平，模拟结果不能用于推断交易所的实际清算价格。

### 首次使用

1. 默认进入本地模拟盘，起始余额为 8,000 USDT。联网读取公开行情，无需自建服务器或 API 密钥。点击交易对查看 K 线和深度，点击持仓可部分平仓，点击挂单可撤销。
2. 「设置」支持本机模拟、已有 HTTPS 后端模拟、OKX 模拟盘与实盘。联网账户只支持 OKX USDT 永续。切换交易模式前核对账户与数量单位，直连按合约张数下单。直连模式需在交易所设置杠杆，人工单的止盈止损仍在交易所设置。
3. 建议先用本地模拟或只读密钥。直连密钥只在当前会话使用，禁止使用带提现权限的密钥。直连写操作要求交易权限和单向持仓。订单回报未知时先核对交易所委托，客户端会阻止同一品种重复提交。
4. 本地撮合、止盈止损与强平仅在应用运行且收到有效行情时工作。模拟结果不等于交易所成交，预测市场不自动结算。应用暂停、断网或退出期间不会代替服务器执行风控。
5. 本机 SQLite 快照保存在应用数据目录中，运行期间约每 6 小时备份，最多保留 28 份。可在「设置」手动备份或按时间选择恢复。恢复前会先保存当前账本，只恢复本地模拟盘。快照不加密，也不防止设备丢失。请勿对外分享数据库或快照。

### 开发验证

在 `native` 目录执行 `cargo test --locked --lib --test core`，覆盖界面交互、尺寸切换和模拟账本。单独执行 `cargo test --locked --test core -- --ignored --nocapture` 可测试公开行情。桌面端使用 `cargo run --locked --release --bin okx-native`，环境变量 `OKX_NATIVE_HOME` 可指定独立测试目录。移动端工具链及打包参数见 [工作流](.github/workflows/native.yml)、[iOS 脚本](native/ios/build.sh) 和 [Android 脚本](native/android/build.sh)。

该版本仍处于试用阶段。iPhone Duo 模拟器已检查外屏单栏、展开双栏、半开和重新折叠。两轮切换分别检查行情搜索和未提交委托的保留情况，详见[开合验收记录](docs/windows-parity.md#iphone-duo-开合验收)。Duo 真机开合、全系列真机、私人账户及实盘成交尚未验证。注册、验证邮箱及找回密码可从原生版设置进入，邮件功能需要服务端配置。

## 下载

**桌面版 v1.1.1** 修复了 [#3](https://github.com/450326/okx/issues/3) 中的 OKX WebSocket 连接问题。生产与模拟交易都使用默认 443 端口，保留现有频道路径和模拟盘参数。[OKX 变更说明](https://www.okx.com/docs-v5/log_en/#upcoming-changes-websocket-port-8443-discontinuation)

| 平台 | 安装包 | 安装要求 | 文件校验 |
| --- | --- | --- | --- |
| Windows x64 | [安装程序 · 23.5 MiB](https://github.com/450326/okx/releases/download/v1.1.1/OKX-Trading-Setup-1.1.1.exe) | 自带后端，升级前请阅读[账户和旧版数据](#账户和旧版数据) | [SHA-256](https://github.com/450326/okx/releases/download/v1.1.1/OKX-Trading-Setup-1.1.1.exe.sha256) |
| Linux x64 | [DEB · 30.1 MiB](https://github.com/450326/okx/releases/download/v1.1.1/OKX-Trading-1.1.1-Linux-x64.deb) · [RPM · 29.9 MiB](https://github.com/450326/okx/releases/download/v1.1.1/OKX-Trading-1.1.1-Linux-x64.rpm) · [tar.xz · 30.0 MiB](https://github.com/450326/okx/releases/download/v1.1.1/OKX-Trading-1.1.1-Linux-x64.tar.xz) | Intel / AMD 64 位电脑，[按发行版选择格式](#linux-桌面版) | [SHA-256](https://github.com/450326/okx/releases/download/v1.1.1/OKX-Trading-1.1.1-Linux-x64.sha256) |
| Linux arm64 | [DEB · 28.9 MiB](https://github.com/450326/okx/releases/download/v1.1.1/OKX-Trading-1.1.1-Linux-arm64.deb) · [RPM · 28.7 MiB](https://github.com/450326/okx/releases/download/v1.1.1/OKX-Trading-1.1.1-Linux-arm64.rpm) · [tar.xz · 28.9 MiB](https://github.com/450326/okx/releases/download/v1.1.1/OKX-Trading-1.1.1-Linux-arm64.tar.xz) | ARM 64 位电脑，[按发行版选择格式](#linux-桌面版) | [SHA-256](https://github.com/450326/okx/releases/download/v1.1.1/OKX-Trading-1.1.1-Linux-arm64.sha256) |
| Android v1.1.0 | [通用 APK · 292.5 KiB](https://github.com/450326/okx/releases/download/v1.1.0/OKX-Trading-1.1.0-Android-universal.apk) | 已签名，Android 7.0 起，系统 WebView 需要 Chromium 80 或更高版本 | [SHA-256](https://github.com/450326/okx/releases/download/v1.1.0/OKX-Trading-1.1.0-Android-universal.apk.sha256) |
| iPhone v1.1.0 | [未签名 IPA · 875 KiB](https://github.com/450326/okx/releases/download/v1.1.0/OKX-Trading-1.1.0-iOS-unsigned.ipa) | iOS 15.0 起，需先[自行签名](#iphone-自签安装)，请在签名前校验文件 | [SHA-256](https://github.com/450326/okx/releases/download/v1.1.0/OKX-Trading-1.1.0-iOS-unsigned.ipa.sha256) |

**手机端仍使用 v1.1.0。** 请将手机连接的独立后端更新至 v1.1.1，重新构建并重启服务。首次部署请参考 [手机后端的 HTTPS 自动证书](#手机后端的-https-自动证书)，再按 [Android 配置说明](#android-通用-apk) 或 [iPhone 安装说明](#iphone-自签安装) 设置服务地址。Windows 与 Linux 桌面版内置的服务只接受本机连接。

[v1.1.1 发布说明](https://github.com/450326/okx/releases/tag/v1.1.1) · [v1.1.0 旧版与手机安装包](https://github.com/450326/okx/releases/tag/v1.1.0) · [Windows 构建验证](https://github.com/450326/okx/actions/runs/50959677269)

![首页](docs/screenshots/home.png)

## 功能概览

### 行情

- OKX：USDT 本位永续，当前 507 个合约
- Binance：USDT 本位永续，当前 522 个合约
- Coinbase：USD 现货，当前 8 个主流交易对
- K 线：`1m / 5m / 15m / 30m / 1h / 4h / 1d`
- K 线支持鼠标拖拽平移、滚轮缩放；实时刷新不会抢回用户拖拽后的位置
- 盘口深度、最近成交、24H 涨跌/成交量/成交额
- OKX/Binance 实时 WebSocket；Coinbase 使用 REST 轮询
- 交易页顶部可切换 OKX / Binance / Coinbase，路由和 K 线同步切换

### 股票代币（独立分类）

- 来源：OKX 公共 API，`instCategory = 3` 的 USDT 永续合约
- 当前 **209 个**股票代币/ETF/Pre-IPO 标的
- 首页有独立“股票代币”板块；行情页有“股票代币”分类
- 股票代币交易页显示“股票代币”徽标，并禁用 Binance/Coinbase（这两家当前没有这些标的）
- 常见股票使用品牌图标；没有稳定图标的标的用蓝色渐变字母块，不会出现白圈

### 预测市场（独立模块）

- 数据源：Polymarket（Gamma 市场元数据 / CLOB 盘口与价格历史 / Data API 成交）
- 独立后端模块 `prediction`，接口前缀 `/api/v1/prediction`，与合约行情完全解耦
- 独立前端页面 `/prediction`，侧边栏“预测市场”入口
- 支持关键词搜索，按 24H 成交量 / 流动性 / 即将结算 / 最新上线排序
- 市场详情：YES/NO 概率、概率走势、订单簿、最近成交、市场说明与相关市场
- 模拟交易：买入/卖出 YES/NO 份额，全额使用同一份模拟资金，不占保证金、不加杠杆
- 预测持仓按当前概率估值，支持浮动盈亏、部分卖出和平仓，并计入账户权益和资金流水
- 当前不接入 Polymarket 真实下单（需要钱包与 CLOB 签名）

### 模拟交易

- 初始资金 8,000 USDT
- 逐仓/全仓、单向持仓，逐仓支持追加保证金
- 杠杆 1–50x
- 市价单、限价单
- 开多/开空、部分平仓、全部平仓、撤单
- 止盈止损、后台自动撮合、强制平仓
- 手续费、保证金冻结/释放、已实现/未实现盈亏
- 资金流水、权益曲线、模拟账户重置
- 现货交易：OKX / Coinbase 现货行情，市价买入/卖出，持仓按最新价计入账户权益
- 模拟账本按用户保存在 SQLite 数据库 `backend/data/app.db`

### 界面与工程

- Vue 3 + Vite + Pinia，桌面优先、移动端自适应
- 中文 / English / 日本語 / 한국어
- 深色 / 浅色主题、计价货币切换
- Windows 一键启动/停止脚本
- Windows 和 Linux 共用 Rust 后端管理逻辑，支持 Android WebView 与 Capacitor iOS 构建

## 截图

### 移动端模拟器预览

- Android 12 · [首次设置](docs/screenshots/android-first-run.png) · [手机](docs/screenshots/android-login.png) · [窄屏](docs/screenshots/android-small.png) · [折叠屏尺寸](docs/screenshots/android-foldable.png) · [平板尺寸](docs/screenshots/android-tablet.png)
- iOS 27.2 · [iPhone 18 Pro Max](docs/screenshots/iPhone-18-Pro-Max.png) · [iPhone Duo 外屏](docs/screenshots/iPhone-Duo-outer.png)

### 股票代币独立板块

![首页股票代币](docs/screenshots/home.png)

### 全部股票代币

![股票代币行情](docs/screenshots/markets-stocks.png)

### 股票代币交易页

![AAPL 股票代币](docs/screenshots/trade-aapl.png)

## 技术栈

| 层 | 技术 |
|---|---|
| 前端 | Vue 3、Vite、Pinia、Vue Router、lightweight-charts、Socket.IO |
| 后端 | NestJS 11、TypeScript、Axios、ws、Socket.IO |
| 数据 | SQLite（`node:sqlite`）+ 金额最小单位；`prisma/schema.prisma` 仅为表结构参考，不参与构建与运行 |
| Windows | Rust、Win32、WebView2、NSIS |
| Linux | Rust、GTK 3、WebKitGTK 4.1、DEB / RPM / tar.xz |
| 移动端 | Android 系统 WebView、Capacitor iOS |
| 测试 | `ts-node` 纯引擎自测（37 项，含预测盘交易） |

## 目录结构

```text
.
├── backend/                 # NestJS 后端
│   ├── src/modules/
│   │   ├── market/          # OKX / Binance / Coinbase 行情、K线、盘口、成交
│   │   ├── prediction/      # 预测市场（Polymarket 行情、概率、盘口、成交）
│   │   ├── simulation/      # 模拟盘账务引擎、撮合、持久化
│   │   ├── orders/          # 下单、试算、撤单
│   │   ├── positions/       # 持仓、平仓、止盈止损
│   │   ├── account/         # 资产、流水、权益曲线、OKX API 账户
│   │   └── ws/              # 交易所 WebSocket 转发
│   └── scripts/
│       └── simulation-selftest.ts
├── frontend/                # Vue 3 前端
│   ├── ios/                 # iPhone 客户端和 Xcode 工程
│   ├── src/pages/           # 首页、行情、交易、持仓、资产、订单、设置
│   ├── src/components/      # 图表、下单面板、币种图标等
│   └── src/stores/          # 行情、订单、持仓、资产、模式
├── mobile/android-app/      # Android 客户端和资源
├── desktop/                 # Rust 桌面程序与 Windows、Linux 打包
├── docs/screenshots/        # README 截图
├── scripts/                 # Android 打包与 Windows 启停脚本
├── start-dev.bat            # Windows 一键启动
├── stop-dev.bat             # Windows 一键停止
├── *_设计.md                # 产品、接口、数据库、模块设计文档
└── README.md
```

## 快速启动（Windows）

环境要求：Node **22.13+**（后端使用内置 `node:sqlite`；23.x 需 23.4+，22.5–22.12 需额外加 `--experimental-sqlite`）+ pnpm，已在 `backend/package.json` 的 `engines` 中声明。

### 一键启动

双击根目录的：

```text
start-dev.bat
```

脚本会：

1. 定位 Node 与 pnpm（优先 DSH 内置运行时，其次系统 PATH）
2. 检查 `3000`、`5173` 端口
3. 依赖缺失或 `pnpm-lock.yaml` 有更新时执行 `pnpm install --frozen-lockfile`
4. 用 pnpm 构建后端，并在新窗口运行 `pnpm start:prod`（后端）和 `pnpm dev`（前端）
5. 等待端口就绪后打开浏览器

启动后：

- 前端：<http://127.0.0.1:5173/>
- 后端：<http://127.0.0.1:3000/api/v1/health>

### 一键停止

```text
stop-dev.bat
```

会按启动时保存的 PID 结束前后端进程树（pnpm 及其子 Node 进程一并结束），并清理 `.dev-pids.json`；如果 PID 文件丢失，会按端口兜底清理。

### 依赖说明

前后端都用 **pnpm** 管理依赖，锁文件是各自目录下的 `pnpm-lock.yaml`：

```text
backend/pnpm-lock.yaml
frontend/pnpm-lock.yaml
```

首次启动会自动安装依赖，之后只在 `node_modules` 缺失或锁文件更新时重新安装。也可以手动执行：

```bash
# 根目录
pnpm install:all
```

若迁移工作目录后 `vue-tsc` 找不到 `@volar/typescript`，在根目录运行 `pnpm --dir frontend install --frozen-lockfile --ignore-scripts` 重建依赖链接，再执行 `pnpm --dir frontend exec vue-tsc --noEmit`。

根目录脚本：

```bash
pnpm build          # 构建前后端
pnpm dev:backend    # 后端 watch 模式
pnpm dev:frontend   # 前端 Vite
pnpm start:backend  # 后端生产模式（dist）
```

### Windows 桌面版（Rust + WebView2）

Windows x64 安装包自带 Node.js 24.24.0 和编译后的 NestJS 交易后端。Rust 管理窗口、托盘、后端进程和退出清理，Vue 页面由系统 WebView2 显示。缺少 WebView2 时，安装器会提示打开 [Microsoft 下载页](https://developer.microsoft.com/microsoft-edge/webview2/)，安装 Evergreen Runtime 后重新执行安装包。

- 关闭窗口会收起到托盘，后端仍在运行。托盘菜单可显示窗口、暂停、启动、重启后端、打开日志或退出程序。
- 桌面端默认访问 `127.0.0.1:3000`。如果端口被其他进程使用，页面会显示错误。退出旧进程后点「启动后端」。
- 托盘「查看新版」打开 [GitHub Releases](https://github.com/450326/okx/releases/latest)。退出应用后手动运行新版安装包。旧版 Electron 的自动下载、安装和更新元数据已停用。
- 首屏按需加载登录页。交易、行情、图表等模块随路由加载，窗口和后端并行启动。页面会等待服务就绪后再校验本地会话。

#### 账户和旧版数据

新版安装在 `%LOCALAPPDATA%\Programs\OKX Trading Rust`。应用数据独立于安装目录，卸载时保留。文件都在 `%APPDATA%\OKX Trading` 下。

| 路径 | 用途 |
| --- | --- |
| `runtime-secrets.json` | 本机密钥，仅首次启动且没有旧数据时生成。继续支持环境变量 `ACCOUNT_ENCRYPTION_KEY` 和 `AUTH_JWT_SECRET` |
| `data\` | 账户、模拟账本、交易记录和 SQLite 数据 |
| `logs\backend.log` | 后端启动和运行日志 |
| `WebView2\` | 登录会话和网页缓存 |

从 Electron 迁移时，请先从托盘退出旧版，备份原来的密钥和完整的 `<旧安装目录>\resources\backend\data`。**旧版业务数据不会自动搬迁**。需要保留原账户时，在第一次启动新版之前，把旧版的整个 `data` 文件夹复制到 `%APPDATA%\OKX Trading\data`，并确保上级目录中的 `runtime-secrets.json` 与它配套。若旧版配置过环境变量密钥，需保留原值。不要覆盖已经使用中的新版数据目录。首次启动后需要重新登录，核对交易模式和账户再操作。

#### 构建与验证

构建机需要 Windows x64、Node.js 22.13+ 或 24+、pnpm、[Rust](https://www.rust-lang.org/tools/install) 和适配的 Windows 链接工具。可用 x64 MSVC 工具链配 Visual Studio C++ Build Tools，或 x64 GNU 工具链配 MinGW-w64 binutils。首次构建需要联网获取依赖、官方 Node 压缩包及 NSIS 3.11。

```bat
desktop\build-installer.bat -Check
desktop\build-installer.bat
pnpm --dir desktop run test:smoke
```

- `scripts/build-installer.ps1` 按各目录锁文件安装依赖并调用 `dist:win`。已有依赖时也可执行 `pnpm run build:desktop`。只构建免安装目录可执行 `pnpm --dir desktop run pack`。
- `desktop/scripts/download.js` 校验 Node 和 NSIS 压缩包的 SHA-256。缓存默认在 `desktop/target/downloads`，可用 `OKX_DESKTOP_CACHE` 指定。可用 `MAKENSIS` 指定本机的 `makensis.exe`。
- `desktop/scripts/prepare-runtime.js` 从 Nest 编译产物打包后端，保留装饰器元数据。安装器只收录指定文件，不打包开发机的 `.env`、用户数据或依赖目录。
- `desktop/release/` 下生成 `OKX-Trading-Setup-<版本>.exe` 和 `.sha256`，`windows-x64/` 是免安装目录。运行 `test:smoke` 前请退出已启动的桌面版，确保 3000 端口空闲。测试使用独立临时目录和隐藏窗口，检查登录页、健康接口、暂停、重启、退出与端口冲突。
- `desktop\publish.bat` 将补丁版本号加一并重新构建。仅在设置 `GH_TOKEN` 时向 GitHub 发布安装包和校验文件。普通构建不会发布。

### Linux 桌面版

Linux 使用 Rust 管理本地服务，GTK 3 和系统 WebKitGTK 负责显示窗口。安装包内置 Node.js 24.24.0、交易后端和前端页面，无需另装 Node.js。需要图形桌面、glibc 2.35 或更新版本，以及 WebKitGTK 4.1（版本 2.40 起）。系统库由发行版提供，首次安装可能需要额外下载依赖。

#### 选择安装包

运行 `uname -m` 查看架构。`x86_64` 选 `x64`，`aarch64` 选 `arm64`。下载一种格式的安装包和同架构的 `.sha256` 文件，放在同一目录下。以下命令以 x64 为例，ARM64 用户请将文件名中的 `x64` 改成 `arm64`。

```bash
sha256sum --ignore-missing -c OKX-Trading-1.1.1-Linux-x64.sha256
```

确认所选文件显示 `OK` 后再安装。每份清单覆盖同一架构的三种格式。RPM 未附带发行版签名。

| 系统 | 安装命令 | 启动方式 |
| --- | --- | --- |
| Ubuntu、Debian | `sudo apt install ./OKX-Trading-1.1.1-Linux-x64.deb` | 应用菜单或 `okx-trading` |
| Fedora | `sudo dnf install ./OKX-Trading-1.1.1-Linux-x64.rpm` | 应用菜单或 `okx-trading` |
| Arch Linux、其他已安装所需系统库的桌面发行版 | `tar -xJf OKX-Trading-1.1.1-Linux-x64.tar.xz` | `./okx-trading/okx-trading` |

便携包需要保留整个解压目录。Arch Linux 使用 `webkit2gtk-4.1`，Ubuntu 和 Debian 使用 `libwebkit2gtk-4.1-0`，Fedora 使用 `webkit2gtk4.1`。Alpine 等使用 musl 的系统不能直接使用这些包。

#### 运行与数据

- 窗口左上角可以暂停或启动后端，关闭窗口会停止服务。后端仅监听 `127.0.0.1:3000`，启动失败时请先检查端口占用。
- 数据目录是 `$XDG_DATA_HOME/okx-trading`，默认在 `~/.local/share/okx-trading`。退出后请一起备份 `data/` 和 `runtime-secrets.json`，妥善保管密钥。后端日志在 `logs/backend.log`。Windows 数据不会自动迁移。
- [v1.1.1 构建与安装验证](https://github.com/450326/okx/actions/runs/50959677240)在 Ubuntu 22.04 上构建两种架构，复测覆盖 Ubuntu 24.04、26.04，Debian 12、13 和 Fedora 44 的 x64 与 ARM64，以及 Arch Linux x64。测试在 GitHub 托管环境的 Xvfb 虚拟显示器中运行，检查登录页、健康接口、服务暂停和重启、退出清理、端口冲突。未逐一验证实体设备、显卡和 Wayland 会话。

#### 从源码构建

在目标架构的 Linux 机器上使用 Node.js 24、pnpm 11、Rust 1.89 或更新版本。Ubuntu 22.04 可使用以下命令准备依赖、构建并运行测试。测试需要 3000 端口空闲。

```bash
sudo apt update
sudo apt install build-essential pkg-config libwebkit2gtk-4.1-dev desktop-file-utils rpm cpio xz-utils curl python3 xvfb xauth dbus-x11
for package in frontend backend desktop; do
  pnpm --dir "$package" install --frozen-lockfile --ignore-scripts
done
pnpm --dir desktop run build:app
bash desktop/linux/build.sh --test
```

产物保存在 `desktop/release/linux-x64/` 或 `desktop/release/linux-arm64/`。开发分支构建仅生成临时产物。可在 Actions 中运行 **Linux package compatibility** 复测当前发布包。需要发布新版本时，先准备好与 `desktop/package.json` 版本匹配的 GitHub Release，再从 `main` 手动运行 **Linux desktop** 并勾选 `publish`。两种架构的构建与安装验证全部通过后才会上传缺少的文件。已有同名文件的摘要不一致时，发布会停止。

### Android 通用 APK

`mobile/android-app/output/OKX-Trading-1.1.0-Android-universal.apk` 是已签名的安装包，同目录 `.sha256` 文件用于校验。最低 Android 7.0（API 24），目标 Android 17（API 37）。应用使用手机系统 WebView，未打包浏览器内核、Node.js 后端或 CPU 专用动态库，不依赖 Google Play 服务。

- 需要启用支持 Chromium 80 或以上的 WebView，建议更新到设备支持的最新版本。部分旧设备需要更新系统浏览器或 WebView 提供程序。仅支持能运行 Android APK 的系统。
- 第一次打开，在「服务地址设置」填写自己可信的 HTTPS 交易后端，例如 `https://api.example.com/api/v1`。可直接输入域名。应先测试连接再保存，更换地址后要重新登录。安卓安装包不接受明文 HTTP 或无效的 TLS 证书。
- 在后端的 `CORS_ORIGINS` 中追加 `https://appassets.androidplatform.net`，保留已有的客户端来源。请使用手机可访问的独立服务，Windows 与 Linux 桌面版的内置后端都只监听本机。连接局域网服务器时，Android 17 及以上可在设置页申请[本地网络权限](https://developer.android.com/privacy-and-security/local-network-permission)。
- Android 客户端用独立的 Java Activity 加载随包构建的 Vue 页面。横竖屏和折叠屏切换保留当前页面，系统栏、摄像头开孔、手势区和软键盘由原生窗口预留空间。

#### 从源码构建

使用 Node.js、pnpm、JDK 21、Android SDK Platform 37 和 Build Tools 37.0.0。设置 `JAVA_HOME` 和 `ANDROID_HOME`，也可通过 `ANDROID_JAR` 与 `ANDROID_BUILD_TOOLS` 分别指定平台 android.jar 文件与工具目录。

```bat
pnpm --dir frontend install --frozen-lockfile
build-android.bat
```

macOS 和 Linux 请先配置下面的签名环境变量，再运行 `bash build-android.sh`。构建会检查 APK 内的资源路径、ZIP 对齐、签名并生成校验文件。

Windows 首次构建会在当前用户目录的 `.android/okx-trading/` 下创建 `release.p12` 和 `release.dpapi`，密码通过 Windows DPAPI 保护。后续构建复用同一密钥。请妥善备份，迁移到另一台电脑或账户前应先在原账户中安全导出密码，单独复制 DPAPI 文件不能跨用户解密。正式发行或已有签名密钥时，配置 `OKX_ANDROID_KEYSTORE` 和 `OKX_ANDROID_STORE_PASS`，按需指定 `OKX_ANDROID_ALIAS`（默认 `okx`），密钥密码应与库密码一致。覆盖安装需使用同一签名身份。不要提交或公开私钥和密码。

### iPhone 自签安装

`./build-ios.sh iphone` 生成一个适用于常规 iPhone、Pro Max 和 iPhone Duo 的 arm64 真机包。构建会核对主程序和 Info.plist 中的最低系统版本（iOS 15.0）、Duo 所需的 SDK 版本（至少 27.1）和前端入口。1.1.0（2）使用 iOS 27.3 SDK。每台设备仍需运行 Apple 为该机型提供的系统版本。

1. 用 SHA-256 核对 `frontend/ios/App/output/OKX-Trading-1.1.0-iOS-unsigned.ipa` 和同名 `.sha256` 文件。校验针对重签前的文件。
2. 在 Windows 上可使用 [Sideloadly](https://sideloadly.io/) 将 IPA 安装到自己的设备。连接并信任 iPhone，在软件中选择设备、载入 IPA，用自己的 Apple 账户签名并安装。让签名工具同时签名内嵌的 Capacitor 和 Cordova 框架。无需上传 App Store。
3. 若系统要求，在「设置 → 通用 → VPN 与设备管理」中信任自己的开发者身份。iOS 16 及以上如有提示，在「设置 → 隐私与安全性」中启用[开发者模式](https://developer.apple.com/documentation/xcode/enabling-developer-mode-on-a-device)。[免费个人团队](https://developer.apple.com/help/account/basics/about-your-developer-account)的描述文件有效期为 7 天，到期前需重新签名。
4. 在登录页打开「服务地址设置」，输入手机可访问的后端 HTTPS 地址并测试。后端 `CORS_ORIGINS` 要包含 `capacitor://localhost`。手机上的 `localhost` 指向手机本身。Windows 与 Linux 桌面版的内置服务都只监听本机，不能直接用作手机后端。

### iOS 本地构建（macOS）

用 macOS 版 Node.js、pnpm 和完整的 Xcode，在本地磁盘安装依赖。跨系统共享项目时，请在 Mac 上重新安装依赖，避免复用其他平台的 `node_modules`。

```bash
pnpm --dir frontend install --frozen-lockfile
./build-ios.sh all
```

脚本先构建前端再同步 Capacitor，可按目标选择命令。

| 命令 | 产物 |
| --- | --- |
| `./build-ios.sh` | 模拟器应用 `frontend/ios/DerivedData/Build/Products/Debug-iphonesimulator/App.app` |
| `./build-ios.sh device` | 未签名真机包 `frontend/ios/App/output/App-unsigned.ipa` |
| `./build-ios.sh iphone` | 通用 arm64 真机包及 SHA-256，输出到 `frontend/ios/App/output/` |
| `./build-ios.sh duo` | 使用 iOS 27.1 或更高版本 SDK 构建并检查链接版本，生成 `frontend/ios/App/output/App-Duo-unsigned.ipa` |
| `./build-ios.sh all` | 两种产物 |

未签名 IPA 无法直接安装到 iPhone。需要签名时，用 Xcode 打开 `frontend/ios/App/App.xcodeproj`，在 Signing & Capabilities 中设置团队、证书和可用的 Bundle ID，再运行或归档。也可用 `pnpm --dir frontend run cap:ios:open` 打开工程。

- iPhone Duo 使用 iOS 26.5 SDK 构建时运行在系统兼容窗口内。图表、表单和导航按可用空间重新排版。内外屏边到边显示需要用 iOS 27.1 或更高版本的 SDK 重新构建，详见 [Apple 的 iPhone Duo 适配说明](https://developer.apple.com/cn/iphone-duo/prepare/)。

### 手动启动（需要系统 Node + pnpm）

```bash
# 后端（watch 模式）
pnpm --dir backend run start:dev

# 前端（新终端）
pnpm --dir frontend run dev
```

或者用根目录脚本：`pnpm dev:backend` / `pnpm dev:frontend`。

## 数据与接口

### 手机后端的 HTTPS 自动证书

独立 Linux 后端可以用 [Caddy 自动申请和续期公网证书](https://caddyserver.com/docs/automatic-https)，同时为 iPhone 和 Android 提供 HTTPS 和实时推送（WSS）。同一台服务器只需要配置一次。桌面版的本机服务无需执行这些步骤。

1. 把专用域名的 A 记录指向服务器公网 IPv4。有 AAAA 记录时，确保 IPv6 也指向该服务器并可连接。放行公网 TCP 80、443，供 Caddy 验证域名和接收请求。不要对公网开放 3000 和 2019。
2. 在 Ubuntu / Debian 按 [官方安装说明](https://caddyserver.com/docs/install#debian-ubuntu-raspbian) 安装稳定版 Caddy 和 `curl`，使用软件包提供的 `caddy.service`。如果已有 Nginx 等服务占用 80、443，请先规划端口和站点迁移。
3. 在同机启动独立后端，设置 `NODE_ENV=production`、`HOST=127.0.0.1`、`PORT=3000`，按 [后端配置示例](backend/.env.example) 分别设置并保管 `ACCOUNT_ENCRYPTION_KEY` 和 `AUTH_JWT_SECRET`。将 `capacitor://localhost,https://appassets.androidplatform.net` 合并到 `CORS_ORIGINS`，重启后端。

**开放公网前请确认访问范围。** 当前后端允许注册。HTTPS 只保护传输，个人使用时请先限制访问或注册入口。脚本会代理 `/api/v1/*` 和 `/socket.io/*`，保留原有登录和注册行为。

在服务器的仓库根目录运行以下命令。把示例域名改为自己的实际域名，不带协议和路径。

```bash
DOMAIN=api.example.com
bash deploy/https/setup.sh "$DOMAIN" --print  # 预览，不写入文件
sudo bash deploy/https/setup.sh "$DOMAIN"
```

脚本检查本机后端和新配置，在 `/etc/caddy/Caddyfile` 中维护一个 OKX 站点。修改前备份原文件，加载失败时恢复原配置。再次执行会更新同一个站点，换域名会替换原域名。若使用自定义 Caddy 配置，可将预览结果手动合并。

签发完成后，在能访问该域名且装有 Node.js 24 的机器上，从仓库根目录运行 `node deploy/https/check.mjs api.example.com`（替换域名）。它会验证 HTTP 跳转、证书信任和有效期、两个手机端来源的健康检查以及 WSS 握手。通过后在手机「服务地址设置」填写 `https://api.example.com/api/v1`，测试连接并保存。

- **配置加载成功后证书仍未签发**，可用 `sudo journalctl -u caddy -n 100 --no-pager` 查看原因，检查 DNS、云防火墙和服务器端口。Caddy 在后台重试，无需重复安装。
- **续期**由 Caddy 自动管理。保持服务运行、域名解析和端口可达，持久保存 `/var/lib/caddy` 下的证书及私钥，不要提交到仓库。

### 独立后端自动备份与恢复

**先把 `ACCOUNT_ENCRYPTION_KEY` 单独保存在安全位置。丢失原密钥将无法恢复备份。** 备份不会保存这个主密钥、JWT 签名密钥、`.env` 或其他密钥文件。请另行保管生产环境配置。

在 `backend/` 下执行 `pnpm run build`，以 `NODE_ENV=production` 重启独立后端即可启用。没有备份或上次备份已过期时，启动后会补做一次。之后默认每 6 小时备份，保留最近 28 份。失败会记入服务日志，10 分钟后重试。开发环境默认关闭，Windows 和 Linux 内置桌面服务仍按桌面版说明备份。

| 服务环境变量 | 默认值 | 用途 |
|---|---|---|
| `OKX_BACKUP_ENABLED` | 独立生产后端开启 | 设置 `false` 可停用自动任务 |
| `OKX_BACKUP_DIR` | 数据目录下的 `backups/` | 每个实例使用单独的目录，支持指定可写的挂载磁盘 |
| `OKX_BACKUP_INTERVAL_HOURS` | `6` | 间隔小时数，整数 1 至 168 |
| `OKX_BACKUP_KEEP` | `28` | 每个密钥保留 1 至 3650 份，包括手动创建的备份 |

备份进程用 [SQLite 在线快照](https://www.sqlite.org/lang_vacuum.html#vacuuminto) 读取 `app.db`，包含 WAL 中已提交的用户、账本和订单记录。随后逐个收集加密的 `accounts.json`、交易模式与通知 JSON 文件。JSON 和数据库不共享同一个事务。备份先压缩，再用从主密钥派生的独立密钥做 AES-256-GCM 加密。通过试解密和数据库完整性检查后，才发布 `.okxbak` 文件并清理同一密钥下的旧备份。

默认备份与数据库在同一台机器上。请定期把完成的 `.okxbak` 复制到另一台设备或独立存储，并保留相应时期的主密钥。预留快照、压缩和试恢复所需的临时空间。请勿把 `.partial` 文件当成可用备份。

#### 手动备份和恢复演练

在已构建的 `backend/` 目录下，使用与后端相同的服务账户和环境变量。若使用自定义数据目录，在启动后端和运行命令前显式导出相同的 `OKX_DATA_DIR`。以下命令使用 Node.js 24，可从当前目录的 `.env` 补充密钥和备份配置。

```bash
node --env-file-if-exists=.env dist/backup/cli.js create
# 用上一条命令打印的实际文件路径替换示例值
FILE=/path/to/backup.okxbak
node --env-file-if-exists=.env dist/backup/cli.js verify "$FILE"
node --env-file-if-exists=.env dist/backup/cli.js restore "$FILE" /var/lib/okx-restored
```

恢复命令只创建新目录，父目录须可写，不会覆盖现用数据或自动切换服务。正式切换前先暂停交易并停止旧后端，保留旧数据目录。核对备份时间，使用原主密钥，将服务的 `OKX_DATA_DIR` 指向新目录后重启。核对账户、交易模式及交易所的实际订单和持仓后再恢复交易。恢复本地记录不会撤销交易所已执行的操作。

### 服务地址配置（移动端/局域网）

前端不再硬编码 `localhost`：

```bash
# 构建时注入，例如 Android 使用独立 HTTPS 服务
VITE_API_BASE_URL=https://api.example.com/api/v1
```

运行时也可在登录页进入「服务地址设置」：

- 输入服务器地址或完整 `/api/v1` 地址，Android 请使用 HTTPS
- 点击「测试连接」调用 `/health`
- 保存后自动重新加载
- 地址会写入 localStorage，优先于构建时变量

无法连接服务器时统一提示：

```text
无法连接服务器，请检查网络或服务地址
```

Axios、行情 WebSocket、通知 WebSocket 和账户 WebSocket 都使用同一服务地址配置。

### API 超时、重试与缓存

| 请求类型 | 超时 | 重试 | 缓存 |
|---|---|---|---|
| 实盘下单、试算、平仓、撤单和追加保证金 | 75s | 不重试 | 无 |
| 其他交易/账户写操作 | 8s | 不重试 | 无 |
| 实盘持仓、当前委托、订单列表与单笔同步 | 15s | 不重试 | 无 |
| 其他账户/持仓/委托读 | 10s | 1 次 | 3s |
| 单品种行情 | 10s | 1 次 | 1s |
| 全量行情 / 聚合上游 | 30s | 1 次 | 30~60s，stale-while-revalidate |

- GET 重试只针对网络错误、5xx、限流和 5001/5002 上游错误
- 写请求不自动重试，订单重复提交由 `clientOrderId` 幂等保证
- 聚合行情过期时先返回旧数据并后台刷新
- 上游失败时若有缓存则保留旧数据，顶部显示“部分数据可能已过期”
- 账户/持仓写操作会主动失效相关缓存
- 实时 WebSocket 更新也会失效账户/持仓/委托缓存，避免旧缓存覆盖新快照

### 行情数据源

| 交易所 | API | 交易对格式 |
|---|---|---|
| OKX | `https://www.okx.com/api/v5` | `BTC-USDT-SWAP` |
| Binance | `https://fapi.binance.com/fapi/v1` | `BTCUSDT` |
| Coinbase | `https://api.exchange.coinbase.com` | `BTC-USD` |

### 股票代币识别

OKX `/public/instruments?instType=SWAP` 返回的 `instCategory`：

- `1`：加密货币
- `3`：股票代币

后端会将结果统一成：

```json
{
  "symbol": "AAPL-USDT-SWAP",
  "baseCoin": "AAPL",
  "assetClass": "stock"
}
```

### 常用接口

```text
GET /api/v1/market/symbols?exchange=okx
GET /api/v1/market/tickers?exchange=okx
GET /api/v1/market/klines?symbol=AAPL-USDT-SWAP&interval=5m&exchange=okx
GET /api/v1/market/klines?symbol=BTCUSDT&interval=5m&exchange=binance
GET /api/v1/market/klines?symbol=BTC-USD&interval=5m&exchange=coinbase
GET /api/v1/market/depth?symbol=AAPL-USDT-SWAP&exchange=okx
GET /api/v1/market/trades?symbol=AAPL-USDT-SWAP&exchange=okx
```

现货行情与模拟交易接口：

```text
GET /api/v1/spot/markets?exchange=okx
GET /api/v1/spot/tickers?exchange=okx
GET /api/v1/spot/klines?symbol=BTC-USDT&interval=5m&exchange=okx
GET /api/v1/spot/holdings
GET /api/v1/spot/orders?symbol=BTC-USDT
POST /api/v1/spot/orders
```

预测市场接口（独立模块）：

```text
GET /api/v1/prediction/markets?limit=24&sort=volume&keyword=bitcoin
GET /api/v1/prediction/markets/:slug
GET /api/v1/prediction/markets/:slug/history?interval=1w
GET /api/v1/prediction/markets/:slug/orderbook?depth=20
GET /api/v1/prediction/markets/:slug/trades?limit=50
GET /api/v1/prediction/positions
GET /api/v1/prediction/orders?slug=:slug
POST /api/v1/prediction/orders
POST /api/v1/prediction/positions/:id/close
```

接口设计详见 [前后端接口设计.md](前后端接口设计.md)。

## 交易模式状态机

交易模式由服务端按用户持久化到 `backend/data/account-mode-<用户ID>.json`（演示账户沿用 `account-mode.json`），前端刷新、换标签页或重启服务后都以服务端为准。

```text
simulation → live_readonly → live_trading
     ↑             ↓               ↓
     └─────────────┴───────────────┘
```

- `simulation`：模拟盘
- `live_readonly`：实盘只读，必须先绑定并激活 OKX API 账户
- `live_trading`：实盘交易，必须从 `live_readonly` 进入，并校验 API 交易权限与 USDT 可用保证金

接口：

```text
GET /api/v1/account/mode
PUT /api/v1/account/mode { "mode": "simulation" | "live" | "live_readonly" | "live_trading" }
```

`GET` 返回兼容字段 `mode`（`simulation` / `live`）、真实状态 `state`、能力位 `capabilities`、阻塞原因 `blockers` 和最近一次迁移记录。模式错误码：`4301` 模式不支持、`4302` 实盘前置未完成、`4303` 非法迁移、`4304` 缺少 API 账户。

### 能力矩阵

交易权限由服务端模式决定。合约试算、下单、撤单、快捷平仓及追加保证金请求中的 `mode` 若与服务端当前模式不符，服务端会拒绝该操作。

| 能力 | simulation | live_readonly / live_trading |
|---|---|---|
| 行情 / K 线 / 深度 | 允许 | 允许 |
| 合约持仓 / 当前委托 | 模拟 | 读取 OKX |
| 合约下单 / 平仓 / 撤单 / 逐仓追加保证金 | 允许 | `live_readonly` 拒绝；`live_trading` 允许 |
| 现货持仓 / 成交 | 模拟 | 默认隐藏（返回 `4201`） |
| 预测持仓 / 成交 | 模拟 | 默认隐藏（返回 `4201`） |
| 现货买卖 / 预测买卖 | 允许 | 禁止（返回 `4201`） |
| 资金流水 / 收益曲线 | 模拟 | 禁止（返回 `4201`） |

### 交易所 API 密钥安全

- `apiKey` / `apiSecret` / `passphrase` 使用 AES-256-GCM 加密后写入 `backend/data/accounts.json`
- 主密钥来自 `ACCOUNT_ENCRYPTION_KEY`（64 位 hex 或 32 字节 base64）
- 生产环境未设置该环境变量会拒绝启动；开发环境回退到 `backend/data/account-encryption.key`
- 文件里只有密文、`apiKeyMasked`（后 4 位）和不可逆 SHA-256 指纹
- 旧版明文 `accounts.json` 启动时自动加密重写，不保留明文备份
- 绑定 API Key 时调用 OKX 账户配置接口做权限自检；检测到 `withdraw` 权限直接拒绝，不落盘
- OKX 请求日志只记录状态码/业务码/数据条数，不打印完整响应、请求头或密钥
- `GET /exchange-accounts`、绑定和测试响应只返回脱敏字段，不含任何明文密钥

### 认证与用户隔离

- 用户、密码哈希和 refresh token 存在 `backend/data/app.db`（SQLite）
- 密码使用 scrypt + 随机盐哈希
- access token 为 HS256 JWT（15 分钟），refresh token 为不透明随机串（30 天）并持久化
- refresh token 单次使用、轮换；前端 401 后用单飞刷新重试
- 全局 `AuthGuard`：无 token/错误 token 返回 401
- 行情、K 线、预测市场列表等只读行情接口匿名开放；账户、持仓、委托、流水、凭证、模式接口必须登录
- 游客账号：`POST /api/v1/auth/guest`，拥有独立的模拟账户和订单/持仓/流水
- 游客账号 7 天后自动清理（启动时 + 每小时扫描，同时删除模拟账户/模式文件）
- 模拟账户、交易模式、API 账户均按 `userId` 隔离；跨用户按资源 ID 操作返回 403

### 跨域与来源校验

- `CORS_ORIGINS`（逗号分隔）是唯一白名单来源；未配置时只有非生产环境放行本地前端（`http://localhost:5173` / `http://127.0.0.1:5173`，以及 4173 预览端口），生产环境默认不放行任何跨域来源
- 未命中白名单的请求直接返回 `403`（`code=4030`），而不是只让浏览器忽略响应头——避免跨站请求「读不到响应但副作用已经发生」
- 无 `Origin` 的请求（curl、服务端调用、同源）始终放行；不再使用 `Access-Control-Allow-Origin: *`
- 桌面端的后端只监听 `127.0.0.1`。Windows 的 HTTP 跨域来源限定为 `https://okx.localhost`，Linux 限定为 `okx://localhost`。
- 响应不带 cookie 凭据（`credentials: false`）：接口认证依赖 `Authorization` 头，token 不会被浏览器自动携带
- 注销会自增 `token_version` 并撤销全部 refresh token，已签发 access token 立即失效
- 登录限流：同 IP + 邮箱 10 分钟内失败 5 次，锁定 15 分钟（返回 429）
- 邮箱验证：`POST /auth/register` 发验证 token；`POST /auth/verify-email`
- 找回密码：`POST /auth/forgot-password`、`POST /auth/reset-password`；重置后旧 token 全部失效
- 2FA：`POST /auth/2fa/setup|enable|disable`，登录返回 challenge，`POST /auth/2fa/verify` 换取 token
- WebSocket `/market` 私有频道需要在 handshake `auth.token` 携带 access token；公共行情不需要

邮件默认使用控制台日志占位，生产环境需接入 SMTP/SES。开发环境注册/找回密码响应会带 `devVerificationToken` / `devResetToken`，生产环境不返回。设置 `AUTH_REQUIRE_EMAIL_VERIFICATION=true` 可强制邮箱验证后才能登录。

账号初始化：

- 服务端默认不创建任何内置账号，登录页也不会自动登录；未登录访问任意页面会跳转 `/login`，登录后回到原页面。登录页提供注册入口（`/auth/register`），也可以使用游客登录。
- 本地演示需要 `demo` 账号时显式开启：`OKX_SEED_DEMO_ACCOUNTS=true`，可选 `OKX_DEMO_EMAIL` / `OKX_DEMO_PASSWORD`（默认 `demo@test.com` / `demo`），仅建议本地使用。
- 超级账号通过 `OKX_SUPER_EMAIL` / `OKX_SUPER_PASSWORD`（至少 12 位）创建或提升，仓库里不保存任何超管密码。
- 升级旧数据库：以 `NODE_ENV=production` 启动时，仍在使用公开默认密码的内置 `demo@test.com` / `super@test.com` 会被禁用登录、取消超级权限并撤销 refresh token。
- 游客账号通过登录页「游客登录」创建，7 天有效期，与正式账号隔离。

超级账号在实盘模式下可在设置中开启「超级权限 · 实盘模拟数据」，以只读方式查看模拟预测和现货持仓；普通账号即使伪造请求头，服务端也会拒绝。

### 账户实时推送

`/account` WebSocket 命名空间按 `user:<userId>` 房间隔离，连接时在 handshake `auth.token` 携带 access token：

| 事件 | 内容 |
|---|---|
| `order:update` | 当前委托 + 最近历史委托 |
| `position:update` | 全部模拟持仓快照 |
| `position:closed` | 平仓原因：manual / tp / sl / liquidation |
| `asset:update` | 最新账户权益快照 |
| `risk:warning` | 风险跨档通知 |
| `notification` | 通用站内通知 |

所有事件由 `SimulationState` 在领域变更后发布，网关只负责广播。连接断开时前端切换为 5 秒轮询并显示「实时连接已断开」；重连成功后自动拉取资产、持仓、委托全量快照对账。

### 强平预警与通知中心

- 后台撮合每 3 秒检查一次持仓强平距离
- 风险跨档时生成站内通知；同一仓位同一档位只提醒一次，风险改善后再次恶化会重新提醒
- 强平、止盈触发、止损触发分别生成不可自动消失的事件通知
- 通知通过 `/notifications` WebSocket 实时推送，同时保留 10 秒轮询兜底
- 顶部铃铛显示未读红点，通知中心保留最近 200 条历史
- `GET /api/v1/notifications`、`POST /api/v1/notifications/:id/read`、`POST /api/v1/notifications/read-all`

通知存储按 `userId` 隔离，游客过期清理时同步删除。

### 实盘下单与幂等

`live_trading` 状态下支持 OKX USDT 永续市价/限价开平仓：

- 开仓前调用 OKX `POST /api/v5/account/set-leverage` 同步所选杠杆和保证金模式
- 下单 `tdMode` 使用所选 `cross` / `isolated`，不再硬编码逐仓
- 平仓使用 OKX 持仓返回的 `mgnMode`，避免与账户实际模式不一致
- 杠杆设置失败时直接拒绝下单，不按错误的本地保证金估算继续提交
- 前端为每个订单生成 `clientOrderId`，网络异常重试时复用
- 服务端将 `clientOrderId` 映射持久化到 `backend/data/app.db` 的 `live_orders` 表（与模拟账本同一 SQLite，WAL），主键 `(user_id, client_order_id)`；旧的 `data/live-orders.json` 会在首次启动时导入并归档为 `.migrated-<timestamp>`
- 发单前服务端以用户和 `clientOrderId` 为唯一键登记订单，只有登记成功的请求可设置杠杆和发单。重复请求返回已有状态，参数或绑定账户不同则返回 `4111`。
- 超时、回执丢失或编号冲突时，服务端只向 OKX 查单。尚未确认时保留 `submitting` 或 `unknown`，返回 `4113`。请在持仓页同步原订单，避免换编号重发。明确拒单返回 `4112`。
- 撤单受理后显示 `cancel_pending`。查询确认撤销或成交后，平台状态分别更新为 `cancelled` 或 `filled`。参见 [OKX 下单和撤单接口](https://www.okx.com/docs-v5/en/#order-book-trading-trade-post-place-order)。
- `GET /api/v1/orders/live` 按当前用户和激活账户展示全部未结束订单和最近 1000 条已结束订单。旧版未记录绑定账户的订单按用户显示。数据库保留更早的映射以防重复提交，需按实际用量安排备份和容量管理。
- `GET /api/v1/orders/live/:clientOrderId` 查询 OKX 并回填交易所订单号、平台状态和交易所状态。未能查到结果时保留原记录。
- 快捷平仓调用 `POST /api/v1/positions/:id/close`，需传 `mode: "live"`、`symbol`、`side`、`qty` 和 `clientOrderId`。使用持仓列表最新返回的 ID。服务端核对仓位后提交市价平仓，净持仓使用 `reduceOnly`。
- 逐仓追加调用 `POST /api/v1/positions/:id/margin`，需传 `mode: "live"` 和正数 `amount`（USDT）。该操作没有客户订单号，如遇超时请先在 OKX 核对金额。参见 [OKX 追加保证金接口](https://www.okx.com/docs-v5/en/#trading-account-rest-api-increase-decrease-margin)。

实盘暂不支持附带或修改止盈止损，也不支持实盘现货。`live_readonly` 下前后端均禁止交易写入。

### 模拟账本持久化

模拟账本已从单文件迁移到 SQLite（`backend/data/app.db`，WAL 模式）：

- `sim_accounts`：用户账户快照和下一 ID 序列
- `sim_positions` / `sim_orders`
- `sim_ledger`：资金流水
- `sim_spot_holdings` / `sim_spot_orders`
- `sim_prediction_positions` / `sim_prediction_orders`
- `sim_equity_history`

每个用户使用独立的 `user_id` 行，启动时加载全部已有模拟账户。旧 `simulation*.json` 会在首次加载时迁移到 SQLite，并归档为 `.migrated-<timestamp>`。

也可显式执行：

```bash
pnpm --dir backend run migrate:simulation
```

账本以流水为准：`GET /api/v1/account/ledger-reconcile` 返回 `ledgerSum`、`walletBalance` 和 `diff`，用于重算校验；`POST /api/v1/account/ledger-rebuild` 可按流水重建钱包余额。

### 资金费

- 按 UTC 每 8 小时结算一次，费率来自 OKX `/public/funding-rate`
- 费率快照保存在 `sim_funding_rates`
- 结算记录保存在 `sim_funding_settlements`，按 `(user, position, funding_time)` 幂等
- 正费率：多单支付、空单收取；负费率方向相反
- 计算基数：持仓数量 × 结算时标记价格
- 生成 `funding_fee` 流水，持仓页显示累计资金费
- 结算在撮合前执行；进程停机后下一次 tick 会按 8 小时边界补算遗漏周期
- 持仓记录 `last_funding_at` 持久化，避免重复结算

### 风控审计

- 强平、止盈、止损统一记录到 `risk_events`
- 记录字段：用户、持仓、委托、品种、方向、触发类型、触发价、执行价、触发时保证金率、数量、已实现盈亏、关联流水 ID、时间
- `order_id` 唯一，重复 tick/重启不会重复留痕
- 风控动作的已实现盈亏与 `ledger_id` 对应流水可交叉核对
- 用户通过 `GET /api/v1/risk/events` 和持仓页「风控记录」查看
- 通知中心附带触发价、保证金率和执行价
- 超级管理员可通过 `GET /api/v1/risk/stats` 查看强平率等统计，通过 `/risk/events/all` 查看全部事件

### 金额精度

- 账务金额统一使用 `1e-8` 最小单位
- 内部计算和 API 仍使用 number，持久化通过 BigInt 最小单位转换
- 钱包余额由流水金额的 BigInt 汇总反写，浮点尾差不会进入下一笔交易
- SQLite `sim_*` 表的金额列存整数最小单位，`sim_meta.money_units=1` 标记已完成迁移
- 旧库启动时自动执行一次十进制金额到最小单位的转换
- `prisma/schema.prisma`（仅文档镜像）中 `Simulation*` 金额字段标注为 `BigInt`
- 自动化测试增加连续 200 笔现货交易后的流水重算断言

### 品种元数据与下单校验

`/market/symbols` 现在返回完整品种元数据：

- `minQty`：按基础币换算后的最小下单量
- `minNotional`：最小名义价值
- `pricePrecision` / `qtyPrecision`
- `maxLeverage` / `leverageTiers`
- `maintenanceMarginRate`
- `tradable` / `tradableModes` / `status`

下单与试算的后端校验顺序：

```text
4107 品种不存在或不可交易
4301 当前模式不允许
4103 数量精度/最小下单量
4109 限价价格精度/价格无效
4108 最小名义价值
4102 最大杠杆
4101 保证金不足
```

前端会按 `qtyPrecision` / `pricePrecision` 限制输入并在失焦时取整，低于 `minQty` / `minNotional` 时直接红字提示、不发请求；提供「最大可开」按钮。股票代币显示交易时段提示。

### 错误码与响应约定

错误码按域划分，全局唯一：

| 区间 | 用途 |
|---|---|
| `4xxx` | 通用错误、确认类、鉴权 |
| `41xx` | 交易、下单、实盘订单 |
| `42xx` | 风控、能力矩阵、实盘数据权限 |
| `43xx` | 模式与权限 |
| `5xxx` | 服务端内部错误、上游行情/交易所 |

所有异常走同一个全局出口 `ApiExceptionFilter`：

| 异常 | 响应 |
|---|---|
| 业务异常（`BusinessError` 子类：模拟盘 / 能力矩阵 / 实盘下单） | HTTP 200 + 对应业务码，`data` 里带补充字段（如 `capability`、`clientOrderId`） |
| `HttpException`（守卫、404、限流） | 保留原 HTTP 状态码 + 映射后的业务码，额外带 `statusCode` |
| 未知异常 | HTTP 500 + `5000`（`INTERNAL_ERROR`），服务端记录堆栈 |

新增业务异常只要继承 `BusinessError`，不需要再注册过滤器。

失败响应统一为：

```json
{
  "code": 4103,
  "message": "数量低于最小下单量 10 DOGE",
  "reason": "invalid_quantity",
  "suggestedAction": "按最小下单量和数量精度调整",
  "data": null,
  "requestId": "req_...",
  "ts": 1794753900702
}
```

前端 `ApiError` 暴露 `code`、`reason`、`suggestedAction` 和 `data`，业务层可以按 `code` 分支，不需要解析文案。

### 下单确认与风险色阶

以下任一条件触发二次确认：

- `live_trading` 真实资金下单
- 市价单
- 名义价值 > 可用余额 × 20%
- 杠杆 ≥ 20x
- 预估强平价距当前价 < 5%
- 平仓操作

确认弹窗展示方向、品种、类型、数量、杠杆、名义价值、保证金、Maker/Taker 预估手续费、预估强平价与距离、最大可开和预估最大亏损。取消确认不会调用下单接口。

强平距离统一色阶：

```text
> 30%      安全
15% ~ 30%  关注
5% ~ 15%   警告
< 5%       危险
```

持仓列表和确认弹窗共用 [risk.ts](frontend/src/utils/risk.ts)。Maker 手续费当前按 OKX 永续 0.02% 估算，Taker 使用服务端试算结果。

## 模拟盘规则

| 项目 | 规则 |
|---|---|
| 初始资金 | 8,000 USDT |
| 保证金模式 | 逐仓/全仓、单向持仓 |
| 杠杆 | 1–50x |
| Taker 手续费 | 0.05% × 名义价值 |
| Maker 手续费 | 0.02% × 名义价值 |
| 维持保证金率 | 0.5% × 标记价值 |
| 市价成交 | 买一/卖一 + 0.02% 滑点 |
| 限价单 | 冻结保证金，后台每 3 秒撮合，可撤单 |
| 止盈止损 | 后台按标记价触发市价平仓 |
| 强平 | 逐仓按单仓 `margin + uPnL <= 维持保证金`；全仓按账户总权益 <= 总维持保证金 |
| 危险杠杆 | 仅模拟盘可开启 100x / 500x / 1000x / 2000x，下单前弹出强平风险提示 |

- 逐仓仓位支持追加保证金，追加后保证金增加、强平价改善
- 全仓仓位使用账户可用余额作为共享保证金，不支持单仓追加
- 可用余额 = 钱包余额 − 持仓保证金 − 挂单冻结
- 权益恒等式：`equity = walletBalance + contractPnl + spotValue + predictionValue`
- 总浮动盈亏：`totalUnrealizedPnl = contractPnl + spotUnrealizedPnl + predictionUnrealizedPnl`
- 已实现盈亏：`realizedPnl = contractRealizedPnl + spotRealizedPnl + predictionRealizedPnl`
- `spotCost` / `predictionCost` 是成本基数，用于资产页对账明细
- 同一币种在不同交易所是独立持仓，例如 `BTC-USDT-SWAP` 与 `BTC-USD` 不互相覆盖

## 测试与构建

里程碑验收请同时执行 [DOCS-CHECKLIST.md](DOCS-CHECKLIST.md) 中的一致性检查。

```bash
# 模拟盘账务自测（37 项，含预测盘、现货交易和权益恒等式）
pnpm --dir backend run test:simulation
pnpm --dir backend run docs:check

# 实盘交易逻辑离线回归，使用模拟 OKX 接口与隔离的 SQLite 数据库
pnpm --dir backend run test:live

# 交易所 WebSocket 地址回归测试（离线）
pnpm --dir backend run test:ws

# 编译后端，在临时目录中测试自动备份、校验和恢复
pnpm --dir backend run test:backup

# 后端类型检查 + 构建
pnpm --dir backend exec tsc --noEmit
pnpm --dir backend run build

# 前端类型检查 + 构建
pnpm --dir frontend exec vue-tsc --noEmit
pnpm --dir frontend run build
```

## 当前限制

- 已支持 JWT 登录和按用户隔离。订单状态依赖 REST 查询，尚未实现交易所私有订单推送与断线后的自动对账。
- 运行时使用 SQLite（`node:sqlite`）；`prisma/schema.prisma` 只是结构参考，不参与构建与运行
- 实盘 API 已接入查询、下单、撤单和订单同步，实际能力取决于账户权限
- 股票代币只有 OKX 提供；Binance/Coinbase 当前没有
- 预测市场支持模拟买卖，但不接入真实下单（需要钱包与 CLOB 签名）
- Coinbase 没有批量 ticker 接口，先接入 8 个主流 USD 对，避免全量请求被限流
- 按品种动态杠杆、后台管理系统尚未实现；资金费已支持 OKX 永续

## 后续路线

1. 增加真实盘更完整的订单回报补偿和断线恢复
2. 完善按品种动态杠杆、管理后台和运营指标
3. 优化移动端导航、桌面打包和 CI

## 文档

- [真实与模拟期货交易平台完整方案](真实与模拟期货交易平台完整方案.md)
- [前后端接口设计](前后端接口设计.md)
- [数据库表结构设计](数据库表结构设计.md)
- [前端页面字段清单](前端页面字段清单.md)
- [后端模块拆分与开发顺序](后端模块拆分与开发顺序.md)

## License

MIT
