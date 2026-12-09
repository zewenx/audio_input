// swift-tools-version: 5.10
import PackageDescription

let package = Package(
    name: "AudioInput",
    platforms: [
        .macOS(.v14)
    ],
    targets: [
        // System library target exposing the Rust core's C header (built by build-rust.sh)
        .systemLibrary(
            name: "CAudioInputCore",
            path: "Sources/CAudioInputCore"
        ),
        .executableTarget(
            name: "AudioInput",
            dependencies: ["CAudioInputCore"],
            path: "Sources/AudioInput",
            resources: [
                .copy("Resources")
            ],
            linkerSettings: [
                .unsafeFlags([
                    "-L", ".",  // libaudio_input_core.dylib in project root
                ]),
                .linkedLibrary("audio_input_core"),
                .linkedLibrary("c++"),  // llama.cpp needs the C++ stdlib
                // System frameworks needed by Rust dependencies
                .linkedFramework("CoreAudio"),
                .linkedFramework("AudioToolbox"),
                .linkedFramework("CoreFoundation"),
                .linkedFramework("Security"),
                .linkedFramework("SystemConfiguration"),
                .linkedFramework("AppKit"),
                .linkedFramework("CoreGraphics"),
                .linkedFramework("Accelerate"),           // ggml BLAS/vDSP
                .linkedFramework("Carbon"),               // enigo keyboard input source
                .linkedFramework("Metal"),                // llama.cpp Metal GPU
                .linkedFramework("MetalKit"),             // llama.cpp Metal
                .linkedFramework("MetalPerformanceShaders"),
                .linkedFramework("Foundation"),
            ]
        )
    ]
)
