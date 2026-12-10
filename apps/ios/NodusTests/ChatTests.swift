import Foundation
import NodusKit
import Testing

@testable import Nodus

/// A session's chat (27 MOB-120…MOB-124, MOB-132): how its entries become
/// rows, the words it shows, Claude's Markdown, and the chat kept in a
/// machine's snapshot.
@Suite("A session's chat")
struct ChatTests {
    private func entries(_ json: String) throws -> [ChatEntry] {
        try JSONDecoder().decode([ChatEntry].self, from: Data(json.utf8))
    }

    private func fixture<T: Decodable>(_ path: String, as _: T.Type = T.self) throws -> T {
        let file = repository.appending(path: "apps/ios/Fixtures/\(path)")
        return try JSONDecoder().decode(T.self, from: Data(contentsOf: file))
    }

    /// CHAT-009: a run of tool calls is one row; Claude's first row after
    /// the user's message carries its name, and a notice or an error row is
    /// no one's, so Claude's words after one don't.
    @Test func entriesBecomeRows() throws {
        let chat = try entries(
            #"""
            [
              {"kind":"text","id":"a-0","at":1,"markdown":"From before"},
              {"kind":"user","id":"u-1","at":2,"text":"Fix it"},
              {"kind":"text","id":"a-1","at":3,"markdown":"Looking"},
              {"kind":"tool","id":"t-1","at":4,"name":"Read","detail":"a.ts","done":true},
              {"kind":"tool","id":"t-2","at":5,"name":"Edit","detail":"a.ts"},
              {"kind":"notice","id":"n-1","at":6,"text":"Interrupted"},
              {"kind":"text","id":"a-2","at":7,"markdown":"Carrying on"},
              {"kind":"drawing","id":"d-1","at":8},
              {"kind":"error","id":"e-1","at":9,"text":"API Error: 529 Overloaded","passing":true},
              {"kind":"user","id":"u-2","at":10,"text":"Continue.","queued":true},
              {"kind":"tool","id":"t-3","at":11,"name":"Bash","detail":"npm test"}
            ]
            """#)
        let rows = ChatRow.make(chat, shown: ["u-1": Shown(words: "Fix it, please")])
        #expect(rows.map(\.id) == ["a-0", "u-1", "a-1", "t-1", "n-1", "a-2", "e-1", "u-2", "t-3"])
        #expect(rows.map(\.header) == [true, false, true, false, false, false, false, false, true])
        guard case .tools(let run) = rows[3].body, case .user(_, let shown) = rows[1].body else {
            Issue.record("\(rows)")
            return
        }
        #expect(run.map(\.id) == ["t-1", "t-2"])
        #expect(shown?.words == "Fix it, please")
        #expect(rows[1].isUser && !rows[2].isUser)
        #expect(rows[3].at == 4)
    }

    /// One entry of each kind: each becomes a row, the three tool calls one.
    @Test func everyKindBecomesARow() throws {
        let all = try fixture("chat-entries.json", as: [ChatEntry].self)
        let rows = ChatRow.make(all)
        #expect(rows.count == 13)
        #expect(rows.filter(\.isUser).count == 4)
    }

    /// CHAT-037, CHAT-053, CHAT-007: the words around the rows.
    @Test func theRowsWords() throws {
        let chat = try entries(
            #"""
            [
              {"kind":"user","id":"u-1","at":1,"text":"a","queued":true},
              {"kind":"user","id":"u-2","at":1,"text":"b","midTurn":true},
              {"kind":"user","id":"u-3","at":1,"text":"c"}
            ]
            """#)
        let how = chat.map { entry -> String? in
            if case .user(let user) = entry { ChatWords.how(user) } else { nil }
        }
        #expect(how == ["Queued while Claude worked", "Sent while Claude worked", nil])
        #expect(ChatWords.error("API Error: 529 Overloaded") == "529 Overloaded")
        #expect(ChatWords.error("Something else") == "Something else")

        // Answers in the order the message sent them, not by name.
        let message = "<nodus-answers to=\"t\" title=\"T\">\n{\n  \"Where?\": \"Here\",\n  \"Also\": [\"a\", \"b\"]\n}\n</nodus-answers>"
        let answers = try JSONDecoder().decode(
            Answers.self, from: Data(#"{"to":"t","title":"T","answers":{"Where?":"Here","Also":["a","b"]}}"#.utf8))
        let lines = ChatWords.answers(answers, in: message)
        #expect(lines.map(\.question) == ["Where?", "Also"])
        #expect(lines.map(\.answer) == ["Here", "a, b"])
    }

    /// CHAT-019: what Claude is doing, from the last row.
    @Test func whatClaudeIsDoing() throws {
        #expect(ChatWords.doing(name: "Read", detail: "look.rs") == "Reading look.rs")
        #expect(ChatWords.doing(name: "Bash", detail: "cargo test\necho done") == "Running cargo test")
        #expect(ChatWords.doing(name: "Grep", detail: "round") == "Searching for “round”")
        #expect(ChatWords.doing(name: "Edit", detail: "") == "Editing a file")
        #expect(ChatWords.doing(name: "WebFetch", detail: "https://example.com/a/b") == "Reading example.com")
        #expect(ChatWords.doing(name: "show_visual", detail: "") == "Using show visual")
        #expect(ChatWords.doing(name: "Bash", detail: String(repeating: "x", count: 80)).count == "Running ".count + 40)

        let thinking = ChatRow.make(try entries(#"[{"kind":"user","id":"u","at":1,"text":"Go"}]"#))
        #expect(ChatWords.doing(thinking) == "Thinking…")
        let running = ChatRow.make(
            try entries(#"[{"kind":"tool","id":"t","at":1,"name":"Bash","detail":"npm run lint"}]"#))
        #expect(ChatWords.doing(running) == "Running npm run lint")
        let done = ChatRow.make(
            try entries(#"[{"kind":"tool","id":"t","at":1,"name":"Bash","detail":"npm test","done":true}]"#))
        #expect(ChatWords.doing(done) == "Working…")
    }

    /// CHAT-035: the time beside Claude's name: today's time, else the day
    /// and the time.
    @Test func whenClaudeSpoke() {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = TimeZone(identifier: "Europe/London")!
        let locale = Locale(identifier: "en_GB")
        // 10 December 2026, 14:02 in London.
        let now = Date(timeIntervalSince1970: 1_796_911_320)
        let at = { (ago: Double) in
            ChatWords.time((now.timeIntervalSince1970 - ago) * 1000, now: now, calendar: calendar, locale: locale)
        }
        #expect(at(60 * 60) == "13:02")
        #expect(at(24 * 3600) == "Yesterday, 14:02")
        #expect(at(3 * 24 * 3600) == "7 Dec, 14:02")
        #expect(ChatWords.took(12) == "12s")
        #expect(ChatWords.took(4 * 60 + 12) == "4m 12s")
        #expect(ChatWords.took(3600 + 4 * 60) == "1h 4m")
    }

    /// CHAT-028, CONS-036: how a page and a consultation stand.
    @Test func pagesAndConsultations() throws {
        let shows = try entries(
            #"""
            [
              {"kind":"page","id":"p-1","at":1,"title":"A"},
              {"kind":"page","id":"p-2","at":1,"title":"B","viewId":"v"},
              {"kind":"page","id":"p-3","at":1,"title":"C","viewId":"v","answered":{"x":1}},
              {"kind":"consult","id":"c-1","at":1,"consult":{"consultant":"ux","rounds":[{"ask":"?"}]}},
              {"kind":"consult","id":"c-2","at":1,"consult":{"consultant":"ux","rounds":[{"ask":"?","answer":"!"}]}}
            ]
            """#)
        let states = shows.map { entry -> String in
            switch entry {
            case .page(let page): ChatWords.page(page)
            case .consult(let consult): ChatWords.consult(consult.consult)
            default: ""
            }
        }
        #expect(
            states == [
                "Putting it on the board…", "On the board, beside this session", "On the board · Answered",
                "Thinking it over…", "Answered",
            ])
    }

    /// CHAT-009: Claude's Markdown in blocks: a heading, a numbered list,
    /// code, a table, and a paragraph whose inline code doesn't split it.
    @Test func claudesMarkdown() {
        let blocks = Markdown.blocks(
            """
            ## How a total is worked out

            1. **The cart** keeps each line's `price`.
            2. **Tax** is added per line.

            - one
            - two

            ```ts
            const total = 1;
            ```

            | Where | When |
            |---|---|
            | `total.ts` | each line |
            | `pdf.ts` | the total |

            Use `round` once, at the end.
            """)
        let kinds = blocks.map(\.kind)
        #expect(kinds.count == 8, "\(kinds)")
        #expect(kinds.first == .heading(2))
        #expect(kinds[1] == .item(depth: 0, marker: "1."))
        #expect(kinds[2] == .item(depth: 0, marker: "2."))
        #expect(kinds[3] == .item(depth: 0, marker: "•"))
        #expect(kinds[5] == .code)
        #expect(String(blocks[5].text.characters) == "const total = 1;")
        guard case .table(let rows) = kinds[6] else {
            Issue.record("no table: \(kinds)")
            return
        }
        #expect(rows.map(\.header) == [true, false, false])
        #expect(rows.map { $0.cells.map { String($0.characters) } } == [["Where", "When"], ["total.ts", "each line"], ["pdf.ts", "the total"]])
        #expect(kinds[7] == .paragraph)
        #expect(String(blocks[7].text.characters) == "Use round once, at the end.")
        #expect(String(blocks[1].text.characters) == "The cart keeps each line's price.")
    }

    /// MOB-132: a snapshot keeps the chats' newest rows, and one from
    /// before chats still reads.
    @Test func snapshotsKeepChats() throws {
        let id = UUID().uuidString
        let store = MachineStore(
            folder: FileManager.default.temporaryDirectory.appending(path: "nodus-tests-\(id)"),
            service: "dev.saleem.nodus.ios.tests.\(id)")
        defer { store.forgetEverything() }
        let page = ChatPage(
            total: 15, entries: try fixture("chat-entries.json"), shown: ["u-1": Shown(words: "Move it")])
        let snapshot = Snapshot(
            hello: nil, projects: [], stats: [:], chats: ["s-3": SavedChat(page: page, savedAt: Date(timeIntervalSince1970: 1_700_000_000))],
            savedAt: Date(timeIntervalSince1970: 1_700_000_000))
        store.keep(snapshot, for: "http://studio")
        #expect(store.snapshot(for: "http://studio") == snapshot)
        let older = #"{"projects":[],"stats":{},"savedAt":1700000000}"#
        #expect(try JSONDecoder.store.decode(Snapshot.self, from: Data(older.utf8)).chats == nil)
    }

    /// SRV-166: a server from before reading chats out says so as it says
    /// it of any call it doesn't know.
    @Test func aMachineFromBeforeChats() {
        #expect(ChatCall.unknown("Not available on a server"))
        #expect(!ChatCall.unknown("Not connected to the server"))
    }
}
