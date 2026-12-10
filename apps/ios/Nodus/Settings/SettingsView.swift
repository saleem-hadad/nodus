import NodusKit
import SwiftUI

/// The app's Settings (27 MOB-019): the machines this phone paired with,
/// each with `Remove`, and pairing another.
struct SettingsView: View {
    @Environment(Machines.self) private var machines
    @Environment(Pairing.self) private var pairing
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        @Bindable var pairing = pairing
        NavigationStack {
            List {
                Section("Machines") {
                    ForEach(machines.paired) { machine in
                        MachineSettingsRow(machine: machine)
                    }
                    if machines.paired.isEmpty {
                        Text("No machines yet")
                            .foregroundStyle(Theme.text2)
                    }
                }
                .listRowBackground(Theme.elevated.color)
                Section {
                    if Pairing.canScan {
                        Button("Scan Code") { pairing.sheet = .scan }
                    }
                    Button("Paste Link") { pairing.sheet = .paste }
                } header: {
                    Text("Pair")
                } footer: {
                    Text("One code from Nodus on your Mac pairs this phone with the Mac and the servers it’s signed in to.")
                }
                .listRowBackground(Theme.elevated.color)
            }
            .listStyle(.insetGrouped)
            .scrollContentBackground(.hidden)
            .background(Theme.window)
            .accessibilityIdentifier("settings-list")
            .navigationTitle("Settings")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button("Done") { dismiss() }
                }
            }
        }
        // While Settings is up, pairing shows over it.
        .sheet(item: $pairing.sheet) { start in
            PairSheet(start: start)
        }
    }
}

/// A paired machine: its name, `Mac` or `Server`, its address and when it
/// last connected, with `Remove`.
struct MachineSettingsRow: View {
    let machine: MachineModel
    @Environment(Machines.self) private var machines
    @State private var asking = false
    @State private var removing = false

    var body: some View {
        HStack(spacing: 12) {
            VStack(alignment: .leading, spacing: 2) {
                HStack(alignment: .firstTextBaseline, spacing: 6) {
                    Text(machine.name)
                        .foregroundStyle(Theme.text)
                    Text(machine.kind == .mac ? "Mac" : "Server")
                        .font(.subheadline)
                        .foregroundStyle(Theme.text3)
                }
                Text(machine.id)
                    .font(.footnote.monospaced())
                    .foregroundStyle(Theme.text2)
                    .lineLimit(1)
                    .truncationMode(.middle)
                Text(connected)
                    .font(.footnote)
                    .foregroundStyle(Theme.text3)
            }
            Spacer(minLength: 8)
            if removing {
                ProgressView()
            } else {
                Button("Remove", role: .destructive) { asking = true }
                    .buttonStyle(.borderless)
                    .accessibilityIdentifier("remove-\(machine.name)")
            }
        }
        .padding(.vertical, 2)
        .confirmationDialog("Remove \(machine.name)?", isPresented: $asking, titleVisibility: .visible) {
            Button("Remove", role: .destructive) {
                removing = true
                Task { await machines.remove(machine) }
            }
        } message: {
            Text(
                machine.kind == .mac
                    ? "This phone forgets it. Remove the phone on the Mac too, in Settings → Phones."
                    : "This phone forgets it, and is signed out there.")
        }
    }

    /// When it last connected: now, or the time it was last seen.
    private var connected: String {
        if machine.status.state == .connected {
            return "Connected now"
        }
        guard let lastSeen = machine.lastSeen else { return "Not connected yet" }
        return "Last connected \(Away.time(lastSeen))"
    }
}
