#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

// Both branches link this DLL so Rust can use a single copy of the shared dependencies.
use base64 as _;
use bevy_dylib as _;
use futures_channel as _;
use http_body_util as _;
use hyper as _;
use num_integer as _;
use reqwest as _;
use schemars as _;
use serde_json as _;
use symphonia as _;
use tempfile as _;
use tiny_skia as _;
use tinyvec as _;
use tokio as _;
use typenum as _;
use url as _;
use winsafe as _;
