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

// Functions of LiveKit's library that no crate passes on, by their C++ names. A library that names them otherwise does
// not link.
unsafe extern "C" {
    /// `bool webrtc::InitializeSSL()`
    #[link_name = "_ZN6webrtc13InitializeSSLEv"]
    fn initialize_ssl() -> bool;

    /// `void webrtc::SetPlatformCertificateVerifierFactory(std::unique_ptr<webrtc::SSLCertificateVerifier> (*)())`
    #[link_name = "_ZN6webrtc37SetPlatformCertificateVerifierFactoryEPFNSt6__ndk110unique_ptrINS_22SSLCertificateVerifierENS0_14default_deleteIS2_EEEEvE"]
    fn set_platform_certificate_verifier_factory(factory: unsafe extern "C" fn());

    /// `std::unique_ptr<webrtc::SSLCertificateVerifier> webrtc::jni::CreateAndroidCertificateVerifier()`. Only its address
    /// is used: Rust cannot call it, because the C++ result is not declared here.
    #[link_name = "_ZN6webrtc3jni32CreateAndroidCertificateVerifierEv"]
    fn create_android_certificate_verifier();
}

// M0: Task 12c checks step 4 with a relayed call: TURN over TLS on Android, with a public certificate.
/// Does what the `JNI_OnLoad` of LiveKit's own library does. That one is alone in its object file; this one is found first,
/// so the linker never takes that file in, and each of its steps has to be here:
///
/// 1. `InitGlobalJniVariables`: keeps the Java VM;
/// 2. `InitializeSSL`;
/// 3. `InitClassLoader`: looks up LiveKit's Java classes, so `libwebrtc.jar` must be in the app;
/// 4. `SetPlatformCertificateVerifierFactory`: Android's own certificate check, for a chain WebRTC's few built-in roots do
///    not cover. Without it TURN over TLS fails with such a certificate.
///
/// `initialize_android` is 1 and 3 in one, so 2 comes after 3 here; it is `OPENSSL_init_ssl` and touches no Java. Calling 1
/// and 3 one by one would keep the order, but `initialize_android_context` would then do 1 again, which aborts.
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
    // SAFETY: both take and give what is declared above, the factory has the type its setter wants, and no TLS handshake can
    // run yet: the library is still loading.
    unsafe {
        assert!(initialize_ssl(), "InitializeSSL");
        set_platform_certificate_verifier_factory(create_android_certificate_verifier);
    }
    JNI_VERSION_1_6
}
