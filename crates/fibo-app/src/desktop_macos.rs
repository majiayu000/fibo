//! AppKit, through `native.m`. Every entry point runs on the GPUI/main thread.
use std::ffi::{CString, c_char};

pub const APPROVAL_ACTION: bool = true;
pub(super) const HAS_STATUS_ITEM: bool = true;

fn cstring(value: &str) -> CString {
    CString::new(value.replace('\0', " ")).expect("removed NUL")
}

unsafe extern "C" {
    fn kl_desktop_route_applied(
        session: *const c_char,
        terminal: *const c_char,
        tab: *const c_char,
    );
    fn kl_desktop_install(
        route: extern "C" fn(*const c_char),
        approval: extern "C" fn(*const c_char),
    );
    fn kl_desktop_update(json: *const c_char);
    fn kl_notifications_enable();
    fn kl_desktop_show();
    fn kl_request_attention();
    fn kl_end_composition();
    fn kl_set_dock_icon(png: *const u8, length: usize);
    fn kl_desktop_notify(
        session: *const c_char,
        title: *const c_char,
        body: *const c_char,
        sound: i32,
        approval: i32,
        approval_token: *const c_char,
    );
    fn kl_play_sound();
    fn kl_desktop_withdraw(session: *const c_char);
    fn kl_mark_menus(window: usize, help: usize);
}

/// Hands AppKit the bar's 窗口 and 帮助 menus by place, since their titles follow the
/// language: it lists the windows in one and puts its search field in the other.
pub fn mark_menus(window: usize, help: usize) {
    unsafe { kl_mark_menus(window, help) }
}

pub fn set_dock_icon(png: &[u8]) {
    unsafe { kl_set_dock_icon(png.as_ptr(), png.len()) }
}
pub fn route_applied(session: &str, terminal: &str, tab: &str) {
    unsafe {
        kl_desktop_route_applied(
            cstring(session).as_ptr(),
            cstring(terminal).as_ptr(),
            cstring(tab).as_ptr(),
        );
    }
}
pub fn show() {
    unsafe { kl_desktop_show() }
}
/// The input method drops the word it is in the middle of.
pub fn end_composition() {
    unsafe { kl_end_composition() }
}
pub fn request_attention() {
    unsafe { kl_request_attention() }
}
pub fn install(route: extern "C" fn(*const c_char), approval: extern "C" fn(*const c_char)) {
    unsafe { kl_desktop_install(route, approval) }
}
pub fn update(json: &str) {
    unsafe { kl_desktop_update(cstring(json).as_ptr()) }
}
pub fn notifications_enable() {
    unsafe { kl_notifications_enable() }
}
pub fn withdraw(session: &str) {
    unsafe { kl_desktop_withdraw(cstring(session).as_ptr()) }
}
pub fn notify(
    session: &str,
    title: &str,
    body: &str,
    sound: bool,
    approval: bool,
    token: Option<&str>,
) {
    let token = token.map(cstring);
    unsafe {
        kl_desktop_notify(
            cstring(session).as_ptr(),
            cstring(title).as_ptr(),
            cstring(body).as_ptr(),
            i32::from(sound),
            i32::from(approval),
            token
                .as_ref()
                .map_or(std::ptr::null(), |token| token.as_ptr()),
        );
    }
}
pub fn play_sound() {
    unsafe { kl_play_sound() }
}
#[cfg(feature = "visual-test")]
pub fn snapshot(path: &std::path::Path) {
    unsafe extern "C" {
        fn kl_desktop_snapshot(path: *const c_char) -> bool;
    }
    assert!(
        unsafe { kl_desktop_snapshot(cstring(&path.to_string_lossy()).as_ptr()) },
        "native menu panel export"
    );
}
