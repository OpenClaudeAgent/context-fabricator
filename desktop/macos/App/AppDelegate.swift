import AppKit
import Foundation
import LocalAPI

@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate {
  let supervisor: BackendSupervisor = {
    let installedDirectory = URL.applicationSupportDirectory.appending(path: "ContextFabricator")
    let bundledHelper = Bundle.main.url(forAuxiliaryExecutable: "ctxfab-server")
    #if DEBUG
      let environment = ProcessInfo.processInfo.environment
      let directory =
        environment["CTXFAB_TEST_DATA_DIRECTORY"].map {
          URL(filePath: $0, directoryHint: .isDirectory)
        } ?? installedDirectory
      let helper = environment["CTXFAB_TEST_BACKEND_DISABLED"] == "1" ? nil : bundledHelper
      let fixtureArguments =
        if let fixture = environment["CTXFAB_TEST_CREDENTIAL_FIXTURE"],
          let correlation = environment["CTXFAB_TEST_CREDENTIAL_CORRELATION"]
        {
          [fixture, correlation]
        } else if environment["CTXFAB_TEST_DATA_DIRECTORY"] != nil,
          let port = environment["CTXFAB_TEST_GITHUB_FIXTURE_PORT"]
        {
          [
            environment["CTXFAB_TEST_GITHUB_SCHEDULED"] == "1"
              ? "--github-scheduled-fixture" : "--github-fixture",
            port,
          ]
        } else {
          [String]()
        }
    #else
      let directory = installedDirectory
      let helper = bundledHelper
      let fixtureArguments: [String] = []
    #endif
    return BackendSupervisor(
      directory: directory, helper: helper, fixtureArguments: fixtureArguments)
  }()

  func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
    false
  }

  func applicationWillTerminate(_ notification: Notification) {
    supervisor.stop()
  }
}
