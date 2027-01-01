# What R8 must keep in an app that shrinks (the release): the engine is reached by name from native code and by reflection.
# LiveKit's Java side of libwebrtc (libwebrtc.jar): its natives are bound by name, and libwebrtc's C++ finds its classes,
# methods and fields by name (FindClass, GetMethodID) from threads of its own. Both of its packages: livekit.org.jni_zero
# is what webrtc::InitAndroid looks up first, in JNI_OnLoad (without it the app aborts as it loads the library).
-keep class livekit.org.webrtc.** { *; }
-keep class livekit.org.jni_zero.** { *; }
-dontwarn livekit.org.webrtc.**
-dontwarn livekit.org.jni_zero.**
# The UniFFI glue: JNA binds its interface's methods to the library's functions by name, and reads its Structure fields by
# reflection. NativeInit's native method is bound by name.
-keep class chat.dilla.engine.** { *; }
# JNA reads its own classes and fields by reflection, also from its native part.
-keep class com.sun.jna.** { *; }
-keepclassmembers class * extends com.sun.jna.** { public *; }
-dontwarn java.awt.**
