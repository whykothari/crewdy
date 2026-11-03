import Foundation

public enum PhraseEvent: Equatable, Sendable {
    case heard(agent: String)
    case updated(agent: String, command: String)
    case pending(agent: String, command: String, sendAt: Date)
    case cancelled(agent: String)
    case send(agent: String, command: String)
}

/// Turns a stream of transcript results into one command for one agent.
/// It takes the clock as input, so tests and audio files can run faster than real time.
public struct PhraseDetector {
    public static let cancelWord = "cancel"
    private static let namelessWaitSeconds = 5.0

    private enum State {
        case idle
        case capturing(Capture)
        case pending(Capture, sendAt: Date, cancelsAtFreeze: Int)
    }

    private struct Capture {
        var agent: String
        var finals: [String] = []
        var volatile = ""
        var command = ""
        var lastChange: Date

        var fullText: String { (finals + [volatile]).filter { !$0.isEmpty }.joined(separator: " ") }

        mutating func record(_ text: String, isFinal: Bool) {
            if isFinal {
                finals.append(text)
                volatile = ""
            } else {
                volatile = text
            }
        }
    }

    private let matcher: NSRegularExpression
    private let canonicalNames: [String: String]
    private let silenceSeconds: Double
    private let cancelSeconds: Double
    private var state = State.idle
    private var latestAudioEnd = 0.0
    private var ignoreBefore = 0.0

    public init(config: IntercomConfig) {
        self.init(
            agents: config.enabledAgents, silenceSeconds: config.silenceSeconds, cancelSeconds: config.cancelSeconds)
    }

    init(agents: [Agent], silenceSeconds: Double, cancelSeconds: Double) {
        self.silenceSeconds = silenceSeconds
        self.cancelSeconds = cancelSeconds
        let spokenForms = agents.flatMap { agent in ([agent.name] + agent.aliases).map { ($0, agent.name) } }
        canonicalNames = Dictionary(spokenForms.map { ($0.0.lowercased(), $0.1) }, uniquingKeysWith: { first, _ in first })
        // Longest first, so "Grok bot" wins over "Grok".
        let alternatives = spokenForms.map(\.0).sorted { $0.count > $1.count }
            .map(NSRegularExpression.escapedPattern(for:))
        // A name counts only at the start of a sentence. A TV line such as "I read the atlas" must not fire.
        let pattern = alternatives.isEmpty
            ? "(?!)"
            : #"(?:^|[.!?]\s+)\s*(?:(?:hey|hi|ok|okay)[,\s]+)?("# + alternatives.joined(separator: "|")
                + #")\b[,.:;!?\-\s]*(.*)$"#
        matcher = try! NSRegularExpression(pattern: pattern, options: [.caseInsensitive, .dotMatchesLineSeparators])
    }

    public var isIdle: Bool {
        if case .idle = state { return true }
        return false
    }

    public mutating func ingest(_ heard: HeardText, now: Date) -> [PhraseEvent] {
        latestAudioEnd = max(latestAudioEnd, heard.end)
        let newText = heard.text(after: ignoreBefore)
        guard !newText.isEmpty else { return [] }
        return ingest(
            text: newText, isFinal: heard.isFinal, start: max(heard.start, ignoreBefore), end: heard.end, now: now)
    }

    mutating func ingest(text: String, isFinal: Bool, start: Double, end: Double, now: Date) -> [PhraseEvent] {
        latestAudioEnd = max(latestAudioEnd, end)
        // The transcriber can revise audio from before the last send. That audio is already used.
        guard (start + end) / 2 >= ignoreBefore else { return [] }
        switch state {
        case .idle:
            guard let match = match(in: text) else { return [] }
            var capture = Capture(agent: match.agent, command: match.command, lastChange: now)
            capture.record(text, isFinal: isFinal)
            state = .capturing(capture)
            var events = [PhraseEvent.heard(agent: match.agent)]
            if !match.command.isEmpty { events.append(.updated(agent: match.agent, command: match.command)) }
            return events
        case .capturing(var capture):
            capture.record(text, isFinal: isFinal)
            return absorb(&capture, now: now, wasPending: false)
        case .pending(var capture, let sendAt, let cancelsAtFreeze):
            capture.record(text, isFinal: isFinal)
            if Self.cancelCount(capture.fullText) > cancelsAtFreeze { return cancel(capture.agent) }
            let frozen = Self.wordsOnly(capture.command)
            let events = absorb(&capture, now: now, wasPending: true)
            if case .capturing = state, Self.wordsOnly(capture.command) == frozen {
                // A final result that only fixes punctuation must not restart the countdown.
                state = .pending(capture, sendAt: sendAt, cancelsAtFreeze: cancelsAtFreeze)
                return []
            }
            return events
        }
    }

    public mutating func tick(now: Date) -> [PhraseEvent] {
        switch state {
        case .idle:
            return []
        case .capturing(let capture):
            let wait = capture.command.isEmpty ? Self.namelessWaitSeconds : silenceSeconds
            guard now.timeIntervalSince(capture.lastChange) >= wait else { return [] }
            if capture.command.isEmpty { return cancel(capture.agent) }
            let sendAt = now.addingTimeInterval(cancelSeconds)
            state = .pending(capture, sendAt: sendAt, cancelsAtFreeze: Self.cancelCount(capture.fullText))
            return [.pending(agent: capture.agent, command: capture.command, sendAt: sendAt)]
        case .pending(let capture, let sendAt, _):
            guard now >= sendAt else { return [] }
            reset()
            return [.send(agent: capture.agent, command: capture.command)]
        }
    }

    public mutating func reset() {
        state = .idle
        ignoreBefore = latestAudioEnd
    }

    private mutating func absorb(_ capture: inout Capture, now: Date, wasPending: Bool) -> [PhraseEvent] {
        if let match = match(in: capture.fullText), match.agent == capture.agent { capture.command = match.command }
        if Self.lastWord(capture.command) == Self.cancelWord { return cancel(capture.agent) }
        capture.lastChange = now
        state = .capturing(capture)
        return [.updated(agent: capture.agent, command: capture.command)]
    }

    private mutating func cancel(_ agent: String) -> [PhraseEvent] {
        reset()
        return [.cancelled(agent: agent)]
    }

    private func match(in text: String) -> (agent: String, command: String)? {
        let range = NSRange(text.startIndex..., in: text)
        guard let result = matcher.firstMatch(in: text, range: range),
            let nameRange = Range(result.range(at: 1), in: text),
            let commandRange = Range(result.range(at: 2), in: text)
        else { return nil }
        let spoken = String(text[nameRange])
        let command = String(text[commandRange]).trimmingCharacters(in: .whitespacesAndNewlines)
        return (canonicalNames[spoken.lowercased()] ?? spoken, command)
    }

    private static func words(_ text: String) -> [String] {
        text.lowercased().components(separatedBy: CharacterSet.alphanumerics.inverted).filter { !$0.isEmpty }
    }

    private static func wordsOnly(_ text: String) -> String { words(text).joined(separator: " ") }
    private static func lastWord(_ text: String) -> String? { words(text).last }
    private static func cancelCount(_ text: String) -> Int { words(text).filter { $0 == cancelWord }.count }
}
