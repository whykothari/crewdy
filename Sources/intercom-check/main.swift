import Foundation
import IntercomCore

// Runs the same code as the app with no menu bar and no live microphone.
// listen: print what the detector does with an audio file.
// send: deliver one command to one agent from the config.

func fail(_ message: String) -> Never {
    FileHandle.standardError.write(Data((message + "\n").utf8))
    exit(1)
}

var arguments = Array(CommandLine.arguments.dropFirst())
var configPath = IntercomConfig.defaultPath
if let flag = arguments.firstIndex(of: "--config"), arguments.indices.contains(flag + 1) {
    configPath = arguments[flag + 1]
    arguments.removeSubrange(flag...(flag + 1))
}

let usage = "Usage: intercom-check [--config path] listen <audio-file> | send <agent> <text>"
guard let mode = arguments.first else { fail(usage) }

do {
    let config = try IntercomConfig.load(path: configPath)
    switch mode {
    case "listen" where arguments.count == 2:
        try await listen(path: arguments[1], config: config)
    case "send" where arguments.count >= 3:
        try await send(name: arguments[1], text: arguments[2...].joined(separator: " "), config: config)
    default:
        fail(usage)
    }
} catch {
    fail("error: \(error.localizedDescription)")
}

func listen(path: String, config: IntercomConfig) async throws {
    let names = config.enabledAgents.map(\.name)
    let session = try await SpeechSession(localeID: config.locale, names: names)
    var detector = PhraseDetector(config: config)
    try await session.start(input: try AudioFileSource.stream(path: path, target: session.format))
    // A failure here also ends the results stream below, which reports it.
    Task { try? await session.finishInput() }

    func show(_ events: [PhraseEvent]) {
        for event in events {
            switch event {
            case .heard(let agent): print("heard \(agent)")
            case .updated: break
            case .pending(let agent, let command, _): print("pending \(agent): \(command)")
            case .cancelled(let agent): print("cancelled \(agent)")
            case .send(let agent, let command): print("send \(agent): \(command)")
            }
        }
    }

    // Audio time stands in for the clock, because the file runs faster than real time.
    var lastEnd = 0.0
    for try await heard in session.results() {
        if heard.isFinal { print("transcript: \(heard.text)") }
        show(detector.tick(now: Date(timeIntervalSince1970: heard.start)))
        show(
            detector.ingest(
                text: heard.text, isFinal: heard.isFinal, start: heard.start, end: heard.end,
                now: Date(timeIntervalSince1970: heard.end)))
        lastEnd = max(lastEnd, heard.end)
    }
    let settle = config.silenceSeconds + config.cancelSeconds + 10
    for offset in stride(from: 0.5, through: settle, by: 0.5) {
        show(detector.tick(now: Date(timeIntervalSince1970: lastEnd + offset)))
    }
}

func send(name: String, text: String, config: IntercomConfig) async throws {
    guard let agent = config.enabledAgents.first(where: { $0.name.lowercased() == name.lowercased() }) else {
        fail("error: no enabled agent is named \(name)")
    }
    let result = await Dispatcher().send(text, to: agent)
    print(result.output)
    if !result.succeeded { exit(1) }
}
