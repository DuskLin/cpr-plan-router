# v0.2.4

## 问题修复

- 降低长会话并发路由时的内存峰值，减少容器内存耗尽导致的请求中断和 `middleware_failed`
- 回退时只替换顶层 `model` 的值，保留其他字段的原始字节和数字精度

## 优化改进

- 逐条读取消息，跳过无关的工具输出，减少大请求的解析开销
- 优化插件与 CPR 之间的管道读写，缩短并发请求等待路由的时间

## 升级须知

- 可直接从 v0.2.3 升级，沿用 Key 范围、模型规则和请求记录
- CPR v3.65.0 用户建议保留「请求完成与用量」，关闭「上游 WebSocket 事件」，让「按响应 ID 继承 Plan 模式」保持关闭

[配置说明](https://github.com/DuskLin/cpr-plan-router/blob/v0.2.4/README.md#事件观察与响应透传) · [完整变更](https://github.com/DuskLin/cpr-plan-router/compare/v0.2.3...v0.2.4)
