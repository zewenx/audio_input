import SwiftUI
import Combine

final class SettingsViewModel: ObservableObject {
    @Published var settings: AppSettings
    @Published var audioDevices: [AudioDeviceInfo] = []
    @Published var history: [HistoryEntry] = []
    @Published var reprocessingId: String?
    @Published var reprocessError: String?

    // Local LLM model state
    @Published var llmModels: [LlmModelInfo] = []
    @Published var isDownloadingLlmModel = false
    @Published var downloadingLlmModelName: String?
    @Published var llmDownloadProgress: Double = 0

    // LiteLLM server state
    @Published var litellmModels: [String] = []
    @Published var isFetchingLitellmModels = false
    @Published var litellmFetchError: String?

    private let core = AudioInputCore.shared
    private var llmProgressTimer: Timer?

    init() {
        self.settings = AudioInputCore.shared.getSettings()
        loadDevicesAndModels()
    }

    /// Notification posted when settings are saved. AppDelegate observes this to re-register hotkeys etc.
    static let settingsDidChange = Notification.Name("AudioInputSettingsDidChange")

    func save() {
        core.saveSettings(settings)
        NotificationCenter.default.post(name: Self.settingsDidChange, object: settings)
    }

    func resetToDefaults() {
        settings = core.resetSettings()
    }

    func loadDevicesAndModels() {
        audioDevices = core.listAudioDevices()
        loadLlmModels()
    }

    func loadHistory() {
        history = core.getHistory()
    }

    func reprocessEntry(_ id: String) {
        guard reprocessingId == nil else { return }
        reprocessingId = id
        reprocessError = nil

        Task.detached {
            let result = AudioInputCore.shared.reprocessHistory(id: id)
            await MainActor.run { [weak self] in
                self?.reprocessingId = nil
                switch result {
                case .success:
                    self?.loadHistory()
                case .failure(let msg):
                    self?.reprocessError = msg
                }
            }
        }
    }

    func deleteHistoryEntry(_ id: String) {
        _ = core.deleteHistoryEntry(id: id)
        history.removeAll { $0.id == id }
    }

    func clearHistory() {
        _ = core.clearHistory()
        history = []
    }

    // MARK: - Local LLM Models

    func loadLlmModels() {
        llmModels = core.listLlmModels()
    }

    func downloadLlmModel(_ name: String) {
        guard !isDownloadingLlmModel else { return }
        isDownloadingLlmModel = true
        downloadingLlmModelName = name
        llmDownloadProgress = 0

        // Poll for progress updates
        llmProgressTimer = Timer.scheduledTimer(withTimeInterval: 0.5, repeats: true) { [weak self] _ in
            guard let self else { return }
            if let progress = self.core.getLlmDownloadProgress() {
                self.llmDownloadProgress = progress.progress
            }
        }

        Task.detached {
            let success = AudioInputCore.shared.downloadLlmModel(name: name)

            await MainActor.run { [weak self] in
                guard let self else { return }
                self.llmProgressTimer?.invalidate()
                self.llmProgressTimer = nil
                self.isDownloadingLlmModel = false
                self.downloadingLlmModelName = nil
                self.llmDownloadProgress = 0
                if success {
                    self.llmModels = self.core.listLlmModels()
                }
            }
        }
    }

    // MARK: - LiteLLM Server

    func fetchLitellmModels() {
        guard !isFetchingLitellmModels else { return }
        isFetchingLitellmModels = true
        litellmFetchError = nil

        let baseUrl = settings.litellmBaseUrl
        let apiKey = settings.litellmApiKey

        Task.detached {
            let models = AudioInputCore.shared.listLitellmModels(baseUrl: baseUrl, apiKey: apiKey)
            await MainActor.run { [weak self] in
                self?.isFetchingLitellmModels = false
                if models.isEmpty {
                    self?.litellmFetchError = "No models returned — check URL, API key, and that the server is running."
                } else {
                    self?.litellmModels = models
                    // Auto-select the first model if none chosen yet
                    if self?.settings.litellmModel.isEmpty == true || !models.contains(self?.settings.litellmModel ?? "") {
                        self?.settings.litellmModel = models[0]
                        self?.autoSave()
                    }
                }
            }
        }
    }

    // MARK: - Delete Models

    func deleteLlmModel(_ name: String) {
        let success = core.deleteLlmModel(name: name)
        if success {
            llmModels = core.listLlmModels()
        }
    }

    // Auto-save helper: call from .onChange modifiers
    func autoSave() {
        save()
    }
}
