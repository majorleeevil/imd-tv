//! Streams the app reads itself and hands to mpv, as addresses like imdtv://3.
use crate::Why;
use libmpv2_sys as sys;
use std::{ffi::{c_char, c_int, c_void}, sync::{Arc, Mutex}};

/// Something that can be opened again and again; each reader starts where the app wants playing to start.
pub trait Feed: Send + Sync { fn open(&self) -> Arc<dyn Reader>; }
pub trait Reader: Send + Sync {
    /// Waits for more; 0 at the end.
    fn read(&self, b: &mut [u8]) -> Result<usize, Why>;
    /// Ends a read that waits, from another thread, and those to come.
    fn stop(&self);
    /// A file's length in bytes, when it can be read from any place.
    fn size(&self) -> Option<u64> { None }
    /// Goes on reading from there.
    fn seek(&self, _to: u64) {}
}

pub(crate) const SCHEME: &std::ffi::CStr = c"imdtv";
type Failed = Box<dyn Fn(Why) + Send + Sync>;
/// What an address stands for: only the last one asked for is open.
pub(crate) struct Feeds { pub now: Mutex<Option<Arc<dyn Feed>>>, pub failed: Failed }
struct Cookie { reader: Arc<dyn Reader>, feeds: &'static Feeds }

/// Never undone: mpv lives as long as the app.
pub(crate) fn register(ctx: *mut sys::mpv_handle, feeds: &'static Feeds) -> Result<(), String> {
    let e = unsafe { sys::mpv_stream_cb_add_ro(ctx, SCHEME.as_ptr(), feeds as *const Feeds as *mut c_void, Some(open)) };
    if e < 0 { Err(format!("mpv takes no streams from the app ({e})")) } else { Ok(()) }
}
unsafe extern "C" fn open(feeds: *mut c_void, _uri: *mut c_char, info: *mut sys::mpv_stream_cb_info) -> c_int {
    let feeds: &'static Feeds = unsafe { &*(feeds as *const Feeds) };
    let Some(f) = feeds.now.lock().unwrap_or_else(|e| e.into_inner()).clone() else { return sys::mpv_error_MPV_ERROR_LOADING_FAILED };
    let reader = f.open();
    let whole = reader.size().is_some();
    let cookie = Box::into_raw(Box::new(Cookie { reader, feeds }));
    unsafe { *info = sys::mpv_stream_cb_info { cookie: cookie as *mut c_void, read_fn: Some(read), seek_fn: whole.then_some(seek), size_fn: whole.then_some(size), close_fn: Some(close), cancel_fn: Some(cancel) } };
    0
}
unsafe extern "C" fn read(c: *mut c_void, b: *mut c_char, n: u64) -> i64 {
    // Shared with `cancel`, which comes from another thread: nothing in it is changed here.
    let c = unsafe { &*(c as *const Cookie) };
    let b = unsafe { std::slice::from_raw_parts_mut(b as *mut u8, n as usize) };
    match c.reader.read(b) { Ok(n) => n as i64, Err(w) => { (c.feeds.failed)(w); -1 } }
}
unsafe extern "C" fn seek(c: *mut c_void, to: i64) -> i64 { unsafe { &*(c as *const Cookie) }.reader.seek(to.max(0) as u64); to }
unsafe extern "C" fn size(c: *mut c_void) -> i64 { unsafe { &*(c as *const Cookie) }.reader.size().map_or(-1, |n| n as i64) }
unsafe extern "C" fn cancel(c: *mut c_void) { unsafe { &*(c as *const Cookie) }.reader.stop(); }
unsafe extern "C" fn close(c: *mut c_void) { let c = unsafe { Box::from_raw(c as *mut Cookie) }; c.reader.stop(); }
