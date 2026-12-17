# 业务方法范围

- [BRP 调试](BRP%20调试.md)开启后，`brp_list_agent_tools` 返回当前实例发布的方法、参数和结果结构。
- `brp_execute` 调用业务方法时须使用完整名称，以下各项省略共同前缀 `agentelier/`。
- [登记的操作](../../design/工程/BRP%20登记.md)使用当前运行实例的真实账号、文件、会话、设备和剪贴板。
- 改动登录状态或发起交互授权受[登录状态保护](../../../rules/project-context.md#登录状态保护)约束。

# 工作区

## 窗口和输入

- `list_entities` 列举当前已登记实体，可按作用域筛选。
- `resolve_entity` 按作用域及语义键定位当前实体，未绑定时返回空值。
- `ui_focus` 返回当前持有应用内键盘焦点的实体。
- `startup_state` 返回启动演出、窗口可见性和焦点状态。
- `window_placement` 返回系统前台及窗口层叠关系。
- `tray_status` 返回托盘初始化状态，`agent_state` 返回后台助手生命周期。
- `main_window_close` 收起主窗口到托盘，`main_window_restore` 恢复主窗口，二者均保留进程。
- `app_close` 请求正常退出并触发后台清理。
- `ui_cursors` 读取指针图集、热点、时序和当前帧，`ui_cursor_frame` 按意图和帧号返回单帧 PNG。
- `sprite_animation_control` 按实体查询精灵状态，支持暂停、继续、停止和调整速度。

## 设置与模型

- `settings_open` 打开或复用设置窗口，`settings_close` 请求关闭。
- `settings_get_scale` 返回实际缩放，`settings_set_scale` 保存并应用 `scale_factor`，可选 1、1.25、1.5 或 2。
- `settings_get_splash` 和 `settings_set_splash` 分别读取和保存下次启动是否播放演出。
- `model_directory` 按服务顺序返回可选型号，`model_defaults` 返回实际采用的默认型号、推理档位和 Fast。
- `settings_edit_model` 每次只修改 `model`、`effort` 或 `fast` 中的一项。
- `model_error_dismiss` 关闭模型列表错误提示，不改变目录可用状态。

## 登录与头像

- `login_state` 返回账号、凭据恢复及授权阶段和能否打开登录目录选择器。
- `agent_api_config` 返回 API 请求使用的登录目录。
- `login_open_directory` 打开目录选择器，`login_cancel_directory` 放弃当前选择。
- `login_confirm_directory` 确认目录并检查已有凭据，必要时进入浏览器授权。
- `login_copy_authorization_link` 将当前授权链接写入系统剪贴板。
- `login_cancel_authorization` 关闭授权窗口并请求取消，`login_dismiss_error` 关闭登录错误提示。
- `avatar_open` 打开已登录账号的[头像窗口](../工作区/用户头像.md)，`avatar_choose` 打开本地图片选择器。
- `avatar_state` 返回编辑阶段、裁剪范围和反馈。
- `avatar_save` 保存原图和裁剪结果，`avatar_cancel_edit` 放弃草稿并关闭编辑器。

# 项目与会话

## 项目管理

- `chat_projects` 按侧栏顺序返回项目标识、目录、展开状态和汇总未读状态。
- `project_open_create` 打开新建窗口，`project_confirm_create` 按当前输入名称创建，`project_cancel_create` 放弃创建。
- `project_open_rename` 按 `project_id` 打开改名窗口，`project_confirm_rename` 保存，`project_cancel_rename` 放弃修改。
- `project_open_directory` 打开项目默认目录设置，`project_directory_state` 返回待保存路径和选择器状态。
- `project_browse_directory` 浏览目录，`project_clear_directory` 清空待保存路径，均不直接改动已保存目录。
- `project_save_directory` 保存后影响新草稿，`project_cancel_directory` 放弃待保存路径。

## 历史、归档与删除

- `chat_sessions` 按最近聊天时间倒序返回会话标识、项目归属、归档、活动和未读状态。
- `chat_open` 按 `id` 打开未归档会话，`chat_loading_session` 返回正在后台加载的会话标识。
- `chat_session_cache` 按最近打开顺序返回已缓存的完整会话标识。
- `session_open_rename` 以 `session_id` 打开原名称，`session_confirm_rename` 保存，`session_cancel_rename` 放弃修改。
- `chat_archive` 请求归档已结束回复的指定会话。
- `settings_archive_open` 打开归档管理，`settings_archive_close` 关闭窗口。
- `settings_archive_state` 返回搜索条件、选中项目和按显示顺序排列的匹配分组。
- `settings_archive_clear_filters` 清除搜索和项目筛选，`settings_archive_unarchive` 请求恢复可见的指定条目。
- `chat_open_delete` 和 `settings_archive_delete` 分别为侧栏会话及可见归档会话打开永久删除确认。
- `project_open_delete` 打开项目及其全部会话的永久删除确认。
- `chat_cancel_delete` 取消并保留目标，`chat_confirm_delete` 对当前确认窗口的目标执行[永久删除](../会话/会话管理与历史.md)。

# 输入、执行与阅读

## 聊天草稿

- `chat_prepare` 按默认设置准备新聊天，指定 `project_id` 时归入项目，省略时准备独立聊天。
- `chat_state` 返回当前项目、会话、渠道、目录、只读状态、输入内容、附件、候选和反馈。
- `chat_set_channel` 在首条消息接纳前设置 `codex` 或 `api` 渠道。
- `chat_browse_directory` 和 `chat_clear_directory` 分别选择和清除草稿工作目录，已有会话的目录只读。
- `chat_files_query` 按目录和项目发起后台文件查询，`chat_files_result` 返回最近查询、路径及缓存或扫描来源。
- `chat_insert_sticker` 按 `entity` 插入打开的表情面板中的一项，使用当前模式。`chat_state.inline_stickers` 列出草稿内的图片标识和字节位置，独立表情在 `draft_screenshots` 中。`chat` 作用域的 `stickers/toggle`、`stickers/panel`、`stickers/inline`、`stickers/block`、`stickers/collect` 分别定位入口、面板、两种模式和收藏按钮。
- `chat_remove_screenshot` 按草稿中的截图标识移除一张，`chat_undo` 撤销一步编辑。
- `chat_state` 的 `draft_documents` 返回文件标识、名称、大小和读取状态。`chat_remove_document` 移除文件，`chat_document_path` 将指定文件改为路径。两者都按附件标识操作。
- `chat_set_subagent_selection` 调整 Ultra 会话之后新建的子助手型号或推理档位。

## 发送和上下文

- `chat_submit` 通过输入框提交当前内容，普通消息会真实发起模型请求。
- `chat_compact` 在已有会话中提交非空草稿，可在一轮工作中追加。下一次准备请求时先压缩，再判断能否接纳草稿。压缩过程中追加的请求共用这次压缩。
- 新聊天和空草稿的强制压缩请求返回失败。受理成功后仍需检查压缩和回复结果。
- `chat_stop` 请求停止当前会话的回复及后台工作，遵循[压缩期间的限制](../会话/聊天轮次与队列.md)。
- `chat_session_context` 按 `id` 返回模型、上下文容量、当前用量、执行阶段及持久发送限制，无需先切换会话。
- `chat_status_report` 返回当前状态卡读数与填充比例，并单独返回 Codex 额度缓存和刷新状态。

## 消息与动作

- `chat_transcript` 返回有序消息、提示、准备状态和回复来源，跳过独立工具行。`documents` 返回所附文件的标识、文件名和字节数，`sources` 标明响应和输出项，`citations` 按正文编号顺序返回引用的网页标题和网址。
- `chat_reading_position` 返回滚动偏移、最大偏移与底部跟随状态。
- `chat_reply_selection` 返回当前焦点回复块的选中文字，`chat_reply_images` 返回正文图片引用和加载状态。
- `chat_reply_motion` 返回回复动作及当前帧，`chat_tool_motion` 单独返回当前回复旁可见的键盘动作。两个查询可以同时有值。后台进程独立运行时只查帷幕和工作记录。
- `chat_work_logs` 返回已挂载工作记录的会话、轮次、书签实体、展开状态、摘要、总步数、运行、后台、失败、停止和未确认计数。`running` 包含 `background`。聊天作用域内的 `session/{session}/tools/{turn}` 对应整行，`/bookmark` 子键定位书签，`/history` 子键仅在展开时可用。
- `background_tasks` 返回全局帷幕的开合目标、动画进度、按显示顺序排列的会话分组和折叠状态。每项含任务、来源轮次、状态和累计秒数。两项记录查询都省略命令及输出。
- `background_toggle` 打开或收起帷幕，任务列表为空时也可使用。`background_fold` 按 `session` 折叠或展开分组。`background_locate` 按 `task` 从展开的组定位来源工作记录。跨会话加载完成后用 `chat_state` 和 `chat_work_logs` 核对目标。
- `main` 作用域内的 `background.toggle`、`background.panel`、`background.scroll` 分别定位吊坠、帷幕和滚动区。`background/session/{session}` 定位组标题，`background/task/{task}` 定位已挂载的任务行。实体登记不表示当前可见。
- `chat_compaction_motion` 返回可见压缩动作、角色帧及对应会话、轮次和压缩请求标识。

# 媒体与交互产物

## 图片和音频

- `chat_artifact_images` 返回可见产物图片和加载状态，`chat_artifact_audio` 返回音频卡片、时长与波形。
- `chat_artifact_copy` 按媒体卡片的 `entity` 启动系统剪贴板复制，`chat_artifact_save_as` 打开文件保存窗口。
- `chat_image_preview` 打开已加载截图或回复图片的预览，`chat_image_window_close` 按窗口根实体关闭图片窗口。
- `chat_image_editor_open` 打开静态图片编辑器，`chat_image_editor_send` 向来源会话提交当前编辑草稿。
- `image_edit_submit` 直接对指定来源会话中已保存的图片发起文字编辑，`image_edit_status` 按 `request_id` 查询进度。

## 参数、画布和状态

- `chat_artifact_sliders` 返回独立滑块控件、当前输入、有效值和显示结果。
- `chat_reply_artifacts` 返回已显示的组合产物、定义版本和恢复错误。
- `chat_reply_actions` 返回本地事件队列、有效参数和最近一次计算错误。
- `chat_reply_artifact_revisions` 返回正在更新的产物定义数量。
- `chat_reply_number_bindings` 返回数字参数、关联控件和文字。
- `chat_reply_selection_bindings` 返回选项、开关及对应的条件显示内容。
- `chat_reply_text_bindings` 返回文本框、呈现文字及最近的本地输入和提交。
- `chat_reply_saved_states` 区分当前输入、有效状态和已确认保存的状态。
- `chat_reply_state_writes` 返回待写入数量及是否存在正在写入的批次。
- `chat_reply_canvases_2d` 返回二维画布的投影、图元、边界和已应用画面。
- `chat_reply_canvases_3d` 返回三维场景、相机、观察视角、纹理、几何和重绘状态。
- `chat_reply_resources` 按需统计已挂载的组合产物、独立滑块、持有动作脚本的节点、画布与三维画布材质。实体、相机、以图像为目标的相机、三维网格实例、网格和图像资源总数覆盖整个主世界。字节数只统计主世界保留的顶点、索引和图像数据。另列字体图集的键数、图像数和字节数，图集已包含在图像总量中。设备支持时另报 wgpu 分配器的在用字节、保留字节和按名称汇总的在用分配数量及字节数，不能据此推算整个进程的显存。

# 助手、收音与桌面

- `portrait_state` 返回书桌助手的动作、互动部位、视线、表情耗时、笔尖、播音和口型。

## 语音与麦克风

- `settings_get_voice` 和 `settings_set_voice` 分别读取和保存下次启动的播音开关，`voice_state` 返回本次运行状态，`ducked` 表示检测到插话，正在压低播音音量。
- `voice_reading` 只检查整次发音请求与原文位置，不播放声音。
- `voice_preview` 本机试播并替换当前发言，不发送聊天消息。
- `voice_error_dismiss` 处理故障提示并进入退出流程，可同时关闭下次启动的播音。
- `settings_get_microphone` 读取收音偏好，`settings_set_microphone` 保存并立即应用，开启后可能实际采集和发送语音。
- `microphone_native_echo` 检查 Windows 默认输入能否关联默认扬声器并启用回声消除，只初始化设备，不启动录音。
- `settings_get_speaker_filter` 读取声纹过滤偏好，`settings_set_speaker_filter` 修改过滤开关，开启要求已登记声纹。

## 收藏和桌面标记

- `space_search` 按路径、说明和标签检索收藏，`space_change` 实际新增、修改、移动或删除收藏。
- BRP 写入收藏的内容来源限于 UTF-8 文字或本地绝对路径。
- `doodle_show` 按物理屏幕像素绘制临时标记，可指定会话联动书桌助手。
- `doodle_state` 返回待播及已显示的标记、物理位置、透明度和窗口样式。
- `doodle_snapshot` 只导出透明标记层 PNG，返回临时路径。
- `doodle_clear` 清除所有会话已显示及待播的标记，返回移除数量。

# 记忆与扩展

## 长期记忆

- `memory_window_open` 打开或聚焦只读窗口，`memory_window_close` 关闭窗口。
- `memory_window_state` 返回当前选择和主题标识，`memory_window_select_topic` 按标识选中可见主题。
- `memory_active` 读取当前生效的全局条目，`memory_scan` 返回待整理轮次和各会话扫描位置。
- `memory_schedule` 返回材料等待时长、下次可启动时间和上批启动时间。
- `memory_job_state` 返回最近的整理任务及可用的提取结果。
- `memory_extract` 仅请求模型提取观察，`memory_consolidate` 请求模型完成一批提取、整合与发布。
- 两类后台操作均返回开始时间，已有任务运行时返回空值。
- `memory_publish` 发布校验通过的全局记忆变更，时间采用 Unix 毫秒，结果影响各会话。

## Skills 与 MCP

- `skills_open` 和 `skills_close` 分别打开和关闭 Skills 窗口。
- `skill_catalog` 返回本地目录和诊断，可按名称查询。
- `resolve_skill_references` 解析消息中的显式引用并读取完整说明。
- `mcp_open` 和 `mcp_close` 分别打开和关闭 MCP 窗口。
- `mcp_catalog` 返回配置、连接状态和三类能力目录。
- `mcp_card_details` 返回指定服务器卡片的展开状态与当前标签。
