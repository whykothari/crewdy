import Foundation
import Testing

@testable import IntercomCore

private let start = Date(timeIntervalSince1970: 1000)
private func at(_ seconds: Double) -> Date { start.addingTimeInterval(seconds) }

private func detector() -> PhraseDetector {
    PhraseDetector(
        agents: [
            Agent(name: "Atlas", tool: .claude),
            Agent(name: "Grok", tool: .webhook),
            Agent(name: "Grok bot", aliases: ["Rockbot"], tool: .webhook),
        ], silenceSeconds: 1.5, cancelSeconds: 3)
}

@Suite struct PhraseDetectorTests {
    @Test func nameAtStartThenSilenceSendsCommand() {
        var d = detector()
        #expect(
            d.ingest(text: "Atlas, fix the test.", isFinal: true, start: 0, end: 2, now: at(2))
                == [.heard(agent: "Atlas"), .updated(agent: "Atlas", command: "fix the test.")])
        #expect(d.tick(now: at(3)) == [])
        #expect(d.tick(now: at(3.5)) == [.pending(agent: "Atlas", command: "fix the test.", sendAt: at(6.5))])
        #expect(d.tick(now: at(6)) == [])
        #expect(d.tick(now: at(6.5)) == [.send(agent: "Atlas", command: "fix the test.")])
    }

    @Test func nameInsideSentenceDoesNotFire() {
        var d = detector()
        #expect(d.ingest(text: "I read an atlas yesterday.", isFinal: true, start: 0, end: 2, now: at(2)) == [])
    }

    @Test func nameAfterAnotherSentenceFires() {
        var d = detector()
        let events = d.ingest(text: "That was fun. Hey Atlas, stop.", isFinal: true, start: 0, end: 3, now: at(3))
        #expect(events.first == .heard(agent: "Atlas"))
    }

    @Test func nameIsCaseInsensitiveAndNeedsWordEnd() {
        var d = detector()
        #expect(d.ingest(text: "Atlases are heavy.", isFinal: true, start: 0, end: 1, now: at(1)) == [])
        #expect(d.ingest(text: "atlas go", isFinal: true, start: 1, end: 2, now: at(2)).first == .heard(agent: "Atlas"))
    }

    @Test func longestNameWins() {
        var d = detector()
        let events = d.ingest(text: "Grok bot, hello", isFinal: true, start: 0, end: 1, now: at(1))
        #expect(events.first == .heard(agent: "Grok bot"))
    }

    @Test func aliasReachesTheRealAgentName() {
        var d = detector()
        _ = d.ingest(text: "Rockbot, what is new?", isFinal: true, start: 0, end: 2, now: at(2))
        _ = d.tick(now: at(3.5))
        #expect(d.tick(now: at(6.5)) == [.send(agent: "Grok bot", command: "what is new?")])
    }

    @Test func volatileResultIsReplacedNotRepeated() {
        var d = detector()
        _ = d.ingest(text: "Atlas fix", isFinal: false, start: 0, end: 1, now: at(1))
        _ = d.ingest(text: "Atlas, fix the", isFinal: false, start: 0, end: 2, now: at(2))
        let events = d.ingest(text: "Atlas, fix the test.", isFinal: true, start: 0, end: 3, now: at(3))
        #expect(events == [.updated(agent: "Atlas", command: "fix the test.")])
    }

    @Test func moreSpeechAcrossResultsJoinsTheCommand() {
        var d = detector()
        _ = d.ingest(text: "Atlas, fix the test.", isFinal: true, start: 0, end: 2, now: at(2))
        let events = d.ingest(text: "Then push it.", isFinal: true, start: 2, end: 3, now: at(3))
        #expect(events == [.updated(agent: "Atlas", command: "fix the test. Then push it.")])
    }

    @Test func cancelDuringCountdownStopsTheSend() {
        var d = detector()
        _ = d.ingest(text: "Atlas, delete it.", isFinal: true, start: 0, end: 2, now: at(2))
        _ = d.tick(now: at(3.5))
        #expect(d.ingest(text: "Cancel.", isFinal: true, start: 3, end: 4, now: at(4)) == [.cancelled(agent: "Atlas")])
        #expect(d.tick(now: at(20)) == [])
    }

    @Test func cancelWordInTheCommandBeforeTheCountdownStillAllowsMiddleUse() {
        var d = detector()
        _ = d.ingest(text: "Atlas, cancel my trip and book a train.", isFinal: true, start: 0, end: 3, now: at(3))
        _ = d.tick(now: at(4.5))
        #expect(d.tick(now: at(7.5)) == [.send(agent: "Atlas", command: "cancel my trip and book a train.")])
    }

    @Test func commandEndingInCancelStops() {
        var d = detector()
        let events = [
            d.ingest(text: "Atlas, delete it", isFinal: false, start: 0, end: 1, now: at(1)),
            d.ingest(text: "Atlas, delete it, cancel", isFinal: false, start: 0, end: 2, now: at(2)),
        ].flatMap { $0 }
        #expect(events.last == .cancelled(agent: "Atlas"))
    }

    @Test func punctuationFixDoesNotRestartCountdown() {
        var d = detector()
        _ = d.ingest(text: "Atlas fix it", isFinal: false, start: 0, end: 1, now: at(1))
        _ = d.tick(now: at(2.5))
        #expect(d.ingest(text: "Atlas, fix it.", isFinal: true, start: 0, end: 1, now: at(3)) == [])
        #expect(d.tick(now: at(5.5)) == [.send(agent: "Atlas", command: "fix it.")])
    }

    @Test func newSpeechDuringCountdownReopensCapture() {
        var d = detector()
        _ = d.ingest(text: "Atlas, fix it.", isFinal: true, start: 0, end: 1, now: at(1))
        _ = d.tick(now: at(2.5))
        let events = d.ingest(text: "And push it.", isFinal: true, start: 3, end: 4, now: at(4))
        #expect(events == [.updated(agent: "Atlas", command: "fix it. And push it.")])
        #expect(d.tick(now: at(5)) == [])
    }

    @Test func nameAloneGivesUpAfterWait() {
        var d = detector()
        #expect(d.ingest(text: "Atlas.", isFinal: true, start: 0, end: 1, now: at(1)) == [.heard(agent: "Atlas")])
        #expect(d.tick(now: at(5)) == [])
        #expect(d.tick(now: at(6)) == [.cancelled(agent: "Atlas")])
    }

    @Test func audioFromBeforeASendIsIgnored() {
        var d = detector()
        _ = d.ingest(text: "Atlas, fix it", isFinal: false, start: 0, end: 2, now: at(2))
        _ = d.tick(now: at(3.5))
        _ = d.tick(now: at(6.5))
        #expect(d.ingest(text: "Atlas, fix it.", isFinal: true, start: 0, end: 2, now: at(7)) == [])
    }

    @Test func noNamesNeverFires() {
        var d = PhraseDetector(config: IntercomConfig(agents: []))
        #expect(d.ingest(text: "Atlas, go.", isFinal: true, start: 0, end: 1, now: at(1)) == [])
    }
}

@Suite struct ConfigTests {
    @Test func missingFieldsAreReported() {
        let config = IntercomConfig(agents: [
            Agent(name: "A", tool: .claude),
            Agent(name: "B", tool: .webhook, url: "http://example.com"),
            Agent(name: "C", tool: .command),
            Agent(name: "Cancel", tool: .command, run: ["/bin/echo"]),
            Agent(name: "D", aliases: ["c"], tool: .command, run: ["/bin/echo"]),
        ])
        let problems = config.problems()
        #expect(problems.contains { $0.hasPrefix("A: add a session") })
        #expect(problems.contains { $0.hasPrefix("A: add the session folder") })
        #expect(problems.contains { $0.hasPrefix("B: the url") })
        #expect(problems.contains { $0.hasPrefix("C: add a run") })
        #expect(problems.contains { $0.contains("cancel word") })
        #expect(problems.contains { $0.contains("used two times") })
    }

    @Test func aliasUsedByTwoAgentsIsReported() {
        let config = IntercomConfig(agents: [
            Agent(name: "A", aliases: ["same"], tool: .command, run: ["/bin/echo"]),
            Agent(name: "B", aliases: ["Same"], tool: .command, run: ["/bin/echo"]),
        ])
        #expect(config.problems().contains { $0.contains("used two times") })
    }

    @Test func disabledAgentsAreNotChecked() {
        #expect(IntercomConfig(agents: [Agent(name: "A", enabled: false, tool: .claude)]).problems().isEmpty)
    }

    @Test func webhookNeedsHttpsOrLocalhost() {
        #expect(IntercomConfig.isAllowedWebhook("https://example.com/x"))
        #expect(IntercomConfig.isAllowedWebhook("http://localhost:8080/x"))
        #expect(!IntercomConfig.isAllowedWebhook("http://example.com/x"))
        #expect(!IntercomConfig.isAllowedWebhook("ftp://example.com/x"))
        #expect(!IntercomConfig.isAllowedWebhook(nil))
    }

    @Test func exampleFileDecodes() throws {
        let path = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
            .appendingPathComponent("Resources/intercom.example.json").path
        let config = try IntercomConfig.load(path: path)
        #expect(config.enabledAgents.isEmpty)
        #expect(config.agents.map(\.name).contains("Grok bot"))
    }
}

@Suite struct DeliveryTests {
    @Test func claudeUsesSessionAutoModeAndGuardsText() throws {
        let agent = Agent(name: "A", tool: .claude, session: "s", folder: "/tmp")
        #expect(
            try agent.delivery(for: "--help") == .process(
                tool: "claude", arguments: ["-p", "--resume", "s", "--permission-mode", "auto", "--", "--help"],
                folder: "/tmp"))
    }

    @Test func codexUsesSessionAutoReviewAndGuardsText() throws {
        let agent = Agent(name: "A", tool: .codex, session: "s", folder: "/tmp")
        #expect(
            try agent.delivery(for: "hi") == .process(
                tool: "codex",
                arguments: ["exec", "--approve-for-me", "resume", "--skip-git-repo-check", "s", "--", "hi"],
                folder: "/tmp"))
    }

    @Test func commandAppendsTextAsOneArgument() throws {
        let agent = Agent(name: "A", tool: .command, run: ["/bin/echo", "-n"])
        #expect(
            try agent.delivery(for: "a; rm -rf b") == .process(
                tool: "/bin/echo", arguments: ["-n", "a; rm -rf b"], folder: nil))
    }

    @Test func webhookSendsNameAndText() throws {
        let agent = Agent(name: "A", tool: .webhook, url: "https://example.com/x", headers: ["K": "V"])
        guard case .http(let url, let headers, let body) = try agent.delivery(for: "hi") else {
            Issue.record("expected http")
            return
        }
        #expect(url.absoluteString == "https://example.com/x")
        #expect(headers == ["K": "V"])
        #expect(String(decoding: body, as: UTF8.self) == #"{"agent":"A","text":"hi"}"#)
    }

    @Test func commandRunsAndSameAgentRunsInOrder() async throws {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        let agent = Agent(
            name: "A", tool: .command, folder: folder.path,
            run: ["/bin/sh", "-c", "sleep \"$0\"; echo \"$0\" >> order.txt"])
        let dispatcher = Dispatcher()
        async let first = dispatcher.send("0.3", to: agent)
        try await Task.sleep(for: .milliseconds(50))
        async let second = dispatcher.send("0", to: agent)
        let results = await [first, second]
        #expect(results.map(\.succeeded) == [true, true])
        let order = try String(contentsOf: folder.appendingPathComponent("order.txt"), encoding: .utf8)
        #expect(order == "0.3\n0\n")
    }

    @Test func failedCommandReportsFailure() async {
        let result = await Dispatcher().send("x", to: Agent(name: "A", tool: .command, run: ["/usr/bin/false"]))
        #expect(!result.succeeded)
    }

    @Test func missingToolReportsFailure() async {
        let result = await Dispatcher().send("x", to: Agent(name: "A", tool: .command, run: ["no-such-tool-here"]))
        #expect(!result.succeeded)
        #expect(result.output.contains("Could not find"))
    }
}
