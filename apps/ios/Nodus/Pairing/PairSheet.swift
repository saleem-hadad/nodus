import NodusKit
import Observation
import SwiftUI
import VisionKit

/// How pairing starts (27 MOB-013): the system Camera, or a link, opening
/// the app with it; the app's own Scan; or `Paste link`, where there's no
/// camera, as in the simulator.
enum PairStart: Identifiable, Equatable {
    case link(String)
    case scan
    case paste

    var id: String {
        switch self {
        case .link(let link): "link:\(link)"
        case .scan: "scan"
        case .paste: "paste"
        }
    }
}

/// Where pairing is asked for, from anywhere in the app: the one sheet that
/// shows it.
@MainActor @Observable
final class Pairing {
    var sheet: PairStart?

    /// The app's Scan works on a phone with a camera VisionKit can read
    /// codes with, not in the simulator.
    static var canScan: Bool {
        DataScannerViewController.isSupported
    }
}

/// The pairing sheet: scanning or pasting the link, then each machine as it
/// pairs (MOB-015).
struct PairSheet: View {
    let start: PairStart
    @Environment(Machines.self) private var machines
    @Environment(\.dismiss) private var dismiss
    @State private var run: PairingRun?

    var body: some View {
        NavigationStack {
            Group {
                if let run {
                    PairingView(run: run)
                } else if start == .scan {
                    ScanView(found: pair)
                } else {
                    PasteLinkView(found: pair)
                }
            }
            .background(Theme.window)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    if let run, run.anyPaired {
                        Button("Done") { dismiss() }
                    }
                }
                ToolbarItem(placement: .cancellationAction) {
                    if run?.anyPaired != true {
                        Button(run == nil ? "Cancel" : "Close") { dismiss() }
                    }
                }
            }
        }
        .onAppear {
            if case .link(let link) = start, run == nil {
                pair(link)
            }
        }
    }

    private func pair(_ link: String) {
        let run = PairingRun(link: link, deviceName: ThisDevice.name, platform: ThisDevice.platform)
        self.run = run
        Task { await run.run(into: machines) }
    }
}

/// Each machine in the link as it pairs: `Pairing…`, `Paired`, or why not
/// (MOB-015). When none answers, Tailscale (MOB-017).
struct PairingView: View {
    let run: PairingRun
    @Environment(Machines.self) private var machines

    var body: some View {
        List {
            if let problem = run.problem {
                Section {
                    Text(problem)
                        .foregroundStyle(Theme.text)
                        .accessibilityIdentifier("pair-problem")
                }
                .listRowBackground(Theme.elevated.color)
            }
            if !run.targets.isEmpty {
                Section {
                    ForEach(run.targets) { target in
                        PairTargetRow(target: target)
                    }
                }
                .listRowBackground(Theme.elevated.color)
            }
            if run.nothingReachable {
                Section {
                    TurnOnTailscale(again: { Task { await run.tryAgain(into: machines) } })
                }
                .listRowBackground(Theme.elevated.color)
            }
        }
        .listStyle(.insetGrouped)
        .scrollContentBackground(.hidden)
        .accessibilityIdentifier("pair-sheet")
        .navigationTitle("Pair This Phone")
        .navigationBarTitleDisplayMode(.inline)
    }
}

/// One machine in the link.
struct PairTargetRow: View {
    let target: PairingRun.Target

    var body: some View {
        HStack(spacing: 12) {
            VStack(alignment: .leading, spacing: 2) {
                HStack(alignment: .firstTextBaseline, spacing: 6) {
                    Text(target.name)
                        .foregroundStyle(Theme.text)
                    Text(target.mac ? "Mac" : "Server")
                        .font(.subheadline)
                        .foregroundStyle(Theme.text3)
                }
                Text(target.words)
                    .font(.subheadline)
                    .foregroundStyle(Theme.text2)
            }
            Spacer(minLength: 8)
            Group {
                switch target.state {
                case .pairing:
                    ProgressView()
                case .paired:
                    Image(systemName: "checkmark")
                        .foregroundStyle(Theme.accent)
                case .refused, .unreachable:
                    EmptyView()
                }
            }
            .accessibilityHidden(true)
        }
        .padding(.vertical, 2)
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("pair-\(target.name)")
    }
}

/// Nothing could be reached (MOB-017): Tailscale has to be on, on this
/// phone, as the same user as the Mac.
struct TurnOnTailscale: View {
    var again: (() -> Void)?

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("Turn on Tailscale on this phone")
                .font(.headline)
                .foregroundStyle(Theme.text)
            Text("Your Mac and servers are on your tailnet. Sign in to Tailscale here as on your Mac.")
                .font(.subheadline)
                .foregroundStyle(Theme.text2)
            HStack(spacing: 12) {
                Button("Open Tailscale") { Tailscale.open() }
                    .buttonStyle(.borderedProminent)
                if let again {
                    Button("Try Again", action: again)
                        .buttonStyle(.bordered)
                }
            }
            .padding(.top, 2)
        }
        .padding(.vertical, 6)
    }
}

/// `Paste link` (MOB-013): the link as text, where there's no camera.
struct PasteLinkView: View {
    let found: (String) -> Void
    @State private var link = ""
    @FocusState private var focused: Bool

    var body: some View {
        List {
            Section {
                TextField("nodus://pair#…", text: $link)
                    .keyboardType(.URL)
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                    .focused($focused)
                    .submitLabel(.go)
                    .onSubmit(pair)
                    .accessibilityIdentifier("pair-link")
                PasteButton(payloadType: String.self) { strings in
                    if let pasted = strings.first {
                        link = pasted
                    }
                }
            } footer: {
                Text("The link in the pairing code that Nodus on your Mac shows in Settings → Phones.")
            }
            .listRowBackground(Theme.elevated.color)
            Section {
                Button("Pair", action: pair)
                    .disabled(link.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                    .accessibilityIdentifier("pair-go")
            }
            .listRowBackground(Theme.elevated.color)
        }
        .listStyle(.insetGrouped)
        .scrollContentBackground(.hidden)
        .navigationTitle("Paste Link")
        .navigationBarTitleDisplayMode(.inline)
        .onAppear { focused = true }
    }

    private func pair() {
        let link = link.trimmingCharacters(in: .whitespacesAndNewlines)
        if !link.isEmpty {
            found(link)
        }
    }
}
