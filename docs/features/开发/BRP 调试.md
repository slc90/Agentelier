# 开发版调试入口

- `cargo dev` 启动的[开发版](../../design/工程/开发构建.md)支持 Bevy Remote Protocol，是否开启服务取决于启动配置。
- 未启用 BRP 的普通构建和标准 Release 不提供调试入口，可读取含 BRP 字段的配置，保存时只写通用设置。
- BRP 配置位于可执行文件旁的 `config/config.ron`，修改后下次启动生效。
- `brp_enabled` 默认开启，`brp_port` 默认使用 15702 连接主世界，`brp_render_port` 默认使用 15703 连接渲染世界。
- 两个端口须不同，范围均为 1024 至 65534。
- `brp_status` 可核对当前连接的工作区和运行实例。
- `brp_list_agent_tools` 提供[业务方法](BRP%20方法.md)的名称、用途、参数和返回值结构。
- `brp_execute` 使用带 `agentelier/` 前缀的完整业务方法名。
- 业务操作复用正常前置条件，提交成功只表示已受理，后续状态和结果由相应查询或界面反映。

## 实际影响

- 调试操作使用运行实例的账号、设置、文件、会话、设备和系统剪贴板。
- 发送聊天、提交图片编辑、执行记忆整理等操作可能实际调用模型并消耗额度。
- 账号恢复与正常续期照常进行，切换账号、重新授权或改动现有凭据遵守[登录状态保护](../../../rules/project-context.md#登录状态保护)。
- 带 BRP 的构建在 `AGENTELIER_MUTE_AUDIO` 为 `1` 时静音播放，助手仍执行合成并按设备进度计时，媒体音频按零音量播放。
- 静音不关闭[麦克风](../助手/麦克风与声纹.md)，收音与提交仍按实际开关和目标状态决定。

# 窗口与焦点

- 开启 BRP 服务时，启动演出、主窗口和新开的辅助窗口默认在后台显示，不抢焦点，也不置顶。
- 重复打开辅助窗口、通过 BRP 从托盘恢复主窗口，或通过 Bevy 最大化、最小化和还原后台窗口时，原前台应用保留焦点。
- 手动点击应用窗口仍可聚焦。点击托盘图标时按[托盘恢复规则](../工作区/系统托盘.md#恢复主窗口)处理。
- 运行 `cargo dev` 前将 `BRP_EXTRAS_WINDOW_FOCUSED` 设为 `true` 可关闭本次运行的后台策略，允许前台启动和后续窗口激活。
- `window_placement` 的 `foreground` 表示目标是否位于前台，`behind_foreground` 表示是否排在前台窗口之后。
- 缺少可比较的前台窗口时，`behind_foreground` 为空。
- 应用内键盘焦点由 `ui_focus` 单独返回，文字和按键输入以应用内目标焦点为准。

## 实体定位

- 主世界按作用域 `scope` 和稳定语义键 `key` [登记当前实体](../../design/工程/BRP%20登记.md)。
- `list_entities` 可按作用域列举，`resolve_entity` 返回当前绑定的 `entity`，目标尚未绑定或已移除时返回空值。
- 动态列表按业务标识定位，替换、重新绑定、解绑或销毁后不再返回旧实体。
- `main` 包含 `window.background`、`settings.entry`、登录入口和工作区控件。
- `settings` 包含 `scale.selector`、展开后绑定的比例选项、`scale.feedback`、`microphone.feedback`、`speaker.enroll` 和 `speaker.clear`。
- `settings` 中的 `voice.model.trigger` 打开语音模型列表，`voice.model.option/ZonoMini` 和 `voice.model.option/Breeze` 标识对应选项。
- `chat` 包含 `composer`、`transcript.scroll`、项目与会话行、草稿目录和当前会话信息。悬停带标题的网页引用时可用 `link.preview` 定位浮层。
- `project.create`、`project.rename`、`session.rename` 和 `project.directory` 分别对应新建项目、两类改名和项目目录窗口。
- `settings.archive` 只为当前可见的归档条目提供对应操作。
- `chat.artifact.save` 包含媒体菜单的 `copy` 和 `save.as`，可编辑静态图片另有 `edit`。

# 输入与截图

- BRP 自定义指针与系统鼠标独立，真实鼠标同时操作可能干扰当前目标。
- 点击、滚轮、拖动和键盘行为按[实际输入及其界面结果](../../../rules/gui-debugging.md)验证。
- 后台滑块只处理可见且启用的目标，主键点击和拖动按轨道落点设值。
- 有步长的滑块获得应用内焦点后可用方向键调整，窗口回到前台后恢复常规控件输入。
- 自定义指针结果不能证明原生鼠标抓取偏移、系统窗口缩放或跨应用焦点交接正确。
- `brp_extras_screenshot` 记录应用画面，存在延迟更新时可分别观察输入后的最早可用帧和稳定画面。
- `ui_cursors` 返回系统光标的图集、热点、时序和当前帧，`ui_cursor_frame` 按 `intent` 和从零开始的 `index` 提供单帧 PNG。

# 运行状态与计时

## 会话与显示

- `chat_state` 返回当前会话、渠道、草稿、附件和 `feedback`，`chat_session_context` 可按会话查询执行阶段。
- `chat_transcript` 的 `preparing` 表示首个回复请求发出前的准备状态。
- 工作记录不计入消息数。回复、键盘和压缩动作分别查询。回复结束后可通过 `background_tasks` 核对仍在执行的任务、来源轮次和会话，结合 `chat_work_logs` 查看原记录。
- `chat` 范围内的 `transcript.writing` 是流式浮签节点，按实际显示状态判断是否正在输出。
- `chat_reading_position` 反映布局后的垂直偏移、最大偏移和是否跟随底部，偏移以逻辑像素计。新一轮首次定位后 `following` 为 `false`，即使手动滚到最大偏移也保持不跟随。
- 可执行文件旁的 `logs` 按会话区分界面提交和发出模型请求的时间，按 `response` 关联首段正文、首个正文帧和完成帧。
- `execution_us` 只计算工具处理器实际执行时间，未执行时为空。
- 正文呈现帧要求主窗口已提交画面且有可见字形的中心落入裁剪区，不计显示器扫描时间和其他窗口遮挡。
- `bytes` 记录正文的 UTF-8 字节数，`stream_ms` 记录首个正文帧到最后一次可见正文长度变化的间隔。
- 连续可见的单段文字可形成完整计时，切换会话、滚出视区、语音或混排时记录可能不完整。

## 书桌助手

- `portrait_state` 的 `spot`、`pull`、`warmth` 和 `teasing` 反映互动部位、拖动和连续互动影响。
- `gaze`、`head` 和 `tilt` 反映视线和姿势，`pencil_tip` 使用 1920 × 1080 插画坐标。
- `reaction` 和 `gesture` 记录表情与手势选择。
- `send_ms`、`headers_ms`、`decision_ms` 分别记录从接纳表情请求到开始发送、收到响应头和完成选择的时间。
- 服务端 `processing_ms` 已包含在等待耗时中，未提供时为空。
- `settings_get_voice` 和 `settings_get_voice_model` 分别读取下次启动的播音开关和模型选择。`voice_state` 区分本次运行中的禁用、启动、就绪、合成和播放状态。
- `speech`、`mouth`、`mouth_form` 和 `accent` 反映实际播音、口型和重音变化。

# 释放与退出

- `brp_extras/pointer_control` 接受 `release` 释放指针控制，`status` 返回释放阶段和最近错误。
- `draining` 表示仍在释放，`phase` 回到 `inactive` 后结合 `last_error` 判断结果。
- `busy` 为假只表示没有在途操作，不能单独确认释放完成。
- `main_window_close` 只将主窗口收进托盘，`app_close` 请求[正常退出](../工作区/系统托盘.md)，进程结束后才完成退出。
