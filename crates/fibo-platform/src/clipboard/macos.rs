//! NSPasteboard through the Objective-C runtime. AppKit is loaded on first use, not linked:
//! `fibo` also runs once for every Agent hook, which should not pay for loading it.
use std::ffi::{CStr, c_char, c_void};
use std::mem::transmute;
use std::sync::OnceLock;

type Id = *mut c_void;
type Send0 = unsafe extern "C" fn(Id, Id) -> Id;
type SendCount = unsafe extern "C" fn(Id, Id) -> isize;
type Send1 = unsafe extern "C" fn(Id, Id, Id) -> Id;
type SendUtf8 = unsafe extern "C" fn(Id, Id) -> *const c_char;

struct Api {
    send: *mut c_void,
    pool_push: unsafe extern "C" fn() -> *mut c_void,
    pool_pop: unsafe extern "C" fn(*mut c_void),
    board: Id,
    string_type: Id,
    change_count: Id,
    string_for_type: Id,
    utf8: Id,
}
// The general pasteboard and the selectors live for the process; AppKit allows reading
// the pasteboard from any thread.
unsafe impl Send for Api {}
unsafe impl Sync for Api {}

fn api() -> Option<&'static Api> {
    static API: OnceLock<Option<Api>> = OnceLock::new();
    API.get_or_init(|| unsafe { load() }).as_ref()
}

unsafe fn sym(lib: *mut c_void, name: &CStr) -> Option<*mut c_void> {
    let p = unsafe { libc::dlsym(lib, name.as_ptr()) };
    (!p.is_null()).then_some(p)
}

unsafe fn load() -> Option<Api> {
    unsafe {
        let objc = libc::dlopen(c"/usr/lib/libobjc.A.dylib".as_ptr(), libc::RTLD_LAZY);
        let appkit = libc::dlopen(
            c"/System/Library/Frameworks/AppKit.framework/AppKit".as_ptr(),
            libc::RTLD_LAZY,
        );
        if objc.is_null() || appkit.is_null() {
            return None;
        }
        let get_class = transmute::<*mut c_void, unsafe extern "C" fn(*const c_char) -> Id>(sym(
            objc,
            c"objc_getClass",
        )?);
        let sel = transmute::<*mut c_void, unsafe extern "C" fn(*const c_char) -> Id>(sym(
            objc,
            c"sel_registerName",
        )?);
        let send = sym(objc, c"objc_msgSend")?;
        let string_type = *(sym(appkit, c"NSPasteboardTypeString")? as *const Id);
        let class = get_class(c"NSPasteboard".as_ptr());
        if class.is_null() || string_type.is_null() {
            return None;
        }
        let board =
            transmute::<*mut c_void, Send0>(send)(class, sel(c"generalPasteboard".as_ptr()));
        if board.is_null() {
            return None;
        }
        Some(Api {
            send,
            pool_push: transmute::<*mut c_void, unsafe extern "C" fn() -> *mut c_void>(sym(
                objc,
                c"objc_autoreleasePoolPush",
            )?),
            pool_pop: transmute::<*mut c_void, unsafe extern "C" fn(*mut c_void)>(sym(
                objc,
                c"objc_autoreleasePoolPop",
            )?),
            board,
            string_type,
            change_count: sel(c"changeCount".as_ptr()),
            string_for_type: sel(c"stringForType:".as_ptr()),
            utf8: sel(c"UTF8String".as_ptr()),
        })
    }
}

pub fn change_count() -> Option<i64> {
    let api = api()?;
    let count =
        unsafe { transmute::<*mut c_void, SendCount>(api.send)(api.board, api.change_count) };
    Some(count as i64)
}

pub fn text() -> Option<String> {
    let api = api()?;
    unsafe {
        let pool = (api.pool_push)();
        let string = transmute::<*mut c_void, Send1>(api.send)(
            api.board,
            api.string_for_type,
            api.string_type,
        );
        let text = if string.is_null() {
            None
        } else {
            let utf8 = transmute::<*mut c_void, SendUtf8>(api.send)(string, api.utf8);
            (!utf8.is_null()).then(|| CStr::from_ptr(utf8).to_string_lossy().into_owned())
        };
        (api.pool_pop)(pool);
        text
    }
}
