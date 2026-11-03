import AppKit
import IntercomCore
import SwiftUI

@main
struct IntercomApp: App {
    @State private var model = AppModel()

    var body: some Scene {
        MenuBarExtra {
            PanelView(model: model)
        } label: {
            Image(systemName: model.icon)
            if let title = model.menuBarTitle { Text(title) }
        }
        // A plain menu cannot hold the text fields that rename needs.
        .menuBarExtraStyle(.window)
    }
}

struct PanelView: View {
    let model: AppModel
    @State private var search = ""

    private var unnamed: [FoundSession] {
        let named = Set(model.sessions.map(\.sessionID))
        return model.foundSessions.filter { session in
            !named.contains(session.sessionID)
                && (search.isEmpty
                    || "\(session.title) \(session.folder) \(session.tool.rawValue)".localizedCaseInsensitiveContains(search))
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text(model.status).fixedSize(horizontal: false, vertical: true)
            if let problem = model.problem {
                Text(problem).foregroundStyle(.red).fixedSize(horizontal: false, vertical: true)
            }
            HStack {
                Button("Listen now") { model.wake() }
                Button(model.isPaused ? "Resume" : "Pause") { model.togglePause() }
                if model.pendingAgent != nil { Button("Cancel send") { model.cancelPending() } }
            }
            if model.needsMicrophoneAccess { Button("Open microphone settings") { model.openMicrophoneSettings() } }

            Divider()
            SectionTitle("Named sessions")
            if model.sessions.isEmpty { Text("No names yet.").foregroundStyle(.secondary) }
            ForEach(model.sessions) { NamedSessionRow(model: model, session: $0) }

            Divider()
            SectionTitle("Sessions to name")
            TextField("Search sessions", text: $search)
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 8) {
                    ForEach(unnamed) { FoundSessionRow(model: model, session: $0) }
                }
            }
            .frame(height: 200)

            Divider()
            HStack {
                SectionTitle("Bots")
                Spacer()
                Button("Edit bots") { model.openConfig() }
            }
            ForEach(model.agentLines, id: \.self) { Text($0) }

            if !model.deliveries.isEmpty {
                Divider()
                SectionTitle("Sends")
                ForEach(model.deliveries) { Text($0.line).font(.caption).fixedSize(horizontal: false, vertical: true) }
            }

            Divider()
            HStack {
                Button("Reload names") { model.reload() }
                Spacer()
                Button("Quit Intercom") { NSApplication.shared.terminate(nil) }
            }
        }
        .padding()
        .frame(width: 400)
        .onAppear { model.refreshSessions() }
    }
}

private struct SectionTitle: View {
    let text: String

    init(_ text: String) { self.text = text }

    var body: some View {
        Text(text).font(.caption).foregroundStyle(.secondary)
    }
}

private struct NamedSessionRow: View {
    let model: AppModel
    let session: NamedSession
    @State private var isRenaming = false

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            HStack {
                Text(session.name).bold()
                Text(session.tool.rawValue).font(.caption).foregroundStyle(.secondary)
                if model.openSessionIDs.contains(session.sessionID) {
                    Text("Open").font(.caption).foregroundStyle(.orange)
                }
                Spacer()
                Button("Rename") { isRenaming = true }
                Button("Remove") { model.removeSession(session) }
            }
            if !session.title.isEmpty { Text(session.title).font(.caption).lineLimit(1) }
            Text(session.folder).font(.caption).foregroundStyle(.secondary).lineLimit(1)
            if isRenaming {
                NameFields(
                    name: session.name, aliases: session.aliases.joined(separator: ", "),
                    onSave: { try model.renameSession(session, name: $0, aliases: $1) },
                    onClose: { isRenaming = false })
            }
        }
    }
}

private struct FoundSessionRow: View {
    let model: AppModel
    let session: FoundSession
    @State private var isNaming = false

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            HStack {
                Text(session.title.isEmpty ? "No title" : session.title).lineLimit(1)
                Spacer()
                if session.isActive { Text("Active").font(.caption).foregroundStyle(.green) }
                Button("Name") { isNaming = true }
            }
            Text("\(session.tool.rawValue), \(session.folder)").font(.caption).foregroundStyle(.secondary).lineLimit(1)
            if isNaming {
                NameFields(
                    name: "", aliases: "",
                    onSave: { try model.saveSession(session, name: $0, aliases: $1) },
                    onClose: { isNaming = false })
            }
        }
    }
}

private struct NameFields: View {
    @State var name: String
    @State var aliases: String
    let onSave: (String, [String]) throws -> Void
    let onClose: () -> Void
    @State private var error: String?

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            TextField("Name to say, for example Atlas", text: $name).onSubmit(save)
            TextField("Other spellings, with commas. Optional.", text: $aliases).onSubmit(save)
            if let error { Text(error).font(.caption).foregroundStyle(.red).fixedSize(horizontal: false, vertical: true) }
            HStack {
                Button("Save", action: save)
                Button("Cancel", action: onClose)
            }
        }
    }

    private func save() {
        let others = aliases.split(separator: ",").map { $0.trimmingCharacters(in: .whitespaces) }
        do {
            try onSave(name.trimmingCharacters(in: .whitespaces), others.filter { !$0.isEmpty })
            onClose()
        } catch {
            self.error = error.localizedDescription
        }
    }
}
