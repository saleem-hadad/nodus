import Foundation
import NodusKit
import UIKit

/// How a machine that can't be reached reads (27 MOB-111, MOB-112).
enum Away {
    /// A machine's group header while it's away: `Asleep · last seen 14:02`
    /// for a Mac, `Can’t be reached · last seen 14:02` for a server.
    static func header(kind: MachineKind, lastSeen: Date?, now: Date = .now) -> String {
        let away = kind == .mac ? "Asleep" : "Can’t be reached"
        guard let lastSeen else { return away }
        return "\(away) · last seen \(time(lastSeen, now: now))"
    }

    /// The bar over an away machine's project: `Read-only · last seen 14:02`.
    static func readOnly(lastSeen: Date?, now: Date = .now) -> String {
        guard let lastSeen else { return "Read-only" }
        return "Read-only · last seen \(time(lastSeen, now: now))"
    }

    /// A machine that turned this phone's token down: it was removed there.
    static let removed = "It turned this phone down. Pair it again."

    /// When it was last seen: the time today (`14:02`), `Yesterday 14:02`,
    /// or the day before that (`3 Dec 14:02`).
    static func time(
        _ date: Date, now: Date = .now, calendar: Calendar = .current, locale: Locale = .current
    ) -> String {
        var style = Date.FormatStyle(date: .omitted, time: .shortened, locale: locale, calendar: calendar)
        style.timeZone = calendar.timeZone
        let clock = date.formatted(style)
        if calendar.isDate(date, inSameDayAs: now) {
            return clock
        }
        if let yesterday = calendar.date(byAdding: .day, value: -1, to: now),
            calendar.isDate(date, inSameDayAs: yesterday)
        {
            return "Yesterday \(clock)"
        }
        var day = Date.FormatStyle(locale: locale, calendar: calendar).day().month(.abbreviated)
        day.timeZone = calendar.timeZone
        return "\(date.formatted(day)) \(clock)"
    }
}

/// Tailscale on this phone (MOB-017, MOB-029): the phone reaches its Mac and
/// servers only over the tailnet.
enum Tailscale {
    /// Tailscale's app, where it takes the link, else its App Store page.
    static let app = URL(string: "tailscale://")!
    static let appStore = URL(string: "https://apps.apple.com/app/tailscale/id1470499037")!

    /// Opens Tailscale, or its App Store page when it isn't installed.
    @MainActor static func open() {
        Task {
            if await !UIApplication.shared.open(app) {
                _ = await UIApplication.shared.open(appStore)
            }
        }
    }
}
