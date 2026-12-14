# Rhai 接入与函数注册

助手要观察窗口、计算点击位置，再执行几个连贯动作时，可以把本地步骤写成一段 Rhai。`computer_execute` 把脚本送到发起会话的解释器。脚本调用注册在解释器里的 Rust 函数，桌面驱动和 UI Automation 工作线程执行实际操作。

```mermaid
flowchart LR
    Model[助手] -->|script 参数| Tool[computer_execute]
    Tool -->|取得桌面许可后执行| Engine[会话 Rhai Engine]
    Engine <-->|变量与函数定义| State[Scope 与函数 AST]
    Engine -->|已注册函数| Bindings[Rust 适配层]
    Bindings --> Desktop[桌面驱动]
    Bindings --> UIA[UI Automation 工作线程]
    Bindings -->|返回值和错误| Engine
    Engine -->|文字和可选截图| Tool
    Tool -->|工具结果| Model
```

## 把两次工具调用接在一起

让助手从工具声明直接取得看屏和指路所需的调用方式。已知唯一完整窗口标题时，脚本可以直接截取目标。目标有歧义时，先枚举窗口再按标识操作。按任务读取键鼠、标记或控件操作说明，例如只需要了解事件订阅与等待时，调用 `computer_help("events")`。各主题也可合并成完整手册。

会话首次运行 Computer Use 时创建 `Engine`、变量 `Scope` 和保存函数定义的 AST。每次调用用现有 `Scope` 编译本次脚本，再将上次保存的函数定义与本次脚本合并执行。调用成功后只保存函数定义，下一次调用可以继续使用变量或函数，之前的顶层动作不会重放。语法错误在执行前返回。执行中途失败时，已经发生的桌面动作和已经写入的变量保留，失败脚本里的新函数不会发布。

取得桌面许可后，每次执行单独建立取消令牌、截止时间、输出缓冲和输入记录，并从会话取出最近一次截图的坐标映射及 UIA 客户端。执行前用 `Engine::set_default_tag` 传入本次执行上下文，执行离开时清除。运行时将取消信号传给正在计算、等待控件或执行输入的脚本。Rhai 进度回调在计算过程中检查取消和期限，原生函数在调用桌面侧之前做同样的检查。工作线程完成输入收尾后交回结果。

## 注册函数时绑定名称与参数

创建解释器时，由 Computer Use 的 Rust 适配层集中注册函数。`register_fn` 的名称和参数类型定义脚本侧调用方式。同名函数可以按参数区分，例如 `mouse_move(x, y)` 接收屏幕坐标，`mouse_move(id, x, y)` 接收指定窗口的局部坐标。

```rust
engine
    .register_fn("capture_window", capture_window)
    .register_fn("screen_at", screen_at)
    .register_fn("mouse_move", mouse_move)
    .register_fn("mouse_move", mouse_move_in_window);
```

原生函数通过 `NativeCallContext` 取出本次执行上下文，将脚本里的窗口标识、坐标、按钮或按键名称解析成驱动所需的类型，再将驱动结果转成字符串、数组或 Map。UI Automation 走同一层注册，其适配函数转交请求给会话的 UIA 工作线程，并返回控件引用或结构化结果。窗口和控件引用由各自的执行侧解析。

以 `capture_window` 为例，`with_run` 统一读取上下文、检查取消和期限，并把驱动错误转成脚本可捕获的错误。捕获成功后，`run.scan` 保留图片和坐标映射，并返回脚本可读的截图信息。

```rust
fn capture_window(ctx: NativeCallContext<'_>, id: ImmutableString) -> ScriptResult<Map> {
    with_run(ctx, |run| {
        let capture = desktop::capture_window(window_id(&id)?)?;
        Ok(run.scan(capture))
    })
}
```

## 指给用户看

讲解按钮位置时，先把截图上的目标换算到窗口局部坐标，再将标记与窗口身份一起交给桌面绘制线程。脚本在标记受理后就交还桌面许可，让用户能在讲解过程中操作。窗口平移时沿用局部位置，原有布局失效时结束标记，下一步重新观察控件。

如果助手要说“先看这里，再看旁边”，先为两个位置分别约定语段。把会话和轮次作为匹配条件，避免其他会话开口时触发提示。语音播放线程根据设备进度通知绘制线程落笔，自己继续填充音频。语音结束时为已显示的标记留出阅读时间，丢弃未触发的提示。用户清屏后，即使语音继续，也不再重放这些笔迹。

让主窗口按当前会话读取落笔与收笔的时机。说话时保留口型和语气，讲完再抬眼等候。桌面上的笔迹独立计时，主窗口隐藏后仍能按时撤下。

## 助手用函数观察，再根据结果行动

助手先用 `windows()` 选出目标窗口的 `id`。第一段脚本把已选定的窗口标识存入会话变量，激活窗口并获取画面。下面的窗口标识由实际枚举结果填入。

```rhai
let target = "<窗口 id>";
activate(target);
capture_window(target)
```

`capture_window` 的返回值含截图尺寸和捕获范围。图片字节由执行上下文持有，作为工具附件发回。调用取得多张截图时，最后一张和它的坐标映射用于反馈。`print`、脚本的非空返回值和错误说明共用每次调用 16 KiB 的 UTF-8 文字预算。输出过长时，先为错误原因和截断提示预留空间，再按 UTF-8 字符边界截取其余文字。

收到截图后，假设助手在图中选中像素 `(120, 80)`，就可以在下一次调用中复用 `target`，用 `screen_at` 换算真实屏幕位置，点击后再截图确认。

```rhai
activate(target);
let point = screen_at(120, 80);
mouse_move(point.x, point.y);
click("left");
capture_window(target)
```

窗口边界变化使映射失效时，`screen_at` 抛出带 `code` 和 `message` 的桌面错误，脚本可用 `try/catch` 读取。未处理的错误终止调用，助手可以根据错误原因重新截图。取消和执行超时继续交由工具运行时处理。

需要按控件操作时，可以在同一窗口改用 `uia_window_root` 和 `uia_tree`。语义接口返回 `ok` 和 `data`，控件不可用等失败通过 `error` 返回。根据结果来源可进一步读取 `source` 和适用的快照 `generation`。

```rhai
let root = uia_window_root(target);
if root.ok {
    let tree = uia_tree(root.data.ref);
    if tree.ok {
        print(tree.data.nodes);
    } else {
        print(tree.error.message);
    }
} else {
    print(root.error.message);
}
```
