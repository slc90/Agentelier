# BRP 调试

`cargo dev` 编入 BRP。开发版从 EXE 所在目录下的 `config/config.ron` 读取设置，支持以下选项。

| 选项 | 默认值 | 用途 |
| --- | --- | --- |
| `brp_enabled` | `true` | 是否启动 BRP 服务 |
| `brp_port` | `15702` | Main World 的 BRP 端口 |
| `brp_render_port` | `15703` | Render World 的 BRP 端口 |

两个端口须互不相同，且在 `1024..=65534` 内。标准 Release 使用默认 Cargo feature，编译时排除 BRP。Release 可以读取含旧 BRP 字段的配置，生成或保存的配置只包含应用通用设置。

## 在后台调试

开启 BRP 后，主窗口和启动演出默认在后台显示。用 BRP 打开辅助窗口、重复打开或从托盘恢复主窗口时，原前台窗口继续接收键盘输入。主动点击应用仍可正常使用。需要手动前台启动时可在启动前设置环境变量 `BRP_EXTRAS_WINDOW_FOCUSED=true`。

调用 `agentelier/window_placement` 可核对各原生窗口是否可见、是否在前台及是否排在前台窗口之后。系统暂时没有前台窗口时，层级比较返回 `null`。

使用应用内的 Custom Pointer 操作界面，截图和查询无需移动系统鼠标。操作结束后调用 `brp_extras/pointer_control` 的 `release`，再用 `status` 确认阶段为 `inactive` 且没有输入错误。

原生窗口在后台时，Widgetry 滑块会忽略常规输入。此时 BRP 的自定义指针点击和拖动按落点提交数值，已取得应用内焦点且设有步长的滑块可使用方向键。每次变化按一次确定值处理，不能据此判断原生鼠标的抓取偏移或连续拖动事件。窗口处于前台时仍走控件自带的交互。

## 定位 UI

在 Main 端口调用 `agentelier/list_entities`。例如传入 `{"scope":"settings"}` 列出设置窗口当前已登记的 UI Entity。已知键时用 `agentelier/resolve_entity` 直接查找，例如 `{"scope":"settings","key":"scale.option/125"}` 查询 125% 选项的 row Entity。窗口关闭或选项尚未绑定时，结果中的 `entity` 为 `null`。

| 作用域 | 可定位的 UI |
| --- | --- |
| `main` | 主窗口、工作区、会话侧栏切换按钮 `workspace.sidebar_toggle`、登录和设置入口 |
| `chat` | 聊天区 `area`、侧边栏滚动区、项目区开关、创建入口、项目行 `project/<项目标识>`、行内操作菜单 `project/<项目标识>/menu`、重命名项 `project/<项目标识>/rename`、新聊天按钮 `project/<项目标识>/new`、组内列表 `project/<项目标识>/sessions` 和会话行 `session/<会话标识>` |
| `project.create` | 创建项目窗口、名称输入框、创建、取消、标题栏关闭按钮和失败原因 |
| `project.rename` | 重命名窗口、预填当前名称的输入框、保存、取消、标题栏关闭按钮和失败原因 |
| `session.rename` | 会话重命名窗口、预填名称的输入框、保存、取消、标题栏关闭按钮和失败原因 |
| `project.directory` | 工作目录设置窗口、待保存路径、浏览、清除、保存、取消和失败原因 |
| `project.directory.picker` | 项目文件夹选择窗口、地址栏、目录列表、导航、确认和取消 |
| `settings` | 设置窗口、归档管理按钮、缩放控件、下拉层、已绑定的选项和状态反馈，Splash 开关 `splash.toggle` 及保存反馈 `splash.feedback`，语音、麦克风、声纹开关与反馈，以及 `speaker.enroll` 和 `speaker.clear` |
| `settings.archive` | 归档管理窗口、名称搜索框、项目筛选器、分组和会话行 |
| `login.directory` | 登录目录选择器、路径和搜索输入框、目录内容、导航、状态和确认或取消入口 |
| `login.authorization` | 浏览器授权窗口、状态、链接控件和复制入口 |
| `login.error` | 登录错误窗口、错误提示和关闭入口 |
| `models.error` | 模型列表读取失败窗口和错误详情 |

## 调用方法

`agentelier/chat_projects` 按显示顺序返回项目 ID、名称、创建时间、默认目录，以及项目区和各行的展开状态。`agentelier/project_open_create` 打开创建窗口，`agentelier/project_confirm_create` 提交当前输入，`agentelier/project_cancel_create` 放弃输入并关闭窗口。

`agentelier/project_open_rename` 按项目标识打开重命名窗口，`agentelier/project_confirm_rename` 保存输入的名称，`agentelier/project_cancel_rename` 放弃编辑。

会话行的操作按钮和重命名项位于 `chat` 作用域，键为 `session/<会话标识>/menu` 和 `session/<会话标识>/rename`。`agentelier/session_open_rename` 接收 `session_id` 并打开名称编辑框。`agentelier/session_confirm_rename` 保存当前输入，`agentelier/session_cancel_rename` 放弃修改。

在项目行菜单中用 `project/<项目标识>/directory` 定位「设置工作目录」，也可以用 `agentelier/project_open_directory` 传入 `project_id` 打开。`agentelier/project_directory_state` 返回当前编辑状态。浏览、清除、保存和取消分别对应 `project_browse_directory`、`project_clear_directory`、`project_save_directory` 和 `project_cancel_directory`，均位于 `agentelier/` 下。进入项目新聊天后，`agentelier/chat_state` 的 `draft_directory` 返回准备时复制的路径，`chat` 下的 `draft.directory` 对应其显示文本。打开会话后用 `session.directory` 定位只读路径。

`agentelier/chat_prepare` 可带 `project_id` 准备项目聊天，省略时准备独立聊天。`agentelier/chat_state` 返回当前项目归属、会话、输入和接纳错误。`agentelier/chat_submit` 发送输入框中的消息。`agentelier/chat_sessions` 按最近聊天时间倒序返回摘要，每条包含归属项目 ID、等待状态 `waiting` 和未读状态 `unread`。独立会话的 `project_id` 为 `null`。`chat_projects` 的每个项目用 `unread` 汇总其子会话的未读提示。

在 `chat` 作用域中用 `session.title` 定位底栏的当前会话名称。用 `channel.selector`、`channel.codex`、`channel.api` 定位聊天渠道选择器和两个选项，`channel.fixed` 对应接纳后的只读渠道。`agentelier/chat_set_channel` 接收 `channel` 值 `codex` 或 `api`。用 `agentelier/chat_state` 的 `channel` 和 `read_only` 核对当前渠道和锁定状态。

侧栏截断标题的浮层显示时，可以用 `chat` 下的 `session.title_tooltip` 定位。

打开会话后，用 `session/<会话标识>/message/<消息标识>/avatar` 定位用户消息或助手回复的头像。

在 `chat` 作用域中，`transcript.scroll` 对应聊天滚动区。用 `agentelier/chat_reading_position` 读取布局后的垂直偏移、最大偏移（逻辑像素）及是否跟随底部。

`agentelier/chat_transcript` 跳过独立的工具动作行。结果中的 `preparing` 表示助手行正在等待会话发出首个回复请求。该行的实体和头像沿用到实际回复首行。

`agentelier/chat_session_context` 接收会话 `id`。它返回固定模型、上下文容量、执行阶段、持久发送限制和本次运行中最近一次计量的 `current_tokens`。查询无需切换到该会话。

在聊天框输入 `/` 时，在 `chat` 作用域中用 `command_completion` 和 `command_completion/status` 定位补全面板和候选。`agentelier/chat_state` 的 `command_completion` 返回当前命令候选。发送 `/status` 后，用 `status`、`status.context`、`status.five_hour` 和 `status.week` 定位状态卡和进度条。用 `status.quota_hint` 定位额度提示。`agentelier/chat_status_report` 返回当前可见的读数和填充比例。API 卡片的 `five_hour`、`week` 和 `usage_hint` 均为空。`usage_operation`、`usage_loading` 和 `usage_cached` 反映账号的共享查询状态，便于核对打开 API 卡片没有触发新的额度查询。

`agentelier/chat_compact` 提交当前输入框的草稿。在当前打开的已有会话空闲时，Agent 先压缩已保存的上下文，再接纳草稿并发出普通请求。返回 `true` 表示提交已受理，可以通过 `chat_session_context` 和 `chat_compaction_motion` 查看后续进度。空草稿、新会话和忙碌会话会返回 `false`。

`agentelier/chat_reply_motion` 返回当前回复的单个动作及图集帧。没有回复动作时返回 `null`，此时后台工具仍可能在运行。

`agentelier/chat_tool_motion` 返回当前会话可见的工具动画，包含动画实体 `entity`、会话 `session`、动作 `action` 和图集帧 `frame`。没有可见的工具动画时返回 `null`。

`agentelier/chat_compaction_motion` 返回当前聊天区可见的压缩动作、角色帧及其 Session、Turn 和压缩请求标识。压缩失败时，`scatter_frame` 返回飞散纸张图层的帧。在 `chat` 作用域中可用 `session/<会话标识>/compaction/<请求标识>` 定位提示行。

在设置窗口点击 `archives.manage` 打开归档管理。也可调用 `agentelier/settings_archive_open` 打开，再用 `agentelier/settings_archive_state` 查看当前筛选条件和可见会话。

在 `settings.archive` 作用域点击 `session/<会话标识>/unarchive` 可取消该行归档。`agentelier/settings_archive_unarchive` 接受同一行的 `id`，写入错误显示在管理窗口的 `feedback` 中。通过 `session/<会话标识>/delete` 或 `agentelier/settings_archive_delete` 打开删除确认，再调用 `agentelier/chat_confirm_delete` 确认或 `agentelier/chat_cancel_delete` 取消。

用 `brp_list_agent_tools` 查看方法名、参数与返回值，再用 `brp_execute` 调用。例如 `agentelier/settings_open` 打开设置或请求激活现有窗口，`agentelier/settings_set_scale` 接收 `{"scale_factor":1.25}` 并保存缩放。缩放仅接受 `1.0`、`1.25`、`1.5` 和 `2.0`，值不合规时返回参数错误，保存失败时返回错误并保留原比例。

登录方法使用同一套目录选择、凭据检查、浏览器授权和取消流程。`agentelier/login_state` 返回账号和流程状态，确认目录后检查已有凭据的阶段为 `checking_credentials`，授权链接展示后为 `waiting_for_browser`。`agentelier/ui_focus` 返回当前 keyboard focus 对应的 Entity ID，`agentelier/agent_state` 返回后台 Agent 的生命周期状态。`agentelier/tray_status` 返回 Windows 托盘的初始化状态。`agentelier/app_close` 与托盘关机项共用正常退出请求，等待后台任务收尾后退出应用。

`agentelier/settings_get_splash` 读取下次启动时是否播放 Splash。`agentelier/settings_set_splash` 接收 `{"enabled":false}` 这样的参数，保存开关状态并返回配置是否有变化。

`agentelier/model_error_dismiss` 确认并关闭模型列表读取失败的 MessageBox。

`agentelier/main_window_close` 请求隐藏主窗口，`agentelier/main_window_restore` 请求恢复已隐藏到托盘的主窗口。可以在 `main` 作用域使用 `window.close` 定位关闭按钮，使用 `window.native` 查询同一主窗口的可见性。

`agentelier/startup_state` 返回启动演出的阶段和两扇窗口的可见性、焦点状态。Splash 存在期间可通过 `splash` 作用域的 `window.native`、`window.camera` 和 `window.root` 定位窗口、相机和画面。

## 检查收藏和桌面标记

用 `agentelier/space_search` 传入 `query`、`folder`、`offset` 或 `refresh` 检查[个人资料库](../助手/个人资料库.md)。`agentelier/space_change` 共用收藏写入逻辑，调试内容来源限本地绝对路径和文字。改动会保留在当前资料库。

`agentelier/doodle_show` 接受 `{"mark":{"shape":{"circle":[400,300,40]},"ms":5000}}` 这样的参数。`agentelier/doodle_state` 显示位置和窗口样式。`agentelier/doodle_snapshot` 只导出透明标记层，`agentelier/doodle_clear` 清除所有会话的标记和待播提示。

## 检查媒体菜单

从 `agentelier/chat_artifact_images` 或 `agentelier/chat_artifact_audio` 取得 `entity`，传给 `agentelier/chat_artifact_copy` 可复制媒体，传给 `agentelier/chat_artifact_save_as` 可打开另存窗口。也可以右键点开媒体菜单，在 `chat.artifact.save` 作用域定位 `copy` 和 `save.as`。复制会写系统剪贴板，返回 `true` 表示已开始，最终结果见日志或卡片下方的错误提示。

## 区分模型等待和显示等待

开发版启用 BRP 后，可在日志中从「界面已提交聊天消息」按会话标识找到「发送会话模型请求」，再按 `response` 关联首段正文、主窗口首个正文帧和完成帧。窗口帧要求主交换链已提交，回复正文的字形中心处在可见裁剪范围内。它不计入显示器扫描和前台窗口遮挡。

`bytes` 为当前正文的 UTF-8 字节数。`stream_ms` 从第一个正文帧算到最后一次可见正文长度变化。适合用持续可见的单段纯文字做对照。切换会话、回复滚出画面、语音或混排媒体时可能没有完整记录。工具日志的 `execution_us` 只包括处理器实际执行时间，拒绝执行时为空。

## 静音检查播放进度

启动开发版前，在本次启动进程中设置 `AGENTELIER_MUTE_AUDIO=1`。助手语音仍做本机合成并由播放设备计时，输出缓冲区标记为静音。聊天音频也以零音量播放。此设置仅在启用 BRP 的构建生效，不改系统音量或用户保存的语音开关。

## 检查水彩指针

`agentelier/ui_cursors` 返回已绑定的指针、图集尺寸、落点、帧数、帧时长和原生窗口当前帧。把返回的 `intent` 和从 0 开始的 `index` 交给 `agentelier/ui_cursor_frame`，可单独读取一帧的 Base64 PNG。应用内截图不包含系统鼠标，BRP 的独立指针也不会改变用户的原生鼠标位置或模拟原生鼠标持有的拖动状态。

在 `main` 作用域中，`codex.update` 指向标题栏的版本提示。未发现新稳定版、仍在检查或检查失败时，它的 `Display` 为 `None`。

## 检查助手动作

`main` 下的 `window.background` 和 `window.background.camera` 对应助手和画布相机。用 `agentelier/portrait_state` 观察当前动作、部位 `spot`、局部位移 `pull`、互动反馈 `warmth` 和 `teasing`。`gaze`、`head` 和 `tilt` 分别表示视线、头部朝向和侧倾。`lamp` 表示灯光增量。`reaction` 和 `gesture` 是本轮 Decisions 的选择。`send_ms`、`headers_ms` 和 `decision_ms` 分别表示从接纳表情请求到开始发送、收到响应头和结束的累计毫秒数。`processing_ms` 是服务端报告的处理时长，包含在等待响应的时间中。未到达的阶段和缺失的服务端耗时显示为空。`speech`、`brightness`、`accent`、`mouth` 和 `mouth_form` 可对照当前语音与嘴形。

`pencil_tip` 是 1920 × 1080 插画画布上的当前笔尖中心。

## 检查语音设置

`agentelier/settings_get_voice` 读取下次启动的语音开关。`agentelier/settings_set_voice` 接收 `{"enabled":true}` 并返回保存值是否改变。`agentelier/voice_state` 读取本次运行的状态，取值为 `disabled`、`starting`、`ready`、`synthesizing` 或 `playing`。语音故障弹窗使用 `voice.error` 作用域，`agentelier/voice_error_dismiss` 接收 `{"disable_voice":true}`，保存关闭选择并完成退出。

`agentelier/settings_get_speaker_filter` 读取声纹过滤开关，`agentelier/settings_set_speaker_filter` 保存过滤选择。未录入声纹时无法启用。

`agentelier/settings_get_microphone` 读取全局麦克风开关。`agentelier/settings_set_microphone` 接收 `{"enabled":true}`，保存并立即应用，返回保存值是否改变。
