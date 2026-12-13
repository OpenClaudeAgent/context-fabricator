import AppKit
import Foundation
import SwiftUI

@main
struct ContextFabricatorApp: App {
  @NSApplicationDelegateAdaptor(AppDelegate.self) private var delegate
  @AppStorage(AppLanguage.preferenceKey) private var appLanguage: AppLanguage = .system

  init() {
    #if DEBUG
      if ProcessInfo.processInfo.environment["CTXFAB_TEST_DATA_DIRECTORY"] != nil {
        _appLanguage = AppStorage(
          wrappedValue: .system, AppLanguage.preferenceKey,
          store: UserDefaults(suiteName: "org.contextfabricator.uitests.preferences"))
      }
    #endif
  }

  var body: some Scene {
    let locale = appLanguage.locale()
    let visibleScreen = NSScreen.main?.visibleFrame
    Window("Context Fabricator", id: "dashboard") {
      RootView(supervisor: delegate.supervisor, appLanguage: $appLanguage)
        .frame(minWidth: 900, minHeight: 660)
        .environment(\.locale, locale)
    }
    .defaultSize(
      width: min(1280, visibleScreen?.width ?? 1280),
      height: min(820, visibleScreen?.height ?? 820)
    )
    .windowResizability(.contentMinSize)
    .commands {
      SidebarCommands()
      GitHubCommands(locale: locale)
    }
  }
}
