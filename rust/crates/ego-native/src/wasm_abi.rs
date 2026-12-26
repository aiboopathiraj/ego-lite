use crate::snapshot;
use serde::Deserialize;
use std::cell::RefCell;

thread_local! {
    static LAST_RESULT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

fn store_result(bytes: Vec<u8>) -> *const u8 {
    LAST_RESULT.with(|cell| {
        let mut buf = cell.borrow_mut();
        *buf = bytes;
        buf.as_ptr()
    })
}

#[no_mangle]
pub extern "C" fn ego_alloc(len: usize) -> *mut u8 {
    let mut buf = Vec::<u8>::with_capacity(len);
    let ptr = buf.as_mut_ptr();
    std::mem::forget(buf);
    ptr
}

#[no_mangle]
pub unsafe extern "C" fn ego_dealloc(ptr: *mut u8, cap: usize) {
    if !ptr.is_null() && cap > 0 {
        drop(Vec::from_raw_parts(ptr, 0, cap));
    }
}

#[no_mangle]
pub extern "C" fn ego_result_len() -> usize {
    LAST_RESULT.with(|cell| cell.borrow().len())
}

#[no_mangle]
pub unsafe extern "C" fn ego_compact_snapshot(ptr: *const u8, len: usize) -> *const u8 {
    let slice = std::slice::from_raw_parts(ptr, len);
    let input = std::str::from_utf8(slice).unwrap_or("");
    let out = snapshot::compact_snapshot_content(input);
    store_result(out.into_bytes())
}

#[derive(Deserialize)]
struct RewritePayload {
    content: String,
    pairs: Vec<(String, String)>,
}

#[no_mangle]
pub unsafe extern "C" fn ego_rewrite_refs(ptr: *const u8, len: usize) -> *const u8 {
    let slice = std::slice::from_raw_parts(ptr, len);
    let input = std::str::from_utf8(slice).unwrap_or("");
    let out = match serde_json::from_str::<RewritePayload>(input) {
        Ok(payload) => snapshot::rewrite_snapshot_ref_ids(&payload.content, &payload.pairs),
        Err(_) => String::new(),
    };
    store_result(out.into_bytes())
}

#[no_mangle]
pub unsafe extern "C" fn ego_iframe_refs(ptr: *const u8, len: usize) -> *const u8 {
    let slice = std::slice::from_raw_parts(ptr, len);
    let input = std::str::from_utf8(slice).unwrap_or("");
    let refs = snapshot::iframe_descendant_ref_ids(input);
    let json = serde_json::to_string(&refs).unwrap_or_else(|_| "[]".into());
    store_result(json.into_bytes())
}
