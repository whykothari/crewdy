import AVFoundation
import AppKit
import IntercomCore
import Observation
import Speech

struct DeliveryLine: Identifiable {
    let id = UUID()
    let line: String
}

@MainActor
@Observable
final class AppModel {
    private(set) var status = "Starting"
    private(set) var problem: String?
    private(set) var icon = "waveform"
    private(set) var menuBarTitle: String?
    private(set) var isPaused = false
    private(set) var needsMicrophoneAccess = false
    private(set) var pendingAgent: String?
    private(set) var agentLines: [String] = []
    private(set) var deliveries: [DeliveryLine] = []

    private static let maxDeliveries = 8
    private static let retrySeconds = 5.0
    private let dispatcher = Dispatcher()
    private var config = IntercomConfig(agents: [])
    private var detector = PhraseDetector(config: IntercomConfig(agents: []))
    private var listenTask: Task<Void, Never>?
    private var clock: Timer?

    init() {
        installDefaultConfigIfNeeded()
        reload()
        clock = Timer.scheduledTimer(withTimeInterval: 0.1, repeats: true) { [weak self] _ in
            MainActor.assumeIsolated { self?.tick() }
        }
    }

    func reload() {
        listenTask?.cancel()
        clearPending()
        do {
            config = try IntercomConfig.load()
            problem = nil
        } catch {
            problem = error.localizedDescription
            agentLines = []
            status = "Fix the names file"
            icon = "exclamationmark.triangle"
            return
        }
        agentLines = config.agents.map { agent in
            agent.enabled ? "\(agent.name): \(agent.tool.rawValue)" : "\(agent.name): off"
        }
        detector = PhraseDetector(config: config)
        isPaused = false
        listenTask = Task { await listenLoop() }
    }

    func togglePause() {
        if isPaused {
            reload()
        } else {
            listenTask?.cancel()
            clearPending()
            isPaused = true
            status = "Paused. The microphone is off."
            icon = "mic.slash"
        }
    }

    func cancelPending() {
        guard let agent = pendingAgent else { return }
        detector.reset()
        handle([.cancelled(agent: agent)])
    }

    func openConfig() {
        NSWorkspace.shared.open(URL(fileURLWithPath: IntercomConfig.defaultPath))
    }

    func openMicrophoneSettings() {
        if let url = URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone") {
            NSWorkspace.shared.open(url)
        }
    }

    private func installDefaultConfigIfNeeded() {
        let path = IntercomConfig.defaultPath
        guard !FileManager.default.fileExists(atPath: path),
            let example = Bundle.main.url(forResource: "intercom.example", withExtension: "json")
        else { return }
        let folder = URL(fileURLWithPath: path).deletingLastPathComponent()
        try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        try? FileManager.default.copyItem(at: example, to: URL(fileURLWithPath: path))
        // Headers can hold bot tokens, so only this user may read the file.
        try? FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: path)
    }

    private func listenLoop() async {
        guard await AVCaptureDevice.requestAccess(for: .audio) else {
            needsMicrophoneAccess = true
            status = "Microphone access is off"
            icon = "mic.slash"
            return
        }
        needsMicrophoneAccess = false
        // Listening must survive a failed model load or a stopped analyzer, because nobody watches this app.
        while !Task.isCancelled {
            do {
                try await listenOnce()
            } catch is CancellationError {
                return
            } catch {
                if Task.isCancelled { return }
                problem = error.localizedDescription
                status = "Listening stopped. Trying again."
                icon = "exclamationmark.triangle"
            }
            try? await Task.sleep(for: .seconds(Self.retrySeconds))
        }
    }

    private func listenOnce() async throws {
        status = "Loading on-device speech"
        let names = config.enabledAgents.map(\.name)
        let session = try await SpeechSession(localeID: config.locale, names: names)
        let (input, inputWriter) = AsyncStream.makeStream(of: AnalyzerInput.self)
        let microphone = Microphone()
        defer {
            microphone.stop()
            inputWriter.finish()
        }
        try await session.start(input: input)
        try microphone.start(target: session.format) { inputWriter.yield($0) }
        status = names.isEmpty ? "No names are on" : "Listening for \(names.joined(separator: ", "))"
        icon = "waveform"
        problem = nil
        do {
            for try await heard in session.results() {
                try Task.checkCancellation()
                handle(
                    detector.ingest(
                        text: heard.text, isFinal: heard.isFinal, start: heard.start, end: heard.end, now: Date()))
            }
        } catch {
            await session.stop()
            throw error
        }
        await session.stop()
    }

    private func tick() {
        handle(detector.tick(now: Date()))
    }

    private func handle(_ events: [PhraseEvent]) {
        for event in events {
            switch event {
            case .heard(let agent):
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
            case .send(let agent, let command):
                clearPending()
                deliver(command, to: agent)
            }
        }
    }

    private func clearPending() {
        pendingAgent = nil
        menuBarTitle = nil
        if !isPaused && icon != "exclamationmark.triangle" { icon = "waveform" }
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
