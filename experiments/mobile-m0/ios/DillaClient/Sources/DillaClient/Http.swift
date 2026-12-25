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
    /// No route here answers more than a sealed backup, 4 MiB and a little.
    var answer = 5 << 20
    /// Of every status but a 2xx: a code, a text and a few numbers.
    var refusal = 16 << 10
    /// The whole request. A server that sends one byte now and then is never idle.
    var seconds: Double = 60
  }

  let server: URL
  /// Lets a computer's own server be reached without TLS, for a test. No other is, ever.
  var allowLoopback = false
  /// Nil: what the route needs.
  var limits: Limits?
  var exchange: Exchange = Http.live

  /// The server's address, under the desktop's rule (dilla-client/src/instances.rs, `canonical_instance`): TLS, or
  /// loopback where it is allowed, and nothing in it but the place and the path an instance may live under.
  private func address() throws -> URLComponents {
    guard let parts = URLComponents(url: server, resolvingAgainstBaseURL: true), let host = parts.host?.lowercased(),
      !host.isEmpty, !host.hasSuffix("."), parts.user == nil, parts.password == nil, parts.query == nil, parts.fragment == nil
    else { throw DillaError(.address) }
    let scheme = parts.scheme?.lowercased()
    let local = allowLoopback && ["127.0.0.1", "[::1]", "::1", "localhost"].contains(host)
    guard scheme == "https" || local && scheme == "http" else { throw DillaError(.insecure) }
    return parts
  }

  /// Where the gateway's socket is opened: with TLS exactly when the server is asked with TLS, and at the root whatever the
  /// instance's path, as the desktop does (gateway/mod.rs, `gateway_url`).
  func gateway() throws -> URL {
    var parts = try address()
    parts.scheme = parts.scheme?.lowercased() == "https" ? "wss" : "ws"
    parts.path = "/gateway"
    guard let url = parts.url else { throw DillaError(.address) }
    return url
  }

  /// Sends one request. `body` is CBOR. A status outside `ok` is thrown as the server's code.
  @discardableResult
  func call(_ method: String, _ path: String, _ body: Data? = nil, token: String? = nil, ok: Set<Int> = [200, 201, 204])
    async throws -> (status: Int, body: Data)
  {
    var parts = try address()
    while parts.percentEncodedPath.hasSuffix("/") { parts.percentEncodedPath.removeLast() }
    parts.percentEncodedPath += path
    guard let url = parts.url else { throw DillaError(.address) }
    var request = URLRequest(url: url, timeoutInterval: 30)  // without a byte
    request.httpMethod = method
    request.httpBody = body
    if body != nil { request.setValue("application/cbor", forHTTPHeaderField: "Content-Type") }
    if let token { request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization") }
    // A sealed backup may take its time on a slow line.
    let limits = limits ?? Limits(seconds: path.hasPrefix("/v1/backups/") ? 300 : 60)
    let (answer, status) = try await exchange(request, limits)
    guard ok.contains(status) else { throw Http.refusal(status, answer) }
    return (status, answer)
  }

  /// The server's refusal is [code, detail, retry_after_ms | null, …]. The detail is somebody's text and stays here.
  static func refusal(_ status: Int, _ body: Data) -> DillaError {
    let parts = try? Cbor(decoding: body).array(3)
    let code = (try? parts?[0].text()) ?? ""
    let known = code.wholeMatch(of: /E_[A-Z0-9_]{1,46}/) != nil
    return DillaError(.instance, known ? code : "E_HTTP_\(status)", status: status, retryAfterMs: try? parts?[2].uint())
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
    // No cookie and no cache.
    let configuration = URLSessionConfiguration.ephemeral
    configuration.httpCookieStorage = nil
    configuration.httpShouldSetCookies = false
    configuration.urlCache = nil
    configuration.urlCredentialStorage = nil
    let session = URLSession(configuration: configuration, delegate: self, delegateQueue: nil)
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
