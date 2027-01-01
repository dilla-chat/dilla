import os

/// What the app may say in a log: a code, never a name, an id, a route, who speaks or is muted, or an error's text (phone voice
/// plan, section 6). check-phone-sources.mjs holds every other file to no log at all, and this one to a code alone.
enum DiagCode: String {
    case voiceJoinFailed
    case voiceLeaveFailed
    case audioSessionInterrupted
    case audioRouteChanged
}

/// The app's one log, in a debug build only, never in a release. Used nowhere yet.
enum Diag {
    /// Notes `code`.
    static func note(_ code: DiagCode) {
        #if DEBUG
        Logger(subsystem: "chat.dilla", category: "diag").debug("\(code.rawValue, privacy: .public)")
        #endif
    }
}
