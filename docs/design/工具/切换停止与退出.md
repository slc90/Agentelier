# Session 切换、删除与应用关闭

## 1. 前台 Session 与后台工作分离

Session 是任务和本地进程的归属单位，当前选中的 Session 只是 UI 的前台选择。

切换 Session 只改变当前前台会话，不取消原 Session 的异步任务，也不把任务迁移到新 Session。Runtime 同时管理多个 Session 的后台工作；每项任务完成后仍写回其来源 Session。

左侧 Session 列表分别显示各自的活动状态。切回某个 Session 后，可以继续查看它的聊天历史和已保存结果。

`Ctrl+C` 只停止当前选中的 Session，不影响其他 Session。

## 2. 删除只作用于空闲 Session

当 Session 仍在生成回复或存在未完成任务时，不允许删除。

这里的未完成工作包括仍在运行的异步任务，以及由这些任务启动、仍需管理或回收的本地进程。删除操作不负责自动取消任务。

待前台回复结束、后台任务终结、进程资源完成回收且必要的存储提交完成后，才允许删除 Session。

本轮不提供 Reset Session 功能。

## 3. 应用关闭是全局收尾

应用关闭时，所有 Session 都进入统一收尾流程，不区分当前前台 Session 和后台 Session。

关闭顺序：

1.  停止接纳新的用户消息、模型请求和工具任务。
2.  停止所有 Session 正在进行的前台回复。
3.  取消所有 Session 的未完成异步任务。
4.  终止这些任务关联的本地进程及其子进程。
5.  收集任务和进程的最终状态，保存成功、失败、取消、未执行或结果未确认等事实。
6.  等待进程、输出采集、退出监视和其他后台任务完成资源回收。
7.  排空 Session Store，确认必要的持久化提交完成。
8.  关闭 Runtime 和应用宿主。

终止请求、任务取消请求和实际资源回收是不同事实。只有清理和必要提交完成后，才进入正常关闭完成状态。

关闭时，AgentHost 等待 Worker 结束当前轮次、等待任务与进程监视完成，再核对本次打开的会话 journal。若仍有未确认的清理或提交，应用记录具体原因并以错误状态退出。

## 4. 程序重启后的恢复

重启后只恢复持久化的 Session 历史、任务结果和必要的终态事实，不恢复旧 OS 进程，不自动重跑工具，也不自动发起模型请求。

尚未闭合的 `function_call` 按最后确认的持久化事实恢复：

- 尚未完整接纳的模型响应不产生工具调用。
- 已接纳但尚未开始执行的调用标记为 `NotExecuted`。
- 已开始执行但没有可靠结果的调用标记为 `Unconfirmed`。
- 结果已经保存但尚未追加协议历史的调用，使用真实结果补齐。
- 已经追加结果的调用不重复处理。

恢复结果通过原始 `call_id` 配对并持久化，避免悬空调用和重复执行。

## 5. 参考

- Agentelier main：`crates/ui/navigation/sessions/src/indicator.rs`
- Agentelier main：`crates/ui/chat/session/src/selection.rs`
- Agentelier main：`crates/agent/session_store/src/sessions.rs`
- Agentelier main：`crates/agent/session_store/src/sessions/journal.rs`
- Agentelier prototype：`docs/design/native-async-tools/05-interaction-and-integration.md`
- Agentelier prototype：`plans/native-async-tools/13-cross-turn-continuation.md`
