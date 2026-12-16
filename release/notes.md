## 按 Key 选择适用范围，分别设置 Plan 和非 Plan 模型

- 多选适用的 Client Key，或勾选「全部 Key」。未选中的 Key 原样通过，也不会新增插件请求记录。
- 当前模式范围内的模型原样转发。两个模式可以选择相同的模型。
- 超出范围时，可以独立选择「原样放行」或「回退到指定模型」。回退目标从当前模式的允许列表中选择。
- 仅在请求发出前按需替换模型 ID，保留客户端思考强度和其他请求参数。

例如 Plan 允许 A、B，超出范围回退到 B，非 Plan 原样放行。客户端请求 C 时，Plan 使用 B，非 Plan 继续使用 C。

## 独立请求记录

- 打开「Plan 模式路由 → 请求记录」，按 Plan、非 Plan 和 Key 筛选，也可搜索模型或请求 ID。Plan 标签显示在请求模型旁边。
- 内置 SQLite，按实例保留最近 30 天的记录。仅保存请求及路由元数据和用量，不保存提示词、响应正文和 API Key 原文。
- 数据库位于 `<host.runtime_data_dir>/dusklin.plan-router/`。请确保目录可写且持久化。新增的观察能力使用 CPR 请求完成事件补齐状态、用量和耗时。未收到事件的记录显示「待确认」。

## 安装和升级

在 CPR「插件管理 → 安装插件 → GitHub」填写 `DuskLin/cpr-plan-router`，版本留空或填 `v0.2.0`，下载认证选「无需认证」。按网关平台选择对应的 Linux x86_64、Linux ARM64 或 macOS Apple Silicon 包。支持 CPR 稳定版 `>=3.65.0, <4.0.0`。预发行版如 `3.66.0-rc.2` 会显示兼容性警告。

新装默认放行。请在「Plan 模式路由」选择适用 Key 并配置两种模式。只有匹配 CPR 高级设置中 request 绑定范围的请求才会进入插件。

从 v0.1.0 升级时，保留 CPR 原有入口限制，插件内默认「全部 Key」。原固定模型会转换为各自的单项允许列表和回退目标。本次更新将私有状态升级到 v2。[v0.1.0](https://github.com/DuskLin/cpr-plan-router/releases/tag/v0.1.0) 仍可下载，旧版无法直接读取新状态，请在升级前备份。

[完整说明和页面截图](https://github.com/DuskLin/cpr-plan-router/blob/v0.2.0/README.md)
