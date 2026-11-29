# 登录执行方案总览

登录从一个用户选定的凭据目录开始。Agent 完成 Codex 浏览器授权，把凭据保存到该目录，再发布可用账号。同一存储承接启动恢复和续期，模型请求从 Agent 取得已保存且与当前账号和工作区匹配的访问凭据。

应用通过 `AgentHost` 把启动恢复和手动登录交给共享 Bridge。手动登录先完成目录确认和配置保存，再显示授权窗口。授权窗口消费当前操作的进度和结果，主窗口同时承接账号的恢复或登录。登录不可用的原因由界面显示。BRP 双端口由应用配置独立装配，用于运行时调试。

```mermaid
flowchart LR
    subgraph AG["Agent"]
        OAuth["Codex 浏览器授权"] --> Login["登录操作"]
        Store["凭据持久化"] --> Login
        Store --> Restore["账号恢复"]
        Login --> Renew["凭据续期"]
        Restore --> Renew
        Renew --> Model["模型请求认证"]
        Worker["后台运行"] --> Login
        Worker --> Restore
        Worker --> Renew
    end
    subgraph AP["Bridge 与应用"]
        Bridge["共享连接"] <-->|命令与结果| Worker
        Host["AgentHost"] <-->|命令与结果| Bridge
        Config["登录目录配置"] -->|启动目录| Host
        BRP["BRP 双端口配置"]
    end
    subgraph UI["界面"]
        Entry["登录入口与目录选择"] -->|保存选择| Config
        Entry -->|确认的目录| Auth["浏览器授权窗口"]
        Auth <-->|授权操作与结果| Host
        Host -->|账号状态| Entry
        Entry -->|目录处理错误| Error["登录错误提示"]
        Auth -->|授权失败| Error
        Host -->|恢复或账号不可用| Error
    end
```

Agent 内部增量可先用真实入口和受控依赖验证。Bridge 和应用阶段把这些入口接到主线程，UI 阶段用实际输入验证可见行为。图中的箭头表达职责和数据关系，下面的顺序用于逐项实施。

## 执行顺序

1. [Codex 浏览器授权](01-Codex浏览器授权.md)
2. [登录凭据持久化](02-登录凭据持久化.md)
3. [从凭据目录恢复账号](03-从凭据目录恢复账号.md)
4. [Agent 登录操作](04-Agent登录操作.md)
5. [按需续期登录凭据](05-按需续期登录凭据.md)
6. [模型请求认证恢复](06-模型请求认证恢复.md)
7. [Agent 后台运行](07-Agent后台运行.md)
8. [Bridge 登录连接](08-Bridge登录连接.md)
9. [持久化登录目录配置](09-持久化登录目录配置.md)
10. [BRP 双端口配置](10-BRP双端口配置.md)
11. [AgentHost 接入主窗口](11-AgentHost接入主窗口.md)
12. [登录入口与目录选择](12-登录入口与目录选择.md)
13. [浏览器授权窗口](13-浏览器授权窗口.md)
14. [登录错误提示与重新登录](14-登录错误提示与重新登录.md)
