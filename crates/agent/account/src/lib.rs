#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

mod account;

pub use account::{
    AccessCredential, AccessError, AccountBinding, AccountHandle, AccountState, AccountUnavailable,
    LoginAttempt, LoginError, ModelRequestError, ModelSendError, OutputBoundary,
};
