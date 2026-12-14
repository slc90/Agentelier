use crate::{Job, Packet};
use std::{ffi::c_void, os::windows::ffi::OsStrExt, path::Path, slice};
use tokio::sync::{mpsc, oneshot};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
use windows::{
    Win32::{
        Foundation::HMODULE,
        System::LibraryLoader::{
            GetProcAddress, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32,
            LoadLibraryExW,
        },
    },
    core::{HSTRING, s},
};

type Next = unsafe extern "C" fn(*mut c_void, *mut *const u8) -> usize;
type Emit = unsafe extern "C" fn(*mut c_void, *const f32, usize, usize) -> bool;
type Fail = unsafe extern "C" fn(*mut c_void, *const u8, usize);
type Run = unsafe extern "C" fn(*const u16, usize, *mut c_void, Next, Emit, Fail);

struct Host {
    ready: Option<oneshot::Sender<()>>,
    queue: mpsc::UnboundedReceiver<Job>,
    current: Option<Job>,
    error: Option<String>,
}

unsafe extern "C" fn next(state: *mut c_void, input: *mut *const u8) -> usize {
    // SAFETY: the DLL calls next on the GPU thread after joining the PCM worker.
    let host = unsafe { &mut *state.cast::<Host>() };
    if let Some(ready) = host.ready.take()
        && ready.send(()).is_err()
    {
        return 0;
    }
    if let Some(previous) = host.current.take() {
        // An interrupted player has already closed its receiver.
        drop(previous.frames.blocking_send(Packet::Complete));
    }
    let Some(job) = host.queue.blocking_recv() else {
        return 0;
    };
    let current = host.current.insert(job);
    // SAFETY: the request remains owned by current until the next callback.
    unsafe {
        *input = current.input.as_ptr();
    }
    current.input.len()
}

unsafe extern "C" fn emit(
    state: *mut c_void,
    samples: *const f32,
    count: usize,
    spoken: usize,
) -> bool {
    // SAFETY: the host remains borrowed for run's lifetime. The DLL passes
    // a complete PCM slice and waits for this callback before reusing it.
    let host = unsafe { &*state.cast::<Host>() };
    let Some(job) = host.current.as_ref() else {
        return false;
    };
    let bytes = unsafe { slice::from_raw_parts(samples.cast::<u8>(), count * size_of::<f32>()) };
    job.frames
        .blocking_send(Packet::Audio(bytes.to_vec(), spoken))
        .is_ok()
}

unsafe extern "C" fn fail(state: *mut c_void, message: *const u8, len: usize) {
    // SAFETY: fail is the last callback and the diagnostic belongs to the DLL.
    let host = unsafe { &mut *state.cast::<Host>() };
    host.error =
        Some(String::from_utf8_lossy(unsafe { slice::from_raw_parts(message, len) }).into_owned());
}

pub(super) fn load(path: &Path) -> Result<HMODULE> {
    // CUDA and Rayon can retain callbacks on background threads after model
    // teardown. Keep the code mapped until process exit, without changing PATH.
    let flags = LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32;
    // SAFETY: use an absolute library path and constrain dependency lookup.
    unsafe { LoadLibraryExW(&HSTRING::from(path), None, flags) }
        .map_err(|error| format!("无法加载 {}：{error}", path.display()).into())
}

pub(super) fn run(
    root: &Path,
    queue: mpsc::UnboundedReceiver<Job>,
    ready: oneshot::Sender<()>,
) -> Result<()> {
    let module = load(&root.join("agentelier_voice.dll"))?;
    // SAFETY: v1 fixes the C calling convention and callback signatures.
    // The library stays loaded and no Rust allocations cross the ABI boundary.
    let address = unsafe { GetProcAddress(module, s!("agentelier_voice_v1")) }
        .ok_or("Candle 语音库版本不匹配")?;
    let run: Run = unsafe { std::mem::transmute(address) };
    let mut host = Host {
        ready: Some(ready),
        queue,
        current: None,
        error: None,
    };
    let path: Vec<_> = root.as_os_str().encode_wide().collect();
    // SAFETY: path and host outlive all callbacks, including the last PCM packet.
    unsafe {
        run(
            path.as_ptr(),
            path.len(),
            std::ptr::from_mut(&mut host).cast(),
            next,
            emit,
            fail,
        );
    }
    if let Some(error) = host.error {
        return Err(error.into());
    }
    Ok(())
}
