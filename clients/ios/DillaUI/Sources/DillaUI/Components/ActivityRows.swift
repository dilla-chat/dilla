import ScreenModels
import SwiftUI

/// What somebody did, as one stop that leads there. What is new has a dot and a word. After a missed call stands a button of its own.
struct ActivityEntryRow: View {
  @Environment(\.look) private var look
  let entry: ActivityEntry
  let isNew: Bool
  let open: () -> Void
  let callBack: () -> Void

  var body: some View {
    let isCall = entry.what == .missedCall
    let layout = look.isLarge ? AnyLayout(VStackLayout(alignment: .leading, spacing: 0)) : AnyLayout(HStackLayout(spacing: 0))
    layout {
      Button(action: open) { ActivityFrame(isNew: isNew) { firstLine; what } }
        .buttonStyle(RowStyle()).isOneButton().accessibilityLabel(Text(said: spoken))
      if isCall {
        SmallButton(title: Words.androidCallBack(), action: callBack).fixedSize(horizontal: !look.isLarge, vertical: true)
          .padding(.trailing, Sizes.marginRow)
          .padding(.leading, look.isLarge ? Sizes.marginRow + Sizes.activityDot + Sizes.memberRowGap : 0).padding(.bottom, look.isLarge ? Sizes.activityRowPaddingVertical : 0)
      }
    }
    .overlay(alignment: .bottom) { look.colors.hairline.frame(height: 1) }
  }

  private var name: String { entry.person?.name ?? Words.mentionUnknownUser() }
  /// Drawn, and as a reader says it: without the "#".
  private var place: (drawn: String, said: String) {
    switch entry.place {
    case .channel(let name, let server): ("#\(name.isolated) · \(server.isolated)", "\(name.isolated) · \(server.isolated)")
    case .group(let name): (name.isolated, name.isolated)
    case .direct: (Words.activityDm(), Words.activityDm())
    }
  }
  /// How the person was written to, where the row is about that.
  private var lead: String? {
    guard case .mentioned(_, let how) = entry.what else { return nil }
    return switch how {
    case .byName: Words.g4ActivityMentionedYou()
    case .reply: Words.g4RepliedToYou()
    case .everyone: Words.g4MentionedEveryone()
    case .unknown: Words.g4WroteToYou()
    }
  }
  private var text: String {
    switch entry.what {
    case .mentioned(let excerpt, _), .wrote(let excerpt): excerpt.written(by: nil)
    case .missedCall: Words.g4ActivityMissedCall()
    case .deleted: Words.searchUnavailable()
    }
  }
  private var spoken: String {
    ([isNew ? Words.activityUnread() : nil, name.isolated, place.said, [lead, text].compactMap(\.self).joined(separator: " "), entry.time] as [String?]).compactMap(\.self).joined(separator: " · ")
  }

  @ViewBuilder private var firstLine: some View {
    let who = Text(verbatim: name).type(isNew ? Type.body.bold : Type.body.semibold).foregroundStyle(isNew ? Colors.text : Colors.textStrong)
    let place = Text(verbatim: place.drawn).type(Type.extraSmall).foregroundStyle(look.colors.textQuiet)
    let time = Text(verbatim: entry.time).type(Type.extraSmall).foregroundStyle(look.colors.textQuiet)
    if look.isLarge {
      who.lineLimit(2).mayShorten()
      place
      time
    } else {
      NameLine(gap: Sizes.fieldGap) {
        who.lineLimit(1).mayShorten()
        place.lineLimit(1).mayShorten()
        time.lineLimit(1)
      }
    }
  }

  private var what: some View {
    let ink = !isNew || entry.what == .deleted ? look.colors.textQuiet : entry.what == .missedCall ? Colors.danger : look.colors.textBody
    var whole = AttributedString()
    if let lead {
      var first = AttributedString("\(lead) ")
      if isNew { (first.foregroundColor, first.inlinePresentationIntent) = (Colors.warn, .stronglyEmphasized) }
      whole += first
    }
    whole += AttributedString(text)
    return Text(whole).type(Type.interfaceLarge).foregroundStyle(ink)
  }
}

/// A channel that is gone. The row leads nowhere, and a swipe to the left takes it away. A reader has that as an action.
struct ActivityGoneRow: View {
  @Environment(\.look) private var look
  let channel: String?
  let isNew: Bool
  let dismiss: () -> Void

  var body: some View {
    let text = channel.map { Words.cYouCanNoLongerSee(channel: $0.isolated) } ?? Words.g4NoLongerSeeThatChannel()
    ActivityFrame(isNew: isNew) { Text(verbatim: text).type(Type.interfaceLarge).foregroundStyle(look.colors.textQuiet) }
      .frame(minHeight: Sizes.touchTarget).contentShape(Rectangle()) // a finger swipes beside the letters too
      .overlay(alignment: .bottom) { look.colors.hairline.frame(height: 1) }
      .accessibilityElement(children: .ignore)
      .accessibilityLabel(Text(said: [isNew ? Words.activityUnread() : nil, text].compactMap(\.self).joined(separator: " · ")))
      .offers([ReaderAction(Words.shellBannerDismiss(), dismiss)])
      .swipe(Swipe(toTheRight: false), title: Words.shellBannerDismiss(), action: dismiss)
  }
}

/// The dot stands beside the first line, and what has none begins where the others do.
private struct ActivityFrame<Content: View>: View {
  let isNew: Bool
  @ViewBuilder let content: Content

  var body: some View {
    HStack(alignment: .top, spacing: Sizes.memberRowGap) {
      Circle().fill(isNew ? Colors.accent : .clear).frame(width: Sizes.activityDot, height: Sizes.activityDot).padding(.top, Sizes.activityDotTop)
      VStack(alignment: .leading, spacing: Sizes.rowPreviewGap) { content }.multilineTextAlignment(.leading).frame(maxWidth: .infinity, alignment: .leading)
    }
    .padding(.horizontal, Sizes.marginRow).padding(.vertical, Sizes.activityRowPaddingVertical).frame(minHeight: Sizes.touchTarget)
  }
}

/// A name, a place and a time on one line. The name has its own width, but never so much that nothing is left for the place; the place
/// has the rest; the time stands at the edge.
struct NameLine: Layout {
  /// The part of the line that a name takes at most.
  static let most = 0.6
  let gap: CGFloat

  func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
    let width = proposal.width ?? subviews.map { $0.sizeThatFits(.unspecified).width }.reduce(gap * 2, +)
    let above = subviews.map { $0.dimensions(in: .unspecified)[.firstTextBaseline] }.max() ?? 0
    let below = subviews.map { let size = $0.dimensions(in: .unspecified); return size.height - size[.firstTextBaseline] }.max() ?? 0
    return CGSize(width: width, height: above + below)
  }

  func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
    guard subviews.count == 3 else { return }
    let time = subviews[2].sizeThatFits(.unspecified).width
    let name = min(subviews[0].sizeThatFits(.unspecified).width, bounds.width * Self.most)
    let place = max(bounds.width - name - time - gap * 2, 0)
    let baseline = subviews.map { $0.dimensions(in: .unspecified)[.firstTextBaseline] }.max() ?? 0
    var x = bounds.minX
    for (view, width) in zip(subviews, [name, place, time]) {
      let proposed = ProposedViewSize(width: width, height: nil)
      view.place(at: CGPoint(x: x, y: bounds.minY + baseline - view.dimensions(in: proposed)[.firstTextBaseline]), proposal: proposed)
      x += width + gap
    }
  }
}
