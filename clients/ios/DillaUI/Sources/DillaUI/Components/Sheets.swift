import SwiftUI
import UIKit

/// How high a sheet is: as its content, half of the screen at most; half of it; or up to just under the status bar.
enum SheetSize: Equatable, Sendable, CaseIterable { case small, half, full }

/// How a sheet says what it is. A screen reader hears it in any case, and first.
enum SheetTitle { case heading, label, spoken }

/// A sheet from the bottom, over a page that `withSheet` holds back. Its height, its edge and what lies behind it are the design's,
/// so it is not the system's.
struct BottomSheet<Content: View>: View {
  @Environment(\.look) private var look
  @Environment(\.sheetRoom) private var room
  @Environment(\.sheetOffersClose) private var offersClose
  @State private var pulled: CGFloat = 0
  @State private var titleHeight: CGFloat = 0
  /// A half sheet that may grow is pulled up to the full height, and down again.
  @State private var isUp = false
  let size: SheetSize
  let title: String
  var titled = SheetTitle.heading
  /// A list of actions is never cut at half of the screen: it may be as high as the full sheet.
  var mayGrow = false
  /// How many actions it lists. A reader hears it after the title.
  var actions: Int?
  /// A half sheet that may be pulled up to the full height. A reader has its size as a stop of its own.
  var canGrow = false
  let onClose: () -> Void
  @ViewBuilder let content: Content

  private var grows: Bool { canGrow && size == .half }
  /// With less motion the other size is just there: only a sheet that comes or goes fades.
  private var resize: Animation? { look.reducedMotion ? nil : Motion.sheetUp.animation(look) }

  var body: some View {
    // On a low phone half of the screen is too little for anything.
    let most = size == .full || mayGrow || grows && isUp || size == .small && room.isLow ? room.full : min(room.half, room.full)
    sheet(isHigh: size != .small, most: most)
      .offset(y: pulled)
      .gesture(DragGesture().onChanged { pull in
        if !look.reducedMotion { pulled = SheetPull(height: most).offset(for: pull.translation.height) }
      }.onEnded { drag in
        let pull = SheetPull(height: most), (at, heading) = (drag.translation.height, drag.predictedEndTranslation.height)
        // Its size goes by the handle: what moves the list inside is no pull.
        let isOnHandle = drag.startLocation.y <= Sizes.sheetPaddingTop + Sizes.touchTarget
        if grows && isOnHandle && !isUp && pull.rises(at: at, heading: heading) {
          withAnimation(resize) { isUp = true }
        } else if grows && isOnHandle && isUp && pull.closes(at: at, heading: heading) {
          withAnimation(resize) { isUp = false } // down to half, and from there away
        } else if pull.closes(at: at, heading: heading) {
          onClose()
        }
        withAnimation(Motion.sheetDown.animation(look)) { pulled = 0 }
      })
      .accessibilityElement(children: .contain)
      .accessibilityAddTraits(.isModal)
      .accessibilityAction(.escape, onClose)
  }

  private func sheet(isHigh: Bool, most: CGFloat) -> some View {
    let shape = UnevenRoundedRectangle(topLeadingRadius: Sizes.radiusSheetTop, topTrailingRadius: Sizes.radiusSheetTop)
    // The name of a server may be long. A title that takes more than half of the sheet scrolls with the rest, or the buttons had no room.
    let isTitled = titled != .spoken && titleHeight <= most / 2
    return AtMost(height: most, fills: isHigh) {
      VStack(spacing: 0) {
        head(isTitled: isTitled).overlay(alignment: .bottom) { if grows { sizeStop } }
        AtMost(height: .infinity, fills: isHigh) {
          ScrollView {
            VStack(alignment: .leading, spacing: 0) {
              if titled != .spoken && !isTitled { drawnTitle.accessibilityHidden(true) } // the sheet has said it
              content
            }
            .frame(maxWidth: .infinity, alignment: .leading).padding(.bottom, Sizes.sheetPaddingBottom)
          }
          .scrollBounceBehavior(.basedOnSize)
        }
      }
      .padding(.top, Sizes.sheetPaddingTop).padding(.horizontal, Sizes.sheetPaddingHorizontal)
    }
    .background {
      shape.fill(Colors.surface2)
        .overlay { shape.strokeBorder(look.colors.cardEdge).padding(.horizontal, -1).padding(.bottom, -Sizes.radiusSheetTop) }
        .compositingGroup()
        .shadow(color: Colors.inkOnAccent.opacity(Double(Sizes.shadowSheetOpacity) / 100), radius: Sizes.shadowSheetBlur / 2, y: Sizes.shadowSheetY)
        .ignoresSafeArea(edges: .bottom)
    }
  }

  /// The handle, and the title under it if it is drawn there. The first stop of the sheet. Someone who hears it closes it as any other
  /// thing of the system's, with the escape gesture.
  private func head(isTitled: Bool) -> some View {
    VStack(spacing: 0) {
      Capsule().fill(Colors.controlEdge).frame(width: Sizes.sheetHandleWidth, height: Sizes.sheetHandleHeight)
      if isTitled { drawnTitle } else { Color.clear.frame(height: Sizes.sheetTitleGap) }
    }
    // A handle alone is lower than a finger needs, so it can be taken from over the sheet's edge too.
    .frame(minHeight: isTitled ? nil : Sizes.touchTarget, alignment: .bottom)
    .contentShape(Rectangle())
    .accessibilityElement(children: .ignore)
    .accessibilityLabel(Text(said: title)).accessibilityValue(Text(said: actions.map { Words.s413SheetNActions(n: $0) } ?? "")).accessibilityAddTraits(.isHeader)
    .modifier(OffersClose(isOffered: offersClose, close: onClose))
    .accessibilitySortPriority(2) // the size, after it, before all else
    .padding(.top, isTitled ? 0 : Sizes.sheetHandleHeight + Sizes.sheetTitleGap - Sizes.touchTarget)
  }

  /// What a reader has in the place of pulling: how large the sheet is, and the way to the other size. It lies over the handle, after the
  /// title.
  private var sizeStop: some View {
    // As the handle's own place for a finger: from its lower edge up, over the sheet's edge, and over nothing in the sheet.
    Color.clear.frame(maxWidth: .infinity).frame(height: Sizes.touchTarget).padding(.horizontal, Sizes.touchTarget).contentShape(Rectangle())
      .accessibilityElement().accessibilityLabel(Text(said: Words.s413SheetSize())).accessibilityValue(Text(said: isUp ? Words.s413Full() : Words.s413Half()))
      .accessibilityAction(named: Text(said: isUp ? Words.s413Collapse() : Words.s413Expand())) { withAnimation(resize) { isUp.toggle() } }
      .accessibilitySortPriority(1)
  }

  private var drawnTitle: some View {
    Text(ours: title).type(titled == .label ? Type.micro : Type.large).foregroundStyle(titled == .label ? look.colors.textQuiet : Colors.text)
      .padding(EdgeInsets(top: Sizes.sheetTitleGap, leading: Sizes.sheetRowPadding, bottom: Sizes.sheetTitleGap, trailing: Sizes.sheetRowPadding))
      .frame(maxWidth: .infinity, alignment: .leading).fixedSize(horizontal: false, vertical: true)
      .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { titleHeight = $0 }
  }
}

/// What a finger that pulls a sheet does.
struct SheetPull {
  let height: CGFloat

  func offset(for pull: CGFloat) -> CGFloat { max(pull, 0) }
  /// Closed when it is pulled or thrown more than a third of its height; a throw back up keeps it.
  func closes(at pull: CGFloat, heading: CGFloat) -> Bool { pull > 0 && heading > height / 3 }
  /// Pulled or thrown up by a third of its height, a sheet that may grow does.
  func rises(at pull: CGFloat, heading: CGFloat) -> Bool { pull < 0 && -heading > height / 3 }
}

/// As high as what is in it wants to be, up to a height; or always that high.
struct AtMost: Layout {
  let height: CGFloat
  let fills: Bool

  func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout Void) -> CGSize {
    let width = proposal.width, room = min(height, proposal.height ?? .infinity)
    let wanted = subviews.first?.sizeThatFits(ProposedViewSize(width: width, height: nil)) ?? .zero
    return CGSize(width: width ?? wanted.width, height: fills && room.isFinite ? room : min(wanted.height, room))
  }

  func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout Void) {
    subviews.first?.place(at: bounds.origin, proposal: ProposedViewSize(bounds.size))
  }
}

/// How high a sheet may be on this screen.
private struct SheetRoom: Equatable {
  var half: CGFloat = .infinity
  var full: CGFloat = .infinity
  var isLow = false
}

extension EnvironmentValues {
  @Entry fileprivate var sheetRoom = SheetRoom()
  /// How long a sheet takes to leave, in seconds; nil: the design's time. Only `SheetTrial` sets it.
  @Entry var sheetLeaves: Double?
}

extension View {
  /// Lays a sheet over the page. While it is open, a screen reader reaches nothing behind it; closed, it goes on where it was.
  /// `onClose` is for a finger beside the sheet. `kind` tells one sheet from another that takes its place: then a reader begins at the top.
  func withSheet(isOpen: Bool, kind: Int = 0, onClose: @escaping () -> Void, @ViewBuilder sheet: () -> some View) -> some View {
    modifier(WithSheet(shown: isOpen ? kind : nil, onClose: onClose, sheet: sheet()))
  }
}

private struct WithSheet<Sheet: View>: ViewModifier {
  @Environment(\.look) private var look
  @Environment(\.readerFocus) private var reader
  @Environment(\.sheetLeaves) private var leaves
  @State private var opener: NSObject?
  /// Still in sight, also while it leaves.
  @State private var isThere = false
  @State private var leaving = Leaving()
  /// The kind of the sheet that is open.
  let shown: Int?
  let onClose: () -> Void
  let sheet: Sheet
  private var isOpen: Bool { shown != nil }

  func body(content: Content) -> some View {
    content.accessibilityElement(children: .contain).accessibilityHidden(isOpen)
      .overlay {
        GeometryReader { space in
          let edges = space.safeAreaInsets, whole = space.size.height + edges.top + edges.bottom
          let half = whole - whole * CGFloat(Sizes.sheetHalfTop) / 100 - edges.bottom, full = space.size.height - Sizes.sheetFullTopBelowStatus
          ZStack(alignment: .bottom) {
            Color.clear
            if isOpen {
              // no role: the way out for a finger beside the sheet. A reader has the escape gesture, and does not see this.
              DeafWhenLeaving(leaving: leaving, content: look.colors.scrim.ignoresSafeArea().onTapGesture(perform: onClose))
                .accessibilityHidden(true)
                .transition(.opacity)
              DeafWhenLeaving(leaving: leaving, content: sheet).environment(\.sheetRoom, SheetRoom(half: half, full: full, isLow: whole < Sizes.lowPhone))
                .transition(look.reducedMotion ? .opacity : .move(edge: .bottom).combined(with: .offset(y: edges.bottom)))
            }
          }
          .animation(isOpen ? Motion.sheetUp.animation(look) : leaves.map { .linear(duration: $0) } ?? Motion.sheetDown.animation(look), value: isOpen)
        }
        // Until a sheet that leaves is gone, the page takes no finger either.
        .allowsHitTesting(isOpen || isThere)
      }
      .task(id: isOpen) {
        if !isOpen && isThere { try? await Task.sleep(for: .seconds(leaves ?? Motion.sheetDown.seconds(look))) }
        if !Task.isCancelled { isThere = isOpen }
      }
      .onChange(of: shown) { before, _ in
        leaving.now = !isOpen
        if before == nil { opener = reader.current() }
        let next = isOpen ? nil : opener
        // The tree for the reader follows with the next turn: what was behind the sheet is not there yet.
        Task { reader.move(next) }
      }
  }
}

/// Whether a sheet is leaving. Then a button on it does nothing, also not for a finger that was on it before: refusing new touches
/// alone would let that one through. A view that is being taken away is given nothing new any more, but it still sees what it watches.
@MainActor @Observable private final class Leaving { var now = false }

private struct DeafWhenLeaving<Content: View>: View {
  let leaving: Leaving
  let content: Content
  var body: some View { content.disabled(leaving.now) }
}

// MARK: What stands in a sheet

/// A row of a sheet: something to do, in a word or two, and what it means in a second line.
struct SheetAction {
  let title: String
  var detail: String?
  /// Written after the title and as quietly as the detail: a state, or a "›" where something else opens.
  var side: String?
  /// What is chosen now, before `side`. It is said too.
  var value: String?
  /// Why it leads elsewhere, as quiet as `side` and in its place, and said after the detail: "blocked · open Settings".
  var hint: String?
  var isDanger = false
  var isOff = false
  let action: () -> Void
}

struct SheetRow: View {
  @Environment(\.look) private var look
  let row: SheetAction

  var body: some View {
    Button(action: row.action) {
      HStack(spacing: Sizes.settingsRowGap) {
        VStack(alignment: .leading, spacing: Sizes.textGapSmall) {
          Text(verbatim: row.title).type(Type.row).foregroundStyle(row.isOff ? look.colors.textQuiet : row.isDanger ? Colors.danger : Colors.text)
          if let detail = row.detail { Text(verbatim: detail).type(Type.interface).foregroundStyle(look.colors.textQuiet) }
        }
        .multilineTextAlignment(.leading).frame(maxWidth: .infinity, alignment: .leading)
        if let value = row.value { Text(verbatim: value).type(Type.interface).foregroundStyle(look.colors.textQuiet) }
        if let side = row.hint ?? row.side { Text(verbatim: side).type(Type.interface).foregroundStyle(look.colors.textQuiet).accessibilityHidden(true) }
      }
      .padding(.horizontal, Sizes.sheetRowPadding).padding(.vertical, Sizes.dropdownPadding).frame(minHeight: Sizes.sheetAction)
    }
    .buttonStyle(RowStyle()).disabled(row.isOff)
    .isOneButton()
    .accessibilityLabel(Text(said: row.title)).accessibilityValue(Text(said: [row.value, row.detail, row.hint].compactMap(\.self).joined(separator: " · ")))
    .overlay(alignment: .top) { look.colors.hairline.frame(height: 1) }
  }
}

/// The sheet of a long press, and any other that is a list of things to do. What is dangerous stands last, and in red.
struct ActionSheet<Top: View, Below: View>: View {
  let title: String
  var titled = SheetTitle.spoken
  let actions: [SheetAction]
  let onClose: () -> Void
  /// Above the rows, such as the reactions of a message.
  @ViewBuilder let top: Top
  /// After the rows, where something is said and not offered.
  @ViewBuilder let below: Below

  var body: some View {
    BottomSheet(size: .small, title: title, titled: titled, mayGrow: true, actions: actions.count, onClose: onClose) {
      top
      ForEach(actions.indices, id: \.self) { SheetRow(row: actions[$0]) }
      below
    }
  }
}

extension ActionSheet where Below == EmptyView {
  init(title: String, titled: SheetTitle = .spoken, actions: [SheetAction], onClose: @escaping () -> Void, @ViewBuilder top: () -> Top) {
    self.init(title: title, titled: titled, actions: actions, onClose: onClose, top: top) { EmptyView() }
  }
}

extension ActionSheet where Top == EmptyView, Below == EmptyView {
  init(title: String, titled: SheetTitle = .spoken, actions: [SheetAction], onClose: @escaping () -> Void) {
    self.init(title: title, titled: titled, actions: actions, onClose: onClose) { EmptyView() }
  }
}

/// Asks before something that cannot be taken back. The main answer stands out, and the other below it does not: that is the way out,
/// or on purpose the dangerous one, which nobody takes in passing then.
struct Question: View {
  enum Answer { case main, other }

  @Environment(\.look) private var look
  let title: String
  let text: String
  let main: SheetAction
  /// Nil: "Cancel".
  var other: SheetAction?
  /// Why the last answer came to nothing. It stands over the buttons.
  var wrong: String?
  /// What was asked for is under way, and this answer says so: nothing takes it back, and nothing closes the sheet.
  var busy: Answer?
  /// There is nothing to decide, only to read.
  var hasOneAnswer = false
  let onCancel: () -> Void

  var body: some View {
    BottomSheet(size: .small, title: title, mayGrow: true, onClose: { if busy == nil { onCancel() } }) {
      VStack(spacing: Sizes.composerGap) {
        Text(ours: text).type(Type.interfaceLarge).foregroundStyle(look.colors.textQuiet).frame(maxWidth: .infinity, alignment: .leading).padding(.bottom, Sizes.sheetPaddingBottom)
        if let wrong { ProblemLine(text: wrong).padding(.bottom, Sizes.sheetPaddingHorizontal - Sizes.composerGap) }
        WideButton(title: main.title, kind: main.isDanger ? .danger : .main, busy: busy == .main, saysBusy: true, off: busy != nil, action: main.action)
        if !hasOneAnswer { TextButton(title: other?.title ?? Words.adminCancel(), quiet: true, isDanger: other?.isDanger == true, busy: busy == .other, off: busy != nil, action: other?.action ?? onCancel) }
      }
      .padding(.horizontal, Sizes.sheetRowPadding)
    }
  }
}

/// Says what a permission is for, before the system asks for it.
struct Explainer: View {
  @Environment(\.look) private var look
  let icon: Image
  let title: String
  let text: String
  let main: SheetAction
  let other: SheetAction
  let onClose: () -> Void

  var body: some View {
    BottomSheet(size: .small, title: title, titled: .spoken, mayGrow: true, onClose: onClose) {
      VStack(spacing: 0) {
        RoundMark(icon: icon, ink: look.colors.accentSign).padding(.bottom, Sizes.formTitleTop)
        Text(verbatim: title).type(Type.large).foregroundStyle(Colors.text).accessibilityHidden(true) // the sheet has said it
        Text(ours: text).type(Type.interfaceLarge).foregroundStyle(Colors.textStrong).padding(.top, Sizes.sheetTitleGap).padding(.bottom, Sizes.formTitleTop)
        WideButton(title: main.title, action: main.action)
        TextButton(title: other.title, quiet: true, action: other.action).padding(.top, Sizes.composerGap)
      }
      .multilineTextAlignment(.center).padding(.horizontal, Sizes.sheetPaddingHorizontal)
    }
  }
}

extension EnvironmentValues {
  /// Over a conversation the title of a sheet also says "Close" as an action, beside the escape gesture.
  @Entry var sheetOffersClose = false
}

private struct OffersClose: ViewModifier {
  let isOffered: Bool
  let close: () -> Void

  func body(content: Content) -> some View {
    if isOffered { content.accessibilityAction(named: Text(said: Words.shellLightboxClose()), close) } else { content }
  }
}
