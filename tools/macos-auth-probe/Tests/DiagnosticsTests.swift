import Foundation
import MSAL
import XCTest

@testable import MacAuthProbe

final class DiagnosticsTests: XCTestCase {
  func testDiagnosticsNeverForwardCredentialsOrIdentities() throws {
    let error = NSError(
      domain: MSALErrorDomain, code: -50000,
      userInfo: [
        MSALInternalErrorCodeKey: -42008,
        MSALErrorDescriptionKey: "AADSTS500014 for person@example.invalid token=secret-value",
        MSALOAuthErrorKey: "person@example.invalid",
        MSALInvalidResultKey: ["accessToken": "secret-value"],
        NSUnderlyingErrorKey: NSError(
          domain: "secret-value", code: 10,
          userInfo: [NSLocalizedDescriptionKey: "keychain denied for person@example.invalid"]),
      ])
    let fields = sanitizedError(error)
    let bytes = try JSONSerialization.data(withJSONObject: fields)
    let output = try XCTUnwrap(String(data: bytes, encoding: .utf8))
    XCTAssertFalse(output.contains("person@example.invalid"))
    XCTAssertFalse(output.contains("secret-value"))
    XCTAssertEqual(fields["aadsts"] as? [String], ["AADSTS500014"])
    XCTAssertEqual(fields["internal_code"] as? Int, -42008)
    XCTAssertNil(fields["oauth_error"])
  }

  func testOnlyBoundedAADSTSCodesAreReturned() {
    XCTAssertEqual(
      aadstsCodes("AADSTS500014; AADSTS700016; token=AADSTS1234567890123 xAADSTS12345"),
      ["AADSTS500014", "AADSTS700016"])
  }

  func testReadinessDoesNotEstablishTokenBrokerEvidence() {
    let evidence = BrokerEvidence()
    evidence.observe("SSO extension available")
    XCTAssertFalse(evidence.observed)
    evidence.observe("Beginning silent broker extension flow.")
    XCTAssertTrue(evidence.observed)
  }
}
