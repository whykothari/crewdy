import Foundation
import SQLite3

public struct NamedSession: Sendable, Equatable, Identifiable {
    public var name: String
    public var aliases: [String]
    public var tool: AgentTool
    public var sessionID: String
    public var title: String
    public var folder: String

    public var id: String { name }

    public init(
        name: String, aliases: [String] = [], tool: AgentTool, sessionID: String, title: String = "", folder: String
    ) {
        self.name = name
        self.aliases = aliases
        self.tool = tool
        self.sessionID = sessionID
        self.title = title
        self.folder = folder
    }

    public var agent: Agent {
        Agent(name: name, aliases: aliases, tool: tool, session: sessionID, folder: folder)
    }
}

public enum SessionStoreError: LocalizedError, Equatable {
    case database(String)

    public var errorDescription: String? {
        switch self {
        case .database(let message): "Session database: \(message)"
        }
    }
}

/// Saved spoken names for Claude and Codex sessions, in one SQLite file on this Mac.
public final class SessionStore: @unchecked Sendable {
    public static var defaultPath: String {
        expandTilde("~/Library/Application Support/Intercom/intercom.sqlite")
    }

    private static let transient = unsafeBitCast(-1, to: sqlite3_destructor_type.self)
    private let lock = NSLock()
    private var database: OpaquePointer?

    public init(path: String = defaultPath) throws {
        let folder = URL(fileURLWithPath: path).deletingLastPathComponent()
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        guard sqlite3_open(path, &database) == SQLITE_OK else { throw failure() }
        // The file links spoken names to private session ids and folders.
        try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: path)
        try execute(
            """
            CREATE TABLE IF NOT EXISTS sessions (
                name TEXT PRIMARY KEY COLLATE NOCASE,
                aliases TEXT NOT NULL,
                tool TEXT NOT NULL CHECK (tool IN ('claude', 'codex')),
                session_id TEXT NOT NULL,
                title TEXT NOT NULL,
                folder TEXT NOT NULL
            )
            """)
    }

    deinit { sqlite3_close(database) }

    public func all() throws -> [NamedSession] {
        try lock.withLock {
            let statement = try prepare(
                "SELECT name, aliases, tool, session_id, title, folder FROM sessions ORDER BY name COLLATE NOCASE")
            defer { sqlite3_finalize(statement) }
            var sessions: [NamedSession] = []
            while sqlite3_step(statement) == SQLITE_ROW {
                let aliases = (try? JSONDecoder().decode([String].self, from: Data(text(statement, 1).utf8))) ?? []
                guard let tool = AgentTool(rawValue: text(statement, 2)) else { continue }
                sessions.append(
                    NamedSession(
                        name: text(statement, 0), aliases: aliases, tool: tool, sessionID: text(statement, 3),
                        title: text(statement, 4), folder: text(statement, 5)))
            }
            return sessions
        }
    }

    public func save(_ session: NamedSession) throws {
        let aliases = String(decoding: try JSONEncoder().encode(session.aliases), as: UTF8.self)
        try lock.withLock {
            let statement = try prepare(
                "INSERT INTO sessions (name, aliases, tool, session_id, title, folder) VALUES (?, ?, ?, ?, ?, ?)")
            defer { sqlite3_finalize(statement) }
            let values = [session.name, aliases, session.tool.rawValue, session.sessionID, session.title, session.folder]
            for (index, value) in values.enumerated() {
                sqlite3_bind_text(statement, Int32(index + 1), value, -1, Self.transient)
            }
            guard sqlite3_step(statement) == SQLITE_DONE else { throw failure() }
        }
    }

    public func rename(_ name: String, to newName: String, aliases: [String]) throws {
        let encoded = String(decoding: try JSONEncoder().encode(aliases), as: UTF8.self)
        try lock.withLock {
            let statement = try prepare("UPDATE sessions SET name = ?, aliases = ? WHERE name = ?")
            defer { sqlite3_finalize(statement) }
            for (index, value) in [newName, encoded, name].enumerated() {
                sqlite3_bind_text(statement, Int32(index + 1), value, -1, Self.transient)
            }
            guard sqlite3_step(statement) == SQLITE_DONE else { throw failure() }
            guard sqlite3_changes(database) == 1 else { throw SessionStoreError.database("no session is named \(name)") }
        }
    }

    public func remove(name: String) throws {
        try lock.withLock {
            let statement = try prepare("DELETE FROM sessions WHERE name = ?")
            defer { sqlite3_finalize(statement) }
            sqlite3_bind_text(statement, 1, name, -1, Self.transient)
            guard sqlite3_step(statement) == SQLITE_DONE else { throw failure() }
        }
    }

    private func execute(_ sql: String) throws {
        guard sqlite3_exec(database, sql, nil, nil, nil) == SQLITE_OK else { throw failure() }
    }

    private func prepare(_ sql: String) throws -> OpaquePointer? {
        var statement: OpaquePointer?
        guard sqlite3_prepare_v2(database, sql, -1, &statement, nil) == SQLITE_OK else { throw failure() }
        return statement
    }

    private func text(_ statement: OpaquePointer?, _ column: Int32) -> String {
        sqlite3_column_text(statement, column).map { String(cString: $0) } ?? ""
    }

    private func failure() -> SessionStoreError {
        .database(database.map { String(cString: sqlite3_errmsg($0)) } ?? "could not open the file")
    }
}

extension IntercomConfig {
    /// Bots come from the config file and sessions come from the database. A name must be unique across both.
    public func adding(sessions: [NamedSession]) -> IntercomConfig {
        var merged = self
        merged.agents = sessions.map(\.agent) + agents
        return merged
    }

    /// The old name must not count, or a change of case alone would look like a duplicate.
    public func problems(renaming name: String, to session: NamedSession) -> [String] {
        var others = self
        others.agents.removeAll { $0.name == name }
        return others.adding(sessions: [session]).problems()
    }
}
