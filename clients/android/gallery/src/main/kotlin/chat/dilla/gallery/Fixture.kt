package chat.dilla.gallery

import android.app.Activity
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.lifecycle.ViewModel
import chat.dilla.design.PictureSource
import chat.dilla.design.WatchCover
import chat.dilla.design.avatarGround
import chat.dilla.design.initialsOf
import chat.dilla.design.recentsCover
import chat.dilla.model.Excerpt
import chat.dilla.model.Host
import chat.dilla.model.MessageBody
import chat.dilla.model.Person
import chat.dilla.model.PictureRef
import chat.dilla.model.Presence
import chat.dilla.model.RemoteId
import chat.dilla.model.ScreenModel
import chat.dilla.model.ShareFrame
import chat.dilla.model.Span
import chat.dilla.model.excerpt
import java.lang.ref.WeakReference
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow

/** One entry of the catalogue as a screen with invented data. [sideways]: drawn for a phone on its side. [after]: so many milliseconds until it shows what it is for. */
class Fixture(val id: String, val sideways: Boolean = false, val after: Int = 0, val screen: @Composable () -> Unit)

/** One of the design's nine paths, played by touch. */
class Walk(val number: Int, val screen: @Composable () -> Unit)

/** What the gallery has of a family. [later]: the ids whose screens are not begun yet, while a family is built in parts. */
class Built(val fixtures: List<Fixture>, val walks: List<Walk> = emptyList(), val later: Set<String> = emptySet())

/** A model that answers from a rule: [next] gives the state after an action. [sent] is what the screen asked for. */
class FixtureModel<S, A>(start: S, val next: (S, A) -> S = { state, _ -> state }) : ScreenModel<S, A> {
    private val now = MutableStateFlow(start)
    private val actions = mutableListOf<A>()
    override val state: StateFlow<S> get() = now
    val sent: List<A> get() = actions

    override fun send(action: A) {
        actions += action
        now.value = next(now.value, action)
    }
}

/** The models of what is open. They outlive a recomposition, a new text size and a turned phone, and go when another id is opened. */
class Models : ViewModel() {
    /** What the gallery's pages watch, kept across a turn of the phone as the engine's set is. [watched]: each set as it was told. */
    val watched = mutableListOf<Set<ShareFrame>>()
    /** The activity that shows the pages now: its window is the one covered. */
    var shownBy: WeakReference<Activity>? = null
    val watch = WatchCover(watched = { watched += it }) { on -> shownBy?.get()?.let { recentsCover(it)(on) } }
    /** The id that a person tapped in the list. A fixture that lies on its side turns the phone, and the activity is made again. */
    var tapped by mutableStateOf<String?>(null)
    /** How often something else was asked for while the gallery was open. */
    var asks by mutableIntStateOf(0)
    private var open: String? = null
    private val kept = mutableMapOf<String, FixtureModel<*, *>>()

    /** The models of [shown]; those of what was open before are gone. */
    fun of(shown: String): Models = apply {
        if (open != shown) kept.clear()
        open = shown
    }

    /** What was left for good begins anew when it is opened again. */
    fun forget(name: String) { kept.remove(name) }

    @Suppress("UNCHECKED_CAST") // One name is one model of one fixture, which always asks for the same types.
    fun <S, A> model(name: String, make: () -> FixtureModel<S, A>) = kept.getOrPut(name, make) as FixtureModel<S, A>
}
val LocalModels = staticCompositionLocalOf<Models> { error("no gallery around this fixture") }

/**
 * A model that is made once for the open id: a `FixtureModel(…)` written into a screen would start anew at every recomposition.
 * A walk with several gives each a [name].
 */
@Composable
fun <S, A> keptModel(start: S, name: String = "", next: (S, A) -> S = { state, _ -> state }): FixtureModel<S, A> =
    LocalModels.current.model(name) { FixtureModel(start, next) }

/** A fixture with a model of its own: [start] is what the id draws, [next] what an action does to it. */
fun <S, A> fixture(id: String, start: S, sideways: Boolean = false, after: Int = 0, next: (S, A) -> S = { state, _ -> state }, screen: @Composable (S, (A) -> Unit) -> Unit) =
    Fixture(id, sideways, after) {
        val model = keptModel(start, next = next)
        val state by model.state.collectAsState()
        screen(state, model::send)
    }

/** One step of a walk. Each has a [name], so that what was typed there is still there when a person comes back. */
@Composable
fun <S, A> Shown(name: String, start: S, next: (S, A) -> S, screen: @Composable (S, (A) -> Unit) -> Unit) {
    val model = keptModel(start, name, next)
    val state by model.state.collectAsState()
    screen(state, model::send)
}

/** Something of an instance, of Midgard's where no other is named. */
fun idOf(id: String, host: String = Cast.Hosts.midgard) = RemoteId(checkNotNull(Host.of(host)), id)
val CastServer.at get() = idOf(id, host)

/** Someone of the cast as the screens show them. */
fun CastPerson.person(presence: Presence = Presence.Online, picture: PictureRef? = null) =
    Person(idOf(id), name, handle, initialsOf(name), picture, isBot, presence)

/** What somebody wrote, as another place shows it: by the way that every message takes. */
fun excerptOf(text: String): Excerpt = checkNotNull(MessageBody.Text(listOf(Span.Plain(text))).excerpt())

/** Of the picture that the board of the viewer draws. */
private const val SHAPE = 390f / 293f
/** A ground of the avatars for each picture: the gallery has no photo. */
object PlaceholderPictures : PictureSource {
    @Composable
    override fun Picture(picture: PictureRef, modifier: Modifier, whole: Boolean) = Box(modifier, Alignment.Center) { Box((if (whole) Modifier.aspectRatio(SHAPE) else Modifier.fillMaxSize()).background(avatarGround(picture.id))) }
}

/** Every family has a file of its own, so that two of them can be built at once. */
val Family.built: Built
    get() = when (this) {
        Family.Signin -> signIn
        Family.Components -> components
        Family.Join -> join
        Family.Home -> home
        Family.Conversation -> conversation
        Family.People -> people
        Family.Voice -> voice
        Family.Call -> call
        Family.You -> you
        Family.SystemMessages -> notices
    }
