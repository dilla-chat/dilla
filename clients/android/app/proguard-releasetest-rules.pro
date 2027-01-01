# releaseTest only (never the release): what the instrumented tests' runner and code take from the app's own
# dependencies, which R8 would otherwise remove from the app under test. Nothing of the engine: its rules are the release's.
-keep class androidx.tracing.** { *; }
-keep class kotlin.** { *; }
