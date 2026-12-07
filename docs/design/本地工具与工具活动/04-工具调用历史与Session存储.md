# 工具调用历史与 Session 存储

## 1. 三类状态承担不同职责

工具调用协议历史、用户可见聊天历史和运行时状态不是同一份内容。

- **聊天历史**：展示用户消息和助手最终回复。
- **模型协议历史**：保存模型调用工具、工具返回结果及其配对关系。
- **运行时状态**：管理仍在执行的任务、本地进程和临时资源。

UI 动画状态不属于持久化历史。

## 2. 沿用 prototype 的会话所有权

跨 Turn 后，前台和后台会同时产生事实。会话的权威状态由 Conversation 持有：

- Runtime 负责 I/O 等待、执行句柄、任务控制和资源管理。
- Conversation 负责调用身份、任务状态转换、协议历史追加和是否可以继续。
- Runner 负责当前活动 Turn 的局部执行状态与模型请求。
- Session Store 负责持久化提交，并提供单写入者的提交顺序。

Runner 不用一份旧的完整 Session 状态覆盖 Conversation 的最新状态。后台结果、前台响应和用户输入都由 Conversation 按各自身份归并。

## 3. 保存的协议内容

需要保存：

- 模型发起的原始工具调用请求。
- 工具返回给模型的结果。
- 原始 `call_id`、输出项 `id`、应用 `task_id` 及其关联关系。
- 来源 Session、来源 Turn 和执行实例身份。
- 助手最终回复。
- 任务执行、结果保存和协议追加所需的终态事实。

不作为聊天历史保存：

- 工具动画播放状态。
- 工具调用时间线。
- 实时输出增量。
- 运行中的 OS 进程句柄。

原始调用与工具结果通过 `call_id` 配对。一个原始调用只允许形成一份对应的协议结果。

## 4. 结果先持久化，再进入协议历史

工具执行器只返回结果事实。Conversation 校验任务来源、调用身份和当前任务状态，随后按以下顺序处理：

1.  保存工具实际结果；结果包含附件时先提交附件。
2.  确认结果持久化成功。
3.  检查原始调用存在且尚未追加结果。
4.  追加唯一的 `function_call_output`。
5.  允许后续模型请求使用该结果。

重复完成通知由任务账本去重。相同身份却出现不同结果时，阻断该 Session 的后续执行并保留冲突信息，不能自行选择其中一份。

附件键由任务和附件序号构成。重报时逐一比对已保存的附件字节和结果内容，真实结果和协议输出分别追加到同一个 journal。工具结果保存失败时，会话保留执行终态与保存失败记录，等待可靠保存后才可交付协议输出。

## 5. 请求继续沿用 main 的 EffectiveContext

模型请求继续使用 main 已有的 `EffectiveContext` 构造方式，不增加独立的请求快照管理系统。

新消息到来时，Conversation 提供当时已经提交的有效历史；`EffectiveContext` 按现有流程构造请求 payload。请求发出后，该 payload 自然保持不变。

如果后台结果在请求期间到达：

- 先保存结果事实。
- 不修改已经发出的请求。
- 在当前响应形成合法历史边界后追加结果。
- 结果由后续请求使用。

后台结果不会自动启动新的模型请求。用户下一次发送消息时，新的请求可以携带已经保存并追加的结果。

完整历史按会话中形成的边界插入工具结果。存在检查点时，从 journal 后缀继续读取这些追加记录。请求会记录实际携带的输出，并在完整响应到达后记录请求成功。中止或失败的请求把当次交付记为未知。

## 6. 程序重启与未完成调用恢复

程序重启后不恢复旧 OS 进程、不自动重新执行历史工具，也不自动发起模型请求。恢复过程根据最后持久化的事实闭合未完成的原生调用。

| 重启前最后确认的状态               | 恢复行为                                           |
|------------------------------------|----------------------------------------------------|
| 模型响应尚未完整接纳               | 不创建任务，也不补工具结果                         |
| 调用已保存，但执行开始记录尚未保存 | 标记 `NotExecuted`，为原调用补充唯一的未执行结果   |
| 已记录执行开始，但实际结果尚未保存 | 标记 `Unconfirmed`，为原调用补充执行结果未知的说明 |
| 实际结果已保存，尚未追加协议历史   | 使用真实保存结果补齐唯一的 `function_call_output`  |
| 对应 output 已经追加               | 保持现状，不重复追加                               |

恢复生成的 `function_call_output` 是协议闭合说明，不代表工具执行成功。`NotExecuted` 与 `Unconfirmed` 保持区别：前者表示能够确认没有开始执行；后者表示副作用可能已经发生，只是结果没有可靠保存。

恢复占位必须持久化并且幂等。重复打开 Session 不会重复生成占位，也不会重跑工具。

每次应用运行中，Session Store 在首次打开会话时处理待闭合的调用。新建会话直接登记为已打开。执行前独立提交开始记录。重启时，已经标记为携带结果且尚无请求终态的交付改记为未知。

## 7. 与 main 当前 Session 结构的关系

main 已经保存 Reply 中的原始模型响应项，并通过 Session Store journal 持久化。原生异步协议历史和结果追加沿用 prototype 的 Conversation 统一历史与任务账本设计，与现有 Session / Turn / Reply 结构衔接，不另建独立任务数据库，也不建立面向 UI 的工具日志系统。

## 8. 参考

- Agentelier main：`crates/agent/session_store/src/sessions.rs`
- Agentelier main：`crates/agent/session_store/src/sessions/journal.rs`
- Agentelier main：`crates/agent/turns/src/conversation.rs`
- Agentelier main：`crates/agent/context/src/context.rs`
- Agentelier main：`crates/ui/chat/transcript/src/projection.rs`
- Agentelier prototype：`docs/design/native-async-tools/02-history-and-delivery.md`
- Agentelier prototype：`docs/design/native-async-tools/04-durability-and-context.md`
