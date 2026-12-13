import Foundation
import SwiftUI

struct DiagnosticTraceLookup: View {
  let cancel: () -> Void
  let select: (String) -> Void
  @State private var traceInput = ""

  private var traceIDForLookup: String {
    traceInput.trimmingCharacters(in: .whitespacesAndNewlines)
  }

  var body: some View {
    VStack(alignment: .leading, spacing: 12) {
      Text("Open Trace").font(.headline).accessibilityAddTraits(.isHeader)
      TextField("Trace ID", text: $traceInput)
        .textFieldStyle(.roundedBorder)
        .autocorrectionDisabled()
        .accessibilityIdentifier("diagnostic-trace-id")
      HStack {
        Spacer()
        Button("Cancel", action: cancel).keyboardShortcut(.cancelAction)
        Button("Open") {
          select(traceIDForLookup)
        }
        .keyboardShortcut(.defaultAction)
        .disabled(traceIDForLookup.isEmpty)
        .accessibilityIdentifier("diagnostic-open-trace")
      }
    }
    .padding(16)
    .frame(width: 320)
  }
}
