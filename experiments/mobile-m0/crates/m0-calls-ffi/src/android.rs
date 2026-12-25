//! What Android runs when `System.loadLibrary` loads this library.

use std::ffi::c_void;
use std::sync::OnceLock;

use jni::JavaVM;
use jni::sys::{JNI_ERR, JNI_VERSION_1_6, jint};

static JAVA_VM: OnceLock<JavaVM> = OnceLock::new();

/// The Java VM that loaded this library; `None` when nothing called `System.loadLibrary` for it (JNA alone does not).
pub fn java_vm() -> Option<&'static JavaVM> {
    JAVA_VM.get()
}

/// Keeps the Java VM and hands it to LiveKit's library, which looks up its own Java classes here: `libwebrtc.jar` must be
/// in the app. LiveKit's library has a `JNI_OnLoad` too, alone in its object file; this one is found first, so the
/// linker never takes that file in.
///
/// # Safety
/// Only the Java VM calls this, with a pointer to itself.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn JNI_OnLoad(
    vm: *mut jni::sys::JavaVM,
    _reserved: *mut c_void,
) -> jint {
    // SAFETY: the VM passes a valid pointer to itself; from_raw refuses a null one.
    let Ok(vm) = (unsafe { JavaVM::from_raw(vm) }) else {
        return JNI_ERR;
    };
    libwebrtc::android::initialize_android(JAVA_VM.get_or_init(|| vm));
    JNI_VERSION_1_6
}
