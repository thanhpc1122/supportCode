#[cfg(target_os = "linux")]
pub fn configure_webkit_environment() {
    use std::path::Path;

    if std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER").is_some()
        || std::env::var("SMARTPATCH_GPU_MODE").as_deref() == Ok("native")
    {
        return;
    }

    let force_safe = std::env::var("SMARTPATCH_GPU_MODE").as_deref() == Ok("safe")
        || std::env::args().any(|a| a == "--software-render");
    let has_proprietary_nvidia = Path::new("/proc/driver/nvidia/version").exists()
        || Path::new("/sys/module/nvidia_drm").exists();
    let is_appimage_on_wayland = std::env::var_os("APPIMAGE").is_some()
        && std::env::var_os("WAYLAND_DISPLAY").is_some();

    if force_safe || has_proprietary_nvidia {
        unsafe {
            std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1");
        }
    }
    if force_safe && is_appimage_on_wayland {
        unsafe {
            std::env::set_var("GDK_BACKEND", "x11");
            std::env::set_var("WEBKIT_DISABLE_COMPOSITING_MODE", "1");
        }
    }
}

#[cfg(not(target_os = "linux"))]
pub fn configure_webkit_environment() {}
