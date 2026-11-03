import Foundation

/// Counts complete WAKE lines in the bytes from the board.
public struct WakeLineParser {
    private static let maxLineBytes = 256
    private var line = Data()

    public init() {}

    public mutating func feed(_ bytes: Data) -> Int {
        var wakes = 0
        for byte in bytes {
            if byte == UInt8(ascii: "\n") {
                let text = String(decoding: line, as: UTF8.self).trimmingCharacters(in: .whitespacesAndNewlines)
                if text == "WAKE" { wakes += 1 }
                line.removeAll(keepingCapacity: true)
            } else if line.count < Self.maxLineBytes {
                line.append(byte)
            }
        }
        return wakes
    }
}

/// Watches the USB port of the wake board. The Mac microphone stays off until the board sends WAKE.
public final class WakeDeviceReader: @unchecked Sendable {
    private static let retrySeconds = 1.0
    private static let pollMilliseconds: Int32 = 250

    private let pattern: String
    private let onConnectedChange: @Sendable (Bool) -> Void
    private let onWake: @Sendable () -> Void
    private let lock = NSLock()
    private var isStopped = false

    public init(
        pattern: String, onConnectedChange: @escaping @Sendable (Bool) -> Void, onWake: @escaping @Sendable () -> Void
    ) {
        self.pattern = expandTilde(pattern)
        self.onConnectedChange = onConnectedChange
        self.onWake = onWake
    }

    public func start() {
        Thread.detachNewThread { [self] in run() }
    }

    public func stop() {
        lock.withLock { isStopped = true }
    }

    private var stopped: Bool { lock.withLock { isStopped } }

    static func firstMatch(pattern: String) -> String? {
        let url = URL(fileURLWithPath: pattern)
        let folder = url.deletingLastPathComponent().path
        let names = (try? FileManager.default.contentsOfDirectory(atPath: folder)) ?? []
        return names.sorted().first { fnmatch(url.lastPathComponent, $0, 0) == 0 }.map { "\(folder)/\($0)" }
    }

    private func run() {
        var connected: Bool?
        func report(_ value: Bool) {
            guard connected != value else { return }
            connected = value
            onConnectedChange(value)
        }
        while !stopped {
            if let path = Self.firstMatch(pattern: pattern) {
                let descriptor = open(path, O_RDONLY | O_NOCTTY | O_NONBLOCK)
                if descriptor >= 0 {
                    report(true)
                    read(from: descriptor)
                    close(descriptor)
                }
                // A FIFO stays in the folder after its writer goes, so only a missing path means disconnected.
                if Self.firstMatch(pattern: pattern) == nil { report(false) }
            } else {
                report(false)
            }
            if !stopped { Thread.sleep(forTimeInterval: Self.retrySeconds) }
        }
    }

    private func read(from descriptor: Int32) {
        var settings = termios()
        if tcgetattr(descriptor, &settings) == 0 {
            cfmakeraw(&settings)
            tcsetattr(descriptor, TCSANOW, &settings)
        }
        var parser = WakeLineParser()
        var buffer = [UInt8](repeating: 0, count: 256)
        var poller = pollfd(fd: descriptor, events: Int16(POLLIN), revents: 0)
        while !stopped {
            let ready = poll(&poller, 1, Self.pollMilliseconds)
            if ready < 0 && errno != EINTR { return }
            guard ready > 0 else { continue }
            let count = Darwin.read(descriptor, &buffer, buffer.count)
            if count == 0 || (count < 0 && errno != EAGAIN && errno != EINTR) { return }
            guard count > 0 else { continue }
            for _ in 0..<parser.feed(Data(buffer[0..<count])) { onWake() }
        }
    }
}
