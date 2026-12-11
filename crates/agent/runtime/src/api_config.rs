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

pub(crate) struct ApiConfig {
    current: Mutex<ApiConfigSnapshot>,
    on_exhausted: Box<dyn Fn(u64) + Send + Sync>,
}

impl ApiConfig {
    pub(crate) fn new(on_exhausted: impl Fn(u64) + Send + Sync + 'static) -> Self {
        Self {
            current: Mutex::new(ApiConfigSnapshot {
                enabled: true,
                login_directory: None,
                version: 0,
            }),
            on_exhausted: Box::new(on_exhausted),
        }
    }

    pub(crate) fn exhaust(&self, version: u64) {
        let mut current = self.lock();
        if current.version == version && current.enabled {
            current.enabled = false;
            drop(current);
            (self.on_exhausted)(version);
        }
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
        self.current
            .lock()
            .unwrap_or_else(|_| panic!("API configuration lock was poisoned"))
    }
}
