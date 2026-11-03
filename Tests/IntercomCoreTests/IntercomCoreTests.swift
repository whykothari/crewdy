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

    @Test func newSpeechJoinedToAnOpenSegmentSendsOnlyNewWords() {
        var d = detector()
        _ = d.ingest(text: "Atlas, write a note.", isFinal: false, start: 0, end: 2, now: at(2))
        _ = d.tick(now: at(3.5))
        #expect(d.tick(now: at(6.5)) == [.send(agent: "Atlas", command: "write a note.")])
        let joined = HeardText(
            text: "Atlas, write a note. Atlas, push it.", isFinal: true, start: 0, end: 12,
            spans: [
                .init(text: "Atlas, write a note.", end: 2), .init(text: " ", end: nil),
                .init(text: "Atlas, push it.", end: 12),
            ])
        #expect(d.ingest(joined, now: at(12)).first == .heard(agent: "Atlas"))
        _ = d.tick(now: at(13.5))
        #expect(d.tick(now: at(16.5)) == [.send(agent: "Atlas", command: "push it.")])
    }

    @Test func resultWithOnlyOldWordsIsIgnored() {
        var d = detector()
        _ = d.ingest(text: "Atlas, go.", isFinal: false, start: 0, end: 2, now: at(2))
        _ = d.tick(now: at(3.5))
        _ = d.tick(now: at(6.5))
        let old = HeardText(
            text: "Atlas, go.", isFinal: true, start: 0, end: 2, spans: [.init(text: "Atlas, go.", end: 2)])
        #expect(d.ingest(old, now: at(7)) == [])
    }

    @Test func resultWithNoTimesStillWorks() {
        var d = detector()
        let plain = HeardText(text: "Atlas, go.", isFinal: true, start: 0, end: 2)
        #expect(d.ingest(plain, now: at(2)).first == .heard(agent: "Atlas"))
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
        #expect(!config.agents.contains { $0.tool == .claude || $0.tool == .codex })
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

    @Test func openClaudeSessionIsNotSent() async {
        let dispatcher = Dispatcher(openClaudeSessions: { [OpenClaudeSession(sessionId: "s")] })
        let result = await dispatcher.send("hi", to: Agent(name: "A", tool: .claude, session: "s", folder: "/tmp"))
        #expect(!result.succeeded)
        #expect(result.output.contains("open in a window"))
    }

    @Test func failedOpenCheckStopsTheSend() async {
        let dispatcher = Dispatcher(openClaudeSessions: { throw IntercomError.sessionCheckFailed("no list") })
        let result = await dispatcher.send("hi", to: Agent(name: "A", tool: .claude, session: "s", folder: "/tmp"))
        #expect(!result.succeeded)
        #expect(result.output.contains("no list"))
    }

    @Test func otherToolsSkipTheOpenCheck() async {
        let dispatcher = Dispatcher(openClaudeSessions: { throw IntercomError.sessionCheckFailed("no list") })
        let result = await dispatcher.send("x", to: Agent(name: "A", tool: .command, run: ["/bin/echo"]))
        #expect(result.succeeded)
    }
}

private func temporaryFolder() throws -> URL {
    let folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    return folder
}

@Suite struct SessionStoreTests {
    private let session = NamedSession(
        name: "Atlas", aliases: ["At last"], tool: .claude, sessionID: "id-1", title: "Login work", folder: "/tmp/a")

    @Test func savedSessionSurvivesReopen() throws {
        let folder = try temporaryFolder()
        defer { try? FileManager.default.removeItem(at: folder) }
        let path = folder.appendingPathComponent("nested/intercom.sqlite").path
        try SessionStore(path: path).save(session)
        #expect(try SessionStore(path: path).all() == [session])
        let permissions = try FileManager.default.attributesOfItem(atPath: path)[.posixPermissions] as? Int
        #expect(permissions == 0o600)
    }

    @Test func sameNameInAnyCaseIsRefused() throws {
        let folder = try temporaryFolder()
        defer { try? FileManager.default.removeItem(at: folder) }
        let store = try SessionStore(path: folder.appendingPathComponent("db.sqlite").path)
        try store.save(session)
        var copy = session
        copy.name = "ATLAS"
        #expect(throws: SessionStoreError.self) { try store.save(copy) }
        #expect(try store.all().count == 1)
    }

    @Test func textWithQuotesIsStoredAsData() throws {
        let folder = try temporaryFolder()
        defer { try? FileManager.default.removeItem(at: folder) }
        let store = try SessionStore(path: folder.appendingPathComponent("db.sqlite").path)
        var odd = session
        odd.name = "Rob'); DROP TABLE sessions;--"
        try store.save(odd)
        #expect(try store.all().map(\.name) == [odd.name])
        try store.remove(name: odd.name)
        #expect(try store.all().isEmpty)
    }

    @Test func renameKeepsTheSessionAndChangesTheName() throws {
        let folder = try temporaryFolder()
        defer { try? FileManager.default.removeItem(at: folder) }
        let store = try SessionStore(path: folder.appendingPathComponent("db.sqlite").path)
        try store.save(session)
        try store.rename("Atlas", to: "Juno", aliases: ["June"])
        var expected = session
        expected.name = "Juno"
        expected.aliases = ["June"]
        #expect(try store.all() == [expected])
    }

    @Test func renameToATakenNameIsRefused() throws {
        let folder = try temporaryFolder()
        defer { try? FileManager.default.removeItem(at: folder) }
        let store = try SessionStore(path: folder.appendingPathComponent("db.sqlite").path)
        try store.save(session)
        var other = session
        other.name = "Juno"
        try store.save(other)
        #expect(throws: SessionStoreError.self) { try store.rename("Juno", to: "atlas", aliases: []) }
        #expect(try store.all().map(\.name) == ["Atlas", "Juno"])
    }

    @Test func renameOfAMissingNameIsRefused() throws {
        let folder = try temporaryFolder()
        defer { try? FileManager.default.removeItem(at: folder) }
        let store = try SessionStore(path: folder.appendingPathComponent("db.sqlite").path)
        #expect(throws: SessionStoreError.self) { try store.rename("Atlas", to: "Juno", aliases: []) }
    }

    @Test func renameChecksSkipTheOldNameOnly() {
        let config = IntercomConfig(agents: [session.agent, Agent(name: "Dot", tool: .command, run: ["/bin/echo"])])
        var renamed = session
        renamed.name = "ATLAS"
        #expect(config.problems(renaming: "Atlas", to: renamed).isEmpty)
        renamed.name = "dot"
        #expect(config.problems(renaming: "Atlas", to: renamed).contains { $0.contains("used two times") })
        renamed.name = ""
        #expect(!config.problems(renaming: "Atlas", to: renamed).isEmpty)
    }

    @Test func sessionNameCannotRepeatABotName() {
        let bots = IntercomConfig(agents: [Agent(name: "atlas", tool: .command, run: ["/bin/echo"])])
        #expect(bots.adding(sessions: [session]).problems().contains { $0.contains("used two times") })
    }

    @Test func sessionBecomesAnAgentWithItsID() {
        let agent = session.agent
        #expect(agent.session == "id-1")
        #expect(agent.aliases == ["At last"])
        #expect(agent.folder == "/tmp/a")
    }

    @Test func configFileRefusesEnabledSessions() throws {
        let folder = try temporaryFolder()
        defer { try? FileManager.default.removeItem(at: folder) }
        let file = folder.appendingPathComponent("config.json")
        try Data(#"{"agents":[{"name":"A","tool":"claude","session":"s","folder":"/tmp"}]}"#.utf8).write(to: file)
        #expect(throws: IntercomError.self) { try IntercomConfig.load(path: file.path) }
    }
}

@Suite struct ClaudeActivityTests {
    @Test func listingKeepsEveryRowAndIgnoresOtherFields() throws {
        let listing = #"""
            [{"id":"a","sessionId":"a","kind":"background","state":"blocked"},
             {"pid":1,"sessionId":"a","kind":"interactive","status":"idle","name":"Fix","cwd":"/work"}]
            """#
        #expect(
            try ClaudeActivity.parse(Data(listing.utf8)) == [
                OpenClaudeSession(sessionId: "a"), OpenClaudeSession(sessionId: "a", name: "Fix", cwd: "/work"),
            ])
    }

    @Test func unknownListingIsAnError() {
        #expect(throws: (any Error).self) { try ClaudeActivity.parse(Data(#"{"sessions":[]}"#.utf8)) }
    }

    private let now = Date(timeIntervalSince1970: 100_000)

    private func found(_ tool: AgentTool, _ id: String, minutesAgo: Double) -> FoundSession {
        FoundSession(
            tool: tool, sessionID: id, title: id, folder: "/work", updated: now.addingTimeInterval(-minutesAgo * 60))
    }

    @Test func activeSessionsComeFirst() {
        let sessions = [found(.claude, "closed", minutesAgo: 1), found(.claude, "open", minutesAgo: 90)]
        let marked = SessionFinder.markingActive(sessions, open: [OpenClaudeSession(sessionId: "open")], now: now)
        #expect(marked.map(\.sessionID) == ["open", "closed"])
        #expect(marked.map(\.isActive) == [true, false])
    }

    @Test func codexIsActiveOnlyAfterARecentWrite() {
        let sessions = [found(.codex, "new", minutesAgo: 5), found(.codex, "old", minutesAgo: 30)]
        let marked = SessionFinder.markingActive(sessions, open: [], now: now)
        #expect(marked.map(\.isActive) == [true, false])
    }

    @Test func openSessionOutsideTheRecentListIsAddedOnce() {
        let open = [
            OpenClaudeSession(sessionId: "far"), OpenClaudeSession(sessionId: "far", name: "Far work", cwd: "/far"),
            OpenClaudeSession(sessionId: "near"),
        ]
        let marked = SessionFinder.markingActive([found(.claude, "near", minutesAgo: 1)], open: open, now: now)
        #expect(marked.map(\.sessionID).sorted() == ["far", "near"])
        #expect(marked.map(\.isActive) == [true, true])
    }

    @Test func sameIDInCodexDoesNotHideAnOpenClaudeSession() {
        let marked = SessionFinder.markingActive(
            [found(.codex, "same", minutesAgo: 60)], open: [OpenClaudeSession(sessionId: "same")], now: now)
        #expect(marked.map(\.tool) == [.claude, .codex])
    }
}

@Suite struct SessionFinderTests {
    private func write(_ lines: [String], to path: String, in home: URL) throws {
        let file = home.appendingPathComponent(path)
        try FileManager.default.createDirectory(
            at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
        try Data(lines.joined(separator: "\n").utf8).write(to: file)
    }

    @Test func findsClaudeSessionWithFolderAndNewestTitle() throws {
        let home = try temporaryFolder()
        defer { try? FileManager.default.removeItem(at: home) }
        try write(
            [
                #"{"type":"user","cwd":"/work/app"}"#, #"{"type":"custom-title","customTitle":"Old"}"#,
                #"{"type":"custom-title","customTitle":"New"}"#, "not json",
            ], to: ".claude/projects/app/abc.jsonl", in: home)
        #expect(
            SessionFinder.recent(home: home).map { [$0.sessionID, $0.title, $0.folder] } == [["abc", "New", "/work/app"]])
    }

    @Test func claudeSessionWithNoTitleShowsLastPrompt() throws {
        let home = try temporaryFolder()
        defer { try? FileManager.default.removeItem(at: home) }
        try write(
            [#"{"cwd":"/work/app"}"#, #"{"type":"last-prompt","lastPrompt":"fix the login"}"#],
            to: ".claude/projects/app/abc.jsonl", in: home)
        #expect(SessionFinder.recent(home: home).map(\.title) == ["fix the login"])
    }

    @Test func findsCodexSessionWithIndexTitle() throws {
        let home = try temporaryFolder()
        defer { try? FileManager.default.removeItem(at: home) }
        try write([#"{"id":"t1","thread_name":"Named"}"#], to: ".codex/session_index.jsonl", in: home)
        try write(
            [#"{"type":"session_meta","payload":{"id":"t1","cwd":"/work/b"}}"#],
            to: ".codex/sessions/2026/11/02/rollout-t1.jsonl", in: home)
        let found = SessionFinder.recent(home: home)
        #expect(found.map(\.tool) == [.codex])
        #expect(found.map(\.title) == ["Named"])
        #expect(found.map(\.folder) == ["/work/b"])
    }

    @Test func codexBatchRunsAreSkipped() throws {
        let home = try temporaryFolder()
        defer { try? FileManager.default.removeItem(at: home) }
        try write([], to: ".codex/session_index.jsonl", in: home)
        try write(
            [#"{"type":"session_meta","payload":{"id":"batch","cwd":"/work/b","originator":"codex_exec"}}"#],
            to: ".codex/sessions/2026/11/02/rollout-batch.jsonl", in: home)
        try write(
            [#"{"type":"session_meta","payload":{"id":"mine","cwd":"/work/b","originator":"codex_cli_rs"}}"#],
            to: ".codex/sessions/2026/11/02/rollout-mine.jsonl", in: home)
        #expect(SessionFinder.recent(home: home).map(\.sessionID) == ["mine"])
    }

    @Test func missingFoldersGiveAnEmptyList() throws {
        let home = try temporaryFolder()
        defer { try? FileManager.default.removeItem(at: home) }
        #expect(SessionFinder.recent(home: home).isEmpty)
    }

    @Test func largeFileKeepsHeadFolderAndTailTitle() throws {
        let home = try temporaryFolder()
        defer { try? FileManager.default.removeItem(at: home) }
        let filler = #"{"type":"assistant","text":"\#(String(repeating: "x", count: 4000))"}"#
        try write(
            [#"{"cwd":"/work/big"}"#] + Array(repeating: filler, count: 200)
                + [#"{"type":"custom-title","customTitle":"Last"}"#],
            to: ".claude/projects/big/huge.jsonl", in: home)
        #expect(SessionFinder.recent(home: home).map { [$0.title, $0.folder] } == [["Last", "/work/big"]])
    }
}

@Suite struct WakeDeviceTests {
    @Test func countsOnlyExactWakeLines() {
        var parser = WakeLineParser()
        #expect(parser.feed(Data("WAKE\nboot ok\nWAKEUP\nwake\nWAKE\r\n".utf8)) == 2)
    }

    @Test func lineCanArriveInParts() {
        var parser = WakeLineParser()
        #expect(parser.feed(Data("WA".utf8)) == 0)
        #expect(parser.feed(Data("KE".utf8)) == 0)
        #expect(parser.feed(Data("\n".utf8)) == 1)
    }

    @Test func noiseCannotFillMemoryOrFakeAWake() {
        var parser = WakeLineParser()
        #expect(parser.feed(Data(repeating: 0xFF, count: 100_000)) == 0)
        #expect(parser.feed(Data("\nWAKE\n".utf8)) == 1)
    }

    @Test func findsDeviceByPattern() throws {
        let folder = try temporaryFolder()
        defer { try? FileManager.default.removeItem(at: folder) }
        #expect(WakeDeviceReader.firstMatch(pattern: "\(folder.path)/cu.usbmodem*") == nil)
        FileManager.default.createFile(atPath: folder.appendingPathComponent("cu.other").path, contents: nil)
        FileManager.default.createFile(atPath: folder.appendingPathComponent("cu.usbmodem1").path, contents: nil)
        let match = try #require(WakeDeviceReader.firstMatch(pattern: "\(folder.path)/cu.usbmodem*"))
        #expect(match.hasSuffix("/cu.usbmodem1"))
    }

    @Test func readerReportsWakeFromADevice() async throws {
        let folder = try temporaryFolder()
        defer { try? FileManager.default.removeItem(at: folder) }
        let path = folder.appendingPathComponent("wake-pipe").path
        #expect(mkfifo(path, 0o600) == 0)
        let (wakes, wakeWriter) = AsyncStream.makeStream(of: Void.self)
        let reader = WakeDeviceReader(pattern: path, onConnectedChange: { _ in }, onWake: { wakeWriter.yield() })
        reader.start()
        defer { reader.stop() }
        Thread.detachNewThread {
            if let writer = FileHandle(forWritingAtPath: path) {
                writer.write(Data("boot ok\nWAKE\n".utf8))
                try? writer.close()
            }
        }
        var iterator = wakes.makeAsyncIterator()
        await iterator.next()
    }

    @Test func detectorReportsIdle() {
        var d = PhraseDetector(config: IntercomConfig(agents: [Agent(name: "Atlas", tool: .command, run: ["/bin/echo"])]))
        #expect(d.isIdle)
        _ = d.ingest(text: "Atlas, go", isFinal: true, start: 0, end: 1, now: start)
        #expect(!d.isIdle)
    }

    @Test func oldConfigGetsWakeDefaults() throws {
        let config = try JSONDecoder().decode(IntercomConfig.self, from: Data(#"{"agents":[]}"#.utf8))
        #expect(config.listenSeconds == 10)
        #expect(config.wakeDevice == "/dev/cu.usbmodem*")
    }
}
