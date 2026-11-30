# Windows 系统托盘

系统托盘给后台运行的应用提供两个入口。单击托盘图标恢复主窗口，右键菜单中的红色关机图标发起正常退出。主窗口收到关闭请求后，只有在托盘可用时才隐藏。窗口隐藏期间，Agent 和界面后台任务继续工作。功能需求见 `docs/features/系统托盘.md`。

```mermaid
flowchart LR
    Assets["应用图标资源"] --> Exe["EXE 图标资源"]
    Assets --> WindowIcon["主窗口和任务栏图标"]
    Assets --> Tray["Widgetry 原生托盘"]
    Tray -->|确认不可用| Fatal["记录错误日志后 panic"]
    PrimaryClose["主窗口关闭请求"] --> Visibility["主窗口可见性处理"]
    Tray -->|就绪状态与左键事件| Visibility
    Visibility --> Primary["原有主窗口"]
    Tray -->|右键菜单关机项| Shutdown["正常退出请求"]
    Shutdown --> Host["AgentHost 与 JobManager 收尾"]
    Host -->|最终 AppExit| End["释放托盘并退出进程"]
```

`ui/assets` 管理应用选定的图案。EXE 资源写入可执行文件，运行时的图标由 Widgetry 写入主窗口和任务栏。通知区域的图标与菜单属于 Widgetry 创建的原生托盘实例，由 `ui/bootstrap` 在启动时装配。三个位置各自使用对应的资源入口，因此可以先验收文件和窗口图标，再接入原生托盘。

托盘只负责原生呈现、就绪状态和事件转发。`ui/bootstrap` 处理主窗口可见性，并将关机菜单意图交给现有 `AgentHost` 收尾流程。隐藏路径只操作现有主窗口，退出路径负责结束后台工作和释放托盘。使用独立的正常退出请求，使右键菜单与 `agentelier/app_close` 都能走完收尾，主窗口关闭则可以单独接入隐藏路径。

托盘是应用的必需能力。确认不可用时，宿主记录错误日志后立即 `panic`。

## 执行顺序

1. `01-为程序文件和主窗口接入应用图标.md`
2. `02-从系统托盘正常退出应用.md`
3. `03-通过系统托盘隐藏与恢复主窗口.md`
