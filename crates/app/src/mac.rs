//! What Tauri does not have on macOS: keys that work in any app, typing in another app, the size of the notch, and a window over
//! the menu bar. It calls the system frameworks as C functions, so Crewdy needs no other crate for it.

use std::ffi::{CStr, c_char, c_void};
use std::sync::OnceLock;

type Id = *mut c_void;
type Point = (f64, f64);

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CgPoint {
    x: f64,
    y: f64,
}

/// NSEdgeInsets and NSRect are both four numbers.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Four(f64, f64, f64, f64);

#[repr(C)]
struct HotKeyId {
    signature: u32,
    id: u32,
}

#[repr(C)]
struct EventKind {
    class: u32,
    kind: u32,
}

type Handler = extern "C" fn(Id, Id, *mut c_void) -> i32;

#[link(name = "objc")]
unsafe extern "C" {
    fn objc_getClass(name: *const c_char) -> Id;
    fn objc_autoreleasePoolPush() -> Id;
    fn objc_autoreleasePoolPop(pool: Id);
    fn sel_registerName(name: *const c_char) -> Id;
    fn objc_msgSend();
    #[cfg(target_arch = "x86_64")]
    fn objc_msgSend_stret();
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFBooleanTrue: Id;
    static kCFTypeDictionaryKeyCallBacks: c_void;
    static kCFTypeDictionaryValueCallBacks: c_void;
    fn CFDictionaryCreate(allocator: Id, keys: *const Id, values: *const Id, count: isize, key_calls: *const c_void, value_calls: *const c_void) -> Id;
    fn CFRelease(object: Id);
}

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    static kAXTrustedCheckOptionPrompt: Id;
    fn AXIsProcessTrustedWithOptions(options: Id) -> u8;
    fn CGEventCreate(source: Id) -> Id;
    fn CGEventGetLocation(event: Id) -> CgPoint;
    fn CGEventCreateKeyboardEvent(source: Id, key: u16, down: bool) -> Id;
    fn CGEventKeyboardSetUnicodeString(event: Id, count: usize, text: *const u16);
    fn CGEventSetFlags(event: Id, flags: u64);
    fn CGEventPost(place: u32, event: Id);
    fn CGEventSourceKeyState(state: i32, key: u16) -> bool;
    fn CGEventSourceCounterForEventType(state: i32, kind: u32) -> u32;
    fn CGPreflightScreenCaptureAccess() -> bool;
    fn CGRequestScreenCaptureAccess() -> bool;
}

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn GetApplicationEventTarget() -> Id;
    fn InstallEventHandler(target: Id, handler: Handler, count: usize, kinds: *const EventKind, data: *mut c_void, made: *mut Id) -> i32;
    fn RegisterEventHotKey(key: u32, modifiers: u32, id: HotKeyId, target: Id, options: u32, made: *mut Id) -> i32;
    fn UnregisterEventHotKey(key: Id) -> i32;
    fn GetEventParameter(event: Id, name: u32, kind: u32, found: *mut u32, size: usize, read: *mut usize, data: *mut c_void) -> i32;
    fn IsSecureEventInputEnabled() -> u8;
}

fn selector(name: &CStr) -> Id {
    // SAFETY: the name is a C text, and the call only reads it.
    unsafe { sel_registerName(name.as_ptr()) }
}

/// Frees what the system makes in `work`. The main thread does that by itself, and other threads do not.
fn pooled<T>(work: impl FnOnce() -> T) -> T {
    // SAFETY: the pool ends on the thread where it started, after the work, and `work` returns no object of it.
    unsafe {
        let pool = objc_autoreleasePoolPush();
        let result = work();
        objc_autoreleasePoolPop(pool);
        result
    }
}

/// Sends a message with no argument that returns a pointer or a number of its size.
///
/// # Safety
/// `object` must be an object that knows `name`, and the message must return a value of 8 bytes that is no `f64`.
unsafe fn get(object: Id, name: &CStr) -> Id {
    let send: unsafe extern "C" fn(Id, Id) -> Id = unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    unsafe { send(object, selector(name)) }
}

/// Sends a message with one whole number.
///
/// # Safety
/// `object` must be an object that knows `name`, which takes one `NSInteger` or `NSUInteger`.
unsafe fn set(object: Id, name: &CStr, value: isize) {
    let send: unsafe extern "C" fn(Id, Id, isize) = unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    unsafe { send(object, selector(name), value) }
}

/// Sends a message with no argument that returns four numbers.
///
/// # Safety
/// `object` must be an object that knows `name`, which returns an `NSRect` or `NSEdgeInsets`.
unsafe fn four(object: Id, name: &CStr) -> Four {
    #[cfg(target_arch = "x86_64")]
    {
        let mut out = Four::default();
        let send: unsafe extern "C" fn(*mut Four, Id, Id) = unsafe { std::mem::transmute(objc_msgSend_stret as *const ()) };
        unsafe { send(&mut out, object, selector(name)) };
        out
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let send: unsafe extern "C" fn(Id, Id) -> Four = unsafe { std::mem::transmute(objc_msgSend as *const ()) };
        unsafe { send(object, selector(name)) }
    }
}

/// The screen for the island: the one with a notch, or the first one.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Screen {
    /// The left edge and the width, in points. The top edge is `y`, as the mouse counts it.
    pub x: f64,
    pub y: f64,
    pub width: f64,
    /// 0 on a screen with no notch.
    pub notch_width: f64,
    pub notch_height: f64,
}

/// Call it on the main thread. None when no screen is on.
pub fn screen() -> Option<Screen> {
    // SAFETY: NSScreen has had these messages since macOS 12, which is older than the oldest macOS that Crewdy runs on. The
    // caller is on the main thread, so the list of screens cannot change here.
    unsafe {
        let screens = get(objc_getClass(c"NSScreen".as_ptr()), c"screens");
        let count = get(screens, c"count") as usize;
        let at = |index: usize| {
            let send: unsafe extern "C" fn(Id, Id, usize) -> Id = std::mem::transmute(objc_msgSend as *const ());
            send(screens, selector(c"objectAtIndex:"), index)
        };
        // The system counts up from the bottom of the first screen, and the mouse counts down from its top.
        let first = (count > 0).then(|| four(at(0), c"frame"))?;
        let read = |screen: Id| {
            let (frame, safe) = (four(screen, c"frame"), four(screen, c"safeAreaInsets"));
            let (left, right) = (four(screen, c"auxiliaryTopLeftArea"), four(screen, c"auxiliaryTopRightArea"));
            let notch = safe.0 > 0.0 && left.2 > 0.0 && right.2 > 0.0;
            Screen {
                x: frame.0,
                y: first.3 - frame.1 - frame.3,
                width: frame.2,
                notch_width: if notch { frame.2 - left.2 - right.2 } else { 0.0 },
                notch_height: if notch { safe.0 } else { 0.0 },
            }
        };
        let screens: Vec<Screen> = (0..count).map(|index| read(at(index))).collect();
        screens.iter().find(|screen| screen.notch_width > 0.0).or(screens.first()).copied()
    }
}

/// The process ID of the app in front. 0 when it is Crewdy or none.
pub fn front_app() -> i32 {
    // SAFETY: NSWorkspace and NSRunningApplication work on every thread, and a message to nil returns 0. The ID is in the low
    // half of the value, and the cast keeps only that.
    let pid = pooled(|| unsafe {
        get(get(get(objc_getClass(c"NSWorkspace".as_ptr()), c"sharedWorkspace"), c"frontmostApplication"), c"processIdentifier") as usize as i32
    });
    if pid == std::process::id() as i32 { 0 } else { pid }
}

/// Puts an app in front again. It does nothing when that app ended.
pub fn to_front(pid: i32) {
    // SAFETY: as above. The arguments have the types that the messages take.
    pooled(|| unsafe {
        let find: unsafe extern "C" fn(Id, Id, i32) -> Id = std::mem::transmute(objc_msgSend as *const ());
        let app = find(objc_getClass(c"NSRunningApplication".as_ptr()), selector(c"runningApplicationWithProcessIdentifier:"), pid);
        set(app, c"activateWithOptions:", 0);
    });
}

/// Puts a window over the menu bar on every desktop, out of the way of the window keys.
///
/// # Safety
/// `window` must be a live NSWindow, and the caller must be on the main thread.
pub unsafe fn float(window: *mut c_void) {
    /// NSStatusWindowLevel is 25. One more is over the items of the menu bar.
    const LEVEL: isize = 26;
    /// On all desktops, still when they change, over full screen apps, and not in the list of windows.
    const PLACES: isize = 1 | 1 << 4 | 1 << 6 | 1 << 8;
    unsafe {
        set(window, c"setLevel:", LEVEL);
        set(window, c"setCollectionBehavior:", PLACES);
    }
}

/// Where the mouse is, from the top left corner of the first screen.
pub fn mouse() -> Option<Point> {
    // SAFETY: an event with no source only holds the state of now. Null is checked, and the event is released once.
    unsafe {
        let event = CGEventCreate(std::ptr::null_mut());
        if event.is_null() {
            return None;
        }
        let place = CGEventGetLocation(event);
        CFRelease(event);
        Some((place.x, place.y))
    }
}

/// The state of all keys, from every keyboard.
const ALL_KEYS: i32 = 0;
/// A key goes down, and the left, the right, and another button of the mouse.
const PRESSES: [u32; 4] = [10, 1, 3, 25];
/// Command, Shift, Option, and Control, left and right.
const MODIFIERS: [u16; 8] = [55, 54, 56, 60, 58, 61, 59, 62];

/// The number of a key that a person can hold to speak.
pub fn hold_key(name: &str) -> Option<u16> {
    match name {
        "fn" => Some(63),
        "right_option" => Some(61),
        _ => None,
    }
}

/// Whether a key is down now. It needs no permission, because it reads one key and no text.
pub fn is_down(key: u16) -> bool {
    // SAFETY: the call takes two numbers and returns one.
    unsafe { CGEventSourceKeyState(ALL_KEYS, key) }
}

/// Whether another modifier key is down with this one.
pub fn other_modifier(key: u16) -> bool {
    MODIFIERS.into_iter().any(|other| other != key && is_down(other))
}

/// How many keys and mouse buttons were pressed so far. It tells that one was pressed, and not which one.
pub fn presses() -> u32 {
    // SAFETY: the call takes two numbers and returns one.
    PRESSES.into_iter().fold(0, |sum, kind| sum.wrapping_add(unsafe { CGEventSourceCounterForEventType(ALL_KEYS, kind) }))
}

/// Whether macOS hides the keys from other apps now, as it does in a password box.
pub fn in_password_box() -> bool {
    // SAFETY: the call takes nothing.
    unsafe { IsSecureEventInputEnabled() != 0 }
}

/// Whether macOS lets Crewdy type in other apps. `ask` shows the window of macOS about it.
pub fn can_type(ask: bool) -> bool {
    // SAFETY: the dictionary holds one key and one value, which are constants of the system, and it is released once.
    unsafe {
        let (keys, values) = ([kAXTrustedCheckOptionPrompt], [kCFBooleanTrue]);
        let options = CFDictionaryCreate(
            std::ptr::null_mut(), keys.as_ptr(), values.as_ptr(), isize::from(ask), &raw const kCFTypeDictionaryKeyCallBacks,
            &raw const kCFTypeDictionaryValueCallBacks,
        );
        let trusted = AXIsProcessTrustedWithOptions(options);
        CFRelease(options);
        trusted != 0
    }
}

/// Types a text in the app in front. The clipboard stays as it is.
pub fn type_text(text: &str) -> Result<(), &'static str> {
    /// An event takes only a short text.
    const PART: usize = 16;
    const SESSION: u32 = 1;
    if !can_type(false) {
        return Err("Allow Crewdy in System Settings, Privacy & Security, Accessibility.");
    }
    let mut parts = vec![Vec::new()];
    for letter in text.chars() {
        // A letter of two units must not end up in two events.
        if parts.last().is_some_and(|part: &Vec<u16>| part.len() + letter.len_utf16() > PART) {
            parts.push(Vec::new());
        }
        parts.last_mut().expect("there is one part").extend(letter.encode_utf16(&mut [0; 2]).iter());
    }
    for part in parts {
        for down in [true, false] {
            // SAFETY: null is checked, the text lives longer than the call that copies it, and the event is released once.
            unsafe {
                let event = CGEventCreateKeyboardEvent(std::ptr::null_mut(), 0, down);
                if event.is_null() {
                    return Err("macOS did not take the text.");
                }
                CGEventKeyboardSetUnicodeString(event, part.len(), part.as_ptr());
                // A key that the person still holds must not turn the text into a command.
                CGEventSetFlags(event, 0);
                CGEventPost(SESSION, event);
                CFRelease(event);
            }
        }
        // Some apps lose letters that come at the same time.
        std::thread::sleep(std::time::Duration::from_millis(4));
    }
    Ok(())
}

/// Whether macOS lets Crewdy see other windows. The first question shows the window of macOS about it.
pub fn can_see_screen() -> bool {
    // SAFETY: both calls take nothing.
    unsafe { CGPreflightScreenCaptureAccess() || CGRequestScreenCaptureAccess() }
}

/// The keys that open the quick chat.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum HotKey {
    Chat = 1,
    /// The same keys with Shift. The person picks a part of the screen for the chat.
    Screen = 2,
}

const SIGNATURE: u32 = u32::from_be_bytes(*b"Crwd");
static PRESSED: OnceLock<Box<dyn Fn(HotKey) + Send + Sync>> = OnceLock::new();

extern "C" fn pressed(_: Id, event: Id, _: *mut c_void) -> i32 {
    const DIRECT: u32 = u32::from_be_bytes(*b"----");
    const HOT_KEY: u32 = u32::from_be_bytes(*b"hkid");
    /// eventNotHandledErr: the system gives the keys to the next one that waits for them.
    const NOT_MINE: i32 = -9874;
    let mut id = HotKeyId { signature: 0, id: 0 };
    // SAFETY: the system gives a live event, and `id` has the size that the call gets.
    let status = unsafe {
        GetEventParameter(event, DIRECT, HOT_KEY, std::ptr::null_mut(), size_of::<HotKeyId>(), std::ptr::null_mut(), (&raw mut id).cast())
    };
    let key = [HotKey::Chat, HotKey::Screen].into_iter().find(|key| *key as u32 == id.id);
    let (0, SIGNATURE, Some(key), Some(run)) = (status, id.signature, key, PRESSED.get()) else {
        return NOT_MINE;
    };
    run(key);
    0
}

/// Calls `run` on the main thread each time the person presses one of the keys. Call this once, on the main thread.
pub fn on_hot_key(run: impl Fn(HotKey) + Send + Sync + 'static) {
    const KEYBOARD: u32 = u32::from_be_bytes(*b"keyb");
    const PRESS: u32 = 5;
    if PRESSED.set(Box::new(run)).is_ok() {
        let kinds = [EventKind { class: KEYBOARD, kind: PRESS }];
        // SAFETY: the system copies the list, and the handler is a function that lives as long as the program.
        unsafe { InstallEventHandler(GetApplicationEventTarget(), pressed, 1, kinds.as_ptr(), std::ptr::null_mut(), std::ptr::null_mut()) };
    }
}

/// The number of the main key and the modifiers, as the system wants them, such as for "ctrl+option+space".
fn keys(text: &str) -> Option<(u32, u32)> {
    let (rest, last) = text.rsplit_once('+')?;
    let modifiers = rest.split('+').map(|name| match name {
        "cmd" => Some(0x100),
        "shift" => Some(0x200),
        "option" => Some(0x800),
        "ctrl" => Some(0x1000),
        _ => None,
    });
    let modifiers = modifiers.sum::<Option<u32>>()?;
    (last == "space").then_some((49, modifiers))
}

/// The keys that Crewdy takes now.
#[derive(Default)]
pub struct HotKeys {
    text: String,
    taken: Vec<usize>,
}

impl HotKeys {
    /// Takes these keys in every app, and gives the old ones back. An empty text takes none. Call it on the main thread. False
    /// when another app has one of the keys.
    pub fn take(&mut self, text: &str) -> bool {
        const SHIFT: u32 = 0x200;
        if self.text == text {
            return true;
        }
        self.text = text.into();
        for key in self.taken.drain(..) {
            // SAFETY: the key came from the call below, and it goes back once.
            unsafe { UnregisterEventHotKey(key as Id) };
        }
        let Some((key, modifiers)) = keys(text) else {
            return true;
        };
        let mut wanted = vec![(HotKey::Chat, modifiers)];
        // Keys that have Shift already have no second form.
        if modifiers & SHIFT == 0 {
            wanted.push((HotKey::Screen, modifiers | SHIFT));
        }
        wanted.into_iter().fold(true, |ok, (id, modifiers)| {
            let mut made = std::ptr::null_mut();
            let id = HotKeyId { signature: SIGNATURE, id: id as u32 };
            // SAFETY: `made` is a place for one pointer, and the target is the one of this app.
            let status = unsafe { RegisterEventHotKey(key, modifiers, id, GetApplicationEventTarget(), 0, &raw mut made) };
            if status == 0 {
                self.taken.push(made as usize);
            }
            ok && status == 0
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_offered_key_is_known() {
        assert!(crewdy_core::desk::HOLD_KEYS.iter().all(|key| hold_key(key).is_some()));
        assert!(crewdy_core::desk::QUICK_KEYS.iter().all(|text| keys(text).is_some()));
        assert_eq!(keys("ctrl+option+space"), Some((49, 0x1800)));
        assert_eq!((keys(""), keys("space"), keys("hyper+space"), keys("cmd+x")), (None, None, None, None));
    }

    #[test]
    fn the_system_answers() {
        // The main screen of a computer that runs this test can be off, so only the numbers of a screen count.
        if let Some((x, y)) = mouse() {
            assert!(x.is_finite() && y.is_finite());
        }
        assert!(!is_down(200), "no keyboard has this key");
    }
}
