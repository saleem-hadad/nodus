import NodusKit
import SwiftUI

/// + on the home (27 MOB-160…MOB-166): one line and one tap. A field with
/// a mic and Send, and under it the chip `Starts in ‹project› · Change`,
/// which Claude's guess moves while the words settle, with its reason under
/// it. Change picks the project by hand. Send starts a session there, and
/// the new card's chat opens.
struct StartSheet: View {
    @Bindable var model: StartModel
    /// The new card's chat, once the sheet has closed.
    let started: (ChatRef) -> Void
    @Environment(Machines.self) private var machines
    @Environment(\.dismiss) private var dismiss
    @Environment(\.openURL) private var openURL
    @State private var mic = MicModel()
    @State private var picking = false
    @FocusState private var focused: Bool

    var body: some View {
        NavigationStack {
            VStack(alignment: .leading, spacing: 10) {
                pill
                chip
                if let problem = model.problem {
                    Text(problem)
                        .font(.footnote)
                        .foregroundStyle(Theme.waiting)
                        .padding(.horizontal, 4)
                        .accessibilityIdentifier("start-problem")
                }
                if let problem = mic.problem {
                    micProblem(problem)
                }
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 16)
            .padding(.top, 8)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
            .background(Theme.window)
            .navigationTitle("Start something")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Close", systemImage: "xmark") { dismiss() }
                        .accessibilityIdentifier("start-close")
                }
            }
            .navigationDestination(isPresented: $picking) {
                StartPicker(model: model) { picking = false }
            }
        }
        .presentationDetents([.medium, .large])
        .presentationBackground(Theme.window.color)
        .accessibilityIdentifier("start-sheet")
        .onAppear {
            model.opened(machines)
            focused = true
        }
        .onChange(of: model.text) { model.edited(machines) }
        // Projects that come after it opened give the chip one.
        .onChange(of: machines.all.map(\.listed.count)) { model.listed(machines) }
        .onDisappear { mic.cancel() }
    }

    /// The field, with the mic and Send at its end, as the composer has
    /// them (MOB-125).
    private var pill: some View {
        HStack(alignment: .bottom, spacing: 6) {
            TextField("What should Claude do?", text: $model.text, selection: $model.selection, axis: .vertical)
                .lineLimit(1...8)
                .font(.body)
                .foregroundStyle(Theme.text)
                .tint(Theme.accent.color)
                .focused($focused)
                .padding(.vertical, 6)
                .frame(minHeight: 32)
                .accessibilityIdentifier("start-field")
                .onKeyPress(.return, phases: .down) { press in
                    guard !press.modifiers.contains(.shift) else { return .ignored }
                    send()
                    return .handled
                }
            MicButton(mic: mic, id: "start-mic", action: speak)
            Button(action: send) {
                Group {
                    if model.sending {
                        ProgressView()
                            .controlSize(.small)
                            .tint(Theme.onAccent.color)
                    } else {
                        Image(systemName: "arrow.up")
                            .font(.system(size: 15, weight: .bold))
                    }
                }
                .foregroundStyle(ready ? Theme.onAccent : Theme.text3)
                .frame(width: 32, height: 32)
                .background(ready || model.sending ? Theme.accent : Theme.pressed, in: Circle())
                .animation(.spring(duration: 0.3, bounce: 0.3), value: ready)
            }
            .buttonStyle(.plain)
            .disabled(!ready)
            .accessibilityLabel("Start")
            .accessibilityIdentifier("start-send")
        }
        .padding(.leading, 16)
        .padding(.trailing, 6)
        .padding(.vertical, 6)
        .background(Theme.elevated, in: RoundedRectangle(cornerRadius: 22))
        .overlay(
            RoundedRectangle(cornerRadius: 22)
                .strokeBorder(focused ? Theme.borderStrong : Theme.border, lineWidth: 0.5)
        )
    }

    /// `Starts in ‹project› · Change` (MOB-160), and Claude's reason under
    /// it when it guessed the project (MOB-161).
    @ViewBuilder private var chip: some View {
        let shown = model.project.flatMap { machines.project($0) }
        VStack(alignment: .leading, spacing: 3) {
            HStack(spacing: 6) {
                Button { picking = true } label: {
                    HStack(spacing: 6) {
                        if let (_, project) = shown {
                            Circle()
                                .fill(Theme.folder(project.color))
                                .frame(width: 8, height: 8)
                            Text("Starts in \(Text(project.name).foregroundStyle(Theme.text)) ·")
                                .foregroundStyle(Theme.text2)
                        } else {
                            Text("No project to start in ·")
                                .foregroundStyle(Theme.text2)
                        }
                        Text("Change")
                            .foregroundStyle(Theme.accent)
                    }
                    .font(.subheadline)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(shown.map { "Starts in \($0.1.name) · Change" } ?? "No project to start in · Change")
                .accessibilityValue(model.project?.project ?? "")
                .accessibilityIdentifier("start-chip")
                if model.guessing {
                    ProgressView()
                        .controlSize(.mini)
                        .accessibilityIdentifier("start-guessing")
                }
            }
            if let why = model.why {
                Text(why)
                    .font(.footnote)
                    .foregroundStyle(Theme.text3)
                    .transition(.opacity)
                    .accessibilityIdentifier("start-why")
            }
        }
        .padding(.horizontal, 4)
        .animation(.easeOut(duration: 0.18), value: model.project)
        .animation(.easeOut(duration: 0.18), value: model.why)
    }

    private var ready: Bool {
        model.ready(machines)
    }

    private func send() {
        guard ready else { return }
        mic.cancel()
        Task {
            if let chat = await model.send(machines) {
                dismiss()
                started(chat)
            }
        }
    }

    /// The mic (MOB-129): the words go in at the caret, through the chip's
    /// machine when it's a Mac, else another Mac.
    private func speak() {
        let machine = model.project.flatMap { machines.machine($0.machine) }
        let mac = machine.flatMap { machines.voice(for: $0) } ?? machines.all.first { $0.kind == .mac && !$0.readOnly }
        let hint = mac != nil && mac?.id == model.project?.machine ? model.project?.project : nil
        Task {
            await mic.tap(mac: mac, projectId: hint) { words in
                model.put(words)
                focused = true
            }
        }
    }

    /// Why the mic couldn't (MOB-130), as the composer says it.
    private func micProblem(_ problem: MicModel.Problem) -> some View {
        HStack(spacing: 8) {
            Text(problem.text)
                .font(.footnote)
                .foregroundStyle(Theme.text2)
                .frame(maxWidth: .infinity, alignment: .leading)
                .accessibilityIdentifier("start-mic-problem")
            if problem.settings {
                Button("Open Settings") {
                    if let settings = URL(string: UIApplication.openSettingsURLString) {
                        openURL(settings)
                    }
                }
                .font(.footnote.weight(.medium))
                .buttonStyle(.borderless)
                .tint(Theme.accent.color)
                .fixedSize()
            }
        }
        .padding(.horizontal, 4)
    }
}

/// Change (MOB-163): every project by machine, as the home lists them. An
/// away machine's are greyed out, since nothing can start there.
struct StartPicker: View {
    let model: StartModel
    let done: () -> Void
    @Environment(Machines.self) private var machines

    var body: some View {
        List {
            ForEach(machines.all) { machine in
                Section {
                    ForEach(machine.listed) { project in
                        let ref = ProjectRef(machine: machine.id, project: project.id)
                        Button {
                            model.pick(ref)
                            done()
                        } label: {
                            HStack(spacing: 12) {
                                Circle()
                                    .fill(Theme.folder(project.color))
                                    .frame(width: 10, height: 10)
                                Text(project.name)
                                    .foregroundStyle(Theme.text)
                                Spacer()
                                if model.project == ref {
                                    Image(systemName: "checkmark")
                                        .font(.subheadline.weight(.semibold))
                                        .foregroundStyle(Theme.accent)
                                }
                            }
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .disabled(machine.readOnly)
                        .opacity(machine.readOnly ? 0.45 : 1)
                        .accessibilityIdentifier("start-project-\(project.id)")
                    }
                } header: {
                    HStack(alignment: .firstTextBaseline, spacing: 6) {
                        Text(machine.name)
                            .font(.headline)
                            .foregroundStyle(Theme.text)
                        Text(machine.kind == .mac ? "Mac" : "Server")
                            .foregroundStyle(Theme.text3)
                        Spacer(minLength: 8)
                        if let state = ConnectionWords(machine) {
                            Text(state.text)
                                .font(.footnote)
                                .foregroundStyle(Theme.text3)
                                .lineLimit(1)
                        }
                    }
                    .textCase(nil)
                }
                .listRowBackground(Theme.elevated.color)
            }
        }
        .listStyle(.insetGrouped)
        .scrollContentBackground(.hidden)
        .background(Theme.window)
        .navigationTitle("Start in")
        .navigationBarTitleDisplayMode(.inline)
        .accessibilityIdentifier("start-picker")
    }
}
