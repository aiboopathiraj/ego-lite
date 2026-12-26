fn main() {
    #[cfg(target_os = "macos")]
    {
        // Allow Node-API `napi_*` symbols to resolve dynamically from the host Node binary (`ego Helper (Node)`).
        println!("cargo:rustc-cdylib-link-arg=-undefined");
        println!("cargo:rustc-cdylib-link-arg=dynamic_lookup");
    }
}
