import Foundation

public enum Delivery: Equatable, Sendable {
    case process(tool: String, arguments: [String], folder: String?)
    case http(url: URL, headers: [String: String], body: Data)
}

extension Agent {
    public func delivery(for text: String) throws -> Delivery {
        switch tool {
        case .claude:
            // "--" keeps spoken text from being read as a flag.
            return .process(
                tool: "claude",
                arguments: ["-p", "--resume", session ?? "", "--permission-mode", "auto", "--", text],
                folder: folder.map(expandTilde))
        case .codex:
            return .process(
                tool: "codex",
                arguments: ["exec", "--approve-for-me", "resume", "--skip-git-repo-check", session ?? "", "--", text],
                folder: folder.map(expandTilde))
        case .webhook:
            guard let url = url.flatMap(URL.init(string:)) else {
                throw IntercomError.invalidConfig(["\(name): the url is not valid."])
            }
            let body = try JSONSerialization.data(
                withJSONObject: ["agent": name, "text": text], options: [.sortedKeys])
            return .http(url: url, headers: headers ?? [:], body: body)
        case .command:
            guard let run, let first = run.first else {
                throw IntercomError.invalidConfig(["\(name): add a run command."])
            }
            return .process(tool: first, arguments: Array(run.dropFirst()) + [text], folder: folder.map(expandTilde))
        }
    }
}

public struct DeliveryResult: Sendable, Equatable {
    public var succeeded: Bool
    public var output: String

    public init(succeeded: Bool, output: String) {
        self.succeeded = succeeded
        self.output = output
    }
}

/// Sends one command at a time to each agent. Two writers on one session would corrupt its order.
public actor Dispatcher {
    private static let timeoutSeconds = 30.0 * 60
    private var lastTask: [String: Task<DeliveryResult, Never>] = [:]
    private let openClaudeSessions: @Sendable () async throws -> [OpenClaudeSession]

    public init(
        openClaudeSessions: @escaping @Sendable () async throws -> [OpenClaudeSession] = {
            try await Task.detached { try ClaudeActivity.open() }.value
        }
    ) {
        self.openClaudeSessions = openClaudeSessions
    }

    public func send(_ text: String, to agent: Agent) async -> DeliveryResult {
        let previous = lastTask[agent.name]
        let openClaudeSessions = self.openClaudeSessions
        let task = Task {
            _ = await previous?.value
            do {
                // claude -p on an open session runs a hidden branch in auto mode, and the open window never shows it.
                // If the check fails, the send stops, because a lost send costs less than a hidden run.
                if agent.tool == .claude, try await openClaudeSessions().contains(where: { $0.sessionId == agent.session }) {
                    return DeliveryResult(
                        succeeded: false, output: "Not sent. This session is open in a window. Close it, then say it again.")
                }
                switch try agent.delivery(for: text) {
                case .process(let tool, let arguments, let folder):
                    return try await Self.runProcess(tool: tool, arguments: arguments, folder: folder)
                case .http(let url, let headers, let body):
                    return try await Self.post(url: url, headers: headers, body: body)
                }
            } catch {
                return DeliveryResult(succeeded: false, output: error.localizedDescription)
            }
        }
        lastTask[agent.name] = task
        return await task.value
    }

    private static func post(url: URL, headers: [String: String], body: Data) async throws -> DeliveryResult {
        var request = URLRequest(url: url, timeoutInterval: 60)
        request.httpMethod = "POST"
        request.httpBody = body
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        for (key, value) in headers { request.setValue(value, forHTTPHeaderField: key) }
        let (data, response) = try await URLSession.shared.data(for: request)
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        let text = String(decoding: data.prefix(2000), as: UTF8.self)
        return DeliveryResult(succeeded: (200..<300).contains(status), output: "HTTP \(status) \(text)")
    }

    private static func runProcess(tool: String, arguments: [String], folder: String?) async throws -> DeliveryResult {
        guard let executable = ToolLocator.find(tool) else { throw IntercomError.toolNotFound(tool) }
        let process = Process()
        process.executableURL = URL(fileURLWithPath: executable)
        process.arguments = arguments
        if let folder { process.currentDirectoryURL = URL(fileURLWithPath: folder) }
        process.environment = ToolLocator.environment(for: executable)
        // With an open stdin, the CLIs wait for more prompt text and never start.
        process.standardInput = FileHandle.nullDevice
        let output = OutputTail()
        let pipe = Pipe()
        process.standardOutput = pipe
        process.standardError = pipe
        pipe.fileHandleForReading.readabilityHandler = { output.append($0.availableData) }

        return try await withCheckedThrowingContinuation { continuation in
            process.terminationHandler = { finished in
                pipe.fileHandleForReading.readabilityHandler = nil
                continuation.resume(
                    returning: DeliveryResult(succeeded: finished.terminationStatus == 0, output: output.text))
            }
            do {
                try process.run()
                DispatchQueue.global().asyncAfter(deadline: .now() + timeoutSeconds) { [process] in
                    if process.isRunning { process.terminate() }
                }
            } catch {
                pipe.fileHandleForReading.readabilityHandler = nil
                continuation.resume(throwing: error)
            }
        }
    }
}

private final class OutputTail: @unchecked Sendable {
    private static let limit = 4000
    private let lock = NSLock()
    private var data = Data()

    func append(_ chunk: Data) {
        lock.withLock {
            data.append(chunk)
            if data.count > Self.limit { data = data.suffix(Self.limit) }
        }
    }

    var text: String {
        lock.withLock { String(decoding: data, as: UTF8.self).trimmingCharacters(in: .whitespacesAndNewlines) }
    }
}

/// A menu bar app starts with a minimal PATH and cannot see the tools that a login shell can.
public enum ToolLocator {
    private static var searchFolders: [String] {
        let home = FileManager.default.homeDirectoryForCurrentUser.path
        let nvmRoot = "\(home)/.nvm/versions/node"
        let nvm = ((try? FileManager.default.contentsOfDirectory(atPath: nvmRoot)) ?? [])
            .sorted { $0.compare($1, options: .numeric) == .orderedDescending }
            .map { "\(nvmRoot)/\($0)/bin" }
        return ["\(home)/.local/bin"] + nvm + ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin"]
    }

    public static func find(_ tool: String) -> String? {
        if tool.contains("/") {
            let path = expandTilde(tool)
            return FileManager.default.isExecutableFile(atPath: path) ? path : nil
        }
        return searchFolders.map { "\($0)/\(tool)" }.first(where: FileManager.default.isExecutableFile(atPath:))
    }

    static func environment(for executable: String) -> [String: String] {
        var environment = ProcessInfo.processInfo.environment
        let folder = (executable as NSString).deletingLastPathComponent
        // Codex is a Node script, so the node next to it must come first.
        environment["PATH"] = ([folder] + searchFolders).joined(separator: ":")
        return environment
    }
}
