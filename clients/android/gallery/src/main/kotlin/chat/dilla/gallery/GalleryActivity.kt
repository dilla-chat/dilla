package chat.dilla.gallery

import android.content.Intent
import android.content.pm.ActivityInfo
import android.content.res.Configuration
import android.os.Build
import android.os.Bundle
import android.view.SurfaceControl
import android.view.View
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.BackHandler
import androidx.activity.compose.LocalActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.viewModels
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.node.RootForTest
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.unit.DpSize
import androidx.compose.ui.unit.dp
import chat.dilla.design.Colors
import chat.dilla.design.Dilla
import chat.dilla.design.DillaText
import chat.dilla.design.DillaTheme
import chat.dilla.design.LocalSecretPages
import chat.dilla.design.LocalWatchCover
import chat.dilla.design.LookSettings
import chat.dilla.design.SecretPages
import chat.dilla.design.SecureWindow
import chat.dilla.design.Sizes
import chat.dilla.design.Type
import chat.dilla.design.systemLook
import java.io.File
import java.lang.ref.WeakReference
import kotlin.coroutines.resume
import kotlinx.coroutines.delay
import kotlinx.coroutines.suspendCancellableCoroutine

/** What stands in the file `drawn` before an id that has no screen yet, or that the catalogue does not know. */
internal const val NOT_BUILT = "not built: "
internal const val UNKNOWN = "unknown: "
/** What stands there for the list of all ids. */
internal const val LIST = "list"
internal const val FRAME = "frame"

/**
 * Opens any state of the design. The extras are all texts:
 *   id        an id of the catalogue; without one, the list
 *   walk      the number of a path, instead of an id
 *   rows      a conversation of so many messages, instead of an id: scripts/measure.sh scrolls through it
 *   text      the factor of the text size, such as 2.0      contrast  on | off
 *   motion    full | reduced                                frame     a smaller phone inside this one, such as 360x640
 *   pictures  on: somebody takes pictures, also of a page with a secret, which else keeps itself out of every screenshot as in the app.
 *             `drawn` then waits for the display itself, which only a phone from Android 13 on tells
 *   part      2, 3 …: a page that is longer than the display, so many times moved on from where it opens
 * Without text, contrast and motion the phone's settings count.
 * When it stands on the display, the files folder holds `look` (what counts now), `more` (yes | no: whether there is another part) and
 * then `drawn` (the id).
 */
class GalleryActivity : ComponentActivity() {
    private var asked by mutableStateOf<Request?>(null)
    private val models: Models by viewModels()

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val bars = SystemBarStyle.dark(Color.Transparent.toArgb())
        enableEdgeToEdge(bars, bars)
        asked = Request(intent)
        // By number, not by the request: that is a new one after the phone was turned, and what a page saved would not be found again.
        setContent { asked?.let { key(models.asks) { Gallery(it, filesDir, models) } } }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        models.tapped = null
        models.asks++
        asked = Request(intent)
    }
}

/** Not a data class: who asks for the same again gets it opened again. */
internal class Request(intent: Intent) {
    private val extras = intent.extras ?: Bundle.EMPTY
    val id: String? = extras.getString("id")
    val walk: Int? = extras.getString("walk")?.toInt()
    val rows: Int? = extras.getString("rows")?.toInt()
    val part: Int = extras.getString("part")?.toInt() ?: 1
    private val text: Float? = extras.getString("text")?.toFloat()
    private val contrast: Boolean? = extras.getString("contrast")?.let { oneOf("contrast", it, no = "off", yes = "on") }
    private val reducedMotion: Boolean? = extras.getString("motion")?.let { oneOf("motion", it, no = "full", yes = "reduced") }
    val pictures: Boolean = extras.getString("pictures")?.let { oneOf("pictures", it, no = "off", yes = "on") } ?: false
    val frame: DpSize? = extras.getString("frame")?.split("x")?.let { (width, height) -> DpSize(width.toInt().dp, height.toInt().dp) }

    fun look(system: LookSettings) = LookSettings(text ?: system.textFactor, contrast ?: system.contrast, reducedMotion ?: system.reducedMotion)

    private fun oneOf(name: String, value: String, no: String, yes: String): Boolean {
        require(value == no || value == yes) { "$name is $no or $yes, not $value" }
        return value == yes
    }
}

@Composable
internal fun Gallery(request: Request, files: File, models: Models, fixtures: List<Fixture> = Family.entries.flatMap { it.built.fixtures }) {
    val look = request.look(system = systemLook())
    val id = models.tapped ?: request.id
    val fixture = fixtures.firstOrNull { it.id == id }
    val walk = Family.entries.firstNotNullOfOrNull { family -> family.built.walks.firstOrNull { it.number == request.walk } }
    val sideways = fixture?.sideways == true
    val activity = LocalActivity.current
    SideEffect { activity?.requestedOrientation = if (sideways) ActivityInfo.SCREEN_ORIENTATION_LANDSCAPE else ActivityInfo.SCREEN_ORIENTATION_PORTRAIT }

    val secrets = remember(activity, request) {
        SecretPages { secret -> activity?.window?.let { SecureWindow.hold(it, SecureWindow.Reason.SecretPage, secret && !request.pictures) } }
    }
    // Kept across a turn of the phone: what is watched is not let go while the activity is made again.
    SideEffect { models.shownBy = activity?.let { WeakReference(it) } }
    val watched = models.watch
    DillaTheme(look, PlaceholderPictures) { CompositionLocalProvider(LocalSecretPages provides secrets, LocalWatchCover provides watched) {
        Frame(if (sideways) request.frame?.let { DpSize(it.height, it.width) } else request.frame) {
            BackHandler(enabled = models.tapped != null) { models.tapped = null }
            val entry = Catalogue.entries.firstOrNull { it.id == id }
            val shows = when {
                fixture != null -> fixture.id
                id != null && entry != null -> NOT_BUILT + id
                id != null -> UNKNOWN + id
                request.rows != null -> "rows=${request.rows}"
                walk != null -> "walk=${walk.number}"
                request.walk != null -> "${NOT_BUILT}walk=${request.walk}"
                else -> LIST
            }
            key(shows) {
                CompositionLocalProvider(LocalModels provides remember { models.of(shows) }) {
                    when {
                        fixture != null -> fixture.screen()
                        id == null && request.rows != null -> longConversation(request.rows).screen()
                        shows == LIST -> List { models.tapped = it }
                        walk != null && id == null -> walk.screen()
                        else -> Message(listOfNotNull(shows, entry?.title))
                    }
                }
                // A phone that is still turning is not there yet.
                val turned = (LocalConfiguration.current.orientation == Configuration.ORIENTATION_LANDSCAPE) == sideways
                val view = LocalView.current
                if (turned) LaunchedEffect(look) {
                    delay(fixture?.after?.toLong() ?: 0L)
                    repeat(FRAMES_TO_SETTLE) { withFrameNanos {} }
                    val more = (view as RootForTest).moveOn(request.part - 1)
                    if (request.pictures) view.waitForDisplay() else repeat(FRAMES_TO_SETTLE) { withFrameNanos {} }
                    files.put("look", "text=${look.textFactor} contrast=${if (look.contrast) "on" else "off"} motion=${if (look.reducedMotion) "reduced" else "full"}")
                    files.put("more", if (more) "yes" else "no")
                    files.put("drawn", shows)
                }
            }
        }
    } }
}
/** One in which the page is laid out, and one for what it does only once it knows how large it is. */
private const val FRAMES_TO_SETTLE = 2

/** Goes on [times] through what scrolls up and down here, most of the display each time, and tells whether there is more. A conversation opens at its end, and goes back from there. */
private suspend fun RootForTest.moveOn(times: Int): Boolean {
    fun scroller(): SemanticsNode? = generateSequence(listOf(semanticsOwner.rootSemanticsNode)) { nodes -> nodes.flatMap { it.children }.ifEmpty { null } }.flatten()
        .filter { SemanticsActions.ScrollByOffset in it.config && (it.config.getOrNull(SemanticsProperties.VerticalScrollAxisRange)?.maxValue?.invoke() ?: 0f) > 0f }.maxByOrNull { it.size.height }
    val opened = scroller() ?: return false
    val back = with(opened.config[SemanticsProperties.VerticalScrollAxisRange]) { value() >= maxValue() }
    suspend fun move(node: SemanticsNode, part: Float) = node.config[SemanticsActions.ScrollByOffset](Offset(0f, node.size.height * part * if (back) -1 else 1))
    repeat(times) {
        scroller()?.let { move(it, STEP) }
        repeat(FRAMES_TO_SETTLE) { withFrameNanos {} }
    }
    return scroller()?.config?.get(SemanticsProperties.VerticalScrollAxisRange)?.let { if (back) it.value() > 0f else it.value() < it.maxValue() } == true
}
/** Of the display, so that what is cut at the edge of one part is whole in the next. */
private const val STEP = 0.8f

/**
 * Until the display has what is drawn now. That a frame was drawn says little: on a busy phone the display shows the page before for a
 * while longer.
 */
private suspend fun View.waitForDisplay() {
    check(Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) { "pictures need Android 13" }
    val surface = checkNotNull(rootSurfaceControl) { "the page is in no window" }
    suspendCancellableCoroutine { waits ->
        surface.applyTransactionOnDraw(SurfaceControl.Transaction().addTransactionCommittedListener(context.mainExecutor) { waits.resume(Unit) })
        invalidate()
    }
}

/** Whoever polls the file sees the old text or the new one, never a half. */
private fun File.put(name: String, text: String) {
    val part = resolve("$name.part")
    part.writeText(text)
    check(part.renameTo(resolve(name)))
}

/** The whole display, or a smaller phone in its upper corner, whose lower edge has no gesture area. */
@Composable
private fun Frame(size: DpSize?, content: @Composable () -> Unit) = Box(Modifier.fillMaxSize().background(if (size == null) Colors.ground else Colors.edge)) {
    val inside = if (size == null) Modifier.fillMaxSize() else Modifier.size(size).testTag(FRAME).consumeWindowInsets(WindowInsets.navigationBars)
    Box(inside.background(Colors.ground)) { content() }
}

@Composable
private fun List(open: (String) -> Unit) = LazyColumn(Modifier.fillMaxSize(), contentPadding = WindowInsets.safeDrawing.asPaddingValues()) {
    for (family in Family.entries) {
        val built = family.built.fixtures.map { it.id }.toSet()
        val entries = Catalogue.of(family)
        item(key = family.id) {
            DillaText("${family.id} · ${built.size} of ${entries.size}", Type.large, Modifier.padding(horizontal = Sizes.marginRow, vertical = Sizes.listPadding), Colors.text)
        }
        items(entries, key = { it.id }) { entry ->
            Column(Modifier.fillMaxWidth().heightIn(min = Sizes.touchTarget).clickable(role = Role.Button) { open(entry.id) }.padding(horizontal = Sizes.marginRow, vertical = Sizes.rowPaddingVertical)) {
                DillaText(entry.id, Type.row, color = Dilla.colors.accentSign)
                DillaText(entry.title, Type.extraSmall, color = Dilla.colors.textQuiet)
                if (entry.id !in built) DillaText("not built yet", Type.extraSmall, color = Dilla.colors.textQuiet)
            }
        }
    }
}

@Composable
private fun Message(lines: List<String>) = Column(Modifier.safeDrawingPadding().padding(Sizes.marginForm)) {
    for (line in lines) DillaText(line, Type.body, Modifier.padding(bottom = Sizes.listPadding))
}
