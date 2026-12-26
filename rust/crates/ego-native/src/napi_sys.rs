#![allow(non_camel_case_types, dead_code)]

use std::ffi::{c_char, c_void, CString};
use std::ptr;

pub type napi_env = *mut c_void;
pub type napi_value = *mut c_void;
pub type napi_callback_info = *mut c_void;
pub type napi_status = i32;
pub type napi_valuetype = i32;

pub const NAPI_OK: napi_status = 0;
pub const NAPI_UNDEFINED: napi_valuetype = 0;
pub const NAPI_NULL: napi_valuetype = 1;
pub const NAPI_STRING: napi_valuetype = 4;
pub const NAPI_AUTO_LENGTH: usize = usize::MAX;

pub type napi_callback =
    Option<unsafe extern "C" fn(env: napi_env, info: napi_callback_info) -> napi_value>;

extern "C" {
    pub fn napi_get_cb_info(
        env: napi_env,
        cbinfo: napi_callback_info,
        argc: *mut usize,
        argv: *mut napi_value,
        this_arg: *mut napi_value,
        data: *mut *mut c_void,
    ) -> napi_status;

    pub fn napi_typeof(
        env: napi_env,
        value: napi_value,
        result: *mut napi_valuetype,
    ) -> napi_status;

    pub fn napi_get_value_string_utf8(
        env: napi_env,
        value: napi_value,
        buf: *mut c_char,
        bufsize: usize,
        result: *mut usize,
    ) -> napi_status;

    pub fn napi_get_value_double(
        env: napi_env,
        value: napi_value,
        result: *mut f64,
    ) -> napi_status;

    pub fn napi_create_string_utf8(
        env: napi_env,
        str_: *const c_char,
        length: usize,
        result: *mut napi_value,
    ) -> napi_status;

    pub fn napi_create_double(
        env: napi_env,
        value: f64,
        result: *mut napi_value,
    ) -> napi_status;

    pub fn napi_create_array_with_length(
        env: napi_env,
        length: usize,
        result: *mut napi_value,
    ) -> napi_status;

    pub fn napi_set_element(
        env: napi_env,
        object: napi_value,
        index: u32,
        value: napi_value,
    ) -> napi_status;

    pub fn napi_get_array_length(
        env: napi_env,
        value: napi_value,
        result: *mut u32,
    ) -> napi_status;

    pub fn napi_get_element(
        env: napi_env,
        object: napi_value,
        index: u32,
        result: *mut napi_value,
    ) -> napi_status;

    pub fn napi_is_array(
        env: napi_env,
        value: napi_value,
        result: *mut bool,
    ) -> napi_status;

    pub fn napi_create_function(
        env: napi_env,
        utf8name: *const c_char,
        length: usize,
        cb: napi_callback,
        data: *mut c_void,
        result: *mut napi_value,
    ) -> napi_status;

    pub fn napi_set_named_property(
        env: napi_env,
        object: napi_value,
        utf8name: *const c_char,
        value: napi_value,
    ) -> napi_status;

    pub fn napi_throw_error(
        env: napi_env,
        code: *const c_char,
        msg: *const c_char,
    ) -> napi_status;
}

pub unsafe fn get_args(env: napi_env, info: napi_callback_info, max_args: usize) -> Vec<napi_value> {
    let mut argc = max_args;
    let mut argv = vec![ptr::null_mut(); max_args];
    napi_get_cb_info(
        env,
        info,
        &mut argc,
        argv.as_mut_ptr(),
        ptr::null_mut(),
        ptr::null_mut(),
    );
    argv.truncate(argc);
    argv
}

pub unsafe fn value_to_string(env: napi_env, value: napi_value) -> Result<String, &'static str> {
    let mut vtype = 0;
    if napi_typeof(env, value, &mut vtype) != NAPI_OK || vtype != NAPI_STRING {
        return Err("expected string argument");
    }
    let mut len = 0usize;
    if napi_get_value_string_utf8(env, value, ptr::null_mut(), 0, &mut len) != NAPI_OK {
        return Err("failed to measure string length");
    }
    let mut buf = vec![0u8; len + 1];
    let mut copied = 0usize;
    if napi_get_value_string_utf8(
        env,
        value,
        buf.as_mut_ptr() as *mut c_char,
        buf.len(),
        &mut copied,
    ) != NAPI_OK
    {
        return Err("failed to read utf8 string");
    }
    buf.truncate(copied);
    String::from_utf8(buf).map_err(|_| "invalid utf8 string")
}

pub unsafe fn value_to_opt_string(
    env: napi_env,
    value: napi_value,
) -> Result<Option<String>, &'static str> {
    let mut vtype = 0;
    if napi_typeof(env, value, &mut vtype) != NAPI_OK {
        return Err("failed to inspect argument type");
    }
    if vtype == NAPI_UNDEFINED || vtype == NAPI_NULL {
        return Ok(None);
    }
    value_to_string(env, value).map(Some)
}

pub unsafe fn create_string(env: napi_env, s: &str) -> napi_value {
    let mut out = ptr::null_mut();
    napi_create_string_utf8(env, s.as_ptr() as *const c_char, s.len(), &mut out);
    out
}

pub unsafe fn throw_error(env: napi_env, msg: &str) -> napi_value {
    let cmsg = CString::new(msg).unwrap_or_else(|_| CString::new("native error").unwrap());
    napi_throw_error(env, ptr::null(), cmsg.as_ptr());
    ptr::null_mut()
}

pub unsafe fn export_fn(
    env: napi_env,
    exports: napi_value,
    name: &str,
    cb: unsafe extern "C" fn(napi_env, napi_callback_info) -> napi_value,
) {
    let cname = CString::new(name).unwrap();
    let mut fn_val = ptr::null_mut();
    if napi_create_function(
        env,
        cname.as_ptr(),
        NAPI_AUTO_LENGTH,
        Some(cb),
        ptr::null_mut(),
        &mut fn_val,
    ) == NAPI_OK
    {
        napi_set_named_property(env, exports, cname.as_ptr(), fn_val);
    }
}
