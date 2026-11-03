@preconcurrency import AVFoundation
import Foundation
@preconcurrency import Speech

public struct HeardText: Sendable {
    public struct Span: Sendable {
        public let text: String
        public let end: Double?

        public init(text: String, end: Double?) {
            self.text = text
            self.end = end
        }
    }

    public let text: String
    public let isFinal: Bool
    public let start: Double
    public let end: Double
    public let spans: [Span]

    public init(text: String, isFinal: Bool, start: Double, end: Double, spans: [Span] = []) {
        self.text = text
        self.isFinal = isFinal
        self.start = start
        self.end = end
        self.spans = spans
    }

    /// The transcriber can join new speech to a segment that it has not closed.
    /// Only the words after `time` are new. The result is empty when no word is new.
    func text(after time: Double) -> String {
        guard spans.contains(where: { $0.end != nil }) else { return end > time ? text : "" }
        guard let first = spans.firstIndex(where: { ($0.end ?? 0) > time }) else { return "" }
        return spans[first...].map(\.text).joined()
    }
}

/// Apple's on-device transcriber. Audio does not leave the Mac at this stage.
public final class SpeechSession: @unchecked Sendable {
    public let format: AVAudioFormat
    private let analyzer: SpeechAnalyzer
    private let transcriber: SpeechTranscriber

    public init(localeID: String, names: [String]) async throws {
        guard SpeechTranscriber.isAvailable else {
            throw IntercomError.speechUnavailable("This Mac does not support on-device speech.")
        }
        guard let locale = await SpeechTranscriber.supportedLocale(equivalentTo: Locale(identifier: localeID)) else {
            throw IntercomError.speechUnavailable("On-device speech does not support \(localeID).")
        }
        transcriber = SpeechTranscriber(
            locale: locale, transcriptionOptions: [], reportingOptions: [.volatileResults, .fastResults],
            attributeOptions: [.audioTimeRange])
        if let request = try await AssetInventory.assetInstallationRequest(supporting: [transcriber]) {
            try await request.downloadAndInstall()
        }
        guard let best = await SpeechAnalyzer.bestAvailableAudioFormat(compatibleWith: [transcriber]) else {
            throw IntercomError.speechUnavailable("No audio format works with on-device speech.")
        }
        format = best
        analyzer = SpeechAnalyzer(
            modules: [transcriber], options: .init(priority: .userInitiated, modelRetention: .processLifetime))
        let context = AnalysisContext()
        // Invented names such as "Juno" transcribe badly unless the model expects them.
        context.contextualStrings[.general] = names
        try await analyzer.setContext(context)
        try await analyzer.prepareToAnalyze(in: format)
    }

    public func start(input: AsyncStream<AnalyzerInput>) async throws {
        try await analyzer.start(inputSequence: input)
    }

    public func finishInput() async throws {
        try await analyzer.finalizeAndFinishThroughEndOfInput()
    }

    public func stop() async {
        await analyzer.cancelAndFinishNow()
    }

    public func results() -> AsyncThrowingStream<HeardText, any Error> {
        let transcriber = transcriber
        return AsyncThrowingStream { continuation in
            let task = Task {
                do {
                    for try await result in transcriber.results {
                        let spans = result.text.runs.map { run in
                            HeardText.Span(
                                text: String(result.text[run.range].characters),
                                end: run.audioTimeRange?.end.seconds)
                        }
                        continuation.yield(
                            HeardText(
                                text: String(result.text.characters), isFinal: result.isFinal,
                                start: result.range.start.seconds, end: result.range.end.seconds, spans: spans))
                    }
                    continuation.finish()
                } catch {
                    continuation.finish(throwing: error)
                }
            }
            continuation.onTermination = { _ in task.cancel() }
        }
    }
}

final class AudioConverter {
    private let target: AVAudioFormat
    private var converter: AVAudioConverter?

    init(target: AVAudioFormat) { self.target = target }

    func convert(_ buffer: AVAudioPCMBuffer) -> AVAudioPCMBuffer? {
        if buffer.format == target { return buffer }
        if converter?.inputFormat != buffer.format { converter = AVAudioConverter(from: buffer.format, to: target) }
        guard let converter else { return nil }
        let ratio = target.sampleRate / buffer.format.sampleRate
        let capacity = AVAudioFrameCount((Double(buffer.frameLength) * ratio).rounded(.up)) + 32
        guard let output = AVAudioPCMBuffer(pcmFormat: target, frameCapacity: capacity) else { return nil }
        nonisolated(unsafe) var supplied = false
        var error: NSError?
        let status = converter.convert(to: output, error: &error) { _, inputStatus in
            if supplied {
                inputStatus.pointee = .noDataNow
                return nil
            }
            supplied = true
            inputStatus.pointee = .haveData
            return buffer
        }
        return status != .error && output.frameLength > 0 ? output : nil
    }
}

public final class Microphone: @unchecked Sendable {
    private let engine = AVAudioEngine()
    private var observer: (any NSObjectProtocol)?
    private var converter: AudioConverter?
    private var onInput: (@Sendable (AnalyzerInput) -> Void)?

    public init() {}

    public func start(target: AVAudioFormat, onInput: @escaping @Sendable (AnalyzerInput) -> Void) throws {
        converter = AudioConverter(target: target)
        self.onInput = onInput
        // AirPods or a new default input stop the engine. Without a restart, listening ends with no error.
        observer = NotificationCenter.default.addObserver(
            forName: .AVAudioEngineConfigurationChange, object: engine, queue: .main
        ) { [weak self] _ in
            try? self?.restart()
        }
        try restart()
    }

    public func stop() {
        if let observer { NotificationCenter.default.removeObserver(observer) }
        observer = nil
        engine.inputNode.removeTap(onBus: 0)
        engine.stop()
    }

    private func restart() throws {
        engine.stop()
        let input = engine.inputNode
        input.removeTap(onBus: 0)
        input.installTap(onBus: 0, bufferSize: 4096, format: input.outputFormat(forBus: 0)) { [weak self] buffer, _ in
            guard let self, let converted = self.converter?.convert(buffer) else { return }
            self.onInput?(AnalyzerInput(buffer: converted))
        }
        engine.prepare()
        try engine.start()
    }
}

/// Feeds an audio file through the same path as the microphone, so speech tests need no live mic.
public enum AudioFileSource {
    public static func stream(path: String, target: AVAudioFormat) throws -> AsyncStream<AnalyzerInput> {
        let file = try AVAudioFile(forReading: URL(fileURLWithPath: path))
        let converter = AudioConverter(target: target)
        return AsyncStream { continuation in
            let frames: AVAudioFrameCount = 4096
            while let buffer = AVAudioPCMBuffer(pcmFormat: file.processingFormat, frameCapacity: frames),
                (try? file.read(into: buffer, frameCount: frames)) != nil, buffer.frameLength > 0
            {
                if let converted = converter.convert(buffer) { continuation.yield(AnalyzerInput(buffer: converted)) }
            }
            continuation.finish()
        }
    }
}
