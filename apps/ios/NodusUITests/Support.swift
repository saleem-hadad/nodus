import UIKit
import XCTest

/// The repository, found from this file, as the simulator shares the Mac's
/// files.
let repository = URL(filePath: #filePath)
    .deletingLastPathComponent()  // NodusUITests
    .deletingLastPathComponent()  // ios
    .deletingLastPathComponent()  // apps
    .deletingLastPathComponent()

/// The fake machine (27 MOB-197) the scheme's test action starts with
/// apps/ios/scripts/fake-machine.sh.
enum FakeMachine {
    static let folder = repository.appending(path: "target/nodus-mobile/fake-machine")

    /// Where it listens, `http://127.0.0.1:<port>`.
    static func url() throws -> String {
        let file = folder.appending(path: "url")
        guard let url = try? String(contentsOf: file, encoding: .utf8).trimmingCharacters(in: .whitespacesAndNewlines),
            !url.isEmpty
        else {
            throw Missing(file: file.path(percentEncoded: false))
        }
        return url
    }

    struct Missing: Error, CustomStringConvertible {
        let file: String
        var description: String {
            "No fake machine at \(file): the scheme's test action starts it, or run apps/ios/scripts/fake-machine.sh start"
        }
    }

    /// The calls it has had, one JSON object a line.
    static func calls() -> String {
        (try? String(contentsOf: folder.appending(path: "calls.jsonl"), encoding: .utf8)) ?? ""
    }

    /// A pairing link with a fresh code from the fake machine at `machine`
    /// (MOB-011): the machine's own route for tests.
    static func pairLink(_ machine: String) throws -> String {
        try request("GET", "\(machine)/fake/pair-link")
    }

    /// Another fake machine on a free port, with tokens of its own, which a
    /// test can stop without stopping the one other simulators share.
    static func spare() throws -> String {
        let answer = try request("POST", "\(try url())/fake/spare")
        guard let fields = try JSONSerialization.jsonObject(with: Data(answer.utf8)) as? [String: Any],
            let url = fields["url"] as? String
        else { throw Failed(what: "spare", answer: answer) }
        return url
    }

    /// Stops a spare, as a Mac stops answering when it goes to sleep.
    static func stop(_ machine: String) throws {
        _ = try request("POST", "\(machine)/fake/stop")
    }

    /// One request, waited for: its body.
    private static func request(_ method: String, _ url: String) throws -> String {
        var request = URLRequest(url: URL(string: url)!, timeoutInterval: 10)
        request.httpMethod = method
        let done = DispatchSemaphore(value: 0)
        nonisolated(unsafe) var result: Result<String, any Error> = .failure(Failed(what: url, answer: "no answer"))
        URLSession.shared.dataTask(with: request) { data, response, error in
            if let error {
                result = .failure(error)
            } else if let status = (response as? HTTPURLResponse)?.statusCode, status != 200 {
                result = .failure(Failed(what: url, answer: "HTTP \(status)"))
            } else {
                result = .success(String(decoding: data ?? Data(), as: UTF8.self))
            }
            done.signal()
        }.resume()
        done.wait()
        return try result.get().trimmingCharacters(in: .whitespacesAndNewlines)
    }

    struct Failed: Error, CustomStringConvertible {
        let what: String
        let answer: String
        var description: String { "The fake machine's \(what): \(answer)" }
    }
}

/// The system, outside the app.
enum Springboard {
    /// A link opened from outside an app asks `Open in “Nodus”?` first:
    /// says Open, when it asks.
    @MainActor
    static func allowOpen() {
        let open = XCUIApplication(bundleIdentifier: "com.apple.springboard").buttons["Open"]
        if open.waitForExistence(timeout: 5) {
            open.tap()
        }
    }
}

/// Light or dark, as a debug build is told to look at launch
/// (`-NodusAppearance`), over the system's: a simulator xcodebuild has just
/// booted, or CI's, can miss a change of the system's appearance.
enum Look: String {
    case light, dark

    /// The theme's window colour in it: `Theme.window`, `bg_window` on the
    /// Mac.
    var window: (UInt8, UInt8, UInt8) {
        self == .dark ? (0x1e, 0x1e, 0x20) : (0xf5, 0xf5, 0xf4)
    }

    /// Waits until the app's window shows it, behind everything, sampled
    /// low in the middle of the screen, or low in the middle of `sheet`: an
    /// iPad's form sheet leaves the screen around it dimmed.
    @MainActor
    func waitForIt(in sheet: XCUIElement? = nil) {
        var seen = (UInt8(0), UInt8(0), UInt8(0))
        for _ in 0..<20 {
            seen = Look.background(in: sheet)
            if abs(Int(seen.0) - Int(window.0)) <= 6 && abs(Int(seen.1) - Int(window.1)) <= 6
                && abs(Int(seen.2) - Int(window.2)) <= 6
            {
                return
            }
            Thread.sleep(forTimeInterval: 0.5)
        }
        XCTFail("The window never turned \(rawValue): its background is \(seen), not \(window)")
    }

    /// The screen's colour low in its middle, below the list on an iPhone
    /// and in the empty detail on an iPad; or 24 points above the bottom of
    /// `element`, in its middle.
    @MainActor
    static func background(in element: XCUIElement? = nil) -> (UInt8, UInt8, UInt8) {
        let image = XCUIScreen.main.screenshot().image
        guard let picture = image.cgImage else { return (0, 0, 0) }
        var x = picture.width / 2
        var y = picture.height * 85 / 100
        if let frame = element?.frame, !frame.isEmpty {
            x = Int(frame.midX * image.scale)
            y = Int((frame.maxY - 24) * image.scale)
        }
        var rgba = [UInt8](repeating: 0, count: 4)
        rgba.withUnsafeMutableBytes { bytes in
            guard
                let context = CGContext(
                    data: bytes.baseAddress, width: 1, height: 1, bitsPerComponent: 8, bytesPerRow: 4,
                    space: CGColorSpace(name: CGColorSpace.sRGB)!,
                    bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
            else { return }
            // Quartz counts up from the bottom.
            context.draw(
                picture, in: CGRect(x: -x, y: y - picture.height + 1, width: picture.width, height: picture.height))
        }
        return (rgba[0], rgba[1], rgba[2])
    }
}

/// Screenshots of what a test sees: kept with the test's results, and
/// written to target/nodus-mobile/screenshots as
/// `<name>-<device>-<iOS version>-<appearance>.png`.
enum Screenshots {
    static let folder = repository.appending(path: "target/nodus-mobile/screenshots")

    @MainActor
    static func take(_ name: String, look: Look, in test: XCTestCase) {
        let device = ProcessInfo.processInfo.environment["SIMULATOR_DEVICE_NAME"] ?? UIDevice.current.model
        let file = "\(name)-\(device)-\(UIDevice.current.systemVersion)-\(look.rawValue)"
            .replacingOccurrences(of: " ", with: "-")
        let shot = XCUIScreen.main.screenshot()
        let attachment = XCTAttachment(screenshot: shot)
        attachment.name = file
        attachment.lifetime = .keepAlways
        test.add(attachment)
        try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        try? shot.pngRepresentation.write(to: folder.appending(path: "\(file).png"))
    }
}
