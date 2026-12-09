import Foundation
import CAudioInputCore
import os.log

private let ffiLog = Logger(subsystem: "io.github.zewenx.audio-input", category: "FFI")

/// Swift wrapper around the Rust audio-input-core C FFI.
/// All complex types are exchanged as JSON strings over the C boundary.
final class AudioInputCore {
    static let shared = AudioInputCore()

    private init() {
        // Initialize Rust core with app data directory
        let dataDir = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)
            .first!
            .appendingPathComponent("io.github.zewenx.audio-input")
            .path
        dataDir.withCString { ptr in
            _ = audio_input_init(ptr)
        }
    }

    // MARK: - FFI Helpers

    /// Shared decoder: Rust uses snake_case JSON keys, Swift uses camelCase properties.
    private static let decoder: JSONDecoder = {
        let d = JSONDecoder()
        d.keyDecodingStrategy = .convertFromSnakeCase
        return d
    }()

    /// Shared encoder: Convert Swift camelCase back to Rust snake_case.
    private static let encoder: JSONEncoder = {
        let e = JSONEncoder()
        e.keyEncodingStrategy = .convertToSnakeCase
        return e
    }()

    /// Read a C string returned by Rust, convert to Swift String, then free it.
    private func consumeRustString(_ ptr: UnsafeMutablePointer<CChar>?) -> String? {
        guard let ptr = ptr else { return nil }
        guard let str = String(validatingUTF8: ptr) else {
            ffiLog.warning("Rust FFI returned invalid UTF-8 data")
            audio_input_free_string(ptr)
            return nil
        }
        audio_input_free_string(ptr)
        return str
    }

    /// Decode JSON from a Rust-returned C string.
    private func decodeRustJSON<T: Decodable>(_ ptr: UnsafeMutablePointer<CChar>?, as type: T.Type) -> T? {
        guard let json = consumeRustString(ptr),
              let data = json.data(using: .utf8) else { return nil }
        do {
            return try Self.decoder.decode(type, from: data)
        } catch {
            ffiLog.warning("Failed to decode \(String(describing: type)) from Rust JSON: \(error.localizedDescription)")
            return nil
        }
    }

    // MARK: - Settings

    func getSettings() -> AppSettings {
        let ptr = audio_input_get_settings()
        return decodeRustJSON(ptr, as: AppSettings.self) ?? .default
    }

    func saveSettings(_ settings: AppSettings) {
        guard let data = try? Self.encoder.encode(settings),
              let json = String(data: data, encoding: .utf8) else { return }
        json.withCString { ptr in
            _ = audio_input_save_settings(ptr)
        }
    }

    func resetSettings() -> AppSettings {
        let ptr = audio_input_reset_settings()
        return decodeRustJSON(ptr, as: AppSettings.self) ?? .default
    }

    // MARK: - Audio

    func listAudioDevices() -> [AudioDeviceInfo] {
        let ptr = audio_input_list_audio_devices()
        return decodeRustJSON(ptr, as: [AudioDeviceInfo].self) ?? []
    }

    func startRecording(device: String? = nil) -> Bool {
        if let device = device {
            return device.withCString { ptr in
                audio_input_start_recording(ptr, audioInputMicLevelCallback)
            }
        } else {
            return audio_input_start_recording(nil, audioInputMicLevelCallback)
        }
    }

    func stopRecording() -> String? {
        consumeRustString(audio_input_stop_recording())
    }

    enum StopAndProcessResult {
        case success(ProcessingResult)
        case failure(String)
    }

    /// Stop recording, transcribe, optimize, save to history, and return result.
    func stopAndProcess() -> StopAndProcessResult {
        let ptr = audio_input_stop_and_process()
        guard let json = consumeRustString(ptr),
              let data = json.data(using: .utf8) else {
            return .failure("No response from processing engine")
        }

        // Check if it's an error response
        if let errObj = try? Self.decoder.decode(ProcessingError.self, from: data),
           !errObj.error.isEmpty {
            return .failure(errObj.error)
        }

        // Try to decode as success
        if let result = try? Self.decoder.decode(ProcessingResult.self, from: data) {
            return .success(result)
        }

        return .failure("Failed to decode processing result: \(json)")
    }

    func isRecording() -> Bool {
        audio_input_get_recording_state()
    }

    func cancelProcessing() {
        audio_input_cancel_processing()
    }

    // MARK: - Transcription

    // MARK: - LLM

    func optimizePrompt(transcript: String) -> String? {
        let ptr = transcript.withCString { ptr in
            audio_input_optimize_prompt(ptr)
        }
        return consumeRustString(ptr)
    }

    // MARK: - Local LLM Models

    func listLlmModels() -> [LlmModelInfo] {
        let ptr = audio_input_list_llm_models()
        return decodeRustJSON(ptr, as: [LlmModelInfo].self) ?? []
    }

    func listLitellmModels(baseUrl: String, apiKey: String?) -> [String] {
        let ptr = baseUrl.withCString { base in
            (apiKey ?? "").withCString { key in
                audio_input_list_litellm_models(base, key)
            }
        }
        return decodeRustJSON(ptr, as: [String].self) ?? []
    }

    func downloadLlmModel(name: String) -> Bool {
        name.withCString { ptr in
            audio_input_download_llm_model(ptr)
        }
    }

    func getLlmDownloadProgress() -> LlmDownloadProgress? {
        let ptr = audio_input_get_llm_download_progress()
        return decodeRustJSON(ptr, as: LlmDownloadProgress.self)
    }

    func deleteLlmModel(name: String) -> Bool {
        name.withCString { ptr in
            audio_input_delete_llm_model(ptr)
        }
    }

    // MARK: - History

    func getHistory(limit: Int = 50, offset: Int = 0) -> [HistoryEntry] {
        let ptr = audio_input_get_history(Int32(limit), Int32(offset))
        return decodeRustJSON(ptr, as: [HistoryEntry].self) ?? []
    }

    func deleteHistoryEntry(id: String) -> Bool {
        id.withCString { ptr in
            audio_input_delete_history_entry(ptr)
        }
    }

    func clearHistory() -> Bool {
        audio_input_clear_history()
    }

    enum ReprocessResult {
        case success(ProcessingResult)
        case failure(String)
    }

    /// Re-run recognition + LLM processing on a stored history recording.
    func reprocessHistory(id: String) -> ReprocessResult {
        let ptr = id.withCString { cstr in
            audio_input_reprocess_history(cstr)
        }
        guard let json = consumeRustString(ptr),
              let data = json.data(using: .utf8) else {
            return .failure("No response from processing engine")
        }
        if let errObj = try? Self.decoder.decode(ProcessingError.self, from: data),
           !errObj.error.isEmpty {
            return .failure(errObj.error)
        }
        if let result = try? Self.decoder.decode(ProcessingResult.self, from: data) {
            return .success(result)
        }
        return .failure("Failed to decode processing result")
    }

    // MARK: - Clipboard

    func pasteText(_ text: String) -> Bool {
        text.withCString { ptr in
            audio_input_paste_text(ptr)
        }
    }
}

// MARK: - Supporting Types

struct AudioDeviceInfo: Identifiable, Codable {
    var name: String
    var isDefault: Bool
    var id: String { name }
}

struct ProcessingResult: Codable {
    var rawTranscript: String
    var optimizedPrompt: String
    var mode: String
    var durationSecs: Double
    var llmError: String?
}

private struct ProcessingError: Codable {
    var error: String
}

struct LlmModelInfo: Identifiable, Codable {
    var name: String
    var sizeMb: Int
    var downloaded: Bool
    var description: String
    var id: String { name }
}

struct LlmDownloadProgress: Codable {
    var model: String
    var downloadedBytes: Int
    var totalBytes: Int
    var progress: Double
}
