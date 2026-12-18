import Foundation

struct WorkerFailure: Decodable, Equatable, Sendable {
  enum Stage: String, Decodable, Sendable {
    case broker = "native_broker"
    case brokerDeadline = "native_callback_deadline"
    case expired = "credential_expired"
    case graph = "graph_http"
    case transport = "http_transport"
    case responseLimit = "http_response_too_large"
    case ownerResponse = "graph_owner_response"
    case ownerMismatch = "graph_owner_mismatch"
    case peopleResponse = "people_response"
    case personaOwnerMismatch = "persona_owner_mismatch"
    case filesOwnerMismatch = "files_owner_mismatch"
    case filesRequest = "files_request"
    case filesAccount = "files_account_response"
    case filesAddress = "files_account_address"
    case filesResponse = "files_response"
    case filesLimit = "files_response_limit"
    case calendarRequest = "calendar_request"
    case calendarOwner = "calendar_owner_mismatch"
    case calendarResponse = "calendar_response"
    case calendarNext = "calendar_next_link"
    case calendarPages = "calendar_page_limit"
    case calendarEvents = "calendar_event_limit"
    case calendarBytes = "calendar_reply_limit"
    case workiq = "workiq_http"
    case workiqProtocol = "workiq_protocol"
    case workiqSchema = "workiq_file_schema"
    case workiqDeadline = "workiq_tracking_deadline"
    case suppliedTokenFormat = "supplied_token_format"
    case suppliedTokenClaims = "supplied_token_claims"
    case suppliedTokenOwner = "supplied_token_owner"

    var exitCode: Int32 {
      switch self {
      case .broker, .brokerDeadline, .expired, .personaOwnerMismatch, .filesOwnerMismatch,
        .workiq, .workiqProtocol, .workiqSchema, .workiqDeadline,
        .filesRequest, .filesAccount, .filesAddress, .filesResponse, .filesLimit,
        .calendarRequest, .calendarOwner, .calendarResponse, .calendarNext,
        .calendarPages, .calendarEvents, .calendarBytes,
        .suppliedTokenFormat, .suppliedTokenClaims, .suppliedTokenOwner:
        return 2
      default: return 3
      }
    }
  }

  let stage: Stage
  let code: Int64
  let aadsts: UInt32?
  var ownerChanged: Bool {
    stage == .ownerMismatch || stage == .personaOwnerMismatch || stage == .filesOwnerMismatch
      || stage == .calendarOwner
  }

  var invalidatesEdgeToken: Bool {
    switch stage {
    case .expired, .suppliedTokenFormat, .suppliedTokenClaims, .suppliedTokenOwner:
      return true
    case .graph:
      return code == 401
    default:
      return false
    }
  }

  init(stage: Stage, code: Int64, aadsts: UInt32? = nil) {
    self.stage = stage
    self.code = code
    self.aadsts = aadsts.flatMap { (10_000...999_999_999).contains($0) ? $0 : nil }
  }

  private enum CodingKeys: String, CodingKey { case stage, code, aadsts }

  init(from decoder: Decoder) throws {
    let values = try decoder.container(keyedBy: CodingKeys.self)
    stage = try values.decode(Stage.self, forKey: .stage)
    code = try values.decodeIfPresent(Int64.self, forKey: .code) ?? 0
    aadsts = try values.decodeIfPresent(UInt32.self, forKey: .aadsts)
    if let aadsts {
      guard (10_000...999_999_999).contains(aadsts) else { throw WorkerError.invalidFrame }
    }
    switch stage {
    case .graph, .workiq:
      guard (100...599).contains(code), code != 200 else { throw WorkerError.invalidFrame }
    case .transport:
      guard (1...999).contains(code) else { throw WorkerError.invalidFrame }
    case .broker: break
    default:
      guard code == 0 else { throw WorkerError.invalidFrame }
    }
  }

  var message: String {
    switch stage {
    case .calendarRequest:
      return "The calendar date range is not supported."
    case .calendarOwner:
      return "The work account changed. Refresh Calendar to reconnect."
    case .calendarResponse, .calendarNext:
      return "Microsoft Graph returned an unsupported calendar response."
    case .calendarPages, .calendarEvents, .calendarBytes:
      return "The calendar response exceeded its limit. Your previous cache is unchanged."
    case .filesOwnerMismatch:
      return "The work account changed. Clear the cached files before connecting again."
    case .filesRequest:
      return "Use a shorter search without quotes, backslashes or control characters."
    case .filesAccount:
      return "Microsoft Graph returned an unsupported account response."
    case .filesAddress:
      return
        "This activity filter needs an account email address. Choose Related files or All files."
    case .filesResponse, .filesLimit:
      return "Microsoft Graph returned an unsupported or oversized file response."
    case .workiq:
      return
        "Work IQ Ask returned HTTP \(code). Check tenant access and billing. No automatic retry."
    case .workiqProtocol, .workiqSchema:
      return "Work IQ Ask returned an unsupported result. No automatic retry."
    case .workiqDeadline:
      return "Work IQ Ask stopped waiting. The service may still be working. No automatic retry."
    case .broker:
      if aadsts == 65002 {
        return
          "The app registration is not preauthorized for the requested permission (AADSTS65002)."
      }
      return
        "Company Portal sign-in failed (broker \(code)). Check your work account and tenant access."
    case .brokerDeadline:
      return "Company Portal did not respond in time. Try again."
    case .expired:
      return "The sign-in token is too close to expiry. Refresh to try again."
    case .suppliedTokenFormat, .suppliedTokenClaims, .suppliedTokenOwner:
      return "The Microsoft Edge sign-in token was invalid. Refresh to try again."
    case .ownerMismatch, .personaOwnerMismatch:
      return "The work account changed. Refresh People before continuing."
    case .ownerResponse:
      return "Microsoft Graph returned an invalid account response. Refresh to try again."
    case .peopleResponse:
      return "Microsoft Graph returned an unsupported People response."
    case .responseLimit:
      return "The Microsoft Graph response exceeded the size limit."
    case .graph:
      switch code {
      case 401:
        return "Microsoft Graph rejected the sign-in token (HTTP 401). Refresh to try again."
      case 403:
        return "Microsoft Graph denied access (HTTP 403). Check the required read permissions."
      case 429: return "Microsoft Graph is throttling requests (HTTP 429). Wait before refreshing."
      case 500...599:
        return "Microsoft Graph is temporarily unavailable (HTTP \(code)). Try again later."
      default: return "Microsoft Graph returned HTTP \(code). Refresh to try again."
      }
    case .transport:
      switch code {
      case 5, 6:
        return
          "The Graph network request could not resolve its host (curl \(code)). Check the network."
      case 7: return "The Graph network request could not connect (curl 7). Check the network."
      case 28: return "The Graph network request timed out (curl 28). Try again."
      case 35, 60:
        return
          "The Graph TLS connection failed (curl \(code)). Check certificate trust and the network."
      default: return "The Graph network request failed (curl \(code)). Try again."
      }
    }
  }
}

// Keep only known stage names and numeric codes, never arbitrary SDK text or JSON fields.
final class WorkerDiagnostics: @unchecked Sendable {
  private let lock = NSLock()
  private var line = Data()
  private var oversized = false
  private var failure: WorkerFailure?

  func append(_ bytes: Data) {
    lock.lock()
    defer { lock.unlock() }
    for byte in bytes {
      if byte == 10 {
        finishLine()
      } else if !oversized {
        if line.count == 512 {
          line.removeAll(keepingCapacity: true)
          oversized = true
        } else {
          line.append(byte)
        }
      }
    }
  }

  func finish() {
    lock.lock()
    defer { lock.unlock() }
    finishLine()
  }

  func result(exitCode: Int32) -> WorkerFailure? {
    lock.lock()
    defer { lock.unlock() }
    guard let failure, failure.stage.exitCode == exitCode else { return nil }
    return failure
  }

  private func finishLine() {
    if !oversized, let value = try? JSONDecoder().decode(WorkerFailure.self, from: line) {
      failure = value
    }
    line.removeAll(keepingCapacity: true)
    oversized = false
  }
}
