import SwiftUI

struct TranscriptionSettingsView: View {
    @ObservedObject var vm: SettingsViewModel
    @EnvironmentObject var theme: ThemeManager

    var body: some View {
        VStack(alignment: .leading, spacing: Spacing.sectionGap) {
            Text("Transcription")
                .font(.title2.bold())

            SettingsSection(title: "LiteLLM Server") {
                LabeledField("Model") {
                    HStack(spacing: 8) {
                        if vm.litellmModels.isEmpty {
                            TextField("audio2text", text: $vm.settings.litellmTranscriptionModel)
                                .textFieldStyle(.roundedBorder)
                                .frame(maxWidth: 220)
                                .onChange(of: vm.settings.litellmTranscriptionModel) { vm.autoSave() }
                        } else {
                            Picker("", selection: $vm.settings.litellmTranscriptionModel) {
                                ForEach(vm.litellmModels, id: \.self) { model in
                                    Text(model).tag(model)
                                }
                            }
                            .labelsHidden()
                            .frame(maxWidth: 220)
                            .onChange(of: vm.settings.litellmTranscriptionModel) { vm.autoSave() }
                        }
                        Button {
                            vm.fetchLitellmModels()
                        } label: {
                            if vm.isFetchingLitellmModels {
                                ProgressView().controlSize(.mini)
                            } else {
                                Label("Fetch", systemImage: "arrow.clockwise")
                            }
                        }
                        .disabled(vm.isFetchingLitellmModels)
                    }
                }

                Text("Pick from the models your LiteLLM proxy actually serves (Fetch), or type a name. Uses the server URL and API key from the LLM settings.")
                    .font(.system(size: 12))
                    .foregroundStyle(.secondary)
            }

            // Language
            SettingsSection(title: "Language") {
                LabeledField("Language Code") {
                    TextField("en", text: $vm.settings.language)
                        .textFieldStyle(.roundedBorder)
                        .frame(maxWidth: 80)
                        .onChange(of: vm.settings.language) { vm.autoSave() }
                }

                Text("ISO 639-1 code (e.g., en, es, fr, de, ja, zh)")
                    .font(.system(size: 12))
                    .foregroundStyle(.secondary)
            }
        }
    }
}
