# OKX AI Agent 链上交易

从 2.3.0 开始，Windows、Linux、Android 和 iOS 共用 Solana 主网兑换流程。需要升级客户端。从 2.4.0 开始可选择外部钱包、应用钱包或 OKX 现货。链上签名与交易所订单分开，AI 自动下单和远程指令均无权签名。手机可独立使用，电脑无需开机，也不用自建服务。

## 查行情和试算

1. 在「行情」或「交易」顶部选择「链上」。小屏点币种进入详情，桌面与 Duo 宽屏在左侧选币、右侧兑换。
2. 「全部」合并 Jupiter 热门代币、已收录的 xStocks 和 DEX Screener 推广代币。TradFi 按发行方地址识别 xStocks。Boost 为付费推广。价格和市值以美元显示，涨跌按近 24 小时计算。点「刷新」重新取数。
3. 可搜索符号、名称或完整的 Solana Mint 地址。先核对全地址，点「浏览器」查看 Solana Explorer。名称、图片和涨幅都不能证明资产身份。无法加载的图标用字母替代。
4. 买入填写支付的 USDC 数量，卖出填写持有的代币数量。未连接钱包时可试算。试算只表示当前可查到的报价，不能用于签名。

首批 TradFi 收录 AAPLx、NVDAx、TSLAx、MSFTx、GOOGLx、METAx、AMZNx、SPYx、QQQx、COINx、MSTRx、AMDx、NFLXx、PLTRx、HOODx、AVGOx、INTCx、TSMx、BABAx 和 GLDx。余额和报价按钱包显示单位计算，卖出时向下取整到可提交的链上最小单位。客户端核对链上精度和 [Token-2022 换算比例](https://docs.xstocks.fi/developers/multipliers)，在比例变动前后约 16 分钟内暂停报价。xStocks 是跟踪标的资产的代币化产品，不代表直接持股或拥有股东投票权。请先阅读[发行方说明与使用限制](https://docs.xstocks.fi/docs/product-legal-overview)。合约变更、发行方暂停交易或查询失败都会阻止已收录产品的报价。

## 资金汇总

打开「资产」，点「实盘与钱包合计 · USD」旁的「明细」。手机单栏滚动查看，宽屏左侧显示合计与钱包操作，右侧显示来源和各项余额。进入资产页后自动读取，停留时约每分钟刷新，也可手动刷新。开启首页汇总后，行情首页也会刷新。

- **OKX 实盘** 读取当前连接账户的 [OKX 全账户估值](https://www.okx.com/docs-v5/en/#funding-account-rest-api-get-asset-valuation)。只计入一次美元总额。下方的资金、交易、赚币等账户是该总额的组成项，资产页原交易余额不再相加。模拟资金不会计入「实盘与钱包合计」。
- **外部钱包和应用钱包** 以 Solana 公开地址去重。同一地址可同时出现在两行，合计只包含一份。通过 [Solana RPC](https://solana.com/docs/rpc/http/gettokenaccountsbyowner) 读取原生 SOL、SPL 和 Token-2022 账户，同一合约的余额合并。节点会收到公开地址，Jupiter 会收到待估价的代币合约。
- **部分估值** 表示有余额或价格未取得。无法估价的余额尽量显示数量，美元栏用「—」。SOL、USDC 和可核验的代币按获取的美元价估值，每次最多查询 200 种合约。未连接、无法读取、查到零余额分别显示。汇总仅供查看，不转移资产，不提高任何账户的可下单额度。

## 多链钱包

从 2.5.1 开始，点「设置 → 钱包」或「资产 → 明细 → 多链钱包 · 创建与收款」，先选择主网或测试网。2.4.1 的入口为「资产 → 明细 → 多链钱包 · 添加地址与收款」，只能添加已有地址。

### 在本机创建或恢复

1. 点「创建或恢复多链钱包」。每台设备可各建一个主网和测试网钱包，使用独立的随机数据。已有钱包时只能解锁，无法用新钱包覆盖。使用至少 12 个字符的独立密码。手机可点 ABC、Aa 或 #+= 输入字母、数字和符号。两个输入框可分别点眼睛查看，12 秒后自动遮挡。
2. 离线保存以 `OKXM1-` 开头的加密备份，密码请分开保管。在另一台设备选择相同网络类型，用「恢复钱包」粘贴备份并输入密码。应用不要求输入明文助记词或私钥。备份和钱包密码不通过账号配对同步。
3. 如需在兼容的外部钱包转出，请点「查看恢复短语」，再次输入密码。按顺序手写记录 12 个英文单词，页面会在 60 秒后隐藏。能看到短语的人也能控制钱包。请勿截图、共享或粘贴到网站。
4. 选择网络，先在支持下表路径的钱包离线核对恢复出的完整地址。**只有确实能恢复出同一地址，才可以转入资产。** 确认后点「添加并查看收款码」，该地址才会加入资金汇总，并在查询时发送给对应的服务商。移除地址只停止在地址簿中跟踪它。应用的多链钱包只支持收款及查询，发送和签名需要用兼容的外部钱包完成。

本机创建覆盖 21 个主网和 17 个测试网络，每条链仅显示第一个收款地址。使用 [BIP39](https://github.com/bitcoin/bips/blob/master/bip-0039.mediawiki) 英文词表，助记词附加密码为空。应用密码只用于本机加密。下表列出本版实际路径，便于外部恢复时比对，相关规范可查阅 [Wallet Core](https://github.com/trustwallet/wallet-core/blob/master/registry.json)、[Phantom](https://help.phantom.com/articles/12988493966227) 和 [BIP84](https://github.com/bitcoin/bips/blob/master/bip-0084.mediawiki)。

| 网络 | 派生路径 |
| --- | --- |
| EVM 主网及测试网 | `m/44'/60'/0'/0/0` |
| TRON、Nile、Shasta | `m/44'/195'/0'/0/0` |
| Solana、Devnet、Testnet | `m/44'/501'/0'/0'` |
| Bitcoin 主网、Testnet4 与 Signet | 主网 `m/84'/0'/0'/0/0`，测试网 `m/84'/1'/0'/0/0` |
| Litecoin、Dogecoin | 分别为 `m/84'/2'/0'/0/0` 和 `m/44'/3'/0'/0/0` |
| Zcash 透明地址 | 主网 `m/44'/133'/0'/0/0`，测试网 `m/44'/1'/0'/0/0` |

### 使用已有地址或外部钱包

TON 和门罗币使用外部钱包创建。点「外部钱包创建」进入相应官方站点，在外部应用自行完成创建，返回后仅添加公开地址。请核对所选应用是否支持对应的网络与地址。外部钱包入口不会传递本机备份或密码。

点「添加观察地址」，选择网络，填入自己钱包的收款地址。两套地址簿保存在本机，分别最多 32 条。点地址可查看和复制收款地址、显示二维码或从本机移除。转入前在原钱包逐位核对地址和网络，主网二维码只含地址。系统无法证明地址的所有权。**不要输入私钥、助记词或查看密钥。**

| 主网 | 余额及操作 |
| --- | --- |
| Ethereum、BNB Smart Chain、Arbitrum One、Base、Optimism、Polygon PoS、Avalanche C-Chain | 先核对链编号，再查主币和已收录的稳定币。以太坊和 BNB 链收录 USDT、USDC，其他五条收录 USDC。BNB 链的跨链代币按对应美元币参考价估算 |
| Linea、Scroll、Celo、opBNB、Mantle、Gnosis、Unichain、Berachain | 查主币。以上 15 条 EVM 网络均可加一个自选 ERC-20 或 BEP-20 合约，自选代币只显示数量 |
| TRON | TRX、已收录的 USDT 和 USDC 合约，可加一个自选 TRC-20 合约查数量 |
| Solana | SOL、SPL、Token-2022。与已连接的外部钱包和应用钱包按地址去重 |
| Bitcoin、Litecoin、Dogecoin | 查询单个地址已确认的主币余额。找零地址和其他收款地址需另加 |
| TON | 主币和 USDT。只接受主网友好地址，保留原收款格式，同一账户的两种反弹标志合并计数 |
| Zcash | t1 和 t3 透明地址可查余额。zs1 屏蔽地址和 u1 统一地址仅生成收款码，不查询、不计入估值 |
| Monero | 默认只显示收款码。Windows 与 Linux 可选本机钱包只读查询，手机不发送地址查询余额 |

**钱包权限** 观察地址不持有签名权限。可用时「打开 Trust Wallet」仅跳到对应币种，由用户在外部钱包核对账户和执行操作。此主网入口不会把观察地址、付款金额或密钥放进跳转链接。未装钱包时系统可能打开网页。当前应用内签名和兑换仅支持 Solana 主网，未提供其他网络的应用内签名、跨链桥、代客保管和自动划转。

**隐私和估值** 添加地址会向对应网络服务发送公开地址。节点包括 PublicNode、Base、BNB Chain、[TronGrid](https://developers.tron.network/reference/get-account-info-by-address)、[Blockstream](https://github.com/Blockstream/esplora/blob/master/API.md)、BlockCypher、[TonAPI](https://docs.tonapi.io/tonapi/rest-api/accounts)、Tatum Zebra 和 Solana。非 Solana 参考价来自 CoinGecko 和 Kraken，价格请求使用固定币种列表，不包含地址。查询失败或没有可信价格时将缺项标为「—」，不按零余额处理。只统计已支持的资产，NFT、质押、未收录代币及跨协议头寸可能未计入。

**门罗本机查询** 启用后只对本机 127.0.0.1 端口 18083 发起 [Monero 钱包 RPC](https://docs.getmonero.org/rpc-library/wallet-rpc/) 的 get_balance，读取账户 0 中与录入地址吻合的分地址余额。没有连接本机钱包、认证失败或未匹配时，余额不会计入。请保持钱包访问控制，不要为接入本应用关闭认证或对外开放端口。仅查看钱包缺少花费信息时余额可能不完整，详见 [Monero 官方说明](https://www.getmonero.org/resources/user-guides/view_only.html)。

## 测试网钱包

2.4.1 起在 **设置 → 权益显示** 下方提供两个独立的本机开关，默认关闭。关闭不会删除地址。

- **首页汇总全部资产** 用「全部资产」展示本地模拟权益、已连接的服务器模拟或 OKX 模拟权益、当前 OKX 实盘全账户估值及主网钱包估值。只读取已连接的远端账户。实盘全账户已含交易权益，同一 Solana 钱包通过多个入口添加只算一次。账户权益按 1 USDT ≈ 1 USD 折算，首页跟随权益显示单位，分项列出 USD。缺价或节点失败会提示部分估值。
- **显示测试币余额** 在首页和资产页显示测试网参考值，点「明细」核对每个网络、地址、币种、数量、美元参考单价和金额。单独开启只显示测试网分项。两个开关同时开启时，「全部资产」加上测试网参考值。关闭后可在测试网地址的收款页单独点「查询余额与参考价」。
- **计算范围** 全部资产是跨账户的展示值。主网、测试网和本地账本保持隔离。交易可用余额、浮盈、权益曲线、自动策略及下单限额仍取自原交易账户。测试币没有可按主网价格兑现的保证，参见 [Ethereum 测试网说明](https://ethereum.org/developers/docs/networks/)。

| 网络 | 支持范围 |
| --- | --- |
| Ethereum Sepolia、Hoodi、BNB Smart Chain Testnet、opBNB Testnet、Arbitrum / Base / OP / Linea Sepolia、Polygon Amoy、Avalanche Fuji | 先核对链编号，再查主币和已收录的测试 USDC。可选填一个自定义 ERC-20 合约 |
| [TRON Nile、Shasta](https://developers.tron.network/docs/connect-to-the-tron-network) | TRX 和可选 TRC-20 合约。未激活账户可能暂时查不到 |
| [Solana Devnet、Testnet](https://solana.com/developers/docs/references/clusters) | 先核对创世区块标识，再查 SOL、SPL 和 Token-2022。可填写一个代币的 mint 以指定参考单价 |
| Bitcoin Testnet4、Signet | 查已确认余额。两者可使用相同地址格式，按选择的网络分开查询 |
| [TON Testnet](https://docs.ton.org/foundations/addresses/formats) | 只接受含测试标记的友好地址，查 TON |
| [Zcash Testnet](https://docs.tatum.io/oa/changelog/zcash-zebrad-rpc-support-added) | 透明地址查余额，屏蔽地址与统一地址仅收款 |
| Monero Testnet、Stagenet | 校验地址、收款码和复制地址。桌面可选用本机门罗钱包查询匹配的测试地址，移动端仅收款，不向公共节点发送地址 |

测试主币按对应主网美元价估算。测试 USDC 仅匹配 [Circle 公布的测试合约](https://developers.circle.com/stablecoins/usdc-contract-addresses)，覆盖七个 EVM 测试网络及 Solana Devnet。自定义代币可在添加时填写正数美元参考单价，或点地址编辑、保存。清空单价后保存即可取消手动估值。单价只用于该地址下指定网络和合约，缺价时保留数量。价格来自 CoinGecko 或 Kraken。测试网公开地址将发送给相应的节点服务，可能包括 PublicNode、dRPC、官方 RPC、TronGrid、Blockstream、mempool.space、TonAPI 和 Tatum。

EVM 测试网收款码采用 [ERC-681](https://eips.ethereum.org/EIPS/eip-681)，含地址和链编号。点 [MetaMask 转入](https://docs.metamask.com/metamask-connect/evm/guides/metamask-exclusive/use-deeplinks/) 会将这两项传入链接，由外部钱包填写数量并确认。未安装钱包或未配置对应链时，可能转到网页或需手动添加网络。其他测试网使用地址二维码和复制地址，需在外部钱包手动选择相同网络。请逐位核对地址和网络。测试网观察功能不创建私钥、不签名、不广播交易。

## 选择资金来源

**OKX 现货** 只打开已核对的 USDT 现货交易对。首批按 Solana 地址匹配 SOL、JUP、BONK、WIF、PYTH、RAY、JTO 及上文列出的 xStocks。以交易所实际挂牌、账户权限与可用额度为准，代币化股票可能有不同的交易单位。先连接 OKX 模拟或实盘，检查账户、价格和数量，在现货页独立确认。只支持全额现货，不借币，不用交易所余额替链上钱包付款，不会自动切换交易对。[OKX 官方 App 的 DEX 交易](https://www.okx.com/help/how-do-i-use-dex-trading)需在官方应用另行开通。

**Solana 兑换钱包** 可以在资金明细点「Solana 兑换钱包」（旧版名称为「管理应用钱包」）或在链上详情选「应用钱包 → 创建或恢复」。每份本机应用数据只保存一个 Solana 兑换钱包，其加密备份以 `OKXW1-` 开头，独立于多链钱包和模拟账号。**仅用于 Solana 主网兑换，本版没有向其他地址转账或提现的功能。需要转出请从一开始使用外部钱包。**

1. 设置至少 12 个字符的独立密码。应用在本机生成钱包，以 Argon2id 和 AES-256-GCM 加密保存。请在转入资金前点「备份钱包」，再次输入钱包密码。备份仅适用于本应用。
2. 将加密备份和密码分开保管。不要把备份、二维码或密码发给他人。备份不随模拟账户同步。卸载、清除数据或更换设备前请确认备份可用。密码无法重置。
3. 在没有钱包的设备选择「恢复钱包」，粘贴以 OKXW1- 开头的完整备份并输入原密码。逐位核对收款地址。不会覆盖现有钱包或接收明文私钥。
4. 签名前逐笔核对主网、地址、合约、支付金额、最低到账、费用和有效期。点击「签名并提交交易」后才尝试解锁并签名。没有免密授权。请求完成前点返回或报价过期会取消本次确认，已提交的交易无法撤销。

## 外部钱包

- **Android、iOS** 安装 Phantom 并允许打开应用链接。点「连接钱包」，在 Phantom 授权后返回。签名也通过 Phantom 完成。若系统选择了网页，检查系统中的默认链接打开方式。仅接收当前会话匹配的一次性加密回跳。进程被关闭后需要重连。
- **Windows、Linux** 在默认浏览器启用支持 Solana Wallet Standard 和版本化交易签名的钱包扩展。浏览器中选择钱包并核对账户。每次请求仅在本机回环地址开启临时随机端口，扩展需要允许访问该本机来源。完成或取消后停止监听。关闭标签页时可在客户端取消请求。
- **不要在本应用、网页或聊天中输入外部钱包的私钥、助记词和密码。** 外部钱包只提供公开地址和单次交易签名。关闭链上页面后仍可在资金明细查看余额，点「断开外部钱包」或退出应用结束连接。钱包自身的授权记录可在钱包中管理。

## 核对主网交易

连接后重新报价。页面显示预计到账、最低到账、价格影响、估算的 SOL 网络费与租金以及剩余时间。请留够 SOL 支付费用。部分代币有冻结、转账限制或无法卖出的风险。账户已有包装 SOL 时，本版会阻止自动关闭该账户的操作。

**钱包签名返回后，客户端会提交主网交易。** 必须在钱包再次核对网络、账户、代币及实际收付。遇到无法解释的授权、资产变动或异常提示请拒签。修改数量、切换标的或方向、超时、签名不符均需重新报价。客户端不自动重发。若结果待核实，在「记录」点击回执到区块浏览器核实，避免重复交易。本机保存最近 100 条签名编号、付款额、最低到账、合约、时间和确认状态，不保存可广播的交易正文。回执中的最低到账与实际成交量可能有差异。

## 接口与验证范围

- 行情来自 [Jupiter Tokens](https://developers.jup.ag/docs/tokens)、[DEX Screener](https://docs.dexscreener.com/api/reference) 和 [xStocks](https://docs.xstocks.fi/apis/openapi/assets)。试算用 [Jupiter Order](https://developers.jup.ag/docs/api-reference/swap/order)，交易指令用 [Jupiter Build](https://developers.jup.ag/docs/api-reference/swap/build)。相应服务会收到公开的 Mint、查询内容、数量和连接后用于交易的钱包地址。免费接口可能限流、拒绝部分地区或无法给出路径。
- 仅支持 Solana 主网 USDC 对手币、固定支付数量和受支持的 Jupiter v6 路径。滑点上限 0.5%，报价本地有效期 45 秒。客户端校验目标账户和指令参数，从链上读取地址表，自行组装交易，经 [Solana 预检](https://solana.com/docs/rpc/http/simulatetransaction) 后才允许钱包签名。验证返回报文和签名后[提交](https://solana.com/docs/rpc/http/sendtransaction)并[查询确认状态](https://solana.com/docs/rpc/http/getsignaturestatuses)。预检不能保证成交。
- 离线测试覆盖余额合并与缺价、钱包加密备份和恢复、密码与过期校验、同名合约、停牌、金额精度、指令变更、签名失效、回跳重放、回环来源和多尺寸布局。加载项目环境后在 native 目录执行 `cargo test --locked --lib chain:: -- --ignored --test-threads=1` 进行公开行情、试算、未签名构建和节点只读检查。测试不会向主网广播。真实钱包签名、不同机型的系统回跳和资金到账需单独验证。
