import Foundation

public struct FoundSession: Sendable, Equatable, Identifiable {
    public var tool: AgentTool
    public var sessionID: String
    public var title: String
    public var folder: String
    public var updated: Date
    public var isActive = false

    public var id: String { "\(tool.rawValue):\(sessionID)" }
}

/// One row of `claude agents --json`. A session can have two rows, and other fields are not needed.
public struct OpenClaudeSession: Sendable, Equatable, Decodable {
    public var sessionId: String
    public var name: String?
    public var cwd: String?

    public init(sessionId: String, name: String? = nil, cwd: String? = nil) {
        self.sessionId = sessionId
        self.name = name
        self.cwd = cwd
    }
}

public enum ClaudeActivity {
    private static let timeoutSeconds = 15.0

    public static func parse(_ listing: Data) throws -> [OpenClaudeSession] {
        try JSONDecoder().decode([OpenClaudeSession].self, from: listing)
    }

    /// Blocks until the CLI replies, so call it away from the main actor.
    public static func open() throws -> [OpenClaudeSession] {
        guard let executable = ToolLocator.find("claude") else { throw IntercomError.toolNotFound("claude") }
        let process = Process()
        process.executableURL = URL(fileURLWithPath: executable)
        process.arguments = ["agents", "--json"]
        process.environment = ToolLocator.environment(for: executable)
        process.standardInput = FileHandle.nullDevice
        process.standardError = FileHandle.nullDevice
        let pipe = Pipe()
        process.standardOutput = pipe
        try process.run()
        DispatchQueue.global().asyncAfter(deadline: .now() + timeoutSeconds) { [process] in
            if process.isRunning { process.terminate() }
        }
        let listing = pipe.fileHandleForReading.readDataToEndOfFile()
        process.waitUntilExit()
        guard process.terminationStatus == 0 else {
            throw IntercomError.sessionCheckFailed("claude agents ended with status \(process.terminationStatus).")
        }
        do {
            return try parse(listing)
        } catch {
            throw IntercomError.sessionCheckFailed("the list has an unknown format.")
        }
    }
}

/// Lists recent sessions so that the user can pick one to name.
/// Neither tool documents these files. A session that cannot be read is skipped, so a format change gives a
/// shorter list and not a crash.
public enum SessionFinder {
    private static let limit = 60
    private static let scanBytes = 256 * 1024
    private static let batchMarkerBytes = 4096
    // Codex has no list of open sessions, so a recent write is the best sign that one is in use.
    private static let codexActiveSeconds = 15.0 * 60

    public static func recent(home: URL = FileManager.default.homeDirectoryForCurrentUser) -> [FoundSession] {
        // Each tool has its own limit, so frequent Codex runs cannot push all Claude sessions off the list.
        (claudeSessions(home: home) + codexSessions(home: home)).sorted { $0.updated > $1.updated }
    }

    /// Puts active sessions first. An open Claude session that is not in the recent list is added from its row.
    public static func markingActive(_ found: [FoundSession], open: [OpenClaudeSession], now: Date) -> [FoundSession] {
        let openIDs = Set(open.map(\.sessionId))
        var marked = found.map { session in
            var session = session
            session.isActive =
                session.tool == .claude
                ? openIDs.contains(session.sessionID)
                : now.timeIntervalSince(session.updated) < codexActiveSeconds
            return session
        }
        var known = Set(marked.filter { $0.tool == .claude }.map(\.sessionID))
        for row in open where known.insert(row.sessionId).inserted {
            marked.append(
                FoundSession(
                    tool: .claude, sessionID: row.sessionId, title: row.name ?? "", folder: row.cwd ?? "", updated: now,
                    isActive: true))
        }
        return marked.sorted { ($0.isActive ? 1 : 0, $0.updated) > ($1.isActive ? 1 : 0, $1.updated) }
    }

    static func claudeSessions(home: URL) -> [FoundSession] {
        let manager = FileManager.default
        let projects = home.appendingPathComponent(".claude/projects")
        let folders = (try? manager.contentsOfDirectory(at: projects, includingPropertiesForKeys: nil)) ?? []
        let files = folders.flatMap { folder in
            ((try? manager.contentsOfDirectory(at: folder, includingPropertiesForKeys: [.contentModificationDateKey]))
                ?? []).filter { $0.pathExtension == "jsonl" }
        }
        let dated = files.map { (file: $0, updated: modified($0)) }.sorted { $0.updated > $1.updated }.prefix(limit)
        return dated.compactMap { entry in
            let lines = headAndTailLines(of: entry.file)
            var folder: String?
            var title: String?
            var agentName: String?
            var lastPrompt: String?
            for line in lines {
                guard let object = jsonObject(line) else { continue }
                if folder == nil { folder = object["cwd"] as? String }
                if let value = object["customTitle"] as? String { title = value }
                if let value = object["agentName"] as? String { agentName = value }
                if let value = object["lastPrompt"] as? String { lastPrompt = value }
            }
            guard let folder else { return nil }
            // Most sessions have no title, and the last prompt is the best way to recognize one.
            let label = title ?? agentName ?? lastPrompt.map { String($0.prefix(60)) } ?? ""
            return FoundSession(
                tool: .claude, sessionID: entry.file.deletingPathExtension().lastPathComponent, title: label,
                folder: folder, updated: entry.updated)
        }
    }

    static func codexSessions(home: URL) -> [FoundSession] {
        let index = home.appendingPathComponent(".codex/session_index.jsonl")
        guard let text = try? String(contentsOf: index, encoding: .utf8) else { return [] }
        var titles: [String: String] = [:]
        for line in text.split(separator: "\n") {
            guard let object = jsonObject(String(line)), let id = object["id"] as? String else { continue }
            titles[id] = object["thread_name"] as? String
        }
        let root = home.appendingPathComponent(".codex/sessions")
        guard
            let walker = FileManager.default.enumerator(
                at: root, includingPropertiesForKeys: [.contentModificationDateKey])
        else { return [] }
        let files = walker.compactMap { $0 as? URL }.filter { $0.pathExtension == "jsonl" }
        // A script can start thousands of `codex exec` runs, which would fill the list and all look active.
        let dated = files.map { (file: $0, updated: modified($0)) }.sorted { $0.updated > $1.updated }
            .lazy.filter { !isBatchRun($0.file) }.prefix(limit)
        return dated.compactMap { entry in
            guard let first = headAndTailLines(of: entry.file).first, let object = jsonObject(first),
                let payload = object["payload"] as? [String: Any], let id = payload["id"] as? String,
                let folder = payload["cwd"] as? String
            else { return nil }
            return FoundSession(
                tool: .codex, sessionID: id, title: titles[id] ?? "", folder: folder, updated: entry.updated)
        }
    }

    private static func isBatchRun(_ url: URL) -> Bool {
        guard let handle = try? FileHandle(forReadingFrom: url) else { return false }
        defer { try? handle.close() }
        let start = (try? handle.read(upToCount: batchMarkerBytes)) ?? Data()
        return String(decoding: start, as: UTF8.self).contains(#""originator":"codex_exec""#)
    }

    private static func modified(_ url: URL) -> Date {
        (try? url.resourceValues(forKeys: [.contentModificationDateKey]).contentModificationDate) ?? .distantPast
    }

    private static func jsonObject(_ line: String) -> [String: Any]? {
        (try? JSONSerialization.jsonObject(with: Data(line.utf8))) as? [String: Any]
    }

    // Sessions can reach hundreds of megabytes. The folder is near the start and the newest title is near the end.
    private static func headAndTailLines(of url: URL) -> [String] {
        guard let handle = try? FileHandle(forReadingFrom: url) else { return [] }
        defer { try? handle.close() }
        let size = (try? handle.seekToEnd()) ?? 0
        try? handle.seek(toOffset: 0)
        let head = (try? handle.read(upToCount: scanBytes)) ?? Data()
        var lines = wholeLines(head, dropFirst: false)
        if size > UInt64(scanBytes) {
            try? handle.seek(toOffset: max(UInt64(scanBytes), size - UInt64(scanBytes)))
            lines += wholeLines((try? handle.readToEnd()) ?? Data(), dropFirst: true)
        }
        return lines
    }

    // A line cut by the read window is not valid JSON, so it is skipped by the parser or dropped here.
    private static func wholeLines(_ data: Data, dropFirst: Bool) -> [String] {
        let lines = String(decoding: data, as: UTF8.self).split(separator: "\n").map(String.init)
        return dropFirst ? Array(lines.dropFirst()) : lines
    }
}
