# v0.2.1

修复 Codex 经过协议转换后，进入 Plan 仍按非 Plan 路由，或退出后继续使用 Plan 模型的问题。

- Chat Completions 和 Responses 都能识别拼接的模式指令、Magpie 转发的系统提醒和 Sub2API 转换后的独立模式块。
- 路由和请求列表的 Plan 标签使用同一判断。保留 Claude Code 的模式提醒识别方式。
- 请求列表上方显示入站、Plan、非 Plan 和转换请求数，按当前筛选条件统计全部匹配记录。转换请求数只统计插件实际切换模型的回退。
- 列表与统计默认每 5 秒刷新一次。可改为 15 秒、30 秒、1 分钟或 5 分钟，也可关闭自动刷新。浏览器标签页隐藏时暂停。
- SQLite 启动时补清过期记录，运行期间改为每 24 小时清理一次。列表和统计始终只包含最近 30 天。
- 从 v0.2.0 升级可沿用现有 Key 范围、模型设置和 SQLite 数据。新判断仅用于后续请求，已有记录不重算。

在 CPR 插件详情中检查更新，或从 GitHub 仓库 `DuskLin/cpr-plan-router` 安装。支持 CPR 稳定版 `>=3.65.0, <4.0.0`。请按网关所在平台选择安装包，并核对 SHA-256。

[模式识别和升级说明](https://github.com/DuskLin/cpr-plan-router/blob/v0.2.1/README.md#模式识别)
