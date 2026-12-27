# OKX AI Agent 链上交易

从 2.3.0 开始，Windows、Linux、Android 和 iOS 共用 Solana 主网兑换流程。需要升级客户端。此功能独立于交易所现货、永续、模拟账户、AI 自动下单和远程控制。手机可独立使用，电脑无需开机，也不用自建服务。

## 查行情和试算

1. 在「行情」或「交易」顶部选择「链上」。小屏点币种进入详情，桌面与 Duo 宽屏在左侧选币、右侧兑换。
2. 「全部」合并 Jupiter 热门代币、已收录的 xStocks 和 DEX Screener 推广代币。TradFi 按发行方地址识别 xStocks。Boost 为付费推广。价格和市值以美元显示，涨跌按近 24 小时计算。点「刷新」重新取数。
3. 可搜索符号、名称或完整的 Solana Mint 地址。先核对全地址，点「浏览器」查看 Solana Explorer。名称、图片和涨幅都不能证明资产身份。无法加载的图标用字母替代。
4. 买入填写支付的 USDC 数量，卖出填写持有的代币数量。未连接钱包时可试算。试算只表示当前可查到的报价，不能用于签名。

首批 TradFi 收录 AAPLx、NVDAx、TSLAx、MSFTx、GOOGLx、METAx、AMZNx、SPYx、QQQx、COINx、MSTRx、AMDx、NFLXx、PLTRx、HOODx、AVGOx、INTCx、TSMx、BABAx 和 GLDx。余额和报价按钱包显示单位计算，卖出时向下取整到可提交的链上最小单位。客户端核对链上精度和 [Token-2022 换算比例](https://docs.xstocks.fi/developers/multipliers)，在比例变动前后约 16 分钟内暂停报价。xStocks 是跟踪标的资产的代币化产品，不代表直接持股或拥有股东投票权。请先阅读[发行方说明与使用限制](https://docs.xstocks.fi/docs/product-legal-overview)。合约变更、发行方暂停交易或查询失败都会阻止已收录产品的报价。

## 用钱包确认

- **Android、iOS** 安装 Phantom 并允许打开应用链接。点「连接钱包」，在 Phantom 授权后返回。签名也通过 Phantom 完成。若系统选择了网页，检查系统中的默认链接打开方式。仅接收当前会话匹配的一次性加密回跳。进程被关闭后需要重连。
- **Windows、Linux** 在默认浏览器启用支持 Solana Wallet Standard 和版本化交易签名的钱包扩展。浏览器中选择钱包并核对账户。每次请求仅在本机回环地址开启临时随机端口，扩展需要允许访问该本机来源。完成或取消后停止监听。关闭标签页时可在客户端取消请求。
- **不要在本应用、网页或聊天中输入私钥、助记词和钱包密码。** 本应用只请求公开地址和单次交易签名。断开钱包或退出该模块会清除本次会话，钱包自身的授权记录可在钱包中管理。

连接后重新报价。页面显示预计到账、最低到账、价格影响、估算的 SOL 网络费与租金以及剩余时间。请留够 SOL 支付费用。部分代币有冻结、转账限制或无法卖出的风险。账户已有包装 SOL 时，本版会阻止自动关闭该账户的操作。

**钱包签名返回后，客户端会提交主网交易。** 必须在钱包再次核对网络、账户、代币及实际收付。遇到无法解释的授权、资产变动或异常提示请拒签。修改数量、切换标的或方向、超时、签名不符均需重新报价。客户端不自动重发。若结果待核实，在「记录」点击回执到区块浏览器核实，避免重复交易。本机保存最近 100 条签名编号、付款额、最低到账、合约、时间和确认状态，不保存可广播的交易正文。回执中的最低到账与实际成交量可能有差异。

## 接口与验证范围

- 行情来自 [Jupiter Tokens](https://developers.jup.ag/docs/tokens)、[DEX Screener](https://docs.dexscreener.com/api/reference) 和 [xStocks](https://docs.xstocks.fi/apis/openapi/assets)。试算用 [Jupiter Order](https://developers.jup.ag/docs/api-reference/swap/order)，交易指令用 [Jupiter Build](https://developers.jup.ag/docs/api-reference/swap/build)。相应服务会收到公开的 Mint、查询内容、数量和连接后用于交易的钱包地址。免费接口可能限流、拒绝部分地区或无法给出路径。
- 仅支持 Solana 主网 USDC 对手币、固定支付数量和受支持的 Jupiter v6 路径。滑点上限 0.5%，报价本地有效期 45 秒。客户端校验目标账户和指令参数，从链上读取地址表，自行组装交易，经 [Solana 预检](https://solana.com/docs/rpc/http/simulatetransaction) 后才允许钱包签名。验证返回报文和签名后[提交](https://solana.com/docs/rpc/http/sendtransaction)并[查询确认状态](https://solana.com/docs/rpc/http/getsignaturestatuses)。预检不能保证成交。
- 离线测试覆盖同名合约、停牌、金额精度、指令变更、签名失效、回跳重放、回环来源和多尺寸布局。加载项目环境后在 native 目录执行 `cargo test --locked --lib chain:: -- --ignored --test-threads=1` 进行公开行情、试算、未签名构建和节点只读检查。测试不会向主网广播。真实钱包签名、不同机型的系统回跳和资金到账需单独验证。
