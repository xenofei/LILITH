//! Which ComfyUI the real-engine tests attach to (QA-063): the one `lil test --real` names.

/// `LIL_REAL_COMFYUI`, the URL of the running ComfyUI.
pub fn url() -> String {
    std::env::var("LIL_REAL_COMFYUI").unwrap_or_else(|_| {
        panic!("LIL_REAL_COMFYUI is not set: run the real tests with `lil test --real`")
    })
}

/// The port of [`url`].
pub fn port() -> u16 {
    url()
        .rsplit_once(':')
        .and_then(|(_, p)| p.trim_end_matches('/').parse().ok())
        .unwrap_or_else(|| panic!("LIL_REAL_COMFYUI = {} has no port", url()))
}
