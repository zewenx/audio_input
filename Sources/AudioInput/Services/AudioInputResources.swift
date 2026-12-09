import Foundation

/// Robust lookup for the SwiftPM resource bundle that works in every launch context.
///
/// Replaces `Bundle.module`: the accessor SwiftPM generates only probes the main
/// bundle's root and the build machine's absolute .build path. In a packaged .app
/// (resources live in Contents/Resources) neither exists, so it calls fatalError
/// and the app crashes on launch (GitHub issue #1).
enum AudioInputResources {
    private static let bundleName = "AudioInput_AudioInput"

    static let module: Bundle = {
        let candidates: [URL?] = [
            Bundle.main.resourceURL, // AudioInput.app/Contents/Resources — packaged app
            Bundle.main.bundleURL,   // executable's directory — swift run / .app root
        ]
        for case let url? in candidates {
            if let bundle = Bundle(url: url.appendingPathComponent("\(bundleName).bundle")) {
                return bundle
            }
        }
        // ponytail: degrade to Bundle.main instead of trapping; all callers already
        // handle missing resources (icons fall back to system SF Symbols).
        return Bundle.main
    }()
}
