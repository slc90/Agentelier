use std::{
    path::PathBuf,
    sync::{Mutex, MutexGuard},
};

#[derive(Clone)]
pub struct ApiConfigSnapshot {
    pub enabled: bool,
    pub login_directory: Option<PathBuf>,
    pub version: u64,
}

pub(crate) struct ApiConfig(Mutex<ApiConfigSnapshot>);

impl ApiConfig {
    pub(crate) fn new() -> Self {
        Self(Mutex::new(ApiConfigSnapshot {
            enabled: true,
            login_directory: None,
            version: 0,
        }))
    }

    pub(crate) fn snapshot(&self) -> ApiConfigSnapshot {
        self.lock().clone()
    }

    pub(crate) fn update(&self, enabled: bool, login_directory: Option<PathBuf>) {
        let mut current = self.lock();
        let version = current
            .version
            .checked_add(1)
            .unwrap_or_else(|| panic!("API configuration versions exhausted"));
        *current = ApiConfigSnapshot {
            enabled,
            login_directory,
            version,
        };
    }

    fn lock(&self) -> MutexGuard<'_, ApiConfigSnapshot> {
        self.0
            .lock()
            .unwrap_or_else(|_| panic!("API configuration lock was poisoned"))
    }
}
