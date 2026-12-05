#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

mod avatar;

pub use avatar::{
    AvatarAccess, AvatarPlugin, DefaultUserAvatar, avatar_access_from, open_popup, title_avatar,
};
