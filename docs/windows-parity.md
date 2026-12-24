# Windows v1.1.1 多端移植对照表

旧版基准固定为 [v1.1.1 · 4c1b9ae](https://github.com/450326/okx/tree/v1.1.1)。旧版的维护分支为 [Kaser1](https://github.com/450326/okx/tree/Kaser1)，新版 Rust 与 Slint 的目标分支为 [main](https://github.com/450326/okx/tree/main)。

目标是将原 Windows 端的全部用户功能移植到 Windows、Linux、Android 和 iOS。Duo 要分别验证外屏、内屏以及开合切换。下表中的“已有”只说明共享代码存在。每端还需验证设备上的实际操作。平台没有对应系统控件时，保留工作流程和操作结果，记录替代入口。未实现、未验证或依赖服务的项目均须保留在清单内。

## 按页面核对

| 旧版路由 | 新版已有入口和行为 | 仍需补齐或验收 |
| --- | --- | --- |
| `login` | 本地模拟无需登录。设置中可登录已有服务器模拟账户并输入两步验证码 | 注册、邮箱验证、游客会话、找回及重置密码、会话刷新与退出、过期回跳、异常和锁定提示 |
| `server-settings` | 设置中可保存 HTTPS 服务地址，连接时核对账户类型 | 独立测试连接、默认地址恢复、故障重试、地址切换及缓存隔离 |
| `home` | 行情页提供权益卡片、搜索和交易入口 | 自选概览、热门币种与股票榜、当日区间、收益率、最近持仓和订单、首页平仓 |
| `markets` | OKX 永续支持全部、主流、加密、股票。搜索和自选可组合，支持成交额、涨跌、最新价、成交量、量价积双向排序。其他非预测行情源有全部与主流 | 跨市场切换、长名称和行情断流的逐端验收。缺少类别的合约保留在全部列表。量价积沿用旧版最新价乘以成交量的口径 |
| `trade` | K 线分时、均线、缩放、拖动、盘口、市价和限价、逐仓和全仓、开仓止盈止损、高倍模拟 | 逐笔成交、异常筛选、图表点价、成交标记、持仓线、指标参数及保存、EMA、BOLL、VWAP、SAR、Supertrend、精度和最小下单量、25/50/75/100% 快捷数量、预估费用及强平距离 |
| `spot` | 本机 OKX 和 Coinbase 现货行情、全额买入、持仓部分或全部卖出 | 独立买卖面板、现货持仓成本和盈亏汇总、按交易对查询订单、服务器现货账户与权限 |
| `prediction` | 预测市场列表、搜索、按结果选择、模拟买入和持仓退出 | 分类与排序、翻页、到期和更新时间、市场不可用时重试、持仓汇总、服务端持仓和结算行为 |
| `prediction-detail` | 结果价格、历史图、盘口和本地成交记录 | 事件详情、来源、关联市场、成交带、买卖切换和最大数量、逐市场持仓订单、概率区间图 |
| `positions` | 持仓、挂单、撤单、部分平仓、逐仓追加保证金、模拟止盈止损与强平 | 分市场汇总、ROE、持仓后编辑止盈止损、风险事件列表、交易所订单回报核对入口 |
| `orders-history` | 持仓页提供历史记录，联网账户可查合约订单 | 合约与现货历史分栏、币种与状态筛选、委托和成交明细。模拟流水不能代替完整订单历史 |
| `assets` | 本地和服务器模拟账户权益、可用、浮盈、1/7/30/90 天与 1 年权益曲线、区间收益。本地记录跟随账本快照 | 服务器资金流水、期初与期末分项、多币种折算、服务器账户 API 绑定、测试和删除。服务器曲线仍需联调 |
| `settings` | 中英日韩语言记忆、深浅主题、切换本机和服务器模拟、OKX 直连、备份和恢复、重置本地模拟 | 两步验证的设置与停用、模拟叠加、服务器模式和权限矩阵、服务器重置、交易所账户管理、登出清理 |

## 跨页面行为

| 能力 | 需要验证的行为 |
| --- | --- |
| 交易权限 | 覆盖公共行情、本机模拟、服务器模拟、OKX 模拟、只读和实盘。校验数量单位、账户切换、回报未知与重复下单保护。只读入口不得发送写操作。禁止将高倍模拟参数发送到交易所 |
| 高倍风险 | 本机及支持的服务器模拟须先开启高倍，100、500、1000、2000 倍每笔开仓都要两次确认。检查防连点、任一步取消、超时、切换交易对与切换账户 |
| 全局显示 | 语言、主题、自选和筛选设置重启后保留。补齐 USDT、USD、CNY 显示、汇率状态、通知未读数、单条和全部已读、全局错误、断线重连和过期提示 |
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
| Windows | x64，普通窗口和宽屏 | 共享代码 17 项离线测试通过。控件与曲线使用固定数据，未连接私人账户 |
| Linux | x64 与 ARM64，主要桌面环境 | Alpha 2 在 Ubuntu x64 验证过启动。新版需补实际发行包和 ARM64 验证 |
| Android | arm64-v8a、armeabi-v7a，手机和平板 | Alpha 2 两个架构均构建过，新功能待实机验收 |
| iOS | 常规屏、Pro Max、Duo 内外屏与开合 | Alpha 2 已验证 Pro Max 和 Duo 活动屏启动。新功能与真机开合待验收 |

[Alpha 2 构建记录](https://github.com/450326/okx/actions/runs/51396277781)只对应当次提交。后续将每个平台的提交号、设备、操作步骤、预期、实际结果和测试证据随功能更新。未完成全部验收前不标记为全量移植完成。
