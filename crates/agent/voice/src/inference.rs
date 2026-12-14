use std::{
    env,
    path::{Path, PathBuf},
};
use tokio::sync::{mpsc, oneshot};
use tracing::debug;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const CUDA_LIBRARIES: [&str; 3] = ["cublasLt64_13.dll", "cublas64_13.dll", "curand64_10.dll"];
const BUFFERED_FRAMES: usize = 32;

pub enum Packet {
    Audio(Vec<u8>, usize),
    Complete,
}

pub struct Job {
    pub(super) input: Vec<u8>,
    pub(super) frames: mpsc::Sender<Packet>,
}

pub fn submit(
    queue: &mpsc::UnboundedSender<Job>,
    body: &serde_json::Value,
) -> Result<mpsc::Receiver<Packet>> {
    let (frames, rx) = mpsc::channel(BUFFERED_FRAMES);
    queue
        .send(Job {
            input: serde_json::to_vec(body)?,
            frames,
        })
        .map_err(|_| "助手语音线程已关闭")?;
    Ok(rx)
}

fn cuda_directory() -> Result<PathBuf> {
    // A running desktop app can inherit an old environment after Toolkit
    // installation. Also inspect the standard versioned installation folders.
    let mut roots = Vec::new();
    if let Some(root) = env::var_os("CUDA_PATH") {
        roots.push(PathBuf::from(root));
    }
    roots.extend(
        env::vars_os()
            .filter(|(key, _)| key.to_string_lossy().starts_with("CUDA_PATH_V13_"))
            .map(|(_, root)| PathBuf::from(root)),
    );
    if let Some(programs) = env::var_os("ProgramFiles") {
        let cuda = PathBuf::from(programs).join(r"NVIDIA GPU Computing Toolkit\CUDA");
        if cuda.is_dir() {
            let mut installed = std::fs::read_dir(cuda)?
                .map(|e| e.map(|e| e.path()))
                .collect::<std::io::Result<Vec<_>>>()?;
            installed.retain(|p| {
                p.file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with("v13."))
            });
            installed.sort_unstable();
            roots.extend(installed.into_iter().rev());
        }
    }
    let paths = env::var_os("PATH").unwrap_or_default();
    roots
        .into_iter()
        .flat_map(|p| [p.join(r"bin\x64"), p.join("bin")])
        .chain(env::split_paths(&paths))
        .find(|dir| dir.is_absolute() && CUDA_LIBRARIES.iter().all(|file| dir.join(file).is_file()))
        .ok_or_else(|| {
            "请安装 CUDA Toolkit 13.x 的 cuBLAS 和 cuRAND，或将它们所在的 bin\\x64 目录加入 PATH。"
                .into()
        })
}

pub fn run(
    root: &Path,
    queue: mpsc::UnboundedReceiver<Job>,
    ready: oneshot::Sender<()>,
) -> Result<()> {
    let cuda = cuda_directory()?;
    for library in CUDA_LIBRARIES {
        crate::native::load(&cuda.join(library))?;
    }
    debug!(cuda = %cuda.display(), "已加载助手语音所需的 CUDA 运行库");
    crate::native::run(root, queue, ready)?;
    debug!("已释放助手语音模型");
    Ok(())
}
