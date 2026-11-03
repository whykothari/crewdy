import IntercomCore
import SwiftUI

@main
struct IntercomApp: App {
    @State private var model = AppModel()

    var body: some Scene {
        MenuBarExtra {
            MenuContent(model: model)
        } label: {
            Image(systemName: model.icon)
            if let title = model.menuBarTitle { Text(title) }
        }
    }
}

struct MenuContent: View {
    let model: AppModel

    var body: some View {
        Text(model.status)
        if let problem = model.problem { Text(problem) }
        Divider()
        Button(model.isPaused ? "Resume listening" : "Pause listening") { model.togglePause() }
        if model.pendingAgent != nil { Button("Cancel send") { model.cancelPending() } }
        if model.needsMicrophoneAccess { Button("Open microphone settings") { model.openMicrophoneSettings() } }
        Divider()
        ForEach(model.agentLines, id: \.self) { Text($0) }
        if !model.deliveries.isEmpty {
            Divider()
            ForEach(model.deliveries) { Text($0.line) }
        }
        Divider()
        Button("Edit names") { model.openConfig() }
        Button("Reload names") { model.reload() }
        Button("Quit Intercom") { NSApplication.shared.terminate(nil) }
    }
}
