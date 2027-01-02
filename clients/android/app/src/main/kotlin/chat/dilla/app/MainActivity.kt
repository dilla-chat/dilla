package chat.dilla.app

import kotlinx.coroutines.withContext
import chat.dilla.components.copyToClipboard
import android.app.Application
import android.content.pm.ApplicationInfo
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.provider.Settings
import android.text.format.DateFormat
import android.text.format.DateUtils
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.layout.Box
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.toArgb
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import chat.dilla.conversation.ConversationScreen
import chat.dilla.design.DillaTheme
import chat.dilla.design.LocalSecretPages
import chat.dilla.design.LocalWatchCover
import chat.dilla.design.PictureSource
import chat.dilla.design.SecretPages
import chat.dilla.design.SecureWindow
import chat.dilla.design.WatchCover
import chat.dilla.design.recentsCover
import chat.dilla.home.DmsScreen
import chat.dilla.home.HomeScreen
import chat.dilla.model.OutputKind
import chat.dilla.model.PictureRef
import chat.dilla.signin.AddDeviceScreen
import chat.dilla.signin.CodeScreen
import chat.dilla.signin.SignInScreen
import chat.dilla.signin.StartScreen
import chat.dilla.voice.RoomScreen
import chat.dilla.voice.VoicePreviewScreen
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import java.util.Date
import java.util.Locale
import java.util.TimeZone
import chat.dilla.screens.R as ScreensR

/** What lives as long as the process: the engine, its keys and the pages. The engine's folder and the keys are in noBackupFilesDir. */
class DillaApp : Application() {
    /** The engine's library is loaded by the system first, before the glue (JNA) touches it: only then does its JNI_OnLoad
     *  run, which voice needs, as it needs the application context (NativeInit). */
    override fun onCreate() {
        super.onCreate()
        System.loadLibrary("phone_engine")
        chat.dilla.engine.NativeInit.initAndroid(this)
    }

    val keys: KeyStore by lazy { SealedKeys(noBackupFilesDir.resolve("keys"), KeystoreSealer()) }
    /** The roots go first, before the engine opens and before any sign-in or start. */
    private val library: EngineLibrary by lazy { EngineCalls.also { it.setRoots(systemRoots()) } }
    /** Over noBackupFilesDir/dilla. The loopback only where the app can be debugged: the walk's test host is there. */
    /** A build that can be debugged: only there the engine and the passkey page take a loopback address (the walk's test host). */
    val debuggable: Boolean get() = applicationInfo.flags and ApplicationInfo.FLAG_DEBUGGABLE != 0
    val engine: Engine by lazy {
        library.let { openEngine(noBackupFilesDir.resolve("dilla").path, keys, allowLoopback = debuggable) }
    }
    val session: Session by lazy { Session(engine, library, ::systemRoots, Preferences(this)) }
    val nav: Navigator by lazy { Navigator(if (session.instance != null) Page.Home else Page.Start) }
    /** A voice call, as long as the process: it holds its client while the call lives (VoiceHolder). */
    val voice: VoiceHolder by lazy { VoiceHolder(this, session, Preferences(this)).also { holder -> holder.ended = { read -> desk.seen(withContext(Dispatchers.IO) { desk.read(read) }) { dock -> dockOf(dock, OutputKind.Speaker) } } } }
    /** What the voice pages share. */
    val desk = CallDesk()
    val texts: Texts by lazy { PhoneTexts(this) }
}

/** The instance the app opens, kept in the app's preferences: an id only. */
private class Preferences(context: Context) : Remembered, Refusals {
    private val preferences = context.getSharedPreferences("app", Context.MODE_PRIVATE)
    override var instance: String?
        get() = preferences.getString("instance", null)
        set(value) { preferences.edit().putString("instance", value).apply() }
    override var refused: Set<String>
        get() = preferences.getStringSet("refused", null).orEmpty().toSet()
        set(value) { preferences.edit().putStringSet("refused", value).apply() }
    override var gapsTold: String?
        get() = preferences.getString("gapsTold", null)
        set(value) { preferences.edit().putString("gapsTold", value).apply() }
    override var noArchiveTold: String?
        get() = preferences.getString("noArchiveTold", null)
        set(value) { preferences.edit().putString("noArchiveTold", value).apply() }
}

/** Times as the phone writes them; days as the design words them. */
private class PhoneTexts(private val context: Context) : Texts {
    override val utcOffsetMinutes: Int get() = TimeZone.getDefault().getOffset(System.currentTimeMillis()) / 60_000
    override fun time(atMs: Long): String = DateFormat.getTimeFormat(context).format(Date(atMs))
    override fun lastAt(atMs: Long, day: DayHint): String = when (day) {
        DayHint.Today -> time(atMs)
        DayHint.Yesterday -> context.getString(ScreensR.string.d1_day_yesterday)
        DayHint.ThisWeek -> DateFormat.format(DateFormat.getBestDateTimePattern(Locale.getDefault(), "EEE"), atMs).toString()
        DayHint.Older -> DateUtils.formatDateTime(context, atMs, DateUtils.FORMAT_SHOW_DATE or DateUtils.FORMAT_NUMERIC_DATE)
    }
    override fun day(dayStartMs: Long): String = when {
        DateUtils.isToday(dayStartMs) -> context.getString(ScreensR.string.d1_day_today)
        DateUtils.isToday(dayStartMs + DateUtils.DAY_IN_MILLIS) -> context.getString(ScreensR.string.d1_day_yesterday)
        else -> DateUtils.formatDateTime(context, dayStartMs, DateUtils.FORMAT_SHOW_DATE or DateUtils.FORMAT_SHOW_WEEKDAY)
    }
}

/**
 * The one activity. Foreground only: the client starts when the app is seen and stops when it is not, so that no file of the store stays open in the
 * background, and the pages and their models go with it. A voice call is the one exception: while it lives the client runs on (Session's CallLife).
 */
class MainActivity : ComponentActivity() {
    private val app get() = application as DillaApp
    /** Join from a page of this activity: the microphone and the notification asked at the first one. */
    lateinit var voiceJoin: VoiceJoin
        private set

    /** The call as this activity's pages drive it. */
    internal val calling: Calling by lazy {
        Calling(object : PhoneCall, CallControls by app.voice {
            override fun join(channelId: String, answer: (String?) -> Unit) = voiceJoin.join(channelId, answer)
        }, app.desk)
    }

    /** The system's settings of this app, where the microphone is allowed. */
    internal fun openAppSettings() {
        startActivity(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.fromParts("package", packageName, null)))
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        voiceJoin = VoiceJoin(this, app.voice)
        BluetoothAsk(this, app.voice)
        val bars = SystemBarStyle.dark(Color.Transparent.toArgb())
        enableEdgeToEdge(bars, bars)
        lifecycle.addObserver(LifecycleEventObserver { _, event ->
            when (event) {
                Lifecycle.Event.ON_START -> app.session.start()
                Lifecycle.Event.ON_STOP -> app.session.stop(changingConfigurations = isChangingConfigurations)
                else -> Unit
            }
        })
        setContent { App(app, this) }
    }
}

/** Pictures are not loaded in v0: their place is kept. */
private object NoPictures : PictureSource {
    @Composable
    override fun Picture(picture: PictureRef, modifier: Modifier, whole: Boolean) = Box(modifier, Alignment.Center) {}
}

@Composable
private fun App(app: DillaApp, activity: MainActivity) {
    val secrets = remember(activity) { SecretPages { secret -> SecureWindow.hold(activity.window, SecureWindow.Reason.SecretPage, secret) } }
    val watched = remember(activity) { WatchCover { on -> recentsCover(activity)(on) } }
    DillaTheme(pictures = NoPictures) {
        CompositionLocalProvider(LocalSecretPages provides secrets, LocalWatchCover provides watched) {
            val stack by app.nav.stack.collectAsState()
            BackHandler(enabled = stack.size > 1) { app.nav.back() }
            val page = stack.last()
            // In the background no page of the client is there, and no model with it: they come anew, and ask anew, when the app is seen again.
            // A sign-in's pages keep what was typed, as a person may go to a password manager and back.
            val seen by app.session.seen.collectAsState()
            val tab = remember(activity) { PasskeyTab(activity) }
            if (seen || !page.needsClient) key(page) { PageOf(page, app, tab, activity) }
        }
    }
}

/** A page's model lives as long as the page is on top, and its calls with it. */
@Composable
private fun <M : Model<*, *>> model(make: (CoroutineScope) -> M): M {
    val scope = remember { CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate) }
    val model = remember { make(scope) }
    DisposableEffect(model) { onDispose { model.leave(); scope.cancel() } }
    return model
}

@Composable
private fun PageOf(page: Page, app: DillaApp, tab: PasskeyTab, activity: MainActivity) {
    val io = Dispatchers.IO
    val engine = app.engine
    val session = app.session
    val nav = app.nav
    val texts = app.texts
    when (page) {
        Page.Start -> { val m = model { StartModel(engine, session, nav, it, io) }; val s by m.state.collectAsState(); StartScreen(s, m::send) }
        is Page.SignIn -> {
            val m = model { SignInModel(page.flow, page.address, nav, it, io, allowLoopback = app.debuggable) }
            DisposableEffect(m) { val following = tab.follow(m); onDispose { following.cancel() } }
            val s by m.state.collectAsState()
            SignInScreen(s, m::send)
        }
        is Page.Code -> { val m = model { CodeModel(page.flow, page.address, page.handle, page.wrongBackupCode, nav, it, io) }; val s by m.state.collectAsState(); CodeScreen(s, m::send) }
        is Page.AddDevice -> {
            val m = model { AddDeviceModel(page.flow, page.address, page.handle, page.backupCode, session, nav, it, io, engine::signIn) }
            val s by m.state.collectAsState()
            AddDeviceScreen(s, m::send)
        }
        Page.Home -> { val m = model { HomeModel(session, nav, it, io, activity.calling) }; val s by m.state.collectAsState(); HomeScreen(s, m::send) }
        Page.Dms -> { val m = model { DmsModel(session, texts, nav, it, io, calling = activity.calling) }; val s by m.state.collectAsState(); DmsScreen(s, m::send) }
        is Page.VoicePreview -> { val m = model { VoicePreviewModel(session, page, activity.calling, nav, it, io) }; val s by m.state.collectAsState(); VoicePreviewScreen(s, m::send) }
        is Page.VoiceRoom -> { val m = model { RoomModel(session, page, activity.calling, nav, it, io, activity::openAppSettings) }; val s by m.state.collectAsState(); RoomScreen(s, m::send) }
        is Page.Conversation -> {
            val m = model { ConversationModel(session, page.id, texts, nav, it, io, clipboard = { text -> copyToClipboard(app, text) }, calling = activity.calling) }
            val s by m.state.collectAsState()
            ConversationScreen(s) { _, action -> m.send(action) }
        }
    }
}
