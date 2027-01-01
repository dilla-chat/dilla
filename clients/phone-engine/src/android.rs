//! Android only: the engine's two JNI entry points (phone voice plan, section 5, task A2). UniFFI reaches the library
//! through JNA, whose `dlopen` neither runs `JNI_OnLoad` nor ties the library to the app's class loader, so the app loads
//! it first with `System.loadLibrary("phone_engine")` (which runs [`JNI_OnLoad`]) and then calls
//! `chat.dilla.engine.NativeInit.initAndroid(applicationContext)` ([`Java_chat_dilla_engine_NativeInit_initAndroid`]).
//!
//! - `JNI_OnLoad` hands the Java VM to libwebrtc (`webrtc::InitAndroid`: the VM, and the class loader of the thread that
//!   loads the library, the app's). Without it, building LiveKit's peer connection factory crashes in
//!   `AttachCurrentThreadIfNeeded`: on Android the factory always makes the MediaCodec video factories, which need the VM,
//!   even for a call without video.
//! - `initAndroid` keeps a global reference to the application context and gives it, with the VM, to `ndk-context`, where
//!   cpal's AAudio host finds it (listing devices and opening an output stream panic without it). From then on a voice
//!   call may open media ([`ready`]); before, it answers `E_VOICE_NOT_READY`.
//!
//! Nothing here logs. The unsafe code is the JNI calls and the two initialisers; each states what it relies on.

use std::ffi::c_void;
use std::sync::Once;
use std::sync::atomic::{AtomicBool, Ordering};

use jni_sys::{JNI_ERR, JNI_OK, JNI_VERSION_1_6, JNIEnv, JavaVM, jclass, jint, jobject};

/// Set once `initAndroid` has handed the context over: voice may open media.
static READY: AtomicBool = AtomicBool::new(false);
/// `ndk_context::initialize_android_context` asserts it runs once per process: after it, `initAndroid` does nothing.
static CONTEXT: Once = Once::new();

/// Whether `initAndroid` ran in this process.
pub(crate) fn ready() -> bool {
    READY.load(Ordering::Acquire)
}

/// Runs when `System.loadLibrary("phone_engine")` loads the library (never through JNA's `dlopen`).
///
/// # Safety
/// Called by the Java VM alone, with its own valid `JavaVM` pointer, on the thread that loads the library.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn JNI_OnLoad(vm: *mut JavaVM, _reserved: *mut c_void) -> jint {
    if vm.is_null() {
        return JNI_ERR;
    }
    // A panic must not cross into the VM: it would abort the app.
    // SAFETY: the VM's own pointer, checked non-null above.
    let ok = std::panic::catch_unwind(|| unsafe { webrtc_init(vm) }).is_ok();
    if ok { JNI_VERSION_1_6 } else { JNI_ERR }
}

/// `chat.dilla.engine.NativeInit.initAndroid(context)`: the application context for the audio stack. Idempotent, and
/// retried by the next call if a JNI step fails: those run before the one-time part, which only a reference that was made
/// reaches. Only those are retried: a panic inside the one-time part poisons its `Once`, every later call panics there
/// (caught here), and voice stays not ready for the life of the process. Until it succeeds, voice answers
/// E_VOICE_NOT_READY (fail closed).
///
/// # Safety
/// Called by the Java VM alone, as the static native method it implements: `env` is the calling thread's valid
/// `JNIEnv`, `context` a valid local reference (an `android.content.Context`) or null.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_chat_dilla_engine_NativeInit_initAndroid(
    env: *mut JNIEnv,
    _class: jclass,
    context: jobject,
) {
    if env.is_null() || context.is_null() || ready() {
        return;
    }
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: `env` is the VM's valid JNIEnv for this thread (the contract above); its function table is the VM's and
        // outlives the call, and GetJavaVM, NewGlobalRef and DeleteGlobalRef are JNI 1.2 functions every Android VM has.
        let table = unsafe { &**env };
        let (Some(get_vm), Some(new_global), Some(delete_global)) =
            (table.GetJavaVM, table.NewGlobalRef, table.DeleteGlobalRef)
        else {
            return;
        };
        let mut vm: *mut JavaVM = std::ptr::null_mut();
        // SAFETY: as above; `vm` is a valid place for the VM's pointer.
        if unsafe { get_vm(env, &mut vm) } != JNI_OK || vm.is_null() {
            return;
        }
        // A global reference: the context outlives this call, and the process. The one handed over is never deleted.
        // SAFETY: as above; `context` is a valid local reference.
        let global = unsafe { new_global(env, context) };
        if global.is_null() {
            return;
        }
        let mut handed = false;
        CONTEXT.call_once(|| {
            // SAFETY: `vm` is the process's valid, non-null VM. Idempotent in libwebrtc: JNI_OnLoad did it already, as
            // loading the library through System.loadLibrary is the only way this method resolves.
            unsafe { webrtc_init(vm) };
            // SAFETY: `vm` is the process's VM and `global` a global reference to the application context, both valid
            // for the life of the process; `CONTEXT` makes this the one call ndk-context allows.
            unsafe { ndk_context::initialize_android_context(vm.cast(), global.cast()) };
            READY.store(true, Ordering::Release);
            handed = true;
        });
        if !handed {
            // Another call handed its own over first: this one is not needed.
            // SAFETY: `global` is the global reference made above, used nowhere else.
            unsafe { delete_global(env, global) };
        }
    }));
}

/// Hands the VM to libwebrtc (idempotent there). Without `voice` there is no libwebrtc, and nothing to do.
///
/// # Safety
/// `vm` must be the process's valid, non-null `JavaVM`.
unsafe fn webrtc_init(vm: *mut JavaVM) {
    #[cfg(feature = "voice")]
    // SAFETY: the caller's contract; webrtc_sys's JavaVM is the same C type (`jni.h`'s), opaque.
    unsafe {
        webrtc_sys::android::ffi::init_android(vm.cast())
    };
    #[cfg(not(feature = "voice"))]
    let _ = vm;
}
