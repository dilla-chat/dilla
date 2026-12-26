package chat.dilla.gallery

import android.content.Intent
import android.content.pm.ActivityInfo
import android.content.res.Configuration
import android.os.Bundle
import android.view.WindowManager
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
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.DpSize
import androidx.compose.ui.unit.dp
import chat.dilla.design.Colors
import chat.dilla.design.Dilla
import chat.dilla.design.DillaText
import chat.dilla.design.DillaTheme
import chat.dilla.design.LocalSecretPages
import chat.dilla.design.LookSettings
import chat.dilla.design.SecretPages
import chat.dilla.design.Sizes
import chat.dilla.design.Type
import chat.dilla.design.systemLook
import java.io.File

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
 *   text      the factor of the text size, such as 2.0      contrast  on | off
 *   motion    full | reduced                                frame     a smaller phone inside this one, such as 360x640
 *   pictures  on: also of a page with a secret, which else keeps itself out of every screenshot as in the app
 * Without text, contrast and motion the phone's settings count.
 * When it stands on the display, the files folder holds `look` (what counts now) and then `drawn` (the id).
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
        SecretPages { secret -> if (secret && !request.pictures) activity?.window?.addFlags(WindowManager.LayoutParams.FLAG_SECURE) else activity?.window?.clearFlags(WindowManager.LayoutParams.FLAG_SECURE) }
    }
    DillaTheme(look, PlaceholderPictures) { CompositionLocalProvider(LocalSecretPages provides secrets) {
        Frame(if (sideways) request.frame?.let { DpSize(it.height, it.width) } else request.frame) {
            BackHandler(enabled = models.tapped != null) { models.tapped = null }
            val entry = Catalogue.entries.firstOrNull { it.id == id }
            val shows = when {
                fixture != null -> fixture.id
                id != null && entry != null -> NOT_BUILT + id
                id != null -> UNKNOWN + id
                walk != null -> "walk=${walk.number}"
                request.walk != null -> "${NOT_BUILT}walk=${request.walk}"
                else -> LIST
            }
            key(shows) {
                CompositionLocalProvider(LocalModels provides remember { models.of(shows) }) {
                    when {
                        fixture != null -> fixture.screen()
                        shows == LIST -> List { models.tapped = it }
                        walk != null && id == null -> walk.screen()
                        else -> Message(listOfNotNull(shows, entry?.title))
                    }
                }
                // A phone that is still turning is not there yet.
                val turned = (LocalConfiguration.current.orientation == Configuration.ORIENTATION_LANDSCAPE) == sideways
                if (turned) LaunchedEffect(look) {
                    repeat(FRAMES_TO_DISPLAY) { withFrameNanos {} }
                    files.put("look", "text=${look.textFactor} contrast=${if (look.contrast) "on" else "off"} motion=${if (look.reducedMotion) "reduced" else "full"}")
                    files.put("drawn", shows)
                }
            }
        }
    } }
}
/** One in which the screen is drawn, one until the display has it, one to spare. */
private const val FRAMES_TO_DISPLAY = 3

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
