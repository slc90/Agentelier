# Codex 浏览器授权

交付可独立调用的一次性 Codex 浏览器授权。Agent 先建立本机回调监听，返回授权链接，再用回调中的授权码换取凭据。调用方负责展示链接，用户自行打开浏览器并选择 ChatGPT 账号。

```mermaid
sequenceDiagram
    participant Caller as Agent 调用方
    participant OAuth as 一次性授权
    participant Browser as 浏览器
    participant Provider as Codex 授权服务
    Caller->>OAuth: 开始授权
    OAuth-->>Caller: 监听就绪后交付链接
    Browser->>Provider: 选择账号并授权
    Provider-->>Browser: 转到本机回调
    Browser->>OAuth: 返回授权码与 state
    OAuth->>Provider: 使用 PKCE 校验值交换凭据
    Provider-->>OAuth: 返回令牌
    OAuth-->>Caller: 返回已校验的待保存凭据
```

## 授权与回调

沿用 Codex OAuth 的公开客户端标识和 `auth.openai.com` 的授权码流程，分别使用 `/oauth/authorize` 和 `/oauth/token`。授权请求使用 PKCE S256，携带 `prompt=select_account`、`codex_cli_simplified_flow=true`、`id_token_add_organizations=true` 和 `originator=agentelier`，范围为 `openid profile email offline_access api.connectors.read api.connectors.invoke`。监听绑定回环地址，优先端口 `1455`，回退 `1457`。授权请求和令牌交换使用同一个实际绑定的 `/auth/callback` 地址。

每次操作独立生成 `state` 和 PKCE 校验值。精确匹配本次 `state` 后才接受授权码。属于此前操作的迟到回调结束其自身处理，当前操作继续等待。令牌交换提取 ID Token、Access Token、Refresh Token、到期信息与主体和工作区摘要，并核对令牌声明中的身份。链接是唯一交给展示层的授权数据，令牌和校验材料留在 Agent。

取消、拒绝、超时和回调或换取凭据失败分别产生明确结果，结束时释放本次监听。整次授权限时五分钟，单次回调读取或应答限时两秒，令牌交换限时三十秒。令牌交换使用明确的单次请求，回调页面提示回应用查看结果。

此增量交付授权协议和凭据值。登录操作随后使用同一入口，并在凭据持久化后接纳账号。

## 完成条件

- 通过受控交换端和真实本地回调验证正确授权码、PKCE、实际绑定端口和令牌结果。占用首选端口时检查回退地址与交换地址一致。
- 覆盖拒绝、超时、取消、换取失败和迟到回调。旧回调到达后，当前授权仍能接受自己的回调。各终态能释放监听。
- 检查凭据与摘要的主体、工作区和有效期，并检查日志和结果诊断只包含操作标识与可展示原因。
