import AppKit
import AuthenticationServices
import Foundation
import MSAL

let probe = Probe()
NSApplication.shared.setActivationPolicy(.prohibited)
DispatchQueue.main.async { probe.start() }
NSApplication.shared.run()
