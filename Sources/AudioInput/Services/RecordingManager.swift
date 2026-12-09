import Foundation
import SwiftUI
import Combine
import ApplicationServices

/// Orchestrates the recording workflow: idle → recording → processing → ready/error.
final class RecordingManager: ObservableObject {
    enum Phase: Equatable {
        case idle
        case recording
        case processing
        case ready
        case error
    }

    @Published var phase: Phase = .idle
    @Published var result: ProcessingResult?
    @Published var errorMessage: String?
    @Published var audioLevel: Float = 0
    /// Set to true when CGEvent tap fails due to missing Accessibility permission
    @Published var accessibilityDenied: Bool = false

    private let core = AudioInputCore.shared
    private var audioLevelCancellable: AnyCancellable?

    // MARK: - Actions

    /// Toggle between idle/recording/processing (for toggle hotkey mode).
    func toggle() {
        switch phase {
        case .idle:
            startRecording()
        case .recording:
            stopAndProcess()
        case .ready, .error:
            dismiss()
        case .processing:
            break // ignore during processing
        }
    }

    /// Start recording audio.
    func startRecording() {
        guard phase == .idle else { return }

        // Heal stale Rust-side session (e.g. after a cancelled run) — otherwise
        // the next start can fail with a confusing device error.
        if core.isRecording() {
            _ = core.stopRecording()
        }

        let settings = core.getSettings()
        let success = core.startRecording(device: settings.inputDevice)

        if success {
            phase = .recording
            audioLevelCancellable = AudioLevelBridge.shared.$smoothedLevel
                .receive(on: DispatchQueue.main)
                .assign(to: \.audioLevel, on: self)
        } else {
            errorMessage = "Failed to start recording. Check microphone permissions."
            phase = .error
        }
    }

    /// Stop recording and process (transcribe + optimize).
    func stopAndProcess() {
        guard phase == .recording else { return }
        audioLevelCancellable?.cancel()
        audioLevelCancellable = nil
        AudioLevelBridge.shared.reset()
        audioLevel = 0
        phase = .processing

        let manager = self
        Task.detached {
            let result = AudioInputCore.shared.stopAndProcess()

            await MainActor.run {
                // Cancelled or a newer session took over — don't clobber state.
                guard manager.phase == .processing else { return }
                switch result {
                case .success(let processingResult):
                    manager.result = processingResult
                    manager.phase = .ready
                    if AudioInputCore.shared.getSettings().autoPaste {
                        manager.paste()
                    }
                case .failure(let errorMsg):
                    manager.errorMessage = errorMsg
                    manager.phase = .error
                    print("[RecordingManager] Error: \(errorMsg)")
                }
            }
        }
    }

    /// Cancel an in-flight stop/processing run and dismiss the overlay.
    /// The Rust side stops at the next stage boundary; results are discarded.
    func cancelProcessing() {
        guard phase == .processing else { return }
        core.cancelProcessing()
        dismiss()
    }

    /// Paste the optimized prompt into the focused application.
    func paste() {
        guard phase == .ready, let result = result else { return }
        // Enigo's keystroke synthesis needs Accessibility; without it the paste
        // would silently no-op, so keep the card open with a hint instead.
        guard AXIsProcessTrusted() else {
            accessibilityDenied = true
            return
        }
        let text = result.optimizedPrompt
        dismiss()  // Hide panel first so focus returns to target app
        // Small delay to let focus return to the target app, then paste on main thread
        // (enigo's HIToolbox APIs require the main dispatch queue)
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.15) { [weak self] in
            if AudioInputCore.shared.pasteText(text) { return }
            // Paste failed — restore the card so the recognized text isn't lost
            self?.result = result
            self?.errorMessage = "Paste failed. Grant Accessibility: System Settings → Privacy & Security → Accessibility"
            self?.phase = .error
        }
    }

    /// Copy the optimized prompt to clipboard without pasting.
    func copy() {
        guard let result = result else { return }
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(result.optimizedPrompt, forType: .string)
    }

    /// Dismiss the overlay and reset to idle.
    func dismiss() {
        audioLevelCancellable?.cancel()
        audioLevelCancellable = nil
        audioLevel = 0
        phase = .idle
        result = nil
        errorMessage = nil
    }
}
