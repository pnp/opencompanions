import Foundation

struct GraphFailure: Error {
  let fields: [String: Any]
}

final class GraphRead: NSObject, URLSessionDataDelegate, @unchecked Sendable {
  private let path: String
  private let token: String
  private let completion: (Result<Data, GraphFailure>) -> Void
  private var session: URLSession?
  private var data = Data()
  private var status = 0
  private var limitExceeded = false
  private var redirectRefused = false
  private let maximumBytes = 65_536

  init(path: String, token: String, completion: @escaping (Result<Data, GraphFailure>) -> Void) {
    self.path = path
    self.token = token
    self.completion = completion
  }

  func start() {
    guard let url = URL(string: "https://graph.microsoft.com\(path)") else {
      completion(.failure(GraphFailure(fields: ["error": "invalid_url"])))
      return
    }
    let configuration = URLSessionConfiguration.ephemeral
    configuration.timeoutIntervalForRequest = 15
    configuration.timeoutIntervalForResource = 20
    configuration.httpCookieStorage = nil
    configuration.urlCache = nil
    // All delegate state and completion handling stay on the main queue.
    let session = URLSession(configuration: configuration, delegate: self, delegateQueue: .main)
    self.session = session
    var request = URLRequest(url: url)
    request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
    request.setValue("application/json", forHTTPHeaderField: "Accept")
    session.dataTask(with: request).resume()
  }

  func cancel() {
    session?.invalidateAndCancel()
    session = nil
  }

  func urlSession(
    _ session: URLSession, task: URLSessionTask,
    willPerformHTTPRedirection response: HTTPURLResponse,
    newRequest request: URLRequest, completionHandler: @escaping (URLRequest?) -> Void
  ) {
    redirectRefused = true
    completionHandler(nil)
  }

  func urlSession(
    _ session: URLSession, dataTask: URLSessionDataTask, didReceive response: URLResponse,
    completionHandler: @escaping (URLSession.ResponseDisposition) -> Void
  ) {
    status = (response as? HTTPURLResponse)?.statusCode ?? 0
    limitExceeded = response.expectedContentLength > maximumBytes
    completionHandler(limitExceeded ? .cancel : .allow)
  }

  func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive bytes: Data) {
    guard bytes.count <= maximumBytes - data.count else {
      limitExceeded = true
      dataTask.cancel()
      return
    }
    data.append(bytes)
  }

  func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) {
    session.finishTasksAndInvalidate()
    self.session = nil
    if redirectRefused || limitExceeded {
      completion(
        .failure(
          GraphFailure(fields: [
            "error": redirectRefused ? "redirect_refused" : "response_too_large"
          ])))
    } else if let error {
      completion(.failure(GraphFailure(fields: sanitizedError(error))))
    } else if status != 200 {
      var fields: [String: Any] = ["http_status": status]
      if let text = String(data: data, encoding: .utf8) {
        let codes = aadstsCodes(text)
        if !codes.isEmpty { fields["aadsts"] = Array(Set(codes)).sorted() }
      }
      completion(.failure(GraphFailure(fields: fields)))
    } else {
      completion(.success(data))
    }
  }
}
