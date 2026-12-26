#[cfg(not(target_arch = "wasm32"))]
pub mod clipboard;
#[cfg(not(target_arch = "wasm32"))]
pub mod help_docs;
#[cfg(not(target_arch = "wasm32"))]
mod napi_sys;
pub mod snapshot;
#[cfg(target_arch = "wasm32")]
pub mod wasm_abi;

#[cfg(not(target_arch = "wasm32"))]
use napi_sys::*;
#[cfg(not(target_arch = "wasm32"))]
use std::ptr;

#[cfg(not(target_arch = "wasm32"))]
unsafe extern "C" fn js_compact_snapshot_content(
    env: napi_env,
    info: napi_callback_info,
) -> napi_value {
    let args = get_args(env, info, 1);
    if args.is_empty() {
        return throw_error(env, "compactSnapshotContent(content) requires 1 string");
    }
    match value_to_string(env, args[0]) {
        Ok(content) => create_string(env, &snapshot::compact_snapshot_content(&content)),
        Err(msg) => throw_error(env, msg),
    }
}

#[cfg(not(target_arch = "wasm32"))]
unsafe extern "C" fn js_rewrite_snapshot_ref_ids(
    env: napi_env,
    info: napi_callback_info,
) -> napi_value {
    let args = get_args(env, info, 2);
    if args.len() < 2 {
        return throw_error(env, "rewriteSnapshotRefIds(content, pairs) requires 2 arguments");
    }
    let content = match value_to_string(env, args[0]) {
        Ok(s) => s,
        Err(msg) => return throw_error(env, msg),
    };
    let mut is_arr = false;
    if napi_is_array(env, args[1], &mut is_arr) != NAPI_OK || !is_arr {
        return throw_error(env, "rewriteSnapshotRefIds pairs must be an array of [old, new]");
    }
    let mut len = 0u32;
    napi_get_array_length(env, args[1], &mut len);
    let mut pairs = Vec::with_capacity(len as usize);
    for i in 0..len {
        let mut pair_val = ptr::null_mut();
        if napi_get_element(env, args[1], i, &mut pair_val) != NAPI_OK {
            continue;
        }
        let mut k_val = ptr::null_mut();
        let mut v_val = ptr::null_mut();
        if napi_get_element(env, pair_val, 0, &mut k_val) == NAPI_OK
            && napi_get_element(env, pair_val, 1, &mut v_val) == NAPI_OK
        {
            if let (Ok(k), Ok(v)) = (value_to_string(env, k_val), value_to_string(env, v_val)) {
                pairs.push((k, v));
            }
        }
    }
    create_string(env, &snapshot::rewrite_snapshot_ref_ids(&content, &pairs))
}

#[cfg(not(target_arch = "wasm32"))]
unsafe extern "C" fn js_iframe_descendant_ref_ids(
    env: napi_env,
    info: napi_callback_info,
) -> napi_value {
    let args = get_args(env, info, 1);
    if args.is_empty() {
        return throw_error(env, "iframeDescendantRefIds(content) requires 1 string");
    }
    let content = match value_to_string(env, args[0]) {
        Ok(s) => s,
        Err(msg) => return throw_error(env, msg),
    };
    let refs = snapshot::iframe_descendant_ref_ids(&content);
    let mut arr = ptr::null_mut();
    napi_create_array_with_length(env, refs.len(), &mut arr);
    for (idx, item) in refs.iter().enumerate() {
        let val = create_string(env, item);
        napi_set_element(env, arr, idx as u32, val);
    }
    arr
}

#[cfg(not(target_arch = "wasm32"))]
unsafe extern "C" fn js_begin_darwin_clipboard(
    env: napi_env,
    info: napi_callback_info,
) -> napi_value {
    let args = get_args(env, info, 2);
    if args.is_empty() {
        return throw_error(env, "beginDarwinClipboard(text, html?) requires text");
    }
    let text = match value_to_string(env, args[0]) {
        Ok(s) => s,
        Err(msg) => return throw_error(env, msg),
    };
    let html = if args.len() >= 2 {
        match value_to_opt_string(env, args[1]) {
            Ok(h) => h,
            Err(msg) => return throw_error(env, msg),
        }
    } else {
        None
    };

    match clipboard::begin_darwin_clipboard(&text, html.as_deref()) {
        Ok(handle) => {
            let mut out = ptr::null_mut();
            napi_create_double(env, handle as f64, &mut out);
            out
        }
        Err(msg) => throw_error(env, &msg),
    }
}

#[cfg(not(target_arch = "wasm32"))]
unsafe extern "C" fn js_finish_darwin_clipboard(
    env: napi_env,
    info: napi_callback_info,
) -> napi_value {
    let args = get_args(env, info, 1);
    if args.is_empty() {
        return throw_error(env, "finishDarwinClipboard(handle) requires numeric handle");
    }
    let mut num = 0.0f64;
    if napi_get_value_double(env, args[0], &mut num) != NAPI_OK || num < 1.0 {
        return throw_error(env, "invalid clipboard handle");
    }
    match clipboard::finish_darwin_clipboard(num as u64) {
        Ok(state) => create_string(env, state),
        Err(msg) => throw_error(env, &msg),
    }
}

#[cfg(not(target_arch = "wasm32"))]
unsafe extern "C" fn js_extract_legacy_help_docs(
    env: napi_env,
    info: napi_callback_info,
) -> napi_value {
    let args = get_args(env, info, 1);
    if args.is_empty() {
        return throw_error(env, "extractLegacyHelpDocs(source) requires 1 string");
    }
    let source = match value_to_string(env, args[0]) {
        Ok(s) => s,
        Err(msg) => return throw_error(env, msg),
    };
    let docs = help_docs::extract_legacy_help_docs(&source);
    let json = serde_json::to_string(&docs).unwrap_or_else(|_| "[]".into());
    create_string(env, &json)
}

#[cfg(not(target_arch = "wasm32"))]
#[no_mangle]
pub unsafe extern "C" fn napi_register_module_v1(
    env: napi_env,
    exports: napi_value,
) -> napi_value {
    export_fn(env, exports, "compactSnapshotContent", js_compact_snapshot_content);
    export_fn(env, exports, "rewriteSnapshotRefIds", js_rewrite_snapshot_ref_ids);
    export_fn(env, exports, "iframeDescendantRefIds", js_iframe_descendant_ref_ids);
    export_fn(env, exports, "beginDarwinClipboard", js_begin_darwin_clipboard);
    export_fn(env, exports, "finishDarwinClipboard", js_finish_darwin_clipboard);
    export_fn(env, exports, "extractLegacyHelpDocs", js_extract_legacy_help_docs);
    exports
}
