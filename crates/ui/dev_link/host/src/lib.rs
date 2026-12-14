#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

// Link the renderer first so its shared dependencies appear in only one DLL.
#[cfg(feature = "dev")]
use {agentelier_ui_agent_host as _, agentelier_ui_dev_render as _};
