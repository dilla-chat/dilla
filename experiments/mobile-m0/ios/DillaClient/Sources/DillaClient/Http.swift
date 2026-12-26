// area: the gateway and HTTP
import Foundation
#if canImport(FoundationNetworking)
  import FoundationNetworking
#endif

/// The routes that stay on HTTP (protocol/09 § Socket requests): what a device needs before it has a gateway connection,
/// and large bodies.
struct Http: Sendable {
  typealias Exchange = @Sendable (URLRequest, Limits) async throws -> (Data, Int)

  /// What a server may make the client hold and wait for.
  struct Limits {
    /// A sealed backup is the largest, 4 MiB and a little. `call` allows the other routes less.
    var answer = 5 << 20
    /// Of every status but a 2xx: a code, a text and a few numbers.
    var refusal = 16 << 10
    /// The whole request, as long as the desktop waits (dilla-client/src/http/mod.rs). A server that sends one byte now and then is never idle.
    var seconds: Double = 30
  }

  let server: URL
  /// Lets a computer's own server be reached without TLS, for a test. No other is, ever.
  var allowLoopback = false
  /// Nil: what the route needs.
  var limits: Limits?
  var exchange: Exchange = Http.live

  /// Where the gateway's socket is opened.
  func gateway() throws -> URL { try Address(server.absoluteString, allowLoopback: allowLoopback).gateway() }

  /// Sends one request. `body` is CBOR. A status outside `ok` is thrown as the server's code.
  @discardableResult
  func call(_ method: String, _ path: String, _ body: Data? = nil, token: String? = nil, ok: Set<Int> = [200, 201, 204])
    async throws -> (status: Int, body: Data)
  {
    let url = try Address(server.absoluteString, allowLoopback: allowLoopback).route(path)
    var request = URLRequest(url: url, timeoutInterval: 30)  // without a byte
    request.httpMethod = method
    request.httpBody = body
    if body != nil { request.setValue("application/cbor", forHTTPHeaderField: "Content-Type") }
    if let token { request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization") }
    let limits = limits ?? Http.limits(path)
    let (answer, status) = try await exchange(request, limits)
    guard ok.contains(status) else { throw Http.refusal(status, answer) }
    return (status, answer)
  }

  static func limits(_ path: String) -> Limits {
    // A sealed backup may take its time on a slow line.
    if path.hasPrefix("/v1/backups/") { return Limits(seconds: 120) }
    return Limits(answer: path.contains("/device-list") ? 1 << 20 : 64 << 10)
  }

  /// The server's refusal is [code, detail, retry_after_ms | null, …]. The detail is somebody's text and stays here.
  static func refusal(_ status: Int, _ body: Data) -> DillaError {
    let parts = try? Cbor(decoding: body).array(3)
    let code = (try? parts?[0].text()) ?? ""
    let known = code.wholeMatch(of: /E_[A-Z0-9_]{1,46}/) != nil
    var error = DillaError(.instance, known ? code : "E_HTTP_\(status)", status: status, retryAfterMs: try? parts?[2].uint())
    if let parts, parts.count > 3 { error.rule = try? parts[3].text() }
    return error
  }

  /// No cookie and no cache.
  static func quiet() -> URLSessionConfiguration {
    let configuration = URLSessionConfiguration.ephemeral
    configuration.httpCookieStorage = nil
    configuration.httpShouldSetCookies = false
    configuration.urlCache = nil
    configuration.urlCredentialStorage = nil
    return configuration
  }

  /// Holds no more of an answer than `limits` allow, and waits no longer.
  static let live: Exchange = { request, limits in
    let answer = Answer(limits)
    return try await withTaskCancellationHandler {
      try await withCheckedThrowingContinuation { answer.wait(for: request, $0) }
    } onCancel: {
      answer.end(.failure(CancellationError()))
    }
  }
}

/// One answer on its way. It ends once: whole, over a limit, too late, cancelled, or cut off.
///
/// Each has a session of its own: in a shared one on Linux, servers that never stop sending were cut off far later. The routes
/// that stay on HTTP are few, so a new connection for each is cheap.
final class Answer: NSObject, URLSessionDataDelegate, @unchecked Sendable {
  typealias Ending = Result<(Data, Int), any Error>

  private let limits: Http.Limits
  private let lock = NSLock()
  // Under the lock:
  private var done: CheckedContinuation<(Data, Int), any Error>?
  private var session: URLSession?
  private var ending: Ending?
  private var status = 0
  private var body = Data()

  init(_ limits: Http.Limits) { self.limits = limits }

  private var limit: Int { (200..<300).contains(status) ? limits.answer : limits.refusal }

  /// Whoever waits is let go by `end` alone, whatever Foundation does: on Linux making, starting and cancelling a request can
  /// each wait until some other server has stopped sending, so all three happen on a thread nobody needs.
  func wait(for request: URLRequest, _ done: CheckedContinuation<(Data, Int), any Error>) {
    let ended = lock.withLock {
      if ending == nil { self.done = done }
      return ending
    }
    if let ended { return done.resume(with: ended) }
    // Foundation on Linux has `timeoutIntervalForResource`, and does nothing with it.
    DispatchQueue.global().asyncAfter(deadline: .now() + limits.seconds) { [weak self] in
      self?.end(.failure(DillaError(.timeout)))
    }
    DispatchQueue.global().async { self.start(request) }
  }

  private func start(_ request: URLRequest) {
    let session = URLSession(configuration: Http.quiet(), delegate: self, delegateQueue: nil)
    // Before `end` can see the session: making a task of an invalidated one ends the program.
    let task = session.dataTask(with: request)
    let wanted = lock.withLock {
      if ending == nil { self.session = session }
      return ending == nil
    }
    if wanted { task.resume() } else { session.invalidateAndCancel() }
  }

  func end(_ ending: Ending) {
    let (done, session) = lock.withLock {
      guard self.ending == nil else { return (nil, nil) as (CheckedContinuation<(Data, Int), any Error>?, URLSession?) }
      self.ending = ending
      body = Data()
      defer { (self.done, self.session) = (nil, nil) }
      return (self.done, self.session)
    }
    done?.resume(with: ending)
    if let session { DispatchQueue.global().async { session.invalidateAndCancel() } }
  }

  func urlSession(
    _ session: URLSession, dataTask: URLSessionDataTask, didReceive response: URLResponse,
    completionHandler: @escaping @Sendable (URLSession.ResponseDisposition) -> Void
  ) {
    let limit = lock.withLock {
      status = (response as? HTTPURLResponse)?.statusCode ?? 0
      return self.limit
    }
    // Never `.cancel`: Foundation on Linux takes no notice of it.
    completionHandler(.allow)
    if redirects(response) { return end(.failure(DillaError(.redirect))) }
    if response.expectedContentLength > Int64(limit) { end(.failure(DillaError(.tooLarge))) }
  }

  func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive data: Data) {
    let fits = lock.withLock {
      guard ending == nil else { return true }  // Let go.
      guard body.count + data.count <= limit else { return false }
      body.append(data)
      return true
    }
    if !fits { end(.failure(DillaError(.tooLarge))) }
  }

  func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: (any Error)?) {
    if let error {
      // Its text names the address.
      end(.failure(DillaError((error as? URLError)?.code == .timedOut ? .timeout : .network)))
    } else if redirects(task.response) {
      // On Linux one without a `Location` is not shown before it has ended.
      end(.failure(DillaError(.redirect)))
    } else {
      end(.success(lock.withLock { (body, status) }))
    }
  }

  private func redirects(_ response: URLResponse?) -> Bool {
    (300..<400).contains((response as? HTTPURLResponse)?.statusCode ?? 0)
  }

  /// No redirect: one would carry a password or a token to where it points. No route of the client's answers with one, so its
  /// body is of no interest either. Foundation on Linux asks only when it has that body (results/b.md).
  func urlSession(
    _ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse,
    newRequest request: URLRequest, completionHandler: @escaping @Sendable (URLRequest?) -> Void
  ) {
    #if canImport(FoundationNetworking)
      // There an answer for a request that was given up ends the program. Under the lock it comes before any giving up.
      lock.withLock { if ending == nil { completionHandler(nil) } }
    #else
      completionHandler(nil)
    #endif
    end(.failure(DillaError(.redirect)))
  }
}
