# 仓库约定

- 后续开发、提交和推送统一使用现有的 `main`，不再创建分支。`main` 只维护 Rust/Slint 原生客户端与可选服务器后端；Windows/Linux/Android/iOS 旧版正式源码保留在 `v1.1.1` 标签，不能用旧版恢复操作覆盖新版 Rust 客户端。
- 新版以 Windows `v1.1.1` 全部功能为移植基准，覆盖 Windows、Linux、Android 和 iOS（含 Duo）。逐项核对入口、行为、权限、异常处理和数据，缺项明确标记，平台专属功能提供等效操作。通过构建不代表功能已对齐。
- 每次改动代码或文档后，都要在 `更改时间.txt/txt` 末尾追加变更记录：先写日期行（`YYYY.M.D`），再逐条列出改了什么（文件、行为变化、验证结果）。
- 该文件保持 UTF-8（无 BOM）+ CRLF，历史内容只追加、不改写。

## 长期版本规则

- 产品展示名使用 OKX AI Agent。以 updates/versions.json 最后一条的三段版本号为基准，每次只给对应的一位加 1，另外两位保持原值，禁止进位清零、逐位累计或通过递增 Alpha 序号代替。以 2.3.4 为例，小更新（含一般热更新）为 2.3.5，普通更新为 2.4.4，重大更新或重构为 3.3.4。下次从实际选定的新版本继续计算。
- 每个新版本只规划一次。使用 node scripts/native-version.cjs next small hot 规划内容小更新，安装包用 next small app、next normal app 或 next major app。重新编译、重复校验、重传同一版不再改号。Android versionCode 和 iOS CFBundleVersion 为安装计数器，仅在新安装包版本递增，不能用作产品版本。
- 可通过已安装客户端支持的签名数据格式交付的改动优先热更新。内容独立更新时保留原安装包及其更新源，不改身份、订单、鉴权或风控。提交前运行 node scripts/native-version.cjs check 和对应测试。历史标签、签名身份、数据路径和旧包名称保留兼容。

## 项目数据存放

- 在本机使用当前项目根目录（本项目位于 P 盘）下的对应文件夹保存开发、构建、调试、测试、打包和发布数据。不要再写到 C 盘的 AppData、系统临时目录或从 C 盘联接绕行。不要改变其他项目、系统全局路径或已安装用户的应用数据目录。
- Windows 开发前先在项目根目录执行 . .\scripts\native-env.ps1。工具链、缓存、测试数据、日志与临时文件放在 build/okx-native 各子目录。发布签名材料仅存放在受保护且被 Git 忽略的 build/private/OKXNativePublisher。最终安装包与校验文件放在 native/output 对应版本目录。清理构建缓存时保留 build/private，绝不提交、上传或打包签名私钥。

- 安装包默认只交付到本项目的 `P:\Git 拉取\okx\native\output\agent-<版本号>`。常规推送只做构建和测试，不上传安装包，不发布 GitHub Release，不切换客户端更新源。跨平台构建需要临时回传安装包时须获得当次授权，保存到 P 盘并校验后删除本次远端临时包。仅在用户明确要求公开发布时另行发布。
