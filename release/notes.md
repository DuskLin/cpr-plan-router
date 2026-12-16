## Plan 模式路由

为 Plan 和非 Plan 分别指定一个模型。插件根据客户端的模式标记切换请求模型，保留客户端思考强度和其他参数，无需额外的判断服务或密钥。

在 CPR「插件管理 → 安装插件 → GitHub」填写 `DuskLin/cpr-plan-router`，版本可留空或填 `v0.1.0`，下载认证选「无需认证」。选用网关服务器对应的 `.tar.gz`，核对 SHA-256 和完整信任。

- 支持 Linux x86_64 GNU、Linux ARM64 GNU 和 macOS Apple Silicon。宿主范围为 `>=3.66.0-rc.2, <4.0.0`。
- 首次保存前原样转发。需要限制入口模型或 Client Key 时先设置 CPR 的 request 范围，留空表示全部。
- 独立插件不会自动停用其他路由插件。请先避免多个插件同时改写同一请求。
- 打开「Plan 模式路由」，选择两个不同模型，保存即可。没有明确模式标记和可继承的续接记录时使用非 Plan 模型。

[完整说明及页面截图](https://github.com/DuskLin/cpr-plan-router/blob/v0.1.0/README.md)
