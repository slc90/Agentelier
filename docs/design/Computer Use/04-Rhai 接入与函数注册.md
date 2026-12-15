# 两次桌面脚本之间会保留什么

[解释器](../../../crates/agent/runtime/src/tools/computer.rs)按会话创建。首次调用建立 Rhai `Engine`、变量 `Scope`、函数 AST 和桌面状态。这样可以在第一段脚本枚举窗口，等助手看过结果，再沿用同一个标识检查目标。

| 寿命 | 持有的内容 |
| --- | --- |
| 会话在本次运行期间 | 变量、成功发布的函数、窗口标识、最近交付的截图映射和按需创建的 UI Automation 客户端 |
| 单次调用 | 本次任务身份、取消令牌、截止时间、输出缓冲、动作序号和本次最后取得的截图 |
| 整个应用 | 跨会话的桌面访问许可、尚待释放的输入和桌面标记服务 |

有了历史调用和结果，重启后可以继续对话。解释器环境不会从历史脚本重放。需要重新取得窗口和控件引用。

## 先编译，再执行

本次脚本用当前作用域编译，语法错误不会执行首条语句。编译成功后把保存的函数和新脚本合并，执行本次顶层语句。成功返回并完成输入清理后只保留函数定义。执行中途失败不会发布新函数，但已经写入的变量和实际桌面变化会留下。

每次执行用 `Engine::set_default_tag` 传入本次上下文。`print` 和进度回调使用相同的上下文，结束时解除绑定。[原生调用](../../../crates/agent/runtime/src/tools/computer/native.rs)通过 `NativeCallContext` 取得它，调用前后检查中断。普通桌面错误可以由脚本捕获并读取 `code` 与 `message`，取消和超时会停止执行。

## 哪些说明随请求发送

`computer_execute` 的声明只给出主要观察手段和常用入口。`computer_help()` 返回[完整手册](../../../crates/agent/runtime/src/tools/computer/help.rs)。按主题查询可缩短结果，未知主题会列出有效名称。

| 主题 | 实际注册位置 |
| --- | --- |
| `capture` | [窗口枚举、激活、截图和坐标换算](../../../crates/agent/runtime/src/tools/computer/native.rs) |
| `input` | [鼠标和拖动](../../../crates/agent/runtime/src/tools/computer/mouse.rs)、[键盘](../../../crates/agent/runtime/src/tools/computer/keyboard.rs) |
| `doodle` | [添加和清除标记](../../../crates/agent/runtime/src/tools/computer/doodle.rs) |
| `visual` | [控件截图、缩放、坐标、取色、点击和等待](../../../crates/agent/runtime/src/tools/computer/visual.rs) |
| `uia`、`controls`、`events` | [控件、语义操作、事件和快照](../../../crates/agent/runtime/src/tools/computer/uia.rs) |
| `limits` | [执行时间、输出和桌面占用](01-会话调用与桌面控制.md) |

同名函数按参数类型和个数区分。比如 `mouse_move(x,y)` 使用屏幕物理坐标，`mouse_move(id,x,y)` 使用窗口局部坐标。模型看到的截图还需要[像素换算](02-窗口截图与键鼠输入.md)，不能直接把缩放后的位置传给鼠标。
