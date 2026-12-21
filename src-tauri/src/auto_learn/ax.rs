//! Minimal macOS Accessibility (AX) access: the focused text element, its
//! value, selection and caret. Every call is best effort; `None` means the
//! app doesn't expose it, and callers give up quietly.

use core_foundation::base::{CFEqual, CFGetTypeID, CFType, CFTypeID, CFTypeRef, TCFType};
use core_foundation::boolean::CFBoolean;
use core_foundation::string::{CFString, CFStringRef};
use log::debug;
use std::collections::HashSet;
use std::ffi::c_void;
use std::sync::Mutex;

type AXUIElementRef = CFTypeRef;
type AXError = i32;

#[repr(C)]
#[derive(Default)]
struct CFRange {
    location: isize,
    length: isize,
}

/// `kAXValueTypeCFRange`
const AX_VALUE_CFRANGE: u32 = 4;
/// Seconds an AX call may block before giving up on an unresponsive app.
const MESSAGING_TIMEOUT: f32 = 0.5;

#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    fn AXUIElementGetTypeID() -> CFTypeID;
    fn AXUIElementCreateSystemWide() -> AXUIElementRef;
    fn AXUIElementCreateApplication(pid: i32) -> AXUIElementRef;
    fn AXUIElementCopyAttributeValue(
        element: AXUIElementRef,
        attribute: CFStringRef,
        value: *mut CFTypeRef,
    ) -> AXError;
    fn AXUIElementSetAttributeValue(
        element: AXUIElementRef,
        attribute: CFStringRef,
        value: CFTypeRef,
    ) -> AXError;
    fn AXUIElementGetPid(element: AXUIElementRef, pid: *mut i32) -> AXError;
    fn AXUIElementSetMessagingTimeout(element: AXUIElementRef, timeout: f32) -> AXError;
    fn AXValueGetValue(value: CFTypeRef, the_type: u32, value_ptr: *mut c_void) -> u8;
    fn AXIsProcessTrusted() -> u8;
}

/// Chromium browsers only build their accessibility tree for assistive
/// apps that ask with `AXEnhancedUserInterface`.
const CHROMIUM_BUNDLES: &[&str] = &[
    "com.google.Chrome",
    "com.google.Chrome.beta",
    "company.thebrowser.Browser",
    "com.citrolabs.ego.lite",
    "com.microsoft.edgemac",
    "com.brave.Browser",
    "com.vivaldi.Vivaldi",
];

pub struct Element(CFType);

// SAFETY: AXUIElement is an immutable CF handle; the AX API is callable from
// any thread.
unsafe impl Send for Element {}

impl Element {
    fn from_create(ptr: AXUIElementRef) -> Option<Self> {
        if ptr.is_null() {
            return None;
        }
        // SAFETY: `ptr` came from a Create/Copy function, so we own it.
        let el = Element(unsafe { CFType::wrap_under_create_rule(ptr) });
        // SAFETY: valid element.
        unsafe { AXUIElementSetMessagingTimeout(el.raw(), MESSAGING_TIMEOUT) };
        Some(el)
    }

    fn raw(&self) -> AXUIElementRef {
        self.0.as_CFTypeRef()
    }

    fn attr(&self, name: &str) -> Option<CFType> {
        let key = CFString::new(name);
        let mut value: CFTypeRef = std::ptr::null();
        // SAFETY: valid element and key; `value` is an out-param we own on success.
        let err = unsafe {
            AXUIElementCopyAttributeValue(self.raw(), key.as_concrete_TypeRef(), &mut value)
        };
        if err != 0 || value.is_null() {
            return None;
        }
        // SAFETY: Copy rule: we own `value`.
        Some(unsafe { CFType::wrap_under_create_rule(value) })
    }

    fn string(&self, name: &str) -> Option<String> {
        self.attr(name)?
            .downcast::<CFString>()
            .map(|s| s.to_string())
    }

    fn element(&self, name: &str) -> Option<Element> {
        let value = self.attr(name)?;
        // SAFETY: plain type-id queries.
        if unsafe { CFGetTypeID(value.as_CFTypeRef()) != AXUIElementGetTypeID() } {
            return None;
        }
        // SAFETY: valid element.
        unsafe { AXUIElementSetMessagingTimeout(value.as_CFTypeRef(), MESSAGING_TIMEOUT) };
        Some(Element(value))
    }

    fn set_bool(&self, name: &str, value: bool) -> bool {
        let key = CFString::new(name);
        let v = if value {
            CFBoolean::true_value()
        } else {
            CFBoolean::false_value()
        };
        // SAFETY: valid element, key and value.
        unsafe {
            AXUIElementSetAttributeValue(self.raw(), key.as_concrete_TypeRef(), v.as_CFTypeRef())
                == 0
        }
    }

    pub fn pid(&self) -> Option<i32> {
        let mut pid = 0;
        // SAFETY: valid element; `pid` is an out-param.
        (unsafe { AXUIElementGetPid(self.raw(), &mut pid) } == 0).then_some(pid)
    }

    /// The text of an editable field.
    pub fn value(&self) -> Option<String> {
        self.string("AXValue")
    }

    pub fn selected_text(&self) -> Option<String> {
        self.string("AXSelectedText")
    }

    pub fn is_editable(&self) -> bool {
        matches!(
            self.string("AXRole").as_deref(),
            Some("AXTextField" | "AXTextArea" | "AXComboBox")
        )
    }

    /// Selection as (start, length) in UTF-16 units; length 0 is a caret.
    pub fn selected_range(&self) -> Option<(usize, usize)> {
        let value = self.attr("AXSelectedTextRange")?;
        let mut range = CFRange::default();
        // SAFETY: `range` matches kAXValueTypeCFRange's layout.
        let ok = unsafe {
            AXValueGetValue(
                value.as_CFTypeRef(),
                AX_VALUE_CFRANGE,
                &mut range as *mut CFRange as *mut c_void,
            )
        };
        if ok == 0 || range.location < 0 || range.length < 0 {
            return None;
        }
        Some((range.location as usize, range.length as usize))
    }

    /// Password fields never expose their text, and must never be read.
    pub fn is_secure(&self) -> bool {
        self.string("AXSubrole").as_deref() == Some("AXSecureTextField")
            || self.string("AXRole").as_deref() == Some("AXSecureTextField")
    }

    pub fn same_as(&self, other: &Element) -> bool {
        // SAFETY: both are valid CF objects.
        unsafe { CFEqual(self.raw(), other.raw()) != 0 }
    }
}

pub fn is_trusted() -> bool {
    // SAFETY: no arguments.
    unsafe { AXIsProcessTrusted() != 0 }
}

fn bundle_id(pid: i32) -> Option<String> {
    use objc2_app_kit::NSRunningApplication;
    let app = NSRunningApplication::runningApplicationWithProcessIdentifier(pid)?;
    app.bundleIdentifier().map(|s| s.to_string())
}

/// Asks Electron and Chromium apps to expose their accessibility tree. Done
/// once per process; harmless for apps that ignore it.
fn enable_app_accessibility(pid: i32) {
    static DONE: Mutex<Option<HashSet<i32>>> = Mutex::new(None);
    {
        let mut done = DONE.lock().unwrap_or_else(|e| e.into_inner());
        if !done.get_or_insert_with(HashSet::new).insert(pid) {
            return;
        }
    }
    // SAFETY: plain constructor.
    let Some(app) = Element::from_create(unsafe { AXUIElementCreateApplication(pid) }) else {
        return;
    };
    let manual = app.set_bool("AXManualAccessibility", true);
    let bundle = bundle_id(pid);
    let enhanced = bundle
        .as_deref()
        .is_some_and(|b| CHROMIUM_BUNDLES.contains(&b))
        && app.set_bool("AXEnhancedUserInterface", true);
    debug!(
        "auto-learn: accessibility requested for {:?} (manual={manual}, enhanced={enhanced})",
        bundle
    );
}

/// The focused UI element of the frontmost app.
pub fn focused_element() -> Option<Element> {
    if !is_trusted() {
        return None;
    }
    // SAFETY: plain constructor.
    let system = Element::from_create(unsafe { AXUIElementCreateSystemWide() })?;
    if let Some(app) = system.element("AXFocusedApplication") {
        if let Some(pid) = app.pid() {
            enable_app_accessibility(pid);
        }
        if let Some(el) = app.element("AXFocusedUIElement") {
            return Some(el);
        }
    }
    system.element("AXFocusedUIElement")
}
