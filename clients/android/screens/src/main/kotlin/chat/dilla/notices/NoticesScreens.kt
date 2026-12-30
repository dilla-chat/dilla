package chat.dilla.notices

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import chat.dilla.components.Brand
import chat.dilla.components.BrandMark
import chat.dilla.components.ButtonKind
import chat.dilla.components.DillaButton
import chat.dilla.components.Explainer
import chat.dilla.components.Question
import chat.dilla.components.SheetAction
import chat.dilla.components.SheetOver
import chat.dilla.components.SmallButton
import chat.dilla.components.TextButton
import chat.dilla.components.unspoken
import chat.dilla.design.Colors
import chat.dilla.design.Dilla
import chat.dilla.design.DillaText
import chat.dilla.design.Icons
import chat.dilla.design.Sizes
import chat.dilla.design.Type
import chat.dilla.design.Words
import chat.dilla.design.isolated

/**
 * Before the system asks: what it is for, what works without it, Continue to the system's question and a way on without it. Refused for good, the main
 * button leads to the system's settings, and the text says what still works. Over the page it was needed on ([behind]).
 */
@Composable
fun ExplainerOver(state: ExplainerState, send: (ExplainerAction) -> Unit, behind: @Composable () -> Unit) = SheetOver({ ExplainerSheet(state, send) }) { behind() }

@Composable
private fun ExplainerSheet(state: ExplainerState, send: (ExplainerAction) -> Unit) {
    val need = state.need
    // Only what this app does today: the microphone is said to be used in a voice channel or a call, and nothing is promised about a mute.
    val (icon, title, text) = when (need) {
        is Need.Microphone -> Triple(Icons.microphone, Words.a5MicrophoneTalkInLounge(isolated(need.room)), Words.noticesMicOnlyInCalls())
        Need.Camera -> Triple(Icons.camera, Words.aTakeAPhotoToSend(), Words.aDillaUsesTheCameraOnly())
        Need.SavePictures -> Triple(Icons.save, Words.aSaveToYourPhotos(), Words.aDillaAddsThisPictureTo())
        Need.Headset -> Triple(Icons.headset, Words.androidUseYourHeadset(), Words.androidToSendTheCallTo())
    }
    val refused = when (need) {
        is Need.Microphone -> Words.voiceMicDenied()
        Need.Camera -> Words.s45CameraIsBlocked()
        Need.SavePictures -> Words.aSavingToPhotosIsBlocked()
        // The boards give a headset no words of its own for this: the same text, and the way to the settings.
        Need.Headset -> text
    }
    val without = SheetAction(if (need is Need.Microphone) Words.a5MicrophoneJoinAndListenOnly() else Words.a5NotNow()) { send(ExplainerAction.Without) }
    val main = if (state.refusedForGood) SheetAction(Words.aOpenSettings()) { send(ExplainerAction.OpenSettings) } else SheetAction(Words.a5Continue()) { send(ExplainerAction.Continue) }
    Explainer(icon, title, if (state.refusedForGood) refused else text, main, without) { send(ExplainerAction.Without) }
}

/**
 * A whole screen in the place of an instance, or of the app. Whatever concerns one instance leaves the others one tap away; clearing what this phone saved
 * asks first, and says what goes.
 */
@Composable
fun WholeScreenView(state: WholeScreenState, send: (WholeScreenAction) -> Unit) {
    val screen = state.screen
    if (screen == WholeScreen.Starting) return Starting()
    val ask: (@Composable () -> Unit)? = if (!state.ask) null else ({
        val (title, text) = when (screen) {
            is WholeScreen.SignedOut -> Words.bootRevokedAction() to Words.s44ForgettingClearsWhatDillaSaved(isolated(screen.instance))
            else -> Words.bootStoreLostAction() to Words.nThisCanHappenAfterMoving()
        }
        Question(title, text, SheetAction(title, danger = true) { send(WholeScreenAction.ClearForGood) }) { send(WholeScreenAction.CloseQuestion) }
    })
    SheetOver(ask) {
        when (screen) {
            // That nothing was lost is said only where nothing had been written.
            is WholeScreen.CouldNotStart -> Page(null, Words.bootErrorStatus(), listOf(if (screen.nothingWritten) Words.nNothingWasLostReloadingUsually() else Words.noticesReloadingUsuallyHelps()), extra = {
                DillaText(screen.code, Type.`interface`, color = Dilla.colors.textQuiet)
                SmallButton(Words.factorCodesCopy(), { send(WholeScreenAction.Copy) })
            }) {
                DillaButton(Words.bootErrorAction(), { send(WholeScreenAction.Reload) })
                Another(Words.a3UseAnotherInstance(), send)
            }
            is WholeScreen.DataUnreadable -> Page(screen.instance, Words.bootStoreLostStatus(), listOf(Words.nThisCanHappenAfterMoving())) {
                DillaButton(Words.bootStoreLostAction(), { send(WholeScreenAction.Clear) }, kind = ButtonKind.Danger)
                if (state.hostContact) DillaButton(Words.j1ContactTheHost(), { send(WholeScreenAction.ContactHost) }, kind = ButtonKind.Secondary)
                Another(Words.s43OpenAnotherInstance(), send)
            }
            // Nothing is promised of what stays readable meanwhile: the engine does not say it.
            is WholeScreen.AppTooOld -> Page(screen.instance, Words.updateRequired(), listOfNotNull(Words.shellBannerClientTooOld(), Words.updateRequiredUnavailable().takeIf { !screen.updateReady })) {
                DillaButton(Words.updateRequiredAction(), { send(WholeScreenAction.Update) })
                Another(Words.s43OpenAnotherInstance(), send)
            }
            is WholeScreen.InstanceTooOld -> Page(screen.instance, Words.s43ThisServerNeedsAnUpdate(), listOf(Words.shellBannerInstanceTooOld())) {
                DillaButton(Words.j1TryAgain(), { send(WholeScreenAction.TryAgain) })
                // Only where the host has given a way to reach them.
                if (state.hostContact) DillaButton(Words.j1ContactTheHost(), { send(WholeScreenAction.ContactHost) }, kind = ButtonKind.Secondary)
                Another(Words.s43OpenAnotherInstance(), send)
            }
            is WholeScreen.SignedOut -> Page(screen.instance, Words.bootRevokedStatus(), listOf(Words.bootRevokedDetail(), Words.s44ForgettingClearsWhatDillaSaved(isolated(screen.instance)))) {
                DillaButton(Words.bootRevokedAction(), { send(WholeScreenAction.Clear) }, kind = ButtonKind.Danger)
                if (state.hostContact) DillaButton(Words.j1ContactTheHost(), { send(WholeScreenAction.ContactHost) }, kind = ButtonKind.Secondary)
                Another(Words.s43OpenAnotherInstance(), send)
            }
            WholeScreen.AppOlderThanData -> Page(null, Words.bootStoreNewerStatus(), listOf(Words.nUpdateDillaToOpenIt())) {
                DillaButton(Words.updateRequiredAction(), { send(WholeScreenAction.Update) })
            }
            WholeScreen.Starting -> Unit
        }
    }
}

@Composable
private fun Another(word: String, send: (WholeScreenAction) -> Unit) = TextButton(word, { send(WholeScreenAction.OpenAnother) }, Modifier.fillMaxWidth(), quiet = true)

/** The name of the app, the instance it is about, what happened, and at the bottom what can be done. */
@Composable
private fun Page(instance: String?, title: String, texts: List<String>, extra: (@Composable ColumnScope.() -> Unit)? = null, buttons: @Composable ColumnScope.() -> Unit) =
    Column(Modifier.fillMaxSize().background(Colors.ground).windowInsetsPadding(WindowInsets.safeDrawing)) {
        Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(Sizes.marginRow), Arrangement.spacedBy(Sizes.fieldGap)) {
            Brand()
            if (instance != null) DillaText(instance, Type.micro.copy(capitals = true), color = Dilla.colors.textQuiet)
            DillaText(title, Type.large, Modifier.padding(top = Sizes.formTitleTop).semantics { heading() }, Colors.text)
            for (text in texts) DillaText(text, Type.interfaceLarge, color = Colors.textStrong)
            extra?.invoke(this)
        }
        Column(Modifier.navigationBarsPadding().padding(horizontal = Sizes.marginRow).padding(bottom = Sizes.marginRow), Arrangement.spacedBy(Sizes.chipGap), content = buttons)
    }

/** While the app starts: on the ground, the mark in the middle, where the phone's own launch screen has it, and under it what happens. */
@Composable
private fun Starting() = Box(Modifier.fillMaxSize().background(Colors.ground)) {
    BrandMark(Sizes.avatarProfile, RoundedCornerShape(Sizes.radiusCard), Modifier.align(Alignment.Center).testTag("mark").unspoken())
    DillaText(Words.bootLoadingStatus(), Type.`interface`, Modifier.align(Alignment.Center).offset(y = Sizes.avatarProfile), Dilla.colors.textQuiet)
}

