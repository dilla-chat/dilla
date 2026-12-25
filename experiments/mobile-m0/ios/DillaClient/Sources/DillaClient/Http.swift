// area: the gateway and HTTP
import Foundation
#if canImport(FoundationNetworking)
  import FoundationNetworking
#endif

/// The routes that stay on HTTP (protocol/09 § Socket requests): what a device needs before it has a gateway connection,
/// and large bodies.
struct Http: Sendable {
  typealias Exchange = @Sendable (URLRequest) async throws -> (Data, Int)

  /// The most an answer may hold: no route here answers more than a sealed backup, 4 MiB and a little.
  static let ceiling = 8 << 20

  let server: URL
  var exchange: Exchange = Http.live

  /// Sends one request. `body` is CBOR. A status outside `ok` is thrown as the server's code.
  @discardableResult
  func call(_ method: String, _ path: String, _ body: Data? = nil, token: String? = nil, ok: Set<Int> = [200, 201, 204])
    async throws -> (status: Int, body: Data)
  {
    guard let url = URL(string: path, relativeTo: server) else { throw DillaError(code: "E_ADDRESS") }
    // A sealed backup may take its time on a slow line.
    var request = URLRequest(url: url, timeoutInterval: path.hasPrefix("/v1/backups/") ? 120 : 30)
    request.httpMethod = method
    request.httpBody = body
    if body != nil { request.setValue("application/cbor", forHTTPHeaderField: "Content-Type") }
    if let token { request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization") }
    let (answer, status) = try await exchange(request)
    guard ok.contains(status) else { throw Http.refusal(status, answer) }
    guard answer.count <= Http.ceiling else { throw DillaError(code: "E_TOO_LARGE") }
    return (status, answer)
  }

  /// The server's refusal is [code, detail, retry_after_ms | null, …]. The detail is somebody's text and stays here.
  static func refusal(_ status: Int, _ body: Data) -> DillaError {
    let parts = try? Cbor(decoding: body).array(3)
    let code = (try? parts?[0].text()) ?? ""
    let known = code.wholeMatch(of: /E_[A-Z0-9_]{1,46}/) != nil
    return DillaError(code: known ? code : "E_HTTP_\(status)", status: status, retryAfterMs: try? parts?[2].uint())
  }

  static let live: Exchange = { request in
    do {
      let (body, response) = try await session.data(for: request)
      guard let response = response as? HTTPURLResponse else { throw DillaError(code: "E_NETWORK") }
      return (body, response.statusCode)
    } catch let error as URLError where error.code == .cancelled {
      throw CancellationError()
    } catch {
      // Its text names the address.
      throw DillaError(code: "E_NETWORK")
    }
  }

  /// No cookie, no cache, and no redirect: one would carry a password or a token to where it points.
  private static let session: URLSession = {
    let configuration = URLSessionConfiguration.ephemeral
    configuration.httpCookieStorage = nil
    configuration.httpShouldSetCookies = false
    configuration.urlCache = nil
    configuration.urlCredentialStorage = nil
    return URLSession(configuration: configuration, delegate: NoRedirects(), delegateQueue: nil)
  }()

  private final class NoRedirects: NSObject, URLSessionTaskDelegate, Sendable {
    func urlSession(
      _ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse,
      newRequest request: URLRequest, completionHandler: @escaping @Sendable (URLRequest?) -> Void
    ) {
      completionHandler(nil)
    }
  }
}
