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
    case .messageSheet, .attach, .emoji, .actionSheet, .memberSheet, .formSheet, .question, .explainer, .outputs: over(sheet)
    case .launch: LaunchView()
    // No list: these are moved with a finger, and a list would take them along.
    case .floating: calls.frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading).background { Colors.ground.ignoresSafeArea() }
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
    case .messageSheet(let message, let recent): MessageActions(message: message, recent: recent, onAction: { send(.message(id: message.id, $0)) }, onClose: press)
    case .attach: AttachSheet(choose: { _ in press() }, onClose: press)
    case .emoji(let state): EmojiPicker(state: state, onAction: { send(.emoji($0)) }, onClose: press)
    case .actionSheet:
      ActionSheet(title: Words.s413ChannelActions(), titled: .heading, actions: [
        SheetAction(title: Words.shellChannelsMarkRead(), action: press), SheetAction(title: Words.androidMute(), action: press),
        SheetAction(title: Words.c2Notify(), detail: Words.notifyChannelDefault(), side: "›", action: press),
        SheetAction(title: Words.shellPinsOpen(), action: press), SheetAction(title: Words.messagesLinkCopy(), action: press),
      ], onClose: press)
    case .memberSheet(let rows):
      BottomSheet(size: .half, title: Words.layoutHeaderMembers(), onClose: press) { ForEach(rows, id: \.person.id) { MemberRowView(row: $0, open: press, actions: press) } }
    case .formSheet(let invite):
      BottomSheet(size: .full, title: Words.joinTitle(), onClose: press) {
        VStack(spacing: Sizes.cardPadding) {
          LabelledField(label: Words.joinInviteHint(), text: invite, kind: .invite) { _ in }
          WideButton(title: Words.joinSubmit(), action: press)
          TextButton(title: Words.adminCancel(), quiet: true, action: press)
        }
        .padding(.horizontal, Sizes.sheetRowPadding).padding(.top, Sizes.fieldPadding)
      }
    case .question: Question(title: Words.shellDeleteTitle(), text: Words.shellDeleteBody(), main: SheetAction(title: Words.shellDeleteConfirm(), isDanger: true, action: press), onCancel: press)
    case .explainer(let room):
      Explainer(
        icon: Icons.microphone, title: Words.a5MicrophoneTalkInLounge(room: room.isolated), text: Words.a5MicrophoneDillaUsesTheMicrophoneOnly(),
        main: SheetAction(title: Words.a5Continue(), action: press), other: SheetAction(title: Words.a5MicrophoneJoinAndListenOnly(), action: press), onClose: press)
    case .outputs(let state): OutputSheet(state: state, choose: { send(.output(id: $0)) }, more: press, onClose: press)
    default: EmptyView()
    }
  }

  @ViewBuilder private var content: some View {
    switch page {
    case .tabs, .headers, .home, .callBars, .lines: navigation
    case .channels, .categories, .dms, .members, .swipes: rows
    case .settings, .choices, .fields, .buttons, .chips: controls
    case .messages, .cards, .composer: messages
    case .toasts, .empty, .step: notices
    case .dock, .people, .stage, .floating: calls
    case .icon: icon
    default: EmptyView()
    }
  }

  // MARK: 1

  @ViewBuilder private var navigation: some View {
    switch page {
    case .tabs(let states): stack(states) { state in TabsBar(active: state.active, marks: state.marks) { _ in press() } }
    case .headers(let states): stack(states) { state in PhoneHeader(state: state.title.isEmpty ? HeaderState(title: Words.notifyTitle()) : state, back: press) { _ in press() } }
    case .home(let server, let servers, let isOpen):
      HomeHeader(name: server.name, mentionsElsewhere: server.mentionsElsewhere, line: ServerCount(online: server.online, inVoice: server.inVoice).words, isLive: true, isOpen: isOpen, openServers: { send(.servers(isOpen: !isOpen)) }, search: press)
      if isOpen { ServersDropdown(state: servers) { _ in send(.servers(isOpen: false)) } actions: { _ in press() } remove: { _ in press() } below: {} }
    case .callBars(let bars): stack(bars) { bar in CallBarView(bar: bar, open: press, mute: press, leave: press) }
    case .lines(let lines, let banners, let name, let instance, let code):
      if let first = lines.first { ConnectionLineView(line: first) }
      ForEach(banners, id: \.self) { banner in
        Group {
          switch banner {
          case .messageGone: BannerView(kind: banner.kind, text: Words.searchUnavailable())
          case .numberChanged: BannerView(kind: banner.kind, text: Words.privacyChangedAlert(name: name.isolated), button: (Words.settingsRedesignSafetyCompare(), press))
          case .reportRefused: BannerView(kind: banner.kind, text: Words.h2H3ReportTheReportWasNotAccepted(), detail: Words.h2H3ReportInstanceRefusedItCode(instance: instance.isolated, code: code))
          }
        }
        .padding(.top, Sizes.bannerMarginTop).padding(.horizontal, Sizes.marginBanner)
      }
      stack(Array(lines.dropFirst())) { ConnectionLineView(line: $0) }.padding(.top, Sizes.listPadding)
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
    case .members(let rows): stack(rows, gap: 0) { row in MemberRowView(row: row, open: press, actions: press) }
    case .swipes(let message, let channel):
      MessageView(message: message, swiped: true) { _ in press() }
      ChannelRowView(row: channel, swiped: true, open: press, actions: press, markRead: press).padding(.horizontal, Sizes.listPadding).padding(.top, Sizes.listPadding)
    default: EmptyView()
    }
  }

  @ViewBuilder private func row(_ row: HomeRow, selected: String = "") -> some View {
    switch row {
    case .channel(let channel): ChannelRowView(row: channel, isSelected: channel.id.id == selected, open: press, actions: press, markRead: press)
    case .voice(let voice): VoiceRowView(row: voice, isLive: true, open: press, actions: press)
    case .category(let category): CategoryRowView(row: category, toggle: press)
    }
  }

  @ViewBuilder private var controls: some View {
    switch page {
    case .settings(let codes, let sync, let previews):
      SettingsCard(title: Words.settingsRedesignNavGroupAccount()) {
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
    case .fields(let name, let password, let address, let busyAddress, let placeholder): fields(name, password, address, busyAddress, placeholder)
    case .buttons(let host):
      VStack(spacing: Sizes.buttonBelow) {
        WideButton(title: Words.permConnect(), arrow: true, action: press)
        WideButton(title: Words.a3UseAnotherInstance(), kind: .secondary, action: press)
        WideButton(title: Words.b1AddDevice(), off: true, action: press)
        WideButton(title: Words.bootRevokedAction(), kind: .danger, action: press)
        WideButton(title: Words.callStagePreviewJoin(), kind: .join, action: press)
        TextButton(title: Words.a3Step1AlreadyHaveAnAccountSign(), action: press)
        WideButton(title: Words.a1CheckingHost(host: host), busy: true, saysBusy: true, action: press)
      }
      .padding(.horizontal, Sizes.marginRow)
    case .chips(let few, let thread, let text, let many, let all):
      let act = { (action: MessageAction) in send(.message(id: "", action)) }
      VStack(alignment: .leading, spacing: Sizes.fieldBelow) {
        ReactionChips(reactions: few, onAction: act)
        ThreadChipView(thread: thread, open: press)
        // In a message its text is a part of one stop; alone it has to be made one.
        MessageText(spans: text, onAction: act).accessibilityElement(children: .ignore).accessibilityLabel(Text(said: text.spoken()))
        HStack(spacing: Sizes.listPadding) { ForEach(Tag.allCases, id: \.self) { TagView(tag: $0) } }
        ReactionChips(reactions: many, canReact: false, all: all, onAction: act)
      }
      .padding(.horizontal, Sizes.marginRow)
    default: EmptyView()
    }
  }

  private func fields(_ name: String, _ password: String, _ address: String, _ busyAddress: String, _ placeholder: String) -> some View {
    VStack(spacing: Sizes.fieldBelow) {
      LabelledField(label: Words.onboardingIdentityUsername(), text: name, kind: .username) { _ in press() }
      LabelledField(label: Words.onboardingIdentityPassword(), text: password, kind: .password) { _ in press() }
      LabelledField(label: Words.a1StartInstanceAddress(), text: address, kind: .address, problem: Words.a1CouldNotConnectEnterA()) { _ in press() }
      LabelledField(label: Words.a1StartInstanceAddress(), text: busyAddress, kind: .address, isOff: true) { _ in press() }
      LabelledField(label: Words.a1StartInstanceAddress(), text: "", kind: .address, placeholder: placeholder) { _ in press() }
    }
    .padding(.horizontal, Sizes.marginRow)
  }

  // MARK: 3

  @ViewBuilder private var messages: some View {
    switch page {
    case .messages(let rows, let opened): LazyVStack(spacing: 0) { ForEach(rows) { row in message(row, opened[row.id]) } }
    case .cards(let files, let previews, let rows):
      VStack(alignment: .leading, spacing: Sizes.fieldBelow) {
        ForEach(files.indices, id: \.self) { at in
          FileCards(files: files[at]) { send(.message(id: "", $0)) }
          if at < previews.count { LinkPreviewView(preview: previews[at]) { send(.message(id: "", .openPreview)) } }
        }
      }
      .padding(.horizontal, Sizes.marginRow)
      ForEach(rows) { message($0, Opened()) }
    case .composer(let states): VStack(spacing: Sizes.listPadding) { ForEach(states.indices, id: \.self) { at in MessageField(state: states[at]) { send(.field(at: at, $0)) } } }
    default: EmptyView()
    }
  }

  /// What was opened in it is the page's to keep, as it is a conversation's.
  private func message(_ row: MessageRow, _ opened: Opened) -> some View {
    var row = row
    row.opened = opened
    return MessageView(message: row) { send(.message(id: row.id, $0)) }
  }

  // MARK: 4

  @ViewBuilder private var notices: some View {
    switch page {
    case .toasts(let toasts): VStack(spacing: Sizes.toastGap) { ForEach(toasts) { ToastView(says: $0.says, onAction: press) } }
    case .empty:
      VStack(spacing: Sizes.emptyPadding) {
        EmptyNote(icon: Icons.threads, title: Words.threadListEmpty(), text: Words.threadListEmptyHint())
        RowSkeleton()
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
        ForEach([Mic.on, .muted, .off, .mutedByModerator], id: \.self) { MicButton(mic: $0, action: press) }
        ForEach([false, true], id: \.self) { DeafenButton(isDeafened: $0, action: press) }
        ForEach([OutputKind.speaker, .earpiece, .headset], id: \.self) { OutputButton(output: $0, action: press) }
        LeaveButton(leave: .room, action: press)
      }
      .padding(.horizontal, Sizes.sheetPaddingHorizontal)
      Dock(state: DockState(output: .headset), leave: .room) { _ in press() }.padding(.top, Sizes.roomGap)
    case .people(let people): crowd(people)
    case .stage(let tiles, let volume, let controls):
      ForEach(tiles) { tile in
        let isFirst = tile.id == tiles.first?.id
        StageTile(tile: tile, controls: isFirst ? controls : tile.isCamera) { act(on: $0, isFirst) }
        if isFirst || !tile.hasSound { StageControls(tile: tile, volume: volume) { act(on: $0, isFirst) } } else { Color.clear.frame(height: Sizes.listPadding) }
      }
    case .floating(let tiles):
      VStack(alignment: .leading, spacing: Sizes.marginRow) {
        ForEach(tiles.indices, id: \.self) { FloatingPicture(tile: tiles[$0], width: $0 == 1 ? Sizes.floatingPictureMinWidth : Sizes.floatingPictureWidth, open: press, stop: press) }
      }
      .padding(Sizes.marginRow)
    default: EmptyView()
    }
  }

  private func act(on action: StageAction, _ isFirst: Bool) {
    switch action {
    case .toggleControls where isFirst: send(.toggleControls)
    case .volume(let volume): send(.volume(volume))
    default: press()
    }
  }

  /// One person in the size of each number of people; at a large text the list that a room is then.
  @ViewBuilder private func crowd(_ people: [VoicePerson]) -> some View {
    if look.isLarge {
      stack(people, gap: 0) { RoomPersonRow(person: $0) }
    } else {
      Flow(gap: Sizes.roomGap, lineGap: Sizes.roomGap) { ForEach(Array(zip(people, [1, 2, 3, 7, 13, 3, 3, 3, 3])), id: \.0.id) { RoomPerson(person: $0, size: RoomPerson.size(among: $1)) } }.padding(Sizes.marginRow)
    }
  }

  // MARK: 6

  private var icon: some View {
    HStack(spacing: Sizes.roomGap) { ForEach(BrandMark.Version.allCases, id: \.self) { BrandMark($0, size: Sizes.roomAvatar3To6) } }
      .frame(maxWidth: .infinity)
      .accessibilityElement(children: .ignore).accessibilityLabel(Text(said: Words.settingsRedesignAboutGroupDilla()))
  }
}
