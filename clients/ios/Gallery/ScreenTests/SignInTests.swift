import DillaUI
import ScreenFixtures
import ScreenModels
import SwiftUI
import Testing
import UIKit

@testable import Gallery

private let largest = 3.1

@MainActor @Suite(.serialized) struct SignInTests {
  @Test func everyIdOfTheFamilyOpens() async throws {
    for entry in Catalogue.of(.signin) {
      let hosted = try await Hosted.open(entry.id)
      #expect(!hosted.stops.isEmpty, "\(entry.id)")
    }
  }

  // MARK: Forms

  /// The smallest phone, the largest text and a keyboard: the main button can still be brought into view, and the field in use is seen.
  @Test(arguments: [("SignIn", "Continue"), ("SignInCode", "Verify"), ("AddDevice", "Add device")])
  func theMainButtonIsReachableAtTheWorst(id: String, button: String) async throws {
    let hosted = try await Hosted.open(id, text: largest, size: CGSize(width: 360, height: 640), keyboard: 236)
    let field = try #require(hosted.views(UITextField.self).last)
    field.becomeFirstResponder()
    await hosted.settle()
    let shown = field.convert(field.bounds, to: nil)
    #expect(hosted.free.contains(shown), "the field in use: \(shown) of \(hosted.free)")

    try await hosted.scroll(to: hosted.stop(button).frame)
    let frame = try hosted.stop(button).frame
    #expect(hosted.free.insetBy(dx: 0, dy: -0.5).contains(frame), "\(button): \(frame) of \(hosted.free)")
    #expect(frame.height >= Sizes.touchTarget)
  }

  @Test func whatWasTypedSurvivesEveryStateOfTheScreen() async throws {
    let model = Played(AddDeviceState(instance: Cast.midgard.host, handle: "ada")) { (state: AddDeviceState, action: AddDeviceAction) in
      var next = state
      if case .edit(let key) = action { next.key = key }
      return next
    }
    let hosted = await Hosted(AddDeviceState.screen(model))
    let field = try #require(hosted.views(UITextField.self).first)
    field.becomeFirstResponder()
    field.insertText("0123456789abcdefghjkmnpqrs")
    let half = "0123456789ABCDEFGHJKMNPQRS"
    #expect(model.state.key == half, "small letters become the key's")
    // In the middle: a field that is written anew would leave the cursor at its end.
    field.selectedTextRange = try field.textRange(from: #require(field.position(from: field.beginningOfDocument, offset: 5)), to: #require(field.position(from: field.beginningOfDocument, offset: 5)))
    field.insertText("z")
    let typed = "01234Z56789ABCDEFGHJKMNPQRS"
    func check(_ after: String) throws {
      let now = try #require(hosted.views(UITextField.self).first, "after \(after)")
      let cursor = try now.offset(from: now.beginningOfDocument, to: #require(now.selectedTextRange).start)
      #expect(now === field && now.text == typed && cursor == 6, "after \(after): \(now.text ?? "") at \(cursor)")
    }
    await hosted.settle()
    try check("typing")
    // Each with a text that only it shows, so that the state is known to be on the screen.
    let problems: [(KeyProblem?, String)] = [
      (.wrongKey(wrongGroups: [4]), "Look at group 4."), (.wrongKey(wrongGroups: []), Words.signinErrorWrongKey()), (.damagedData, Words.s46B1TheRecoveryDataStoredFor()),
      (.tooShort, Words.signinErrorKeyLength()), (.backupCodeTyped, Words.signInKeyIsBackupCode()), (.tooManyDevices, Words.signinErrorDeviceCap(instance: Cast.midgard.host)), (nil, Words.b1ItIsThe52Characters()),
    ]
    for (problem, words) in problems {
      model.state.problem = problem
      await hosted.settle()
      #expect(hosted.spoken.contains(words), "\(String(describing: problem)) is not shown")
      try check("\(String(describing: problem))")
    }
    model.state.adding = true
    await hosted.settle()
    #expect(hosted.spoken.contains(Words.signinKeyWorking()))
    model.state.adding = false
    await hosted.settle()
    try check("adding")
    hosted.window.frame.size = CGSize(width: 844, height: 390)
    await hosted.settle()
    try check("a turn of the phone")
    hosted.window.isHidden = true
    await hosted.settle()
    hosted.window.isHidden = false
    await hosted.settle()
    try check("a stop")
    // A screen that the system took down comes back with the text, out of the state.
    let again = await Hosted(AddDeviceState.screen(model))
    #expect(again.views(UITextField.self).first?.text == typed)
  }

  @Test func theCodeFieldTakesAPastedCode() async throws {
    let model = Played(CodeState(instance: Cast.midgard.host, handle: "ada")) { (state: CodeState, action: CodeAction) in
      var next = state
      if case .edit(let digits) = action { next.digits = digits }
      return next
    }
    let hosted = await Hosted(CodeState.screen(model))
    let field = try #require(hosted.views(UITextField.self).first)
    #expect(field.textContentType == .oneTimeCode)
    field.becomeFirstResponder()
    field.insertText("123 456")
    await hosted.settle()
    #expect(model.sent == [.edit("123456")])
    #expect(field.text == "123456")
  }

  /// What a field says when it is empty: its label, not only what stands in it as an example.
  @Test func everyFieldHasItsLabel() async throws {
    let start = await Hosted(StartState.screen(Played<StartState, StartAction>(StartState())))
    #expect(start.views(UITextField.self).map(\.accessibilityLabel) == ["Invite link", "Instance address"])
    let signIn = await Hosted(SignInState.screen(Played<SignInState, SignInAction>(SignInState(instance: Cast.midgard.host))))
    #expect(signIn.views(UITextField.self).map(\.accessibilityLabel) == ["Username", "Password"])
    #expect(signIn.views(UITextField.self).last?.isSecureTextEntry == true)
  }

  @Test(arguments: [SignInProblem.wrongPassword, .tooManyTries(seconds: 42), .passkeyClosed, .passkeyUnknown, .noSecondFactor, .noRecoveryData, .connectionDropped])
  func everyProblemIsSaidInWords(problem: SignInProblem) async throws {
    let host = Cast.midgard.host
    let words = switch problem {
    case .wrongPassword: Words.signinErrorLoginFailed()
    case .tooManyTries(let seconds): Words.signinErrorTooMany(seconds: seconds)
    case .passkeyClosed: Words.a2YouClosedTheSignIn()
    case .passkeyUnknown: Words.factorSigninPasskeyUnknown(instance: host)
    case .noSecondFactor: Words.factorChooseRequired(instance: host)
    case .noRecoveryData: Words.signinErrorNoBackup(instance: host)
    case .connectionDropped: Words.signinErrorNetwork()
    }
    let hosted = await Hosted(SignInState.screen(Played<SignInState, SignInAction>(SignInState(instance: host, name: "ada", problem: problem))))
    #expect(hosted.spoken.contains(words), "\(hosted.spoken)")
  }

  // MARK: The recovery key

  private func key(_ key: String = Cast.Secrets.recoveryKey, _ problem: KeyProblem? = nil) async -> Hosted {
    await Hosted(AddDeviceState.screen(Played<AddDeviceState, AddDeviceAction>(AddDeviceState(instance: Cast.midgard.host, handle: "ada", key: key, problem: problem))))
  }

  /// Capitals would be spelled out, so what is drawn in them is spoken as it is written.
  @Test func capitalsAreOnlyDrawn() async throws {
    #expect(try await Hosted.open("AddDevice").spoken.contains(Words.a2Step1SignInStepNOf(n: 3)))
    #expect(try await Hosted.open("Start").spoken.contains(Words.a1StartYourInstances()))
  }

  @Test func theKeyIsReadGroupByGroup() async throws {
    let groups = AddDeviceState(instance: "", handle: "", key: Cast.Secrets.recoveryKey).groups
    let spoken = await key().spoken
    let first = try #require(spoken.firstIndex(of: groups[0]))
    #expect(Array(spoken[first..<min(first + 13, spoken.count)]) == groups)
    #expect(groups.allSatisfy { $0.count == 4 })
  }

  @Test func aWrongGroupIsMarkedInWordsToo() async throws {
    let one = await key(Cast.Secrets.recoveryKey, .wrongKey(wrongGroups: [4])).spoken
    #expect(one.contains(Words.signinErrorWrongKey()) && one.contains("Look at group 4."), "\(one)")
    let some = await key(Cast.Secrets.recoveryKey, .wrongKey(wrongGroups: [4, 7])).spoken
    #expect(some.contains("Look at groups 4 and 7."), "\(some)")
    let none = await key(Cast.Secrets.recoveryKey, .wrongKey(wrongGroups: [])).spoken
    #expect(none.contains(Words.signinErrorWrongKey()) && !none.contains { $0.hasPrefix("Look at") }, "\(none)")
  }

  @Test func theButtonWaitsForTheWholeKey() async throws {
    func isOff(_ hosted: Hosted) throws -> Bool { try hosted.stop("Add device").traits.contains(.notEnabled) }
    #expect(try isOff(await key(String(Cast.Secrets.recoveryKey.dropLast()))))
    #expect(try !isOff(await key()))
    #expect(try isOff(await key(Cast.Secrets.recoveryKey, .tooManyDevices)))
  }

  // MARK: Home

  private func head(mentions: Int) async -> Hosted {
    let state = HomeState(server: ServerHead(name: Cast.midgard.name, online: 4, inVoice: 3, mentionsElsewhere: mentions), rows: .ready([]))
    return await Hosted(HomeState.screen(Played<HomeState, HomeAction>(state)))
  }

  @Test func oneMentionIsNotOneMentions() async throws {
    #expect(await head(mentions: 1).spoken.contains("Midgard Crew. Switch server. 1 mention in other servers"))
    #expect(await head(mentions: 2).spoken.contains("Midgard Crew. Switch server. 2 mentions in other servers"))
    #expect(await head(mentions: 0).spoken.contains("Midgard Crew. Switch server"))
  }

  @Test func aLongChannelNameWrapsAtTheLargestTextAndIsSpokenWhole() async throws {
    let long = Cast.Channels.longName
    func row(_ mark: Mark, _ text: Double) async throws -> CGFloat {
      let state = HomeState(server: nil, rows: .ready([.channel(ChannelRow(id: "long", name: long, mark: mark))]))
      let hosted = await Hosted(HomeState.screen(Played<HomeState, HomeAction>(state)), text: text)
      return try hosted.stop("\(long), channel").frame.height
    }
    let name = DillaUI.`Type`.row.at(largest).line, mark = DillaUI.`Type`.extraSmall.at(largest).line
    let alone = try await row(.none, largest), marked = try await row(.new(3), largest)
    #expect(alone >= 2 * name, "it goes on in the next line: \(alone)")
    #expect(marked >= alone + mark, "the mark is under the name: \(marked) after \(alone)")
    #expect(try await row(.new(3), 1) == Sizes.channelRow, "at the normal size it is one line, with the mark beside it")
  }

  /// Without a connection nobody can be said to speak now; how many there were is still shown.
  @Test func offlineNobodyIsSaidToSpeak() async throws {
    let offline = try await Hosted.open("C-1.2").stop("Lounge, voice channel, 3 in voice")
    #expect(offline.value.isEmpty && (offline.element.accessibilityHint ?? "").isEmpty)
    let live = try await Hosted.open("Main").stop("Lounge, voice channel, 3 in voice")
    #expect(live.value == "Mira, Sam, Björn" && live.element.accessibilityHint?.contains("Mira speaking") == true, "\(live.element.accessibilityHint ?? "")")
  }

  @Test func theTabsStopGrowing() async throws {
    #expect(DillaUI.`Type`.tabLabel.at(largest).size == 15)
    // The bar follows its label and nothing else, so it is as high at every text above the label's largest.
    var heights: [CGFloat] = []
    for text in [2.0, largest] { heights.append(try await Hosted.open("Tabs:active=home", text: text).stop("Home").frame.height) }
    #expect(heights[0] == heights[1])
  }

  @Test func theTabInUseIsSaid() async throws {
    let hosted = try await Hosted.open("Tabs:active=activity")
    #expect(try hosted.stop("Activity").traits.contains(.selected))
    #expect(try !hosted.stop("Home").traits.contains(.selected))
  }
}
