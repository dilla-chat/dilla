import ScreenModels
import SwiftUI

// A voice channel before joining it, and inside it (task 11 a, b; the first version's room, `RoomV1`: no chat, sounds, share or camera).

extension VoicePreviewState: ScreenState {
  @MainActor public static func screen(_ model: any ScreenModel<VoicePreviewState, PreviewAction>) -> some View { Observed(model: model) { VoicePreviewScreen(state: $0, send: $1) } }
}

extension RoomState: ScreenState {
  @MainActor public static func screen(_ model: any ScreenModel<RoomState, RoomAction>) -> some View { Observed(model: model) { RoomScreen(state: $0, send: $1) } }
}

/// Before joining: who is here, and the way in. Opening it sends nothing.
struct VoicePreviewScreen: View {
  @Environment(\.look) private var look
  let state: VoicePreviewState
  let send: (PreviewAction) -> Void

  var body: some View {
    VStack(spacing: 0) {
      RoomHeader(room: state.room, line: Words.j1BeforeJoiningVoiceChannelServer(server: state.server.isolated), tone: .quiet, signal: false) { send(.back) }
      if state.door == .gone {
        CentredPage { EmptyNote(title: Words.voiceGone(), button: (title: Words.dAChannelBackToServer(server: state.server.isolated), action: { send(.back) })) }
      } else {
        // As high as its words: the rest of the page scrolls.
        doorBanner.padding(.horizontal, Sizes.marginBanner).padding(.top, Sizes.bannerMarginTop).fixedSize(horizontal: false, vertical: true)
        ScrollView {
          VStack(spacing: Sizes.rowPreviewGap) {
            if let people = state.people { Faces(people: people) }
            VStack(spacing: Sizes.textGapSmall) {
              Text(verbatim: state.room).type(Type.large).foregroundStyle(Colors.text).mayShorten()
              if let who { Text(verbatim: who).type(Type.interface).foregroundStyle(look.colors.textQuiet) }
            }
            .multilineTextAlignment(.center)
            .accessibilityElement(children: .ignore).accessibilityAddTraits(.isHeader)
            .accessibilityLabel(Text(said: state.room)).accessibilityValue(Text(said: who ?? ""))
            if state.door.isOpen, let people = state.people, !people.isEmpty {
              VStack(spacing: 0) { ForEach(people.eachOnce()) { PreviewRow(person: $0) } }
                .overlay { RoundedRectangle(cornerRadius: Sizes.radiusCard).strokeBorder(look.colors.cardEdge) }
            }
          }
          .padding(Sizes.marginRow).frame(maxWidth: .infinity)
        }
        .scrollBounceBehavior(.basedOnSize)
        way.padding(.horizontal, Sizes.marginRow).padding(.bottom, Sizes.marginRow).fixedSize(horizontal: false, vertical: true)
      }
    }
    .background(Colors.ground)
  }

  /// Full, or who is here; nothing until the voice list has come.
  private var who: String? {
    if case .full = state.door { return Words.voiceFull() }
    return state.people.map(Self.whoIsHere)
  }

  /// "Mira is here", "Mira, Sam and Björn are here", or nobody.
  static func whoIsHere(_ people: [VoicePerson]) -> String {
    let names = people.map(\.person.name.isolated)
    switch names.count {
    case 0: return Words.callStagePreviewNobody()
    case 1: return Words.callStagePreviewOne(name: names[0])
    case 2: return Words.callStagePreviewMany(names: Words.shellMessageReactorsTwo(a: names[0], b: names[1]))
    case 3: return Words.callStagePreviewMany(names: Words.shellMessageReactorsThree(a: names[0], b: names[1], c: names[2]))
    default: return Words.callStagePreviewMany(names: Words.shellMessageReactorsMany(a: names[0], b: names[1], n: names.count - 2))
    }
  }

  @ViewBuilder private var doorBanner: some View {
    switch state.door {
    case .heldBack(.personChanged(let name)):
      BannerView(
        kind: .warning, text: Words.voiceBlockedChanged(name: name.isolated),
        button: state.offers.contains(.compare) ? (title: Words.settingsRedesignSafetyCompare(), action: { send(.compare) }) : nil)
    case .heldBack: BannerView(kind: .warning, text: Words.voiceBlockedJoin())
    case .networkBlocks(let instance): BannerView(kind: .warning, text: Words.j1CallsCantGetThroughOn(), detail: Words.j1SomeMobileNetworksBlockCalls(instance: instance.isolated))
    default: EmptyView()
    }
  }

  @ViewBuilder private var way: some View {
    VStack(spacing: Sizes.chipGap) {
      if case .networkBlocks = state.door {
        WideButton(title: Words.j1TryAgain(), kind: .secondary) { send(.tryAgain) }
        if state.offers.contains(.contactHost) { TextButton(title: Words.j1ContactTheHost()) { send(.contactHost) } }
      } else {
        let leaves: String? = if case .open(let leaves?, _) = state.door { leaves } else { nil }
        WideButton(title: leaves.map { Words.jJoinVoiceLeavesWhere(where: $0.isolated) } ?? Words.callStagePreviewJoin(), kind: .join, busy: state.door == .joining, off: !state.door.isOpen) { send(.join) }
        if let below {
          Text(ours: below.text).type(Type.extraSmall).foregroundStyle(below.failed ? Colors.danger : look.colors.textQuiet).multilineTextAlignment(.center)
        }
      }
    }
  }

  private var below: (text: String, failed: Bool)? {
    switch state.door {
    case .open(_, true): (Words.voiceFailed(), true)
    case .open, .joining: (Words.j1BeforeJoiningOpeningThisChannelSendsNothing(), false)
    case .full(let here, let max): (Words.j1NOfMaxAreHere(n: here, max: max), false)
    default: nil
    }
  }
}

/// Up to three faces that overlap, or the sign of an empty room.
private struct Faces: View {
  @Environment(\.look) private var look
  let people: [VoicePerson]

  var body: some View {
    Group {
      if people.isEmpty {
        Icons.voice.resizable().frame(width: Sizes.headerIcon, height: Sizes.headerIcon).foregroundStyle(look.colors.textQuiet)
          .frame(width: Sizes.roomAvatar2, height: Sizes.roomAvatar2)
          .overlay { Circle().strokeBorder(look.colors.controlEdge, style: StrokeStyle(lineWidth: 1, dash: [Sizes.dash, Sizes.dashGap])) }
      } else {
        // By a sixth of a face.
        HStack(spacing: -Sizes.largestAvatar / 6) { ForEach(Array(people.prefix(3)).eachOnce()) { Avatar(person: $0.person, size: Sizes.largestAvatar, speaking: $0.speaking) } }
      }
    }
    .accessibilityHidden(true)
  }
}

/// Somebody in the channel before joining: what they do, in a word.
private struct PreviewRow: View {
  @Environment(\.look) private var look
  let person: VoicePerson

  var body: some View {
    HStack(spacing: Sizes.memberRowGap) {
      Avatar(person: person.person, size: Sizes.avatarMessage, speaking: person.speaking)
      Text(verbatim: person.person.name).type(Type.interfaceLarge).foregroundStyle(Colors.text).lineLimit(1).mayShorten().frame(maxWidth: .infinity, alignment: .leading)
      if let how { Text(verbatim: how).type(Type.extraSmall).foregroundStyle(how == Words.voiceRoomSpeaking() ? Colors.liveText : look.colors.textQuiet) }
    }
    .padding(.horizontal, Sizes.fieldPadding).frame(minHeight: Sizes.touchTarget)
    .overlay(alignment: .bottom) { look.colors.hairline.frame(height: 1) }
    .accessibilityElement(children: .ignore).accessibilityLabel(Text(said: person.person.name)).accessibilityValue(Text(said: how ?? ""))
  }

  private var how: String? {
    if person.sharing { return Words.j1BeforeJoiningSharingAScreen() }
    switch person.voice {
    case .deafened: return Words.voiceRoomDeafened()
    case .muted, .mutedByModerator: return Words.voiceRoomMuted()
    default: return person.speaking ? Words.voiceRoomSpeaking() : nil
    }
  }
}

/// The colour of the line under the room's name, and of its signal.
private enum Tone { case live, warn, quiet }

/// The room's line at the top: back, its name with how it is connected as one stop, and the count at the right.
private struct RoomHeader: View {
  @Environment(\.look) private var look
  let room: String
  let line: String
  var here: String?
  let tone: Tone
  var signal = true
  var backName: String?
  let back: () -> Void

  var body: some View {
    HStack(spacing: Sizes.chipGap) {
      BackButton(name: backName, action: back)
      HStack(spacing: Sizes.chipGap) {
        VStack(alignment: .leading, spacing: 0) {
          Text(verbatim: room).type(Type.row.semibold).foregroundStyle(Colors.text).lineLimit(1).mayShorten()
          HStack(spacing: Sizes.textGapSmall) {
            if signal { Icons.signalBars.resizable().frame(width: Sizes.serverSwitchIcon, height: Sizes.serverSwitchIcon).foregroundStyle(sign) }
            // With the largest letters the count goes into this line: there is no room beside it.
            Text(verbatim: look.isLarge ? [line, here].compactMap(\.self).joined(separator: " · ") : line).type(Type.extraSmall).foregroundStyle(ink)
          }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        if let here, !look.isLarge { Text(verbatim: here).type(Type.extraSmall).foregroundStyle(look.colors.textQuiet) }
      }
      // One stop, with the count: it reads the same at every size.
      .accessibilityElement(children: .ignore).accessibilityAddTraits(.isHeader)
      .accessibilityLabel(Text(said: room)).accessibilityValue(Text(said: [line, here].compactMap(\.self).joined(separator: " · ")))
    }
    .padding(.horizontal, Sizes.headerPadding).frame(minHeight: Sizes.header)
    .overlay(alignment: .bottom) { look.colors.hairline.frame(height: 1) }
    // Whole, as the banner below it: what is between them gives way, and scrolls.
    .fixedSize(horizontal: false, vertical: true)
  }

  private var ink: Color {
    switch tone {
    case .live: Colors.liveText
    case .warn: Colors.warn
    case .quiet: look.colors.textQuiet
    }
  }

  private var sign: Color {
    switch tone {
    case .live: Colors.live
    case .warn: Colors.warn
    case .quiet: look.colors.faintSign
    }
  }
}

/// Inside a voice channel. With the largest letters the people are a list. Leave is always there while one is in the call; when it is
/// over the room gives way to why. One banner at a time under the header. Who comes and goes is told while five are here at most, one's
/// own microphone as it changes; nothing else of anybody.
struct RoomScreen: View {
  @Environment(\.look) private var look
  @Environment(\.announce) private var announce
  @AccessibilityFocusState private var endIsRead: Bool
  /// The room as it was drawn last, to say what changed.
  @State private var before: RoomState?
  let state: RoomState
  let send: (RoomAction) -> Void

  var body: some View {
    VStack(spacing: 0) {
      header
      if let end = state.end {
        ended(end)
      } else {
        if let banner = state.banner {
          // As high as its words: the people scroll.
          RoomBannerView(banner: banner, room: state.room, offers: state.offers, send: send).padding(.horizontal, Sizes.marginBanner).padding(.top, Sizes.bannerMarginTop)
            .fixedSize(horizontal: false, vertical: true)
        }
        people
        Dock(state: state.dock, leave: .room) { action in
          switch action {
          case .mic: send(.mic)
          case .deafen: send(.deafen)
          case .outputs: send(.outputs)
          case .leave: send(.leave)
          }
        }
      }
    }
    .background(Colors.ground)
    .withSheet(isOpen: state.end == nil && state.sheet != nil, kind: sheetKind, onClose: { send(.closeSheet) }) { sheet }
    // VoiceOver's two-finger double tap: the microphone, wherever the reader is.
    .accessibilityAction(.magicTap) { send(.magicTap) }
    .onChange(of: state, initial: true) { _, now in
      defer { before = now }
      let told = RoomNews.between(before, now).map { news in
        switch news {
        case .joined(let name): Words.s413NameJoined(name: name.isolated)
        case .left(let name): Words.s413NameLeft(name: name.isolated)
        case .microphone(let on): on ? Words.s413MicrophoneOn() : Words.voiceAnnounceMuted()
        }
      }
      if !told.isEmpty { announce(told.joined(separator: " "), .usual) }
      // The end takes the reader to why.
      if now.end != nil, before?.end == nil { endIsRead = true }
    }
  }

  private var header: some View {
    let (line, tone): (String, Tone) = switch state.line {
    case .notConnected: (Words.voiceRoomNotConnected(), .quiet)
    case .paused: (Words.voiceDockPausedLabel(), .quiet)
    case .connecting: (Words.voiceDockConnecting(), .quiet)
    case .weak(let ping): (Words.roomWeakMs(n: ping), .warn)
    case .connected(let ping?): (Words.roomVoiceConnectedMs(n: ping), .live)
    case .connected(nil): (Words.voiceDockConnected(), .live)
    }
    // The way back leaves the room on the page only: the call goes on.
    return RoomHeader(
      room: state.room, line: line, here: state.end == nil ? Words.roomNHere(n: state.people.count) : nil, tone: tone,
      backName: state.end == nil ? Words.voiceRoomBackToServerTheCall(server: state.server.isolated) : nil
    ) { send(.back) }
  }

  @ViewBuilder private var people: some View {
    let drawn = state.drawn
    ScrollView {
      VStack(spacing: Sizes.rowPreviewGap) {
        if look.isLarge {
          // Each person a row of their own: the grid is a list.
          VStack(spacing: 0) { ForEach(drawn.eachOnce()) { person in Button { send(.openPerson(person.id)) } label: { RoomPersonRow(person: person) }.buttonStyle(RowStyle()) } }
        } else {
          let size = RoomPerson.size(among: drawn.count)
          Flow(gap: Sizes.roomGap, lineGap: Sizes.rowPreviewGap) {
            ForEach(drawn.eachOnce()) { person in Button { send(.openPerson(person.id)) } label: { RoomPerson(person: person, size: size) }.buttonStyle(.plain) }
          }
          .padding(Sizes.marginRow)
        }
        if drawn.count <= 1 { Text(ours: Words.roomNobodyElseIsHereYet()).type(Type.interface).foregroundStyle(look.colors.textQuiet).multilineTextAlignment(.center) }
      }
      .frame(maxWidth: .infinity)
      .frame(minHeight: 0, alignment: .center)
    }
    .scrollBounceBehavior(.basedOnSize)
    .defaultScrollAnchor(.center)
  }

  /// The call is over for this phone: why, and what can be done. Nobody of the room is shown any more, and the dock goes.
  @ViewBuilder private func ended(_ end: RoomEnd) -> some View {
    let room = state.room.isolated
    let (title, text): (String, String) = switch end {
    case .lost: (Words.jTheConnectionWasLost(), Words.voiceRoomThisPhoneIsNoLonger(room: room))
    // For a reason the engine does not give: a title that claims none.
    case .over: (Words.voiceRoomThisCallHasEnded(), Words.voiceRoomThisPhoneIsNoLonger(room: room))
    case .closed: (Words.voiceRoomThisCallHasEnded(), Words.voiceRoomRoomWasClosedForEveryone(room: room))
    case .takenOver(let device): (Words.afkTakenOver(), Words.voiceRoomThisPhoneLeftRoomYou(room: room, device: device.isolated))
    case .disconnected: (Words.voiceModDisconnected(), Words.removedNotice(server: room))
    case .removed: (Words.removedNotice(server: state.server.isolated), Words.voiceRoomTheCallEndedForYou())
    }
    CentredPage {
      Icons.callEnd.resizable().frame(width: Sizes.headerIcon, height: Sizes.headerIcon).foregroundStyle(look.colors.textQuiet)
        .frame(width: Sizes.roomAvatar7To12, height: Sizes.roomAvatar7To12).overlay { Circle().strokeBorder(look.colors.controlEdge) }
        .accessibilityHidden(true)
      VStack(spacing: Sizes.chipGap) {
        Text(verbatim: title).type(Type.large).foregroundStyle(Colors.text)
        Text(verbatim: text).type(Type.interface).foregroundStyle(look.colors.textQuiet)
      }
      .multilineTextAlignment(.center).padding(.top, Sizes.marginRow).padding(.horizontal, Sizes.marginRow)
      // As high as its words: the page scrolls.
      .fixedSize(horizontal: false, vertical: true)
      .accessibilityElement(children: .ignore).accessibilityAddTraits(.isHeader)
      .accessibilityLabel(Text(said: title)).accessibilityValue(Text(said: text))
      .accessibilityFocused($endIsRead)
    }
    VStack(spacing: Sizes.chipGap) {
      switch end {
      case .lost: WideButton(title: Words.voiceRoomRejoinRoom(room: room)) { send(.rejoin) }
      case .takenOver: WideButton(title: Words.voiceRoomMoveItBackToThis()) { send(.moveBack) }
      default: EmptyView()
      }
      WideButton(title: end == .removed ? Words.shellBannerDismiss() : Words.shellLightboxClose(), kind: .secondary) { send(.close) }
    }
    .padding(.horizontal, Sizes.marginRow).padding(.bottom, Sizes.marginRow).fixedSize(horizontal: false, vertical: true)
  }

  private var sheetKind: Int {
    switch state.sheet {
    case .personMenu: 2
    default: 1
    }
  }

  @ViewBuilder private var sheet: some View {
    switch state.sheet {
    case .outputs(let outputs):
      OutputSheet(state: outputs, choose: { send(.pickOutput($0)) }, more: { send(.moreOutputs) }, onClose: { send(.closeSheet) })
    case .personMenu(let person, let volume, let mutedForMe):
      // Somebody who left the call while the menu is open keeps Profile, Message and Block only.
      PersonMenu(
        person: person, volume: volume, mutedForMe: mutedForMe, inCall: person.you || state.people.contains { $0.id == person.id }, offers: state.offers, send: send)
    case nil: EmptyView()
    }
  }
}

/// One at a time, as the boards draw them: what is happening, and its button.
private struct RoomBannerView: View {
  let banner: RoomBanner
  let room: String
  /// The buttons whose page is there: the others' banners are drawn without them.
  let offers: Set<VoiceLead>
  let send: (RoomAction) -> Void

  var body: some View {
    let kind: BannerKind = banner.isWarning ? .warning : .news
    switch banner {
    case .weak: BannerView(kind: kind, text: Words.voiceDockWeak())
    case .rejoining: BannerView(kind: kind, text: Words.voiceAnnounceRejoining(where: room.isolated))
    case .moved(let back):
      // Only with a room the engine gives is there a way back.
      BannerView(
        kind: kind, text: Words.voiceModMoved(room: room.isolated),
        button: back.flatMap { back in offers.contains(.goBack) ? (title: Words.voiceRoomBackToRoom(room: back.isolated), action: { send(.goBack) }) : nil })
    case .mutedByModerator: BannerView(kind: kind, text: Words.voiceModMutedMarker(), detail: Words.voiceRoomYouCanListenOnlyA())
    case .noMicrophone: BannerView(kind: kind, text: Words.voiceMicMissing())
    case .microphoneBlocked: BannerView(kind: kind, text: Words.voiceMicDenied(), button: (title: Words.settingsTitle(), action: { send(.openSettings) }))
    case .pausedSafetyNumber(let name):
      BannerView(
        kind: kind, text: Words.voicePaused(name: name.isolated),
        button: offers.contains(.compare) ? (title: Words.settingsRedesignSafetyCompare(), action: { send(.compare) }) : nil)
    case .pausedUncheckedDevice: BannerView(kind: kind, text: Words.voiceHeld())
    case .onHoldForPhoneCall: BannerView(kind: kind, text: Words.voiceRoomOnHoldDuringYourPhone(), detail: Words.voiceRoomNothingYouSayIsSent())
    }
  }
}

/// Somebody in this call. One's own has only the profile; somebody who is not in it any more has no volume and no mute.
private struct PersonMenu: View {
  @Environment(\.look) private var look
  let person: VoicePerson
  let volume: Int
  let mutedForMe: Bool
  let inCall: Bool
  let offers: Set<VoiceLead>
  let send: (RoomAction) -> Void

  var body: some View {
    let id = person.id
    BottomSheet(size: .small, title: person.person.name, mayGrow: true, onClose: { send(.closeSheet) }) {
      HStack(spacing: Sizes.memberRowGap) {
        Avatar(person: person.person, size: Sizes.avatarMember)
        VStack(alignment: .leading, spacing: 0) {
          Text(verbatim: person.person.name).type(Type.row.semibold).foregroundStyle(Colors.text).mayShorten()
          Text(verbatim: line).type(Type.extraSmall).foregroundStyle(look.colors.textQuiet)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
      }
      .padding(.horizontal, Sizes.sheetRowPadding).padding(.vertical, Sizes.chipGap)
      .accessibilityElement(children: .ignore).accessibilityAddTraits(.isHeader)
      .accessibilityLabel(Text(said: person.person.name)).accessibilityValue(Text(said: line))
      if !person.you, inCall {
        ValueSlider(title: Words.callStageMenuVolume(), value: volume, range: 0...200) { send(.volume(id, percent: $0)) }
          .padding(.horizontal, Sizes.marginRow).padding(.vertical, Sizes.fieldPadding)
        SwitchRow(title: Words.callStageMenuMuteForMe(), isOn: mutedForMe) { send(.muteForMe(id, on: $0)) }
      }
      if offers.contains(.profile) { SettingsRow(title: Words.profileTitle(), opens: false) { send(.profile(id)) } }
      if !person.you {
        if offers.contains(.message) { SettingsRow(title: Words.gMessage(), opens: false) { send(.message(id)) } }
        if offers.contains(.block) { SettingsRow(title: Words.blockBlock(), isDanger: true, opens: false) { send(.block(id)) } }
      }
    }
  }

  /// "@bjorn · muted".
  private var line: String {
    let how: String? = switch person.voice {
    case .deafened: Words.voiceRoomDeafened()
    case .muted, .mutedByModerator: Words.voiceRoomMuted()
    default: person.speaking ? Words.voiceRoomSpeaking() : nil
    }
    return ["@\(person.person.handle.isolated)", how].compactMap(\.self).joined(separator: " · ")
  }
}
