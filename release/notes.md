## Plan 和非 Plan 可分别多选模型

- 当前模式范围内的模型原样转发。两个模式可以选择相同的模型。
- 超出范围时，可以独立选择「原样放行」或「回退到指定模型」。回退目标从当前模式的允许列表中选择。
- 仅在请求发出前按需替换模型 ID，保留客户端思考强度和其他请求参数。

例如 Plan 允许 A、B，超出范围回退到 B，非 Plan 原样放行。客户端请求 C 时，Plan 使用 B，非 Plan 继续使用 C。

## 安装和升级

在 CPR「插件管理 → 安装插件 → GitHub」填写 `DuskLin/cpr-plan-router`，版本留空或填 `v0.2.0`，下载认证选「无需认证」。按网关平台选择对应的 Linux x86_64、Linux ARM64 或 macOS Apple Silicon 包。宿主版本范围为 `>=3.66.0-rc.2, <4.0.0`。

新装默认放行。请在「Plan 模式路由」配置两种模式。只有匹配 CPR 高级设置中 request 绑定范围的请求才会进入插件。

从 v0.1.0 升级时，原固定模型会转换为各自的单项允许列表和回退目标。本次更新将私有状态升级到 v2。[v0.1.0](https://github.com/DuskLin/cpr-plan-router/releases/tag/v0.1.0) 仍可下载，旧版无法直接读取新状态，请在升级前备份。

[完整说明和页面截图](https://github.com/DuskLin/cpr-plan-router/blob/v0.2.0/README.md)
