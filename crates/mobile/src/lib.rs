//! Sonora's providers, queue and playback behind a small C interface, for the native iPhone app
//! in `ios/`. The app sends a JSON request with [`sonora_call`], and every answer and event
//! comes back as JSON through the callback given to [`sonora_start`].

mod core;
mod deck;
mod extras;
mod listening;
mod picks;
mod ranking;
mod settings;
mod wire;

use std::ffi::{CStr, CString, c_char, c_void};
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use serde_json::{Value, json};

pub use crate::core::{Core, Sink};

/// Receives each answer and event as a JSON string that lives only for the call. It may be
/// called from any thread.
pub type Callback = extern "C" fn(context: *mut c_void, json: *const c_char);

static CORE: OnceLock<Arc<Core>> = OnceLock::new();

/// Starts the core. Only the first call counts. `music` is the folder of the listener's own
/// files. `master` is the key downloads are sealed with, from the keychain, or null.
///
/// # Safety
///
/// `music` must be a NUL-terminated string, `master` null or `master_len` readable bytes, and
/// `context` valid in `callback` on any thread for as long as the process runs.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sonora_start(
    callback: Callback,
    context: *mut c_void,
    music: *const c_char,
    master: *const u8,
    master_len: usize,
) {
    // SAFETY: the caller promises a NUL-terminated string.
    let music = unsafe { CStr::from_ptr(music) };
    let music = PathBuf::from(music.to_string_lossy().into_owned());
    let master = (!master.is_null()).then(|| {
        // SAFETY: the caller promises `master_len` readable bytes.
        unsafe { std::slice::from_raw_parts(master, master_len) }.to_vec()
    });
    let context = context as usize;
    let sink: Sink = Arc::new(move |value| {
        if let Ok(text) = CString::new(value.to_string()) {
            callback(context as *mut c_void, text.as_ptr());
        }
    });
    CORE.get_or_init(|| match Core::start(sink.clone(), music, master) {
        Ok(core) => core,
        Err(error) => panic!("cannot start the core: {error:#}"),
    });
}

/// Sends one request, `{"method": …, "args": {…}}`. The answer arrives through the callback as
/// `{"reply": id, "result": …}` or `{"reply": id, "error": …}`.
///
/// # Safety
///
/// `request` must be a NUL-terminated string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sonora_call(id: u64, request: *const c_char) {
    let Some(core) = CORE.get() else {
        return;
    };
    // SAFETY: the caller promises a NUL-terminated string.
    let text = unsafe { CStr::from_ptr(request) }.to_string_lossy();
    match serde_json::from_str::<Value>(&text) {
        Ok(request) => core.request(id, request),
        Err(error) => core.emit(json!({ "reply": id, "error": error.to_string() })),
    }
}
