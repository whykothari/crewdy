import Foundation

public enum AgentTool: String, Codable, Sendable {
    case claude, codex, webhook, command
}

public struct Agent: Codable, Sendable, Equatable {
    public var name: String
    public var aliases: [String]
    public var enabled: Bool
    public var tool: AgentTool
    public var session: String?
    public var folder: String?
    public var url: String?
    public var headers: [String: String]?
    public var run: [String]?

    public init(
        name: String, aliases: [String] = [], enabled: Bool = true, tool: AgentTool, session: String? = nil, folder: String? = nil,
        url: String? = nil, headers: [String: String]? = nil, run: [String]? = nil
    ) {
        self.name = name
        self.aliases = aliases
        self.enabled = enabled
        self.tool = tool
        self.session = session
        self.folder = folder
        self.url = url
        self.headers = headers
        self.run = run
    }

    public init(from decoder: any Decoder) throws {
        let values = try decoder.container(keyedBy: CodingKeys.self)
        name = try values.decode(String.self, forKey: .name)
        aliases = try values.decodeIfPresent([String].self, forKey: .aliases) ?? []
        enabled = try values.decodeIfPresent(Bool.self, forKey: .enabled) ?? true
        tool = try values.decode(AgentTool.self, forKey: .tool)
        session = try values.decodeIfPresent(String.self, forKey: .session)
        folder = try values.decodeIfPresent(String.self, forKey: .folder)
        url = try values.decodeIfPresent(String.self, forKey: .url)
        headers = try values.decodeIfPresent([String: String].self, forKey: .headers)
        run = try values.decodeIfPresent([String].self, forKey: .run)
    }
}

public struct IntercomConfig: Codable, Sendable, Equatable {
    public var locale: String
    public var silenceSeconds: Double
    public var cancelSeconds: Double
    public var listenSeconds: Double
    public var wakeDevice: String
    public var agents: [Agent]

    public static let defaultWakeDevice = "/dev/cu.usbmodem*"

    public init(
        locale: String = "en-US", silenceSeconds: Double = 1.5, cancelSeconds: Double = 3, listenSeconds: Double = 10,
        wakeDevice: String = defaultWakeDevice, agents: [Agent]
    ) {
        self.locale = locale
        self.silenceSeconds = silenceSeconds
        self.cancelSeconds = cancelSeconds
        self.listenSeconds = listenSeconds
        self.wakeDevice = wakeDevice
        self.agents = agents
    }

    public init(from decoder: any Decoder) throws {
        let values = try decoder.container(keyedBy: CodingKeys.self)
        locale = try values.decodeIfPresent(String.self, forKey: .locale) ?? "en-US"
        silenceSeconds = try values.decodeIfPresent(Double.self, forKey: .silenceSeconds) ?? 1.5
        cancelSeconds = try values.decodeIfPresent(Double.self, forKey: .cancelSeconds) ?? 3
        listenSeconds = try values.decodeIfPresent(Double.self, forKey: .listenSeconds) ?? 10
        wakeDevice = try values.decodeIfPresent(String.self, forKey: .wakeDevice) ?? Self.defaultWakeDevice
        agents = try values.decode([Agent].self, forKey: .agents)
    }

    public static var defaultPath: String { expandTilde("~/.config/intercom/intercom.json") }

    public static func load(path: String = defaultPath) throws -> IntercomConfig {
        let config = try JSONDecoder().decode(IntercomConfig.self, from: Data(contentsOf: URL(fileURLWithPath: path)))
        // Sessions live in the database only, so one name has one source of truth.
        let misplaced = config.enabledAgents.filter { $0.tool == .claude || $0.tool == .codex }.map {
            "\($0.name): save Claude and Codex sessions with Name a session."
        }
        let problems = misplaced + config.problems()
        guard problems.isEmpty else { throw IntercomError.invalidConfig(problems) }
        return config
    }

    public var enabledAgents: [Agent] { agents.filter(\.enabled) }

    public func problems() -> [String] {
        var problems: [String] = []
        var seen = Set<String>()
        for agent in enabledAgents {
            let label = agent.name.isEmpty ? "(no name)" : agent.name
            if agent.name.trimmingCharacters(in: .whitespaces).isEmpty { problems.append("An agent has no name.") }
            for spoken in [agent.name] + agent.aliases {
                let key = spoken.lowercased()
                if key == PhraseDetector.cancelWord { problems.append("\"\(spoken)\" is the cancel word.") }
                if !seen.insert(key).inserted { problems.append("\(spoken): this name is used two times.") }
            }
            switch agent.tool {
            case .claude, .codex:
                if (agent.session ?? "").isEmpty { problems.append("\(label): add a session name.") }
                if (agent.folder ?? "").isEmpty { problems.append("\(label): add the session folder.") }
            case .webhook:
                if !Self.isAllowedWebhook(agent.url) { problems.append("\(label): the url must be https or localhost.") }
            case .command:
                if (agent.run ?? []).isEmpty { problems.append("\(label): add a run command.") }
            }
        }
        return problems
    }

    // Spoken words must not cross the network in clear text.
    static func isAllowedWebhook(_ value: String?) -> Bool {
        guard let value, let url = URL(string: value), let host = url.host() else { return false }
        return url.scheme == "https" || (url.scheme == "http" && ["localhost", "127.0.0.1", "::1"].contains(host))
    }
}

public enum IntercomError: LocalizedError, Equatable {
    case invalidConfig([String])
    case toolNotFound(String)
    case speechUnavailable(String)
    case sessionCheckFailed(String)

    public var errorDescription: String? {
        switch self {
        case .invalidConfig(let problems): problems.joined(separator: " ")
        case .toolNotFound(let name): "Could not find \(name) on this Mac."
        case .speechUnavailable(let reason): reason
        case .sessionCheckFailed(let reason): "Could not check for open Claude sessions: \(reason)"
        }
    }
}

public func expandTilde(_ path: String) -> String {
    NSString(string: path).expandingTildeInPath
}
