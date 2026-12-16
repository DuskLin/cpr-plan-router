# CPR Plan Router

为 [Codex Proxy RS](https://github.com/zyycn/codex-proxy-rs) 的 Plan 和非 Plan 模式分别选择一个模型。插件在本地读取模式标记，只改写生成请求的 `model`，保留思考强度、工具和其他请求参数。无需额外的 API 密钥，也不会把提示词发给判断服务。

![Plan 与非 Plan 模型选择页面，使用模拟数据](docs/settings.png)

## 安装和配置

1. 在 CPR 后台进入「插件管理 → 安装插件 → GitHub」。仓库填 `DuskLin/cpr-plan-router`，版本留空，下载认证选「无需认证」。也可从 [Release](https://github.com/DuskLin/cpr-plan-router/releases/latest) 下载插件包上传。
2. 按**运行网关的服务器**选择 `.tar.gz` 附件。支持 Linux x86_64 GNU、Linux ARM64 GNU、macOS Apple Silicon。核对来源、版本和 SHA-256 后再确认完整信任。插件以宿主的系统身份运行。
3. 如果已启用其他改写模型的插件，先停用它们或错开作用范围。新插件有独立 ID `dusklin.plan-router`，不会覆盖现有插件或沿用它们的设置。
4. 在插件详情的「高级设置」中按需限定 request 的入口模型、Client Key 或账号分组。**留空表示全部**，各维度需要同时命中。安装后首次保存两个模型前，请求原样转发。
5. 打开「Plan 模式路由」，分别选择两个不同的模型，点「保存并应用」。目录没有列出的模型可直接输入 ID，再点「使用此 ID」。多个账号时可切换候选目录，已选模型不变。新请求立即使用保存后的配置。

例如，选择 A 作为 Plan 模型、B 作为非 Plan 模型。同一个入口请求在规划时转到 A，退出规划后转到 B。实际可用性、权限、账号调度和计费由 CPR 处理。请确保所选模型支持客户端协议、输入长度和思考参数。目标不可用时，插件不会自行改选另一种模式的模型。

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
