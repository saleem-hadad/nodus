import Foundation
import NodusKit
import Testing

@testable import Nodus

@Suite("The machines and their projects")
struct MachinesTests {
    /// MOB-196: a debug build connects to the machine its launch arguments
    /// name, with no pairing.
    @Test func theLaunchArgumentsNameADevMachine() {
        #expect(
            DevMachine(arguments: ["Nodus", "-NodusDevMachine", "http://127.0.0.1:7420", "-NodusDevToken", "t0k"])
                == DevMachine(url: "http://127.0.0.1:7420", token: "t0k"))
        #expect(
            DevMachine(arguments: ["Nodus", "-NodusDevMachine", "http://studio:7421"])
                == DevMachine(url: "http://studio:7421", token: "dev"))
        #expect(DevMachine(arguments: ["Nodus"]) == nil)
        #expect(DevMachine(arguments: ["Nodus", "-NodusDevMachine"]) == nil)
        #expect(DevMachine(arguments: ["Nodus", "-NodusDevMachine", " "]) == nil)
    }

    /// A debug build takes the look it's told to over the system's.
    @Test func theLaunchArgumentsCanSetTheLook() {
        #expect(DevAppearance.from(arguments: ["Nodus", "-NodusAppearance", "dark"]) == .dark)
        #expect(DevAppearance.from(arguments: ["Nodus", "-NodusAppearance", "light"]) == .light)
        #expect(DevAppearance.from(arguments: ["Nodus", "-NodusAppearance", "dim"]) == nil)
        #expect(DevAppearance.from(arguments: ["Nodus"]) == nil)
    }

    @MainActor
    @Test func noArgumentsNoMachines() {
        let store = MachineStore(
            folder: FileManager.default.temporaryDirectory.appending(path: "nodus-tests-\(UUID().uuidString)"),
            service: "dev.saleem.nodus.ios.tests.\(UUID().uuidString)")
        #expect(Machines(store: store, dev: nil).all.isEmpty)
    }

    /// `-NodusForgetMachines` starts a debug build from nothing, for the UI
    /// tests.
    @Test func theLaunchArgumentsCanForgetTheMachines() {
        #expect(DevFlags.forgetMachines(arguments: ["Nodus", "-NodusForgetMachines"]))
        #expect(!DevFlags.forgetMachines(arguments: ["Nodus"]))
    }

    /// MOB-110: the Mac grid's order, the most recently opened first and
    /// then the newest, with archived projects left out.
    @Test func projectsAreInTheMacsOrder() throws {
        func project(_ id: String, created: Double, opened: Double? = nil, archived: Bool? = nil) throws -> Project {
            var fields: [String: Any] = [
                "id": id, "name": id, "repoPath": "/Users/example/\(id)", "color": "blue", "createdAt": created,
            ]
            fields["openedAt"] = opened
            fields["archived"] = archived
            return try JSONDecoder().decode(Project.self, from: JSONSerialization.data(withJSONObject: fields))
        }
        let projects = [
            try project("old", created: 1),
            try project("new", created: 3),
            try project("opened-long-ago", created: 2, opened: 10),
            try project("opened-just-now", created: 1, opened: 20),
            try project("archived", created: 4, opened: 30, archived: true),
        ]
        #expect(ProjectOrder.listed(projects).map(\.id) == ["opened-just-now", "opened-long-ago", "new", "old"])
    }

    /// The fixtures' projects, as the fake machine lists them.
    @Test func theFixturesProjectsList() throws {
        let fixtures = repository.appending(path: "apps/ios/Fixtures/answers/projects")
        let projects = try JSONDecoder().decode(
            [Project].self, from: Data(contentsOf: fixtures.appending(path: "list.json")))
        let stats = try JSONDecoder().decode(
            [String: ProjectStats].self, from: Data(contentsOf: fixtures.appending(path: "stats.json")))
        #expect(ProjectOrder.listed(projects).map(\.name) == ["Shop", "Website"])
        #expect(ProjectOrder.counts(try #require(stats["p-shop"])) == "1 working · 2 waiting")
    }

    @Test func aFailedCallSaysTheMachinesWords() {
        #expect(
            MachineModel.why(MachineError.Call(channel: "projects:list", message: "Not connected to the server"))
                == "Not connected to the server")
    }
}
