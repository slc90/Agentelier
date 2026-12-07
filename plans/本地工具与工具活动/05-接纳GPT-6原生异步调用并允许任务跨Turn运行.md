# 接纳 GPT-6 原生异步调用并允许任务跨 Turn 运行

沿用原型已在目标模型和实际请求通道上验证的 GPT-6 原生异步 Function Tool 协议。对已接入且符合资格的工具，在请求声明中标记 `async: true`。模型可以在该工具结果暂时缺席时继续处理独立工作。应用仍负责实际执行、并发管理、结果持久化和取消。本增量交付通用响应接纳与后台执行路径，具体工具按各自方案接入后再对模型声明。

```mermaid
sequenceDiagram
    participant M as GPT-6
    participant C as Conversation
    participant S as Session Store
    participant R as Runtime
    M->>C: 包含异步 function_call 的完整响应
    C->>C: 校验完整响应及调用身份
    C->>S: 保存原始调用、task_id 和来源
    C->>R: 按工具执行许可接纳任务
    Note over C,R: 执行开始事实确认后启动工具，前台可以继续
    R-->>C: 实际结果及来源执行实例
    C->>S: 提交结果，在合法边界追加配对的 output
```

## 每项任务的身份在接纳时确定

完整响应通过校验后保存原始调用项，为每项调用分配稳定 `task_id`，保存它与模型原始 `call_id` 的关系。账本还记录所属 Session、来源 Turn、执行实例，固定该次调用上下文和工作目录。执行开始记录可靠保存后才能启动工具，这使重启时能够区分 `NotExecuted` 和 `Unconfirmed`。若工具启动本地进程，另行记录它的进程会话标识，供后续交互使用。

执行完成时 Runtime 返回真实结果，由 Conversation 校验任务和调用来源并可靠保存，按原始 `call_id` 追加唯一的 `function_call_output`。输出项自身的 `id`、管理用 `task_id` 和进程会话标识都有各自用途。即使第二项任务先完成，也不能按完成顺序给第一项调用配对。

## 前台 Turn 结束后谁持有任务

同一 Session 同时只有一个活动前台 Turn，一个 Turn 可以接纳多项异步任务。前台正常给出最终回复后，Runtime 继续持有尚在执行的任务。后续 Turn 可以带着新的任务开始，其他 Session 的任务也可以同时运行。前台选择或当前 Turn 变化不改变任务来源。已发出的请求保留原 payload，晚到结果通过后续合法历史边界交付。空闲时完成的任务先保存结果，用户下一次发消息时才会启动新回复。

## 工具声明范围

| 路径 | 接入后的工具 |
| --- | --- |
| GPT-6 原生异步 Function Tool | `exec_command`、`view_image` |
| 同步 Function Tool | `write_stdin`、`apply_patch`、`clock.curr_time`、`clock.sleep` |
| 同步任务管理工具，走独立控制通道 | `list_async_tasks`、`wait_for_tasks`、`cancel_async_tasks` |
| Hosted Built-in Tool | `web_search`，由托管搜索通道处理 |

## 验收响应接纳和跨 Turn 行为

使用目标请求通道的一组工具声明、对应的完整模型响应和真实工具结果，可复用原型的实际调用记录。在隔离 Session 的调试运行中，以同一次请求的声明和响应作为协议接纳入口的输入，检查原始调用入库、任务分配及 Runtime 接到的执行请求。同一响应在完整接纳前截断，应没有任何任务登记或执行请求。应用对外发送的请求仍只声明当时已接入的工具。

在执行交接处观察前台继续以及正常结束后的运行状态，确认待完成任务仍归来源 Turn，后续 Turn 可以接纳新任务。将两份实际结果按调用发起的相反顺序提交给完成事实入口，检查 journal 中的来源 Turn 和原始 `call_id`，空闲时没有新回复。本阶段的验收止于协议接纳、任务交接与结果归并。真实命令执行、进程会话标识的返回以及图像内容交付分别在 07 和 13 的工具入口验收。

上一份方案给出中断恢复所需的持久化边界。本方案将模型等待与工具执行解耦，下一份方案再按具体工具的副作用决定哪些任务可以同时取得执行机会。
