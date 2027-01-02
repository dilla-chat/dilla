# The release's own rules, beyond the default and the engine's consumer rules.
# No library logs in a release: Core-Telecom writes the call's endpoints to the system log (a Bluetooth device's name among them),
# and the app logs nothing there itself (Diag, debug builds only). R8 takes out every call of android.util.Log whose answer is unused.
-assumenosideeffects class android.util.Log {
    public static int v(...);
    public static int d(...);
    public static int i(...);
    public static int w(...);
    public static int e(...);
    public static int wtf(...);
    public static int println(...);
}
