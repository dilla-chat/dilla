import Foundation

/// The engine's calls block, so they are made one at a time on a queue of their own, never on the main thread.
public final class Calls: Sendable {
  private let queue = DispatchQueue(label: "chat.dilla.engine.calls")

  public init() {}

  public func run<Value: Sendable>(_ call: @escaping @Sendable () throws -> Value) async throws -> Value {
    try await withCheckedThrowingContinuation { answer in
      queue.async { answer.resume(with: Result { try call() }) }
    }
  }
}

/// Asks a client on a thread of its own whether its state has changed, and tells the main thread. It asks again at once, so a change is
/// seen within the engine's own time; `stop` ends it within one wait, and it never asks a client after that.
public final class Changes: @unchecked Sendable {
  private let client: any PhoneClient
  private let wait: UInt64
  private let lock = NSLock()
  private var running = false

  public init(_ client: any PhoneClient, waitMs: UInt64 = 500) { (self.client, self.wait) = (client, waitMs) }

  public func start(_ changed: @escaping @MainActor @Sendable () -> Void) {
    guard lock.withLock({ if running { return false }; running = true; return true }) else { return }
    let thread = Thread { [self] in
      // A wait without a change asks again; a stopped client answers E_STOPPED, and the loop ends there.
      while isRunning {
        do {
          if try client.nextChange(waitMs: wait) != nil, isRunning { Task { @MainActor in changed() } }
        } catch { break }
      }
    }
    thread.name = "chat.dilla.engine.changes"
    thread.start()
  }

  public func stop() { lock.withLock { running = false } }

  private var isRunning: Bool { lock.withLock { running } }
}
