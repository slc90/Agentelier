#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

pub mod account;
mod chat;
mod context;
mod conversation;
pub mod models;
pub mod projects;
mod record_files;
mod service;
pub mod sessions;
pub mod worker;
