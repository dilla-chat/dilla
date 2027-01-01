# The instrumented tests' APK, which R8 shrinks with the app's mapping when the app under test is shrunk (releaseTest):
# the test libraries name annotations that are not on the phone.
-dontwarn com.google.errorprone.annotations.**
