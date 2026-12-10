import SwiftUI
import UIKit
import VisionKit

/// The app's own Scan (27 MOB-013): VisionKit's data scanner, reading QR
/// codes until one holds a pairing link.
struct ScanView: View {
    let found: (String) -> Void

    var body: some View {
        Group {
            if DataScannerViewController.isAvailable {
                ZStack(alignment: .bottom) {
                    QRScanner(found: found)
                        .ignoresSafeArea(edges: .bottom)
                    Text("Scan the code in Nodus on your Mac: Settings → Phones")
                        .font(.subheadline)
                        .multilineTextAlignment(.center)
                        .padding(.horizontal, 16)
                        .padding(.vertical, 10)
                        .background(.regularMaterial, in: .capsule)
                        .padding(24)
                }
            } else {
                // Supported, but the camera isn't allowed.
                VStack(spacing: 12) {
                    Text("Allow the camera for Nodus in Settings.")
                        .foregroundStyle(Theme.text)
                    Button("Open Settings") {
                        if let settings = URL(string: UIApplication.openSettingsURLString) {
                            UIApplication.shared.open(settings)
                        }
                    }
                    .buttonStyle(.bordered)
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .navigationTitle("Scan Code")
        .navigationBarTitleDisplayMode(.inline)
    }
}

/// `DataScannerViewController` for QR codes. The first one that holds a
/// pairing link is handed on, once.
struct QRScanner: UIViewControllerRepresentable {
    let found: (String) -> Void

    func makeUIViewController(context: Context) -> DataScannerViewController {
        let scanner = DataScannerViewController(
            recognizedDataTypes: [.barcode(symbologies: [.qr])],
            qualityLevel: .balanced,
            isHighlightingEnabled: true)
        scanner.delegate = context.coordinator
        return scanner
    }

    func updateUIViewController(_ scanner: DataScannerViewController, context: Context) {
        if !scanner.isScanning {
            try? scanner.startScanning()
        }
    }

    static func dismantleUIViewController(_ scanner: DataScannerViewController, coordinator: Coordinator) {
        scanner.stopScanning()
    }

    func makeCoordinator() -> Coordinator {
        Coordinator(found: found)
    }

    @MainActor
    final class Coordinator: NSObject, DataScannerViewControllerDelegate {
        let found: (String) -> Void
        private var done = false

        init(found: @escaping (String) -> Void) {
            self.found = found
        }

        func dataScanner(
            _ scanner: DataScannerViewController, didAdd added: [RecognizedItem], allItems: [RecognizedItem]
        ) {
            for item in added {
                guard !done, case .barcode(let code) = item, let text = code.payloadStringValue,
                    text.hasPrefix("nodus://pair#")
                else { continue }
                done = true
                scanner.stopScanning()
                found(text)
            }
        }
    }
}
