import SwiftUI

struct LLMSettingsView: View {
    @ObservedObject var vm: SettingsViewModel
    @EnvironmentObject var theme: ThemeManager

    var body: some View {
        VStack(alignment: .leading, spacing: Spacing.sectionGap) {
            Text("LLM")
                .font(.title2.bold())

            SettingsSection(title: "Enable LLM") {
                Toggle("Polish transcripts with LLM", isOn: $vm.settings.llmEnabled)
                    .onChange(of: vm.settings.llmEnabled) { vm.autoSave() }

                Text("When off, the raw transcript is used directly — no model is called.")
                    .font(.system(size: 12))
                    .foregroundStyle(.secondary)
            }

            if vm.settings.llmEnabled {
            // Provider selection
            SettingsSection(title: "Provider") {
                Picker("", selection: $vm.settings.llmProvider) {
                    ForEach(LlmProvider.allCases) { provider in
                        Text(provider.displayName).tag(provider)
                    }
                }
                .labelsHidden()
                .frame(maxWidth: 240)
                .onChange(of: vm.settings.llmProvider) { vm.autoSave() }

                Text("On-device runs fully offline. LiteLLM sends the transcript to a local or self-hosted OpenAI-compatible server (LiteLLM proxy, llama.cpp server, ollama, ...).")
                    .font(.system(size: 12))
                    .foregroundStyle(.secondary)
            }

            if vm.settings.llmProvider == .litellm {
                SettingsSection(title: "LiteLLM Server") {
                    LabeledField("Server URL") {
                        TextField("http://localhost:4000", text: $vm.settings.litellmBaseUrl)
                            .textFieldStyle(.roundedBorder)
                            .frame(maxWidth: 280)
                            .onSubmit { vm.autoSave() }
                    }

                    LabeledField("API Key") {
                        SecureField("optional", text: Binding(
                            get: { vm.settings.litellmApiKey ?? "" },
                            set: { vm.settings.litellmApiKey = $0.isEmpty ? nil : $0; vm.autoSave() }
                        ))
                        .textFieldStyle(.roundedBorder)
                        .frame(maxWidth: 280)
                    }

                    LabeledField("Model") {
                        HStack(spacing: 8) {
                            if vm.litellmModels.isEmpty {
                                TextField("e.g. gpt-4o-mini", text: $vm.settings.litellmModel)
                                    .textFieldStyle(.roundedBorder)
                                    .frame(maxWidth: 220)
                                    .onSubmit { vm.autoSave() }
                            } else {
                                Picker("", selection: $vm.settings.litellmModel) {
                                    ForEach(vm.litellmModels, id: \.self) { model in
                                        Text(model).tag(model)
                                    }
                                }
                                .labelsHidden()
                                .frame(maxWidth: 220)
                                .onChange(of: vm.settings.litellmModel) { vm.autoSave() }
                            }

                            Button {
                                vm.fetchLitellmModels()
                            } label: {
                                if vm.isFetchingLitellmModels {
                                    ProgressView()
                                        .controlSize(.small)
                                } else {
                                    Label("Fetch", systemImage: "arrow.clockwise")
                                }
                            }
                            .disabled(vm.isFetchingLitellmModels)
                        }
                    }

                    if let error = vm.litellmFetchError {
                        Text(error)
                            .font(.system(size: 11))
                            .foregroundStyle(.orange)
                    }

                    Text("URL can include or omit the /v1 suffix. Changes are saved when you press Return or pick a model.")
                        .font(.system(size: 12))
                        .foregroundStyle(.secondary)
                }
            } else {
            SettingsSection(title: "Local Model") {
                VStack(alignment: .leading, spacing: 8) {
                    ForEach(vm.llmModels) { model in
                        HStack {
                            VStack(alignment: .leading, spacing: 2) {
                                Text(model.name)
                                    .font(.system(size: 13, weight: .medium))
                                Text(model.description)
                                    .font(.system(size: 11))
                                    .foregroundStyle(.secondary)
                                Text("\(model.sizeMb) MB")
                                    .font(.system(size: 11))
                                    .foregroundStyle(.tertiary)
                            }

                            Spacer()

                            if model.downloaded {
                                if vm.settings.localLlmModel == model.name {
                                    HStack(spacing: 8) {
                                        Label("Active", systemImage: "checkmark.circle.fill")
                                            .font(.system(size: 12))
                                            .foregroundStyle(.green)

                                        Button {
                                            vm.deleteLlmModel(model.name)
                                        } label: {
                                            Image(systemName: "trash")
                                                .foregroundStyle(.red)
                                        }
                                        .buttonStyle(.borderless)
                                        .controlSize(.small)
                                        .help("Delete this model")
                                    }
                                } else {
                                    HStack(spacing: 8) {
                                        Button("Use") {
                                            vm.settings.localLlmModel = model.name
                                            vm.autoSave()
                                        }
                                        .buttonStyle(.bordered)
                                        .controlSize(.small)

                                        Button {
                                            vm.deleteLlmModel(model.name)
                                        } label: {
                                            Image(systemName: "trash")
                                                .foregroundStyle(.red)
                                        }
                                        .buttonStyle(.borderless)
                                        .controlSize(.small)
                                    }
                                }
                            } else if vm.isDownloadingLlmModel && vm.downloadingLlmModelName == model.name {
                                VStack(spacing: 4) {
                                    ProgressView(value: vm.llmDownloadProgress)
                                        .frame(width: 100)
                                    Text("\(Int(vm.llmDownloadProgress * 100))%")
                                        .font(.system(size: 10))
                                        .foregroundStyle(.secondary)
                                }
                            } else {
                                Button("Download") {
                                    vm.downloadLlmModel(model.name)
                                }
                                .disabled(vm.isDownloadingLlmModel)
                            }
                        }
                        .padding(.vertical, 4)
                    }
                }
            }
            }

            SettingsSection(title: "Performance") {
                Text("Expected ~30-50 tokens/sec on Apple Silicon. Prompt optimization typically completes in under 2 seconds.")
                    .font(.system(size: 12))
                    .foregroundStyle(.secondary)
            }
            }
        }
    }
}