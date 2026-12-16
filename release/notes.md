# v0.2.3

## 问题修复

- 默认由 CPR 直接交付响应，避免 Plan 路由插件逐帧回传大响应时导致 502 或流中断
- 保留 Plan 判断、模型回退、Client Key 范围、请求记录和统计

## 升级须知

- 「插件参数 → 按响应 ID 继承 Plan 模式」默认关闭。只有 `previous_response_id` 而没有模式标记的请求会按非 Plan 规则处理。请优先让客户端携带模式指令，重新开启该选项会恢复大帧风险
- 在「插件设置 → 高级设置」中保留「请求完成与用量」，关闭「上游 WebSocket 事件」并保存。CPR v3.65.0 由宿主管理订阅，安装包无法自动取消这项逐帧通知

[配置说明](https://github.com/DuskLin/cpr-plan-router/blob/v0.2.3/README.md#事件观察与响应透传) · [完整变更](https://github.com/DuskLin/cpr-plan-router/compare/v0.2.2...v0.2.3)
