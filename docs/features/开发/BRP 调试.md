# 用 BRP 在后台调试 Agentelier

用 [Bevy Remote Protocol 调试入口](../../design/工程/BRP%20登记.md)连接正在运行的开发版。可以在保留前台窗口的同时，通过应用内的指针、键盘输入、截图和状态查询观察真实界面。[按任务查方法](BRP%20方法.md)列出了应用发布的业务入口。

## 启动和连接

1. 在仓库根目录打开 PowerShell 7。若要试播语音或音频，先在本次开发进程中设置 `$env:AGENTELIER_MUTE_AUDIO = '1'`。助手语音仍合成并由设备计时，输出静音，聊天音频以零音量播放。这个选项只用于带 BRP 的构建，**不会关闭麦克风**。
2. 执行 `cargo dev`。用 `brp_status` 确认连到本工作区的实例，用 `brp_list_agent_tools` 取得方法、参数和结果结构。本文的业务方法都带 `agentelier/` 前缀。
3. 用 `brp_execute` 调用 `agentelier/window_placement`。窗口可见时，`foreground` 表示它是否正在前台，`behind_foreground` 表示是否在前台窗口之后。系统没有可比较的前台窗口时后者为空。检查启动演出时另看 `agentelier/startup_state`。

连不上时，检查可执行文件旁的 `config/config.ron`。默认 `brp_enabled` 为 `true`，主世界 `brp_port` 为 15702，渲染世界 `brp_render_port` 为 15703。两个端口须不同，范围为 1024 至 65534。修改后重启。

开启服务时，启动演出和主窗口默认在后台显示。调试时打开、重复打开辅助窗口或恢复主窗口也会保留前台焦点。手动点击应用可正常使用。需要手动前台启动时，可在启动前设 `BRP_EXTRAS_WINDOW_FOCUSED=true`。

## 用设置窗口检查一次交互

1. 在主世界调用 `agentelier/list_entities`，传 `{"scope":"main"}`。找到 `settings.entry`，用 BRP 指针点击，观察设置窗口。只需准备窗口时也可调用 `agentelier/settings_open`。
2. 以 `settings` 为作用域列举实体。展开 `scale.selector` 后，用 `agentelier/resolve_entity` 和 `{"scope":"settings","key":"scale.option/125"}` 找 125% 选项。若 `entity` 为空，检查窗口和列表项是否已创建、可见并绑定。
3. 用 `brp_extras_screenshot` 核对弹出位置、字体与选中项。若要验证保存，可点击目标比例，随后查询 `agentelier/settings_get_scale`，观察界面重新排版。更改会保存。遇到写入错误，核对原比例和 `scale.feedback`。
4. 关闭设置，再查一次窗口与焦点。界面有延迟更新时，分别检查输入后最早能取得的帧和稳定后的结果。

输入文字和按键前先让目标获得应用内焦点，用 `agentelier/ui_focus` 核对。验证滚动和拖动需实际发送滚轮或拖动输入。后台滑块会按指针落点设值，有步长时也可聚焦后按方向键。自定义指针与系统鼠标独立，无法验证原生抓取偏移、窗口缩放和跨应用焦点交接。

## 看聊天和助手的变化

业务调用返回成功只说明操作已被接收。`chat_submit` 会真实发送当前草稿，调试时先检查 `chat_state` 的会话、通道、草稿和附件。以下方法名省略 `agentelier/`。

| 现象 | 观察方法 |
| --- | --- |
| 回复区一直在等待 | `chat_transcript` 的 `preparing` 表示首个请求发出前的准备。结合 `chat_state` 的 `feedback` 和 `chat_session_context` 的执行阶段判断 |
| 消息数和动画数对不上 | `chat_transcript` 跳过独立工具行。分别看 `chat_reply_motion`、`chat_tool_motion`、`chat_compaction_motion`。回复结束后工具仍可继续运行 |
| 切换后滚动位置变化 | 在 `chat` 下找 `transcript.scroll`，看 `chat_reading_position` 的偏移、最大偏移和底部跟随。布局完成后再核对 |
| 背景助手出现反应 | 在 `main` 下找 `window.background`。`portrait_state` 的 `spot`、`pull`、`warmth`、`teasing` 反映互动，`gaze`、`head`、`tilt` 反映视线和姿势。`pencil_tip` 用 1920 × 1080 插画坐标 |
| 表情晚到 | `reaction` 和 `gesture` 记录选择。`send_ms`、`headers_ms` 和 `decision_ms` 均从接纳表情请求起算。服务端 `processing_ms` 已包含在等待时间中，缺失时为空 |
| 播音或口型没有变化 | `settings_get_voice` 读下次启动的偏好。`voice_state` 读本次运行的禁用、启动、就绪、合成或播放状态。对照 `portrait_state` 的 `speech`、`mouth`、`mouth_form` 与 `accent` |
| 截图里没有系统光标 | `ui_cursors` 给出落点、图集和当前帧。将 `intent` 与从零开始的 `index` 传给 `ui_cursor_frame` 读取单帧 PNG |

### 区分模型等待和显示等待

在可执行文件旁的 `logs` 里，按会话找到「界面已提交聊天消息」和「发送会话模型请求」。再按 `response` 关联首段正文、首个正文帧与完成帧。`execution_us` 只包括工具处理器的执行时间，未执行时为空。

呈现帧要求主窗口已提交画面，且有可见字形的中心落在裁剪区内。它不计显示器扫描时间和前台窗口遮挡。`bytes` 记录正文的 UTF-8 字节数，`stream_ms` 记录首个正文帧到最后一次可见正文长度变化的间隔。用一直可见的单段文字对照。切换会话、滚出视区、语音和混排内容可能缺少完整记录。

## 观察独立窗口与系统交互

- **录音**可在 `settings` 下查看 `microphone.feedback`、`speaker.enroll` 和 `speaker.clear`。开关偏好与实际录音状态分开查看。启用前注意[收音与发送条件](../助手/麦克风与声纹.md)。
- **媒体**可用右键菜单作用域 `chat.artifact.save` 中的 `copy` 和 `save.as`。静态图片另有 `edit`。复制开始后看卡片下方和日志，核对最终是否成功。复制会改写系统剪贴板。
- **桌面标记**可给 `doodle_show` 传 `{"mark":{"shape":{"circle":[400,300,40]},"ms":5000}}`。用 `doodle_state` 看位置、透明度和窗口样式，`doodle_snapshot` 仅导出标记图层。`doodle_clear` 会清除所有会话的标记和待播提示。

## 结束调试

调用 `brp_extras/pointer_control`，先传 `{"action":"release"}`，再传 `{"action":"status"}`。`draining` 表示还在释放，等到 `phase` 为 `inactive` 并检查 `last_error`。仅有 `busy=false` 无法确认结果。

用 `agentelier/app_close` 请求正常退出，等待进程结束。`agentelier/main_window_close` 只会把主窗口收进托盘。

[方法索引](BRP%20方法.md) · [如何构建开发版](../../design/工程/开发构建.md) · [界面验证规则](../../../rules/gui-debugging.md)
