# CPR Plan Router

在 [Codex Proxy RS](https://github.com/zyycn/codex-proxy-rs) 后台分别设置 Plan 和非 Plan 的模型范围。请求的模型在当前范围内时，原样转发。超出范围时，每种模式可以单独选择「原样放行」或「回退到指定模型」。

![Plan 与非 Plan 模型范围与回退设置，使用模拟数据](docs/settings.png)

## 路由示例

假设 Plan 允许 A、B，范围外回退到 B。非 Plan 允许 C、D，范围外原样放行。

| 客户端请求 | Plan 使用 | 非 Plan 使用 |
| --- | --- | --- |
| A | A，范围内 | A，范围外放行 |
| B | B，范围内 | B，范围外放行 |
| C | B，范围外回退 | C，范围内 |
| E | B，范围外回退 | E，范围外放行 |

回退发生在向上游发起请求之前。插件只在需要回退时改写 `model`，保留客户端思考强度、工具和其他参数。上游调用失败时不会再由插件重试。无需额外密钥，也不会把提示词发给判断服务。

## 安装和配置

1. 在 CPR 后台进入「插件管理 → 安装插件 → GitHub」。仓库填 `DuskLin/cpr-plan-router`，版本留空，下载认证选「无需认证」。也可从 [Release](https://github.com/DuskLin/cpr-plan-router/releases/latest) 下载插件包上传。
2. 按**运行网关的服务器**选择 `.tar.gz` 附件。支持 Linux x86_64 GNU、Linux ARM64 GNU、macOS Apple Silicon。核对来源、版本和 SHA-256 后再确认完整信任。插件以宿主的系统身份运行。
3. 如果已启用其他改写模型的插件，先停用它们或错开作用范围。新插件有独立 ID `dusklin.plan-router`，不会覆盖现有插件或沿用它们的设置。
4. 如需限制哪些请求经过插件，在 CPR「高级设置」中配置 request 的入口模型、Client Key 或账号分组。各维度同时匹配才进入插件，留空表示全部。**要让范围外的模型也触发回退，请把这些模型包含在 CPR 的入口范围内，或将该项留空。**
5. 打开「Plan 模式路由」，在两栏的「允许的模型」中分别多选。支持搜索账号目录，也可输入模型 ID 后选「使用此 ID」。切换目录来源保留已选值，实际账号由 CPR 调度。
6. 分别设置「超出范围时」的处理方式，点「保存并应用」。新请求立即使用保存后的配置。

模型 ID 区分大小写，按完整名称匹配。每栏最多选 256 个模型，两个范围可以重叠。

- **原样放行**会保留该模式下的所有请求模型，包括列表外的模型。可以留空列表，让一种模式不受限制。新装默认两边都放行。
- **回退到指定模型**只对范围外的请求生效。回退目标必须从当前栏的允许列表中选择。若移除已选回退模型，需要重新选择或改为放行。
- 放行或回退后，CPR 仍会检查模型权限、账号范围和可用性。请确保目标支持客户端使用的协议、上下文和思考参数。

## 从 v0.1.0 升级

在 CPR 插件详情中检查更新，确认切换至 `v0.2.0`。已保存的固定模型会自动转换成相应模式的单项允许列表，并将该模型设为回退目标，升级后保持原有行为。需要让更多模型保持原样时，在对应栏添加它们。

[旧版安装包](https://github.com/DuskLin/cpr-plan-router/releases/tag/v0.1.0)继续保留。新版私有状态使用 schema v2，旧版只识别 v1，已有新状态的实例不支持直接切回旧版。需要回退时请先备份配置和数据。

## 模式识别

- 支持 Responses（HTTP、SSE、WebSocket）、Chat Completions 和 Messages 生成请求。其他入口透传。
- Codex 读取系统或开发者指令中 `<collaboration_mode>` 的 Plan 与 Default 标题。Claude Code 读取 `Plan mode is active` 与 `Exited Plan Mode` 提醒。同一请求以最后的有效标记为准。助手回复与工具结果不参与判断。
- Responses 增量续接未携带新标记时，按 Client Key 和 `previous_response_id` 查找上轮模式。插件最多在进程内保留 4096 条映射，最长一小时，重启后清空。没有标记和续接记录时使用非 Plan 模型。原生续接切换模型若被上游拒绝，请使用完整历史重新发起。
- 模式标记取决于客户端，不能用于身份认证或权限控制。普通文字中要求「做个计划」不会自动切换到 Plan。插件只在管理页读取 CPR 提供的可用账号和候选模型 ID，模型目录缺失时仍可手动选择。

## 开发

兼容范围为 CPR `>=3.66.0-rc.2, <4.0.0`，要求清单 v2、RPC v7、中间件 v6 和管理页面 v2。使用 Rust 1.99.1、Node.js 24、pnpm 12.6.0。SDK 和打包 CLI 固定在同一提交。

```sh
(cd frontend && pnpm install --frozen-lockfile && pnpm lint && pnpm build)
cargo fmt --check
cargo clippy --all-targets --all-features --locked -- -D warnings
cargo test --locked
cargo install --locked --git https://github.com/zyycn/codex-proxy-rs.git --rev 15a7b256e1865a7b372b3200c061b33f0bab0bf6 codex-proxy-plugin-cli
bash scripts/package
```

在 frontend 目录运行 `pnpm dev` 可用模拟数据预览页面。进程测试通过 SDK 帧模拟宿主和下游。打包产物在 `dist/`，发布工作流为三个目标分别构建安装包并生成校验文件。
