#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

#[cfg(feature = "brp")]
pub mod brp;
#[cfg(feature = "dev")]
use agentelier_dev_dependencies as _;

pub mod diagnostics;
pub mod window;
