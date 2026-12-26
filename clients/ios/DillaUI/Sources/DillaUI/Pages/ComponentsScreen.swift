import ScreenModels
import SwiftUI

extension ComponentsState: ScreenState {
  @MainActor public static func screen(_ model: any ScreenModel<ComponentsState, ComponentsAction>) -> some View {
    Observed(model: model) { ComponentsScreen(page: $0.page, send: $1) }
  }
}

/// The components of one heading of the design's sheets, in each of their states. For the gallery.
private struct ComponentsScreen: View {
  @Environment(\.look) private var look
  let page: ComponentPage
  let send: (ComponentsAction) -> Void
  private var press: () -> Void { { send(.pressed) } }

  var body: some View {
    switch page {
    case .messageSheet, .attach, .emoji, .sheet, .question, .explainer, .outputs: over(sheet)
    case .launch: LaunchView()
    case .floating(let tile): FloatingPicture(tile: tile, open: press, stop: press).frame(maxWidth: .infinity, maxHeight: .infinity)
    default:
      ScrollView { VStack(alignment: .leading, spacing: 0) { content }.frame(maxWidth: .infinity, alignment: .leading).padding(.vertical, Sizes.listPadding) }
        .background { Colors.ground.ignoresSafeArea() }
    }
  }

  /// A sheet stands over something.
  private func over(_ sheet: some View) -> some View {
    VStack { TextButton(title: Words.s413MessageActions(), action: press); Spacer() }.frame(maxWidth: .infinity, maxHeight: .infinity).withSheet(isOpen: true, onClose: press) { sheet }
  }

  @ViewBuilder private var sheet: some View {
    switch page {
    case .messageSheet(let message, let recent): MessageActions(message: message, recent: recent, onAction: { _ in press() }, onClose: press)
    case .attach: AttachSheet(choose: { _ in press() }, onClose: press)
    case .emoji(let state): EmojiPicker(state: state, onAction: { send(.emoji($0)) }, onClose: press)
    case .sheet(let height):
      BottomSheet(size: height == .small ? .small : height == .half ? .half : .full, title: Words.settingsRedesignSafetyCompare(), onClose: press) {
        Text(verbatim: Words.s46ThisIsRareItCan()).type(Type.body).foregroundStyle(look.colors.textBody).padding(.horizontal, Sizes.sheetRowPadding)
      }
    case .question: Question(title: Words.shellDeleteTitle(), text: Words.shellDeleteBody(), main: SheetAction(title: Words.shellDeleteConfirm(), isDanger: true, action: press), onCancel: press)
    case .explainer(let room):
      Explainer(
        icon: Icons.microphone, title: Words.a5MicrophoneTalkInLounge(room: room), text: Words.a5MicrophoneDillaUsesTheMicrophoneOnly(),
        main: SheetAction(title: Words.a5Continue(), action: press), other: SheetAction(title: Words.a5MicrophoneJoinAndListenOnly(), action: press), onClose: press)
    case .outputs(let state): OutputSheet(state: state, choose: { _ in press() }, more: press, onClose: press)
    default: EmptyView()
    }
  }

  @ViewBuilder private var content: some View {
    switch page {
    case .tabs, .headers, .home, .callBars, .lines: navigation
    case .channels, .categories, .dms, .members, .swipes: rows
    case .settings, .choices, .fields, .buttons, .chips: controls
    case .messages, .attachments, .composer: messages
    case .toasts, .empty, .step: notices
    case .dock, .people, .stage, .camera: calls
    case .icon: icon
    default: EmptyView()
    }
  }

  // MARK: 1

  @ViewBuilder private var navigation: some View {
    switch page {
    case .tabs(let states): stack(states) { state in TabsBar(active: state.active, marks: state.marks) { _ in press() } }
    case .headers(let states): stack(states) { state in PhoneHeader(state: state, back: press) { _ in press() } }
    case .home(let server, let open, let more):
      HomeHeader(name: server.name, mentionsElsewhere: server.mentionsElsewhere, line: "\(Words.layoutSidebarOnline(n: server.online)) · \(Words.layoutSidebarInVoice(n: server.inVoice))", isLive: true, openServers: press, search: press)
      ServersDropdown(state: open) { _ in press() }
      ServersDropdown(state: more) { _ in press() }
    case .callBars(let bars): stack(bars) { bar in CallBarView(bar: bar, open: press, mute: press, leave: press) }
    case .lines(let lines, let banners, let name, let instance, let code):
      stack(lines) { ConnectionLineView(line: $0) }
      ForEach(banners, id: \.self) { banner in
        Group {
          switch banner {
          case .messageGone: BannerView(kind: banner.kind, text: Words.searchUnavailable())
          case .numberChanged: BannerView(kind: banner.kind, text: Words.privacyChangedAlert(name: name), button: (Words.settingsRedesignSafetyCompare(), press))
          case .reportRefused: BannerView(kind: banner.kind, text: Words.h2H3ReportTheReportWasNotAccepted(), detail: Words.h2H3ReportInstanceRefusedItCode(instance: instance, code: code))
          }
        }
        .padding(.top, Sizes.bannerMarginTop).padding(.horizontal, Sizes.marginBanner)
      }
    default: EmptyView()
    }
  }

  private func stack<Item>(_ items: [Item], gap: CGFloat = Sizes.listPadding, @ViewBuilder _ view: @escaping (Item) -> some View) -> some View {
    VStack(alignment: .leading, spacing: gap) { ForEach(items.indices, id: \.self) { view(items[$0]) } }
  }

  // MARK: 2

  @ViewBuilder private var rows: some View {
    switch page {
    case .channels(let rows, let selected): stack(rows, gap: 0) { row($0, selected: selected) }.padding(.horizontal, Sizes.listPadding)
    case .categories(let first, let rest):
      stack(first, gap: 0) { row($0) }.padding(.horizontal, Sizes.listPadding)
      ListLine(text: Words.d1DayToday())
      ListLine(text: Words.messagesNewDivider(), isNew: true)
      stack(rest, gap: 0) { row($0) }.padding(.horizontal, Sizes.listPadding)
    case .dms(let rows): stack(rows, gap: 0) { row in DmRowView(row: row, open: press, actions: press, markRead: press) }
    case .members(let rows): stack(rows, gap: 0) { row in MemberRowView(row: row, open: press) }
    case .swipes(let message, let channel):
      MessageView(message: message, swiped: true) { _ in press() }
      ChannelRowView(row: channel, swiped: true, open: press, actions: press, markRead: press).padding(.horizontal, Sizes.listPadding).padding(.top, Sizes.listPadding)
    default: EmptyView()
    }
  }

  @ViewBuilder private func row(_ row: HomeRow, selected: String = "") -> some View {
    switch row {
    case .channel(let channel): ChannelRowView(row: channel, isSelected: channel.id == selected, open: press, actions: press, markRead: press)
    case .voice(let voice): VoiceRowView(row: voice, isLive: selected.isEmpty, open: press)
    case .category(let category): CategoryRowView(row: category, toggle: press)
    }
  }

  @ViewBuilder private var controls: some View {
    switch page {
    case .settings(let codes, let sync, let previews):
      SettingsCard(title: Words.settingsRedesignNavGroupAccount()) {
        SettingsRow(title: Words.profileTitle(), action: press)
        SettingsRow(title: Words.factorSettingsTitle(), value: Words.mYouNOfTotalCodesLeft(n: codes.done, total: codes.total), action: press)
        SwitchRow(title: Words.settingsRedesignSyncLabel(), detail: Words.mDevicesReadMarksBlocksAndSettings(), isOn: sync) { send(.sync($0)) }
        SwitchRow(title: Words.mPrivacyPreviewLinksIWrite(), isOn: previews) { send(.previews($0)) }
        SettingsRow(title: Words.mYouDeleteAccount(), isDanger: true, opens: false, action: press)
      }
    case .choices(let chosen, let ticked, let volume):
      let choices = [Words.settingsRedesignAppearanceAnimationsSystem(), Words.settingsRedesignAppearanceAnimationsReduce()]
      ForEach(choices.indices, id: \.self) { at in PickRow(title: choices[at], isChosen: at == chosen) { send(.choose(at)) } }
      let ticks = [Words.onboardingKeysAcknowledge(), Words.privacyConfirm()]
      ForEach(ticks.indices, id: \.self) { at in TickRow(title: ticks[at], isTicked: ticked[at]) { send(.tick(at)) } }
      ValueSlider(title: Words.callStageMenuVolume(), value: volume, range: 0...200) { send(.volume($0)) }.padding(.horizontal, Sizes.marginRow).padding(.vertical, Sizes.fieldPadding)
    case .fields(let name, let password, let address): fields(name, password, address)
    case .buttons:
      VStack(spacing: Sizes.buttonBelow) {
        WideButton(title: Words.permConnect(), arrow: true, action: press)
        WideButton(title: Words.a3UseAnotherInstance(), kind: .secondary, action: press)
        WideButton(title: Words.b1AddDevice(), off: true, action: press)
        WideButton(title: Words.b1AddDevice(), busy: true, action: press)
        WideButton(title: Words.bootRevokedAction(), kind: .danger, action: press)
        WideButton(title: Words.callStagePreviewJoin(), kind: .join, action: press)
        SmallButton(title: Words.j1TryAgain(), action: press)
        TextButton(title: Words.a5Continue(), action: press)
        TextButton(title: Words.a5NotNow(), quiet: true, action: press)
      }
      .padding(.horizontal, Sizes.marginRow)
    case .chips(let reactions, let thread, let text):
      VStack(alignment: .leading, spacing: Sizes.fieldBelow) {
        ReactionChips(reactions: reactions, react: { _ in press() }, more: press)
        ThreadChipView(thread: thread, open: press)
      }
      .padding(.horizontal, Sizes.marginRow)
      MessageView(message: text) { send(.message($0)) }
    default: EmptyView()
    }
  }

  private func fields(_ name: String, _ password: String, _ address: String) -> some View {
    VStack(spacing: Sizes.fieldBelow) {
      LabelledField(label: Words.onboardingIdentityUsername(), text: "", kind: .username) { _ in press() }
      LabelledField(label: Words.onboardingIdentityUsername(), text: name, kind: .username) { _ in press() }
      LabelledField(label: Words.onboardingIdentityPassword(), text: password, kind: .password) { _ in press() }
      LabelledField(label: Words.a1StartInstanceAddress(), text: address, kind: .address, problem: Words.a1CouldNotConnectEnterA()) { _ in press() }
      LabelledField(label: Words.onboardingKeysLabel(), text: "", kind: .key, helper: (Words.a1StartPaste(), press)) { _ in press() }
      LabelledField(label: Words.onboardingIdentityUsername(), text: name, kind: .username, isOff: true) { _ in press() }
    }
    .padding(.horizontal, Sizes.marginRow)
  }

  // MARK: 3

  @ViewBuilder private var messages: some View {
    switch page {
    case .messages(let rows), .attachments(let rows): LazyVStack(spacing: 0) { ForEach(rows) { message in MessageView(message: message) { send(.message($0)) } } }
    case .composer(let states): VStack(spacing: Sizes.listPadding) { ForEach(states.indices, id: \.self) { at in MessageField(state: states[at]) { send(.field(at: at, $0)) } } }
    default: EmptyView()
    }
  }

  // MARK: 4

  @ViewBuilder private var notices: some View {
    switch page {
    case .toasts(let toasts, let news, let people):
      VStack(spacing: Sizes.toastGap) {
        ForEach(toasts) { ToastView(says: $0.says, onAction: press) }
        ForEach(news.indices, id: \.self) { NewsLineView(news: news[$0], person: people[$0], open: press) }
      }
    case .empty:
      VStack(spacing: Sizes.emptyPadding) {
        EmptyNote(icon: Icons.threads, title: Words.threadListEmpty(), text: Words.threadListEmptyHint())
        EmptyNote(icon: Icons.messages, title: Words.shellDmsEmpty(), button: (Words.shellDmsNew(), press))
        RowSkeleton(label: Words.historyLoading())
      }
    case .step(let step):
      VStack(alignment: .leading, spacing: 0) {
        StepLabel(text: Words.onboardingStep(n: step.done, total: step.total), step: step.done, of: step.total)
        Text(verbatim: Words.onboardingKeysTitle()).type(Type.heading).foregroundStyle(Colors.text).accessibilityAddTraits(.isHeader).padding(.top, Sizes.formTitleTop)
        Text(verbatim: Words.onboardingKeysBody()).type(Type.body).foregroundStyle(look.colors.textQuiet).padding(.top, Sizes.sheetTitleGap)
      }
      .padding(.horizontal, Sizes.marginForm)
    default: EmptyView()
    }
  }

  // MARK: 5

  @ViewBuilder private var calls: some View {
    switch page {
    case .dock:
      LazyVGrid(columns: [GridItem(.adaptive(minimum: look.isLarge ? Sizes.stageHeight / 2 : Sizes.dockDiscWidth), spacing: 0)], spacing: Sizes.roomGap) {
        ForEach([Mic.on, .muted, .off], id: \.self) { MicButton(mic: $0, action: press) }
        ForEach([false, true], id: \.self) { DeafenButton(isDeafened: $0, action: press) }
        ForEach([OutputKind.speaker, .earpiece, .headset], id: \.self) { OutputButton(output: $0, action: press) }
        DockButton(icon: Icons.camera, title: Words.callStageBarCamera(), action: press)
        ForEach([Dock.Leave.room, .call], id: \.self) { LeaveButton(leave: $0, action: press) }
      }
      .padding(.horizontal, Sizes.sheetPaddingHorizontal)
      Dock(state: DockState(), leave: .room) { _ in press() }.padding(.top, Sizes.roomGap)
    case .people(let people): crowd(people)
    case .stage(let tiles, let volume): stack(tiles) { tile in StageTile(tile: tile, volume: volume) { _ in press() } }
    case .camera(let picture):
      HStack(alignment: .top, spacing: Sizes.emptyPadding) {
        DockButton(icon: Icons.camera, title: Words.callStageBarCamera(), kind: .on, action: press)
        OwnCamera(picture: picture)
        Button(action: press) {
          Icons.switchCamera.resizable().frame(width: Sizes.callBarIcon, height: Sizes.callBarIcon).foregroundStyle(Colors.text).frame(width: Sizes.touchTarget, height: Sizes.touchTarget)
            .background(Colors.surfaceHigh, in: Circle()).overlay { Circle().strokeBorder(look.colors.controlEdgeRaised) }.contentShape(Circle())
        }
        .buttonStyle(.plain).accessibilityLabel(Text(verbatim: Words.voiceRoomSwitchBetweenTheFrontAnd()))
      }
      .padding(Sizes.marginRow)
    default: EmptyView()
    }
  }

  /// One person in the size of each number of people; at a large text the list that a room is then.
  @ViewBuilder private func crowd(_ people: [VoicePerson]) -> some View {
    if look.isLarge {
      stack(people, gap: 0) { RoomPersonRow(person: $0) }
    } else {
      Flow(gap: Sizes.roomGap, lineGap: Sizes.roomGap) { ForEach(Array(zip(people, [1, 2, 3, 7, 13])), id: \.0.id) { RoomPerson(person: $0, size: RoomPerson.size(among: $1)) } }.padding(Sizes.marginRow)
    }
  }

  // MARK: 6

  private var icon: some View {
    HStack(spacing: Sizes.roomGap) { ForEach(BrandMark.Version.allCases, id: \.self) { BrandMark($0, size: Sizes.roomAvatar3To6) } }
      .frame(maxWidth: .infinity)
      .accessibilityElement(children: .ignore).accessibilityLabel(Text(verbatim: Words.settingsRedesignAboutGroupDilla()))
  }
}
