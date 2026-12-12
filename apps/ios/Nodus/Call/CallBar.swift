import AVKit
import NodusKit
import SwiftUI

/// The call bar while the phone is in a call (27 MOB-241): over every
/// screen, at the top. The call's board, how it's going, the route picker
/// (MOB-251), Mute and Leave (MOB-246), and who's in (MOB-247).
struct CallBar: View {
    let current: Calls.Current
    @Environment(Calls.self) private var calls
    @Environment(Machines.self) private var machines

    var body: some View {
        let people = machines.machine(current.machine)?.calls[current.project.id]?.people ?? []
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 10) {
                VStack(alignment: .leading, spacing: 1) {
                    Text("\(current.project.name) call")
                        .font(.subheadline.weight(.semibold))
                        .foregroundStyle(Theme.text)
                        .lineLimit(1)
                    Text(status(people))
                        .font(.caption)
                        .foregroundStyle(Theme.text2)
                        .lineLimit(1)
                        .accessibilityIdentifier("call-status")
                }
                Spacer(minLength: 8)
                RoutePicker()
                    .frame(width: 36, height: 36)
                    .accessibilityIdentifier("call-route")
                muteButton
                leaveButton
            }
            if !people.isEmpty {
                CallPeople(people: people, project: current.project.id, current: current)
            }
            if calls.microphoneRefused {
                AllowMicrophone()
            }
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 8)
        .frame(maxWidth: .infinity, alignment: .leading)
        // Up under the status bar, which it sits beneath.
        .background {
            Theme.elevated.color.ignoresSafeArea(edges: .top)
        }
        .overlay(alignment: .bottom) {
            Rectangle().fill(Theme.border).frame(height: 0.5)
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("call-bar")
    }

    /// Where the call is, or how the phone is in it.
    private func status(_ people: [CallPerson]) -> String {
        switch current.state.phase {
        case .joining: return "Joining…"
        case .reconnecting: return "Getting back in…"
        case .in: break
        }
        if current.state.prompting {
            return "Talking to Claude"
        }
        if current.state.muted {
            return "You’re muted"
        }
        return people.count == 1 ? "Just you" : "\(people.count) in the call"
    }

    private var muteButton: some View {
        let muted = current.state.muted
        return Button {
            calls.setMuted(!muted)
        } label: {
            Image(systemName: muted ? "mic.slash.fill" : "mic.fill")
                .font(.system(size: 15, weight: .semibold))
                .foregroundStyle(muted ? Theme.text : Theme.onAccent)
                .frame(width: 36, height: 36)
                .background(muted ? Theme.sunken : Theme.accent, in: Circle())
                .contentShape(Circle())
        }
        .buttonStyle(.plain)
        .disabled(calls.microphoneRefused)
        .accessibilityLabel(muted ? "Unmute" : "Mute")
        .accessibilityIdentifier("call-mute")
    }

    private var leaveButton: some View {
        Button {
            calls.leave()
        } label: {
            Image(systemName: "phone.down.fill")
                .font(.system(size: 14, weight: .semibold))
                .foregroundStyle(Theme.onAccent)
                .frame(width: 36, height: 36)
                .background(Theme.waiting, in: Circle())
                .contentShape(Circle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel("Leave")
        .accessibilityIdentifier("call-leave")
    }
}

/// A board's call, on its project's screens while the phone isn't in it
/// (MOB-241): who's in, and Join. It shows while people are in it, or to
/// say why the phone's last try ended (MOB-242, MOB-243).
struct ProjectCallBar: View {
    let project: Project
    let machine: MachineModel
    @Environment(Calls.self) private var calls

    var body: some View {
        let people = machine.calls[project.id]?.people ?? []
        let problem = calls.problem(for: project.id, on: machine)
        if Calls.has(machine), !calls.isIn(project.id, on: machine), !people.isEmpty || problem != nil {
            VStack(alignment: .leading, spacing: 8) {
                HStack(spacing: 10) {
                    Text("Call on this board")
                        .font(.subheadline.weight(.semibold))
                        .foregroundStyle(Theme.text)
                    Spacer(minLength: 8)
                    JoinButton(project: project, machine: machine)
                }
                if !people.isEmpty {
                    CallPeople(people: people, project: project.id, current: nil)
                }
                if let problem {
                    Text(problem)
                        .font(.caption)
                        .foregroundStyle(Theme.waiting)
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityIdentifier("call-problem")
                }
            }
            .padding(.horizontal, 16)
            .padding(.vertical, 8)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(Theme.elevated)
            .overlay(alignment: .bottom) {
                Rectangle().fill(Theme.border).frame(height: 0.5)
            }
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("call-join-bar")
        }
    }

}

/// Join (MOB-242): into a board's call, muted, out of any other.
struct JoinButton: View {
    let project: Project
    let machine: MachineModel
    var compact = false
    @Environment(Calls.self) private var calls

    var body: some View {
        Button {
            Task { await calls.join(project, on: machine) }
        } label: {
            if compact {
                Image(systemName: "phone.fill")
            } else {
                Label("Join", systemImage: "phone.fill")
                    .font(.subheadline.weight(.semibold))
                    .labelStyle(.titleAndIcon)
            }
        }
        .buttonStyle(.borderedProminent)
        .buttonBorderShape(.capsule)
        .tint(Theme.added.color)
        .controlSize(.small)
        .disabled(machine.readOnly)
        .accessibilityLabel("Join the call")
        .accessibilityIdentifier("call-join")
    }
}

/// Who's in a call (MOB-247), in the order they joined: each one's avatar
/// and login, dimmed while their board is another, ringed while they talk,
/// and marked while they talk to Claude (UI-348).
struct CallPeople: View {
    let people: [CallPerson]
    /// The call's project.
    let project: String
    /// The phone's call, when it's this one: who's this phone, and levels.
    let current: Calls.Current?

    var body: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 14) {
                ForEach(people) { person in
                    let me = current?.isMe(person) == true
                    let elsewhere = !me && person.board != project
                    HStack(spacing: 8) {
                        CallAvatar(
                            login: person.login, color: Color(hex: person.color),
                            level: current?.level(of: person) ?? 0, prompting: person.prompting)
                        Text(me ? "You" : person.login)
                            .font(.caption.weight(.medium))
                            .foregroundStyle(Theme.text)
                    }
                    .opacity(elsewhere ? 0.45 : 1)
                    .accessibilityElement(children: .ignore)
                    .accessibilityLabel(label(person, me: me, elsewhere: elsewhere))
                    .accessibilityIdentifier("call-person-\(me ? "me" : person.login)")
                }
            }
            .padding(.vertical, 2)
        }
        .scrollClipDisabled()
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("call-people")
    }

    private func label(_ person: CallPerson, me: Bool, elsewhere: Bool) -> String {
        var words = [me ? "You" : person.login]
        if person.prompting {
            words.append("talking to Claude")
        }
        if elsewhere {
            words.append("on another board")
        }
        return words.joined(separator: ", ")
    }
}

/// Someone's initial in their colour, with a ring that swells as they talk
/// and the sparkle while they talk to Claude.
struct CallAvatar: View {
    let login: String
    let color: Color
    var level: Float = 0
    var prompting = false

    var body: some View {
        Text(login.prefix(1).uppercased())
            .font(.system(size: 11, weight: .semibold))
            .foregroundStyle(.white)
            .frame(width: 24, height: 24)
            .background(color, in: Circle())
            .background {
                Circle()
                    .strokeBorder(color, lineWidth: 2)
                    .padding(-3)
                    .scaleEffect(1 + CGFloat(min(level, 1)) * 0.25)
                    .opacity(level > 0.08 ? 0.8 : 0)
                    .animation(.easeOut(duration: 0.12), value: level)
            }
            .overlay(alignment: .bottomTrailing) {
                if prompting {
                    Sparkle(size: 11)
                        .padding(1.5)
                        .background(Theme.elevated, in: Circle())
                        .offset(x: 4, y: 4)
                }
            }
    }
}

/// MOB-252: the microphone isn't allowed, so the call only plays.
struct AllowMicrophone: View {
    var body: some View {
        HStack(spacing: 8) {
            Text(Calls.allowMicrophone)
                .font(.caption)
                .foregroundStyle(Theme.waiting)
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityIdentifier("call-microphone")
            Spacer(minLength: 4)
            Button("Open Settings") {
                if let settings = URL(string: UIApplication.openSettingsURLString) {
                    UIApplication.shared.open(settings)
                }
            }
            .font(.caption.weight(.semibold))
            .accessibilityIdentifier("call-settings")
        }
    }
}

/// The system's picker of where sound plays (MOB-251): the speaker,
/// headphones, a car.
struct RoutePicker: UIViewRepresentable {
    func makeUIView(context: Context) -> AVRoutePickerView {
        let picker = AVRoutePickerView()
        picker.prioritizesVideoDevices = false
        picker.tintColor = UIColor(Theme.text2.color)
        picker.activeTintColor = UIColor(Theme.accent.color)
        return picker
    }

    func updateUIView(_ picker: AVRoutePickerView, context: Context) {}
}
