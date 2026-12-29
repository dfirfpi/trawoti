#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod date;
mod lock;
mod model;
mod ui;
mod views;
mod widgets;

// Prebuilt fltk-bundled Windows GNU archives reference `stat64`, while mingw-w64
// exposes `_stat64` in MSVCRT import libs.
#[cfg(all(target_os = "windows", target_env = "gnu"))]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn stat64(
    path: *const std::ffi::c_char,
    buf: *mut std::ffi::c_void,
) -> std::ffi::c_int {
    unsafe extern "C" {
        fn _stat64(
            path: *const std::ffi::c_char,
            buf: *mut std::ffi::c_void,
        ) -> std::ffi::c_int;
    }
    unsafe { _stat64(path, buf) }
}

fn main() {
    ui::run();
}
