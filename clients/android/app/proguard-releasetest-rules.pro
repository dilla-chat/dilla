# releaseTest only (never the release): what the instrumented tests take from the app, which R8 would otherwise remove from
# the app under test, or merge into another class. Nothing of the engine's glue or LiveKit: their rules are the release's.
# What is kept here R8 does not shrink in releaseTest, so a run of it says nothing about whether the release keeps those
# parts: the real release APK is checked statically only (scripts/check-android-apk.sh: classes and method names).
# The test runner's own parts, from the app's dependencies.
-keep class androidx.tracing.** { *; }
-keep class kotlin.** { *; }
# ReleaseWalk's parts of the app: its engine adapter (Engine.kt, Adapter.kt), keys and roots. Present, but renamed as in the
# release (allowobfuscation: the test APK is shrunk with the app's mapping); FactoryOnThePhone checks that R8 renamed.
-keep,allowobfuscation class chat.dilla.app.Engine, chat.dilla.app.EngineLibrary, chat.dilla.app.PhoneClient, chat.dilla.app.SignInFlow { *; }
-keep,allowobfuscation class chat.dilla.app.EngineException, chat.dilla.app.Owed, chat.dilla.app.Enrolled, chat.dilla.app.Enrolled$* { *; }
-keep,allowobfuscation class chat.dilla.app.InstanceRowView, chat.dilla.app.HomeView, chat.dilla.app.ServerView, chat.dilla.app.ChannelView { *; }
-keep,allowobfuscation class chat.dilla.app.ConversationView, chat.dilla.app.RowView, chat.dilla.app.RowView$*, chat.dilla.app.MessageView { *; }
-keep,allowobfuscation class chat.dilla.app.StatusView, chat.dilla.app.Phase, chat.dilla.app.EngineCalls, chat.dilla.app.AdapterKt { *; }
-keep,allowobfuscation class chat.dilla.app.RootsKt, chat.dilla.app.KeyStore { *; }
-keepclassmembers,allowobfuscation class chat.dilla.app.DillaApp { *; }
