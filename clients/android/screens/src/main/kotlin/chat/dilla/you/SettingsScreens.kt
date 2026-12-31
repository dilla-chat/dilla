package chat.dilla.you

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import chat.dilla.components.Avatar
import chat.dilla.components.BannerBlock
import chat.dilla.components.ButtonKind
import chat.dilla.components.DillaButton
import chat.dilla.components.GroupLabel
import chat.dilla.components.PhoneHeader
import chat.dilla.components.PickRow
import chat.dilla.components.Question
import chat.dilla.components.SettingsRow
import chat.dilla.components.SheetAction
import chat.dilla.components.SheetOver
import chat.dilla.components.SwitchRow
import chat.dilla.components.Touch
import chat.dilla.components.lineBelow
import chat.dilla.components.stacks
import chat.dilla.components.unspoken
import chat.dilla.design.Colors
import chat.dilla.design.Dilla
import chat.dilla.design.DillaText
import chat.dilla.design.Sizes
import chat.dilla.design.Type
import chat.dilla.design.Words
import chat.dilla.design.isolated
import chat.dilla.design.spokenName
import chat.dilla.model.BannerKind
import chat.dilla.model.NotifyChoice
import chat.dilla.model.Trust

/** A page of settings with nothing at its bottom: what scrolls ends above the line for gestures. */
@Composable
private fun Page(title: String, onBack: () -> Unit, content: @Composable () -> Unit) =
    Column(Modifier.fillMaxSize().background(Colors.ground).windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Top + WindowInsetsSides.Horizontal))) {
        PhoneHeader(title, onBack)
        Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).navigationBarsPadding()) { content() }
    }

@Composable
private fun Note(text: String) = DillaText(text, Type.`interface`, Modifier.padding(horizontal = Sizes.marginRow, vertical = Sizes.rowGap), Dilla.colors.textQuiet)

/** A name and its value, that does nothing: one stop. With the largest letters the value goes under the name. */
@Composable
private fun ValueRow(title: String, value: String) {
    val row = Modifier.fillMaxWidth().heightIn(min = Sizes.settingsRow).lineBelow(Dilla.colors.hairline).semantics(mergeDescendants = true) {}.padding(horizontal = Sizes.marginRow, vertical = Sizes.rowGap)
    if (Dilla.look.stacks) Column(row, Arrangement.spacedBy(Sizes.textGapSmall)) {
        DillaText(title, Type.row, color = Colors.text)
        DillaText(value, Type.`interface`, color = Dilla.colors.textQuiet)
    } else Row(row, Arrangement.spacedBy(Sizes.rowGap), Alignment.CenterVertically) {
        DillaText(title, Type.row, Modifier.weight(1f), Colors.text)
        DillaText(value, Type.`interface`, color = Dilla.colors.textQuiet)
    }
}

// M-2.2

@Composable
fun VoiceSettingsScreen(state: VoiceSettingsState, send: (VoiceSettingsAction) -> Unit) = Page(Words.settingsRedesignNavVoiceAudio(), { send(VoiceSettingsAction.Back) }) {
    GroupLabel(Words.mVoiceInACall())
    SwitchRow(Words.settingsVoiceNoise(), state.noiseSuppression, { send(VoiceSettingsAction.Turn(VoiceSetting.NoiseSuppression, it)) })
    SwitchRow(Words.settingsSoundVoice(), state.callSounds, { send(VoiceSettingsAction.Turn(VoiceSetting.CallSounds, it)) }, second = Words.mVoiceASoundWhenSomeoneJoins())
    SwitchRow(Words.settingsSoundRing(), state.ring, { send(VoiceSettingsAction.Turn(VoiceSetting.Ring, it)) })
    Note(Words.mVoiceThePhonePicksTheMicrophone())
}

// M-2.3

@Composable
fun AppearanceScreen(state: AppearanceState, send: (AppearanceAction) -> Unit) = Page(Words.settingsNavAppearance(), { send(AppearanceAction.Back) }) {
    GroupLabel(Words.settingsRedesignAppearanceAnimations())
    Column(Modifier.selectableGroup()) {
        for (choice in Animations.entries) PickRow(
            when (choice) { Animations.System -> Words.settingsRedesignAppearanceAnimationsSystem(); Animations.Reduce -> Words.settingsRedesignAppearanceAnimationsReduce(); Animations.Full -> Words.settingsRedesignAppearanceAnimationsFull() },
            state.animations == choice, { send(AppearanceAction.Choose(choice)) },
        )
    }
    Note(Words.mAppearanceTextSizeAndContrastFollow())
}

// M-3.1

@Composable
fun PrivacyScreen(state: PrivacyState, send: (PrivacyAction) -> Unit) = Page(Words.settingsNavPrivacy(), { send(PrivacyAction.Back) }) {
    GroupLabel(Words.settingsRedesignPrivacyGroupBlocked())
    for (person in state.blocked) ButtonRow(person.name, "@${isolated(person.handle)}", Words.hUnblock(), lead = { Avatar(person, Sizes.avatarHeader, Modifier.unspoken()) }) { send(PrivacyAction.Unblock(person.id)) }
    Note(Words.mH3PrivacyBlockedPeopleCantRingYou())
    GroupLabel(Words.mPrivacyLinks())
    // Off until the person turns it on: the page of a link would see this phone.
    SwitchRow(Words.mPrivacyPreviewLinksIWrite(), state.previews, { send(PrivacyAction.Previews(it)) }, second = Words.previewsSettingHelp())
}

// M-3.2

@Composable
fun SafetyNumbersScreen(state: SafetyNumbersState, send: (SafetyNumbersAction) -> Unit) = Page(Words.settingsRedesignNavSafetyNumbers(), { send(SafetyNumbersAction.Back) }) {
    Note(Words.mSafetyNumbersCompareANumberWithThe())
    for ((person, trust) in state.people) {
        val (word, color) = when (trust) {
            Trust.Changed -> Words.privacyStateChanged() to Colors.warn
            Trust.Verified -> Words.privacyStateVerified() to Dilla.colors.textQuiet
            Trust.NotCompared -> Words.privacyStateNotCompared() to Dilla.colors.textQuiet
            Trust.FirstSeen -> Words.privacyFirstSeenLabel() to Dilla.colors.textQuiet
        }
        // Who is verified has nothing left to compare.
        ButtonRow(person.name, word, Words.settingsRedesignSafetyCompare().takeIf { trust != Trust.Verified }, color, lead = { Avatar(person, Sizes.avatarHeader, Modifier.unspoken()) }) {
            send(SafetyNumbersAction.Compare(person.id))
        }
    }
}

// M-3.3

@Composable
fun AboutScreen(state: AboutState, send: (AboutAction) -> Unit) = Page(Words.mYouAboutHostAndDiagnostics(), { send(AboutAction.Back) }) {
    GroupLabel(Words.settingsRedesignAboutGroupDilla())
    ValueRow(Words.settingsRedesignAboutVersion(), state.version)
    SettingsRow(Words.mAboutLicences(), { send(AboutAction.Licences) })
    GroupLabel(Words.diagnosticsInstance())
    ValueRow(state.instance, if (state.connected) Words.mAboutConnected() else Words.voiceRoomNotConnected())
    val contact = state.contact
    if (contact != null) SettingsRow(Words.j1ContactTheHost(), { send(AboutAction.ContactHost) }, hint = contact)
    else Note(Words.mH4AboutTheHostHasGivenNo())
    GroupLabel(Words.settingsRedesignNavGroupSupport())
    SettingsRow(Words.settingsNavDiagnostics(), { send(AboutAction.Diagnostics) })
}

// M-4.1

@Composable
fun StorageScreen(state: StorageState, send: (StorageAction) -> Unit) = SheetOver(state.ask?.let { ask -> {
    // Both ask: nothing tells the phone which files the host still keeps, and old messages come back only from a history backup.
    val (title, text) = when (ask) {
        StorageAsk.Pictures -> Words.mStoragePicturesAndFiles() to Words.mSettingsFilesMayNotComeBack()
        StorageAsk.OldMessages -> Words.mStorageMessagesOlderThan30Days() to oldMessagesLine(state.backupState)
    }
    Question(title, text, SheetAction(Words.mStorageFree(), danger = true) { send(StorageAction.FreeForGood(ask)) }) { send(StorageAction.CloseSheet) }
} }) {
    Page(Words.mYouStorage(), { send(StorageAction.Back) }) {
        Column(Modifier.padding(Sizes.marginRow).semantics(mergeDescendants = true) {}) {
            DillaText(state.total, Type.large, color = Colors.text)
            DillaText(Words.mStorageUsedByDillaOnThis(), Type.`interface`, color = Dilla.colors.textQuiet)
        }
        GroupLabel(Words.mStorageByInstance())
        for (used in state.instances) ValueRow(used.name, used.size)
        GroupLabel(Words.mStorageCanBeFreed())
        FreeRow(Words.mStoragePicturesAndFiles(), Words.mSettingsFilesMayNotComeBack(), state.pictures, danger = false) { send(StorageAction.Free(StorageAsk.Pictures)) }
        FreeRow(Words.mStorageMessagesOlderThan30Days(), oldMessagesLine(state.backupState), state.oldMessages, danger = state.backupState != BackupState.UpToDate) { send(StorageAction.Free(StorageAsk.OldMessages)) }
        GroupLabel(Words.mStorageOnTheInstance())
        val backup = state.backup
        SettingsRow(Words.syncArchive(), { send(StorageAction.Backup) }, hint = backup?.let { Words.syncArchiveUsage(it.used, it.of) })
    }
}

/** Whether old messages come back follows the history backup: only what it has saved, and turned on is not saved. */
@Composable
private fun oldMessagesLine(backup: BackupState) = when (backup) {
    BackupState.UpToDate -> Words.mSettingsBackupHoldsThem()
    BackupState.CatchingUp -> Words.mSettingsBackupSavesThem()
    BackupState.Off -> Words.mSettingsNoBackupHoldsThem()
}

/** What can be freed: what it is, what follows, its size, and Free, in red where it may not come back. */
@Composable
private fun FreeRow(title: String, second: String, size: String, danger: Boolean, onFree: () -> Unit) =
    ButtonRow(title, second, Words.mStorageFree(), buttonDanger = danger, value = size, onButton = onFree)

// M-4.2

/** What the host may be sent when something is wrong. Nobody is named: no handle, no server, no device. */
@Composable
fun DiagnosticsScreen(state: DiagnosticsState, send: (DiagnosticsAction) -> Unit) =
    Column(Modifier.fillMaxSize().background(Colors.ground).windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Top + WindowInsetsSides.Horizontal))) {
        PhoneHeader(Words.settingsNavDiagnostics(), { send(DiagnosticsAction.Back) })
        Column(Modifier.weight(1f).verticalScroll(rememberScrollState())) {
            GroupLabel(Words.settingsRedesignDiagGroupConnection())
            val delay = state.delay
            ValueRow(Words.mDiagnosticsState(), if (!state.connected) Words.voiceRoomNotConnected() else if (delay != null) Words.mSettingsConnectedMs(delay) else Words.mAboutConnected())
            val node = state.node
            if (node != null) ValueRow(Words.mDiagnosticsNode(), node)
            ValueRow(Words.settingsNavVoice(), if (state.inVoice) Words.mVoiceInACall() else Words.presenceIdle())
            if (state.errors.isNotEmpty()) {
                GroupLabel(Words.mDiagnosticsLastErrors())
                for (error in state.errors) ValueRow(error.code, error.time)
            }
        }
        DillaButton(Words.mDiagnosticsCopyForTheHost(), { send(DiagnosticsAction.Copy) }, Modifier.navigationBarsPadding().padding(Sizes.marginRow), kind = ButtonKind.Secondary)
    }

// I-2.1, I-2.2

@Composable
fun NotificationSettingsScreen(state: NotificationSettingsState, send: (NotificationSettingsAction) -> Unit) = Page(Words.notifyTitle(), { send(NotificationSettingsAction.Back) }) {
    val banner = Modifier.padding(start = Sizes.marginBanner, top = Sizes.bannerMarginTop, end = Sizes.marginBanner)
    if (state.doNotDisturb) BannerBlock(BannerKind.Warning, Words.i2DoNotDisturbIsOn(), banner, second = Words.i2NothingNotifiesAndNoCall(), button = Words.i2TurnOff(), onButton = { send(NotificationSettingsAction.TurnOffDoNotDisturb) })
    if (state.blockedBySystem) {
        BannerBlock(BannerKind.Warning, Words.notifyPermissionDenied(), banner, button = Words.settingsTitle(), onButton = { send(NotificationSettingsAction.SystemSettings) })
        Note(Words.i2DillaWorksWithoutThemYou())
    }
    GroupLabel(Words.i2OnThisIphone())
    SettingsRow(Words.i2SoundsBadgesAndBanners(), { send(NotificationSettingsAction.SystemSettings) }, hint = Words.i2SystemSettings())
    for (group in state.servers) {
        GroupLabel("${isolated(group.server)} · ${Words.notifyServerHint()}")
        Segments(group.choice) { send(NotificationSettingsAction.Server(group.id, it)) }
        SwitchRow(Words.notifyEveryoneLabel(), group.everyone, { send(NotificationSettingsAction.Everyone(group.id, it)) })
    }
    GroupLabel("${Words.g5DirectMessages()} · ${Words.notifyServerHint()}")
    Segments(state.direct) { send(NotificationSettingsAction.Direct(it)) }
}

/** All, Mentions or Nothing, side by side; with the largest letters a list of the three. */
@Composable
private fun Segments(chosen: NotifyChoice, onChoose: (NotifyChoice) -> Unit) {
    val word: @Composable (NotifyChoice) -> String = { when (it) { NotifyChoice.All -> Words.e2All(); NotifyChoice.Mentions -> Words.androidMentions(); NotifyChoice.Nothing -> Words.notifyModeNothing() } }
    if (Dilla.look.stacks) Column(Modifier.selectableGroup()) { for (choice in NotifyChoice.entries) PickRow(word(choice), choice == chosen, { onChoose(choice) }) }
    else {
        val shape = RoundedCornerShape(Sizes.radiusButton)
        Row(Modifier.padding(horizontal = Sizes.marginRow, vertical = Sizes.chipGap).fillMaxWidth().border(1.dp, Dilla.colors.controlEdge, shape).selectableGroup()) {
            for (choice in NotifyChoice.entries) {
                val on = choice == chosen
                val name = word(choice)
                Box(
                    Modifier.weight(1f).heightIn(min = Sizes.touchTarget).background(if (on) Colors.accent else Colors.ground, shape)
                        .selectable(on, null, Touch.raised(Sizes.radiusButton), role = Role.RadioButton) { onChoose(choice) }.semantics { spokenName = name },
                    Alignment.Center,
                ) { DillaText(name, Type.`interface`.copy(weight = if (on) BOLD else Type.`interface`.weight), Modifier.unspoken(), if (on) Colors.inkOnAccent else Colors.text, TextAlign.Center) }
            }
        }
    }
}

private const val BOLD = 700
