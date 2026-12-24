# Windows v1.1.1 多端移植对照表

旧版基准固定为 [v1.1.1 · 4c1b9ae](https://github.com/450326/okx/tree/v1.1.1)。旧版的维护分支为 [Kaser1](https://github.com/450326/okx/tree/Kaser1)，新版 Rust 与 Slint 的目标分支为 [main](https://github.com/450326/okx/tree/main)。

目标是将原 Windows 端的全部用户功能移植到 Windows、Linux、Android 和 iOS。Duo 要分别验证外屏、内屏以及开合切换。下表中的“已有”只说明共享代码存在。每端还需验证设备上的实际操作。平台没有对应系统控件时，保留工作流程和操作结果，记录替代入口。未实现、未验证或依赖服务的项目均须保留在清单内。

## Alpha 5 新增功能

[AI 分析与交易授权使用说明](../README.md#ai-行情分析与自动交易)。这项新增功能独立于原 Windows 版的移植清单。Windows、Linux、iOS 和 Android 使用同一调用层和界面，Duo 展开后在分析页左侧显示行情图表。

- 已有本机模拟及 OKX 直连的独立入口、九家云模型协议、本机模型、订单分享开关、日志、暂停与撤销。服务器模拟仍需原项目后端。每份七天授权限制到对应账户、交易品种、周期、配置、指令和用户设置的交易参数。
- 在 Windows 上用临时账本和本机 HTTP 服务验证请求、流式输出、授权与拒绝路径、模拟成交和止盈。没有向模型提供实际交易数据。尚需逐家供应商密钥验证、服务器模拟与 OKX 模拟盘联调、真机键盘和前后台验收。实盘未试单。主要操作文案有四种语言，动态风控与错误提示仍以中文为主。

## 按页面核对

| 旧版路由 | 新版已有入口和行为 | 仍需补齐或验收 |
| --- | --- | --- |
| `login` | 本地模拟免登录。服务器支持注册、邮件令牌验证、游客、密码找回与重置、登录及两步验证。会话内提前刷新，失效后返回设置页，退出前提示会注销所有设备 | 真实邮箱送达、各语言错误提示、锁定与多设备注销联调。应用重启后需重新登录 |
| `server-settings` | 设置中可测试 HTTPS 健康检查、清空地址并恢复无默认服务器的状态。服务器模拟与 OKX 直连凭据分离，切换时清理账户和曲线 | 多地址切换、证书故障、慢网与断网重试实测 |
| `home` | 行情页提供权益卡片、搜索和交易入口 | 自选概览、热门币种与股票榜、当日区间、收益率、最近持仓和订单、首页平仓 |
| `markets` | OKX 永续支持全部、主流、加密、股票。搜索和自选可组合，支持成交额、涨跌、最新价、成交量、量价积双向排序。其他非预测行情源有全部与主流 | 跨市场切换、长名称和行情断流的逐端验收。缺少类别的合约保留在全部列表。量价积沿用旧版最新价乘以成交量的口径 |
| `trade` | K 线分时、缩放拖动、点价填限价、盘口、MA、EMA、BOLL、VWAP、SAR、Supertrend、成交量开关与周期倍数保存。市价与限价、逐仓与全仓、模拟快捷数量、手续费估算、开仓止盈止损、高倍模拟 | 逐笔成交、异常筛选、成交标记、持仓线、指标配色、秒级周期、交易所精度和最小下单量、强平距离。直连不使用模拟盘快捷数量 |
| `spot` | 本机 OKX 和 Coinbase 现货行情、全额买入、持仓部分或全部卖出 | 独立买卖面板、现货持仓成本和盈亏汇总、按交易对查询订单、服务器现货账户与权限 |
| `prediction` | 预测市场列表、搜索、按结果选择、模拟买入和持仓退出 | 分类与排序、翻页、到期和更新时间、市场不可用时重试、持仓汇总、服务端持仓和结算行为 |
| `prediction-detail` | 结果价格、历史图、盘口和本地成交记录 | 事件详情、来源、关联市场、成交带、买卖切换和最大数量、逐市场持仓订单、概率区间图 |
| `positions` | 持仓、挂单、撤单、部分平仓、逐仓追加保证金、模拟止盈止损与强平。点模拟合约持仓可修改或移除止盈止损，设置中查看服务器风险事件 | 分市场汇总、ROE、交易所订单回报核对入口。直连人工单仍在交易所配置止盈止损，需核对服务器仓位更新和权限异常 |
| `orders-history` | 持仓页的持仓、挂单和历史记录可按交易对、编号或原始状态文本搜索，联网账户可查合约订单 | 合约与现货历史分栏、按状态枚举筛选、完整翻页、委托和成交明细。模拟流水不能代替完整订单历史 |
| `assets` | 本地和服务器模拟账户权益、可用、浮盈、1/7/30/90 天与 1 年权益曲线、区间收益。支持 USDT、USD、CNY 权益卡片折算及缓存标记，设置中有服务器资金流水 | 期初与期末分项、其他页面的币种折算、服务器账户 API 绑定、测试和删除。服务器曲线及流水待联调 |
| `settings` | 中英日韩、主题、显示币种、本机与服务器模拟切换、OKX 直连、备份恢复、重置本机或服务器模拟、账户资料、两步验证设置及停用、通知及未读数、单条或全部已读 | 模拟叠加、服务器模式和权限矩阵、交易所账户管理、实时通知推送，账户安全与危险操作真机复测 |

## 跨页面行为

| 能力 | 需要验证的行为 |
| --- | --- |
| 交易权限 | 覆盖公共行情、本机模拟、服务器模拟、OKX 模拟、只读和实盘。校验数量单位、账户切换、回报未知与重复下单保护。只读入口不得发送写操作。禁止将高倍模拟参数发送到交易所 |
| 高倍风险 | 本机及支持的服务器模拟须先开启高倍，100、500、1000、2000 倍每笔开仓都要两次确认。检查防连点、任一步取消、超时、切换交易对与切换账户 |
| 全局显示 | 语言、主题、自选和筛选设置重启后保留。检查权益卡片的币种、汇率状态和通知已读状态，补齐全局错误和断线重连。模拟委托、手续费和账本保持 USDT 单位 |
| 桌面集成 | 对照旧版托盘的显示主窗口、重启后端、查看后端日志、退出，还有服务启动、暂停和状态。手机需提供等效连接诊断、会话控制、日志查看和前后台恢复，不能承诺后台持续撮合 |
| 数据与设备 | 验证旧账本升级、快照还原、会话隔离和本地数据保留。检查中文字体、键盘开关、窄屏滚动、横竖屏、分屏、Duo 开合、后台恢复以及离线重试 |

## 旧版接口清单

每组来自旧版 [services.ts](../frontend/src/api/services.ts)。接口列入清单只代表已纳入移植范围。原生直连和本地实现可以替代旧接口，但必须核对同一业务行为和权限边界。

| 模块 | 需要对照的调用 |
| --- | --- |
| `authApi` | login verifyTwoFactor register verifyEmail forgotPassword resetPassword setupTotp enableTotp disableTotp me guest refresh logout |
| `accountApi` | getMode updateMode getAssets getEquityHistory getLedger resetSimulation |
| `marketApi` | getSymbols getTickers getDepth getKlines getTrades |
| `predictionApi` | getMarkets getMarket getHistory getOrderBook getTrades getPositions getOrders placeOrder closePosition |
| `spotApi` | getMarkets getTickers getKlines getHoldings getOrders placeOrder |
| `positionApi` | getPositions closePosition updateRisk addMargin |
| `notificationApi` | list markRead markAllRead unreadCount |
| `orderApi` | preview create getOpen getHistory getLiveOrders syncLiveOrder cancel |
| `exchangeApi` | getAccounts createAccount testAccount deleteAccount |
| `riskApi` | events |

## 验收和证据

从仓库根目录运行 `node scripts/check-windows-parity.mjs`，检查路由和接口清单是否遗漏、重复或拼写不一致。脚本检查清单覆盖，不判定业务完成。进入 `native` 运行 `cargo test --locked --lib --test core` 验证模拟账本和界面交互。涉及网络账户的验证须在有授权的测试环境中进行。

| 平台 | 验收范围 | 当前证据与待办 |
| --- | --- | --- |
| Windows | x64，普通窗口和宽屏 | Alpha 4 的 22 项离线测试通过。便携包在独立数据目录启动并创建 SQLite 账本。未连接私人账户 |
| Linux | x64 与 ARM64，主要桌面环境 | Alpha 4 在 Ubuntu 24.04 x64 完成原生测试、Xvfb 启动与账本创建检查。原生 ARM64 待构建验证 |
| Android | arm64-v8a、armeabi-v7a，手机和平板 | Alpha 4 两种 APK 均通过签名和对齐检查，Android 8.0 起。不同厂商的键盘、前后台恢复和升级安装待实机验收 |
| iOS | 常规屏、Pro Max、Duo 内外屏与开合 | Alpha 4 在 Pro Max 和 Duo 模拟器启动。Duo 两轮开合共七个检查点，外屏单栏、内屏双栏，搜索和未提交委托可保留。真机开合仍待验收 |

[Alpha 3 构建记录](https://github.com/450326/okx/actions/runs/51483020660)和 [Alpha 4 构建记录](https://github.com/450326/okx/actions/runs/51517721391)分别对应各自的提交。后续将每个平台的提交号、设备、操作步骤、预期、实际结果和测试证据随功能更新。未完成全部验收前不标记为全量移植完成。

原生构建对应提交 edcae67，后续仅更新说明。Windows x64 便携 ZIP、Linux x64 压缩包、两个 Android APK 及 iOS 未签名 IPA 均已核对 SHA-256 和目标架构。后端通过 37 项账务自测、3 组模拟邮件测试。另在临时数据库核对了游客、两步验证、通知隔离及全端注销。没有验证真实邮件服务和真实交易账户。原有桌面版的 [Windows 构建](https://github.com/450326/okx/actions/runs/51517721447) 和 [Linux 安装检查](https://github.com/450326/okx/actions/runs/51517721485)也通过了，运行结果与新版原生包分开记录。

## iPhone Duo 开合验收

[原生工作流的 Duo 验证](https://github.com/450326/okx/actions/runs/51526436692)在同一台模拟器上只启动一次应用。先在行情页搜索 BTC，再进入本地模拟交易页，填入限价 12345、数量 0.125，不提交订单。每次切换都采集活动屏截图、设备姿态和新的 Slint 界面状态。正常运行及真机 IPA 中不启用采样。

| 步骤 | 姿态 | 应用窗口（逻辑点） | 检查内容 |
| --- | --- | --- | --- |
| 01、02、03 | 合上 → 展平 → 合上 | 466 × 678 → 951 × 669 → 466 × 678 | 行情搜索词保持 BTC，单栏列表展开为列表和图表双栏，合回后恢复单栏 |
| 04、05 | 合上 → 展平 | 466 × 678 → 951 × 669 | 交易页从上下滚动变为左侧图表、右侧委托。核对限价和数量 |
| 06、07 | 半开 → 合上 | 951 × 669 → 466 × 678 | 半开时保持内屏，合上后回到外屏，页面和两项输入不丢失 |

在构建记录的 Artifacts 中下载 Native-iPhone-preview-xcode-27。Duo-01 到 Duo-07 的 PNG 和同名 JSON 一一对应。窗口按设备缩放换算为像素后，应覆盖对应的活动屏。进程号必须相同，采样序号必须递增。黑屏、截到非活动屏、重启、输入被清空或屏幕没有真正切换都会导致失败。记录只证明模拟器上的结果。

在装有匹配 iOS 模拟器的 Mac 上，使用工作流固定的 [hinge CLI v0.4.1](https://github.com/artemnovichkov/hinge/tree/ca8e26191a085807999f11224f4a858e8791bcac) 并运行 bash native/ios/smoke.sh 可复测。仅回放已有记录时，在仓库根目录执行 python3 native/ios/verify-duo.py 截图目录 进程号。进程号取自首个 JSON 的 ui.pid。原始截图的非黑屏检查由工作流中的 verify-preview.swift 在采集时执行。

## Alpha 4 复测步骤

1. 在临时目录中使用测试后端。进入设置，测试服务地址，尝试注册、邮箱验证、游客、找回密码和重置。验证、重置邮件的实际送达需要配置 SMTP。进入 backend 目录运行 pnpm run build 和 node --test scripts/auth-mail-selftest.cjs，可在模拟邮件环境复现三组测试。
2. 登录服务器模拟账户，在账户安全中设置两步验证，再切换面板。确认配置密钥被清除，晚到的响应不会重新显示。检查通知未读数、标为已读和全部已读。取消退出应保持登录，确认退出会使这个账户的所有设备下线。
3. 在交易页打开指标、切换周期和倍数，再重启检查记忆。拖动图表应只平移，轻点价格区应填入限价。模拟仓位的止盈止损可编辑、清除，方向不合法时必须保留原值。检查 25%、50%、75%、100% 数量不会绕过高倍警告。
4. 切换权益显示币种，核对订单输入和账本保持 USDT。首次离线无汇率应显示 USDT，有缓存时标明缓存及时间。搜索持仓和挂单，切换账户后清除检索词。
