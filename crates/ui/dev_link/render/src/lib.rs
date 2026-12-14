#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

// The development host and renderer together exceed the Windows DLL export limit.
#[cfg(feature = "dev")]
use {agentelier_markdown as _, agentelier_ui_theme as _, bevy as _};
