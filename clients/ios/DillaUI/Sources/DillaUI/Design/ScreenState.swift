import ScreenModels
import SwiftUI

/// A state that has a screen. Each family says so beside its screens, and whoever holds a model of that state can show it.
public protocol ScreenState: Equatable, Sendable {
  associatedtype Action: Equatable & Sendable
  associatedtype Screen: View
  @MainActor @ViewBuilder static func screen(_ model: any ScreenModel<Self, Action>) -> Screen
}
