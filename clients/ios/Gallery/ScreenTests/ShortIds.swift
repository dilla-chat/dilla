import ScreenModels

/// In a test a text is enough for something of the first instance.
extension RemoteId: @retroactive ExpressibleByStringLiteral {
  public init(stringLiteral id: String) { self.init(Host.of("chat.midgard.example")!, id) }
}
