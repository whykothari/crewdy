import AVFoundation
import AppKit
import IntercomCore
import Observation
import Speech
import os

struct DeliveryLine: Identifiable {
    let id = UUID()
    let line: String
}

@MainActor
@Observable
final class AppModel {
    private(set) var status = "Starting" {
        didSet { Self.log.notice("status: \(self.status, privacy: .public)") }
    }
    private(set) var problem: String? {
        didSet { if let problem { Self.log.error("problem: \(problem, privacy: .public)") } }
    }
    private(set) var icon = "waveform"
    private(set) var menuBarTitle: String?
    private(set) var isPaused = false
    private(set) var needsMicrophoneAccess = false
    private(set) var pendingAgent: String?
    private(set) var agentLines: [String] = []
    private(set) var sessions: [NamedSession] = []
    private(set) var foundSessions: [FoundSession] = []
    private(set) var openSessionIDs: Set<String> = []
    private(set) var deliveries: [DeliveryLine] = []

    private static let log = Logger(subsystem: "com.whykothari.intercom", category: "app")
    private static let maxDeliveries = 8
    private let dispatcher = Dispatcher()
    private let store: SessionStore?
    private let storeProblem: String?
    // A test with a simulated board must not touch the real names file.
    private let configPath: String = {
        let arguments = CommandLine.arguments
        guard let flag = arguments.firstIndex(of: "--config"), arguments.indices.contains(flag + 1) else {
            return IntercomConfig.defaultPath
        }
        return arguments[flag + 1]
    }()
    private var config = IntercomConfig(agents: [])
    private var detector = PhraseDetector(config: IntercomConfig(agents: []))
    private var listenTask: Task<Void, Never>?
    private var listenID = UUID()
    private var listenUntil: Date?
    private var wakeReader: WakeDeviceReader?
    private var isWakeDeviceConnected = false
    private var clock: Timer?

    init() {
        do {
            store = try SessionStore()
            storeProblem = nil
        } catch {
            store = nil
            storeProblem = error.localizedDescription
        }
        installDefaultConfigIfNeeded()
        reload()
        clock = Timer.scheduledTimer(withTimeInterval: 0.1, repeats: true) { [weak self] _ in
            MainActor.assumeIsolated { self?.tick() }
        }
    }

    func reload() {
        stopListening()
        do {
            let bots = try IntercomConfig.load(path: configPath)
            sessions = try store?.all() ?? []
            config = bots.adding(sessions: sessions)
            let problems = config.problems()
            guard problems.isEmpty else { throw IntercomError.invalidConfig(problems) }
            problem = storeProblem
        } catch {
            problem = error.localizedDescription
            agentLines = []
            status = "Fix the names file. The Mac microphone is off."
            icon = "exclamationmark.triangle"
            return
        }
        agentLines = config.agents.filter { $0.tool == .webhook || $0.tool == .command }.map { agent in
            agent.enabled ? "\(agent.name): \(agent.tool.rawValue)" : "\(agent.name): off"
        }
        isPaused = false
        startWakeReader()
        showIdle()
    }

    /// Opens the Mac microphone for a short window, as the board or the Listen now button asks.
    func wake() {
        guard !isPaused, problem == nil || problem == storeProblem else { return }
        if listenTask != nil {
            if listenUntil != nil { listenUntil = Date().addingTimeInterval(config.listenSeconds) }
            return
        }
        Self.log.notice("wake")
        detector = PhraseDetector(config: config)
        let id = UUID()
        listenID = id
        status = "Loading on-device speech"
        icon = "mic.fill"
        listenTask = Task { await listenWindow(id: id) }
    }

    func togglePause() {
        if isPaused {
            reload()
        } else {
            isPaused = true
            stopListening()
            showIdle()
        }
    }

    func cancelPending() {
        guard let agent = pendingAgent else { return }
        detector.reset()
        handle([.cancelled(agent: agent)])
    }

    func saveSession(_ found: FoundSession, name: String, aliases: [String]) throws {
        guard let store else { throw IntercomError.invalidConfig([storeProblem ?? "The session database is not open."]) }
        let session = NamedSession(
            name: name, aliases: aliases, tool: found.tool, sessionID: found.sessionID, title: found.title,
            folder: found.folder)
        let problems = config.adding(sessions: [session]).problems()
        guard problems.isEmpty else { throw IntercomError.invalidConfig(problems) }
        try store.save(session)
        reload()
    }

    /// Changes only the name to say. The title of the real session stays the same.
    func renameSession(_ session: NamedSession, name: String, aliases: [String]) throws {
        guard let store else { throw IntercomError.invalidConfig([storeProblem ?? "The session database is not open."]) }
        var renamed = session
        renamed.name = name
        renamed.aliases = aliases
        let problems = config.problems(renaming: session.name, to: renamed)
        guard problems.isEmpty else { throw IntercomError.invalidConfig(problems) }
        try store.rename(session.name, to: name, aliases: aliases)
        reload()
    }

    func refreshSessions() {
        Task {
            let (found, open) = await Task.detached {
                // If the check fails, the list only loses its marks. A send does its own check and stops.
                (SessionFinder.recent(), (try? ClaudeActivity.open()) ?? [])
            }.value
            foundSessions = SessionFinder.markingActive(found, open: open, now: Date())
            openSessionIDs = Set(open.map(\.sessionId))
        }
    }

    func removeSession(_ session: NamedSession) {
        do {
            try store?.remove(name: session.name)
            reload()
        } catch {
            problem = error.localizedDescription
        }
    }

    func openConfig() {
        let file = URL(fileURLWithPath: configPath)
        // The default app for JSON can be Xcode, which opens slowly and looks like nothing happened.
        guard let editor = NSWorkspace.shared.urlForApplication(withBundleIdentifier: "com.microsoft.VSCode") else {
            NSWorkspace.shared.open(file)
            return
        }
        NSWorkspace.shared.open([file], withApplicationAt: editor, configuration: .init()) { [weak self] _, error in
            guard let error else { return }
            let message = error.localizedDescription
            Task { @MainActor in self?.problem = message }
        }
    }

    func openMicrophoneSettings() {
        if let url = URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone") {
            NSWorkspace.shared.open(url)
        }
    }

    private func installDefaultConfigIfNeeded() {
        let path = configPath
        guard !FileManager.default.fileExists(atPath: path),
            let example = Bundle.main.url(forResource: "intercom.example", withExtension: "json")
        else { return }
        let folder = URL(fileURLWithPath: path).deletingLastPathComponent()
        try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        try? FileManager.default.copyItem(at: example, to: URL(fileURLWithPath: path))
        // Headers can hold bot tokens, so only this user may read the file.
        try? FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: path)
    }

    private func startWakeReader() {
        wakeReader?.stop()
        let reader = WakeDeviceReader(
            pattern: config.wakeDevice,
            onConnectedChange: { [weak self] connected in
                Task { @MainActor in
                    self?.isWakeDeviceConnected = connected
                    if self?.listenTask == nil { self?.showIdle() }
                }
            },
            onWake: { [weak self] in
                Task { @MainActor in self?.wake() }
            })
        wakeReader = reader
        reader.start()
    }

    private func showIdle() {
        if isPaused {
            status = "Paused. The Mac microphone is off."
            icon = "pause.circle"
        } else {
            status =
                isWakeDeviceConnected
                ? "Waiting for the wake word. The Mac microphone is off."
                : "Wake device not connected. The Mac microphone is off."
            icon = "waveform"
        }
    }

    private func stopListening() {
        listenID = UUID()
        listenTask?.cancel()
        listenTask = nil
        listenUntil = nil
        detector.reset()
        clearPending()
    }

    private func listenWindow(id: UUID) async {
        guard await AVCaptureDevice.requestAccess(for: .audio) else {
            guard id == listenID else { return }
            needsMicrophoneAccess = true
            listenTask = nil
            status = "Microphone access is off"
            icon = "mic.slash"
            return
        }
        needsMicrophoneAccess = false
        do {
            try await listenOnce(id: id)
        } catch {
            if id == listenID && !Task.isCancelled { problem = error.localizedDescription }
        }
        guard id == listenID else { return }
        stopListening()
        showIdle()
    }

    private func listenOnce(id: UUID) async throws {
        let names = config.enabledAgents.map(\.name)
        let session = try await SpeechSession(localeID: config.locale, names: names)
        try Task.checkCancellation()
        let (input, inputWriter) = AsyncStream.makeStream(of: AnalyzerInput.self)
        let microphone = Microphone()
        defer {
            microphone.stop()
            inputWriter.finish()
        }
        try await session.start(input: input)
        try microphone.start(target: session.format) { inputWriter.yield($0) }
        // The chime means the mic is open. Speech before the chime is not heard.
        NSSound(named: "Ping")?.play()
        status = names.isEmpty ? "No names are on" : "Listening for \(names.joined(separator: ", "))"
        listenUntil = Date().addingTimeInterval(config.listenSeconds)
        problem = storeProblem
        do {
            for try await heard in session.results() {
                try Task.checkCancellation()
                handle(detector.ingest(heard, now: Date()))
            }
        } catch {
            await session.stop()
            throw error
        }
        await session.stop()
    }

    private func tick() {
        let now = Date()
        handle(detector.tick(now: now))
        if let listenUntil, now >= listenUntil, detector.isIdle {
            stopListening()
            showIdle()
        }
    }

    private func handle(_ events: [PhraseEvent]) {
        for event in events {
            switch event {
            case .heard(let agent):
                Self.log.notice("heard name: \(agent, privacy: .public)")
                NSSound(named: "Tink")?.play()
                icon = "mic.fill"
                menuBarTitle = agent
            case .updated(let agent, let command):
                icon = "mic.fill"
                pendingAgent = nil
                menuBarTitle = "\(agent): \(Self.short(command))"
            case .pending(let agent, let command, _):
                icon = "clock"
                pendingAgent = agent
                menuBarTitle = "\(agent): \(Self.short(command)). Say cancel."
            case .cancelled:
                NSSound(named: "Pop")?.play()
                clearPending()
                listenUntil = .distantPast
            case .send(let agent, let command):
                clearPending()
                listenUntil = .distantPast
                deliver(command, to: agent)
            }
        }
    }

    private func clearPending() {
        pendingAgent = nil
        menuBarTitle = nil
    }

    private func deliver(_ command: String, to name: String) {
        guard let agent = config.enabledAgents.first(where: { $0.name == name }) else { return }
        record("\(name): sending \"\(Self.short(command))\"")
        Task {
            let result = await dispatcher.send(command, to: agent)
            NSSound(named: result.succeeded ? "Glass" : "Basso")?.play()
            record("\(name): \(result.succeeded ? "done" : "failed"). \(Self.short(result.output))")
        }
    }

    private func record(_ line: String) {
        deliveries.insert(DeliveryLine(line: line), at: 0)
        deliveries = Array(deliveries.prefix(Self.maxDeliveries))
    }

    private static func short(_ text: String) -> String {
        let oneLine = text.replacingOccurrences(of: "\n", with: " ")
        return oneLine.count > 60 ? String(oneLine.prefix(60)) + "..." : oneLine
    }
}
