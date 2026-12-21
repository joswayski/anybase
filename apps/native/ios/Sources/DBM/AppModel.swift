import Combine
import Foundation
import UIKit

@MainActor
final class AppModel: ObservableObject {
    enum Route { case connections, workspace }
    @Published var profiles: [Profile] = []
    @Published var route = Route.connections
    @Published var active: Profile?
    @Published var databases: [String] = []
    @Published var database = ""
    @Published var schema: [SchemaItem] = [] { didSet { schemaRevision &+= 1 } }
    private(set) var schemaRevision = 0
    var sql = ""
    @Published private(set) var lastExecuted: String?
    @Published var queryGrid = GridData()
    /// The open table or Redis key view; its changes are announced with `tableChanged()`.
    @Published var table: TableState?
    @Published var showingTable = false
    @Published var history: [[String: Any]] = []
    @Published var loading = false
    @Published var error: String?
    @Published var privacyEpoch = 0
    private var started = false
    private var disposeTaskID: UIBackgroundTaskIdentifier = .invalid
    let bridge = Bridge()
    var isDemo: Bool { bridge.demo }
    var readOnly: Bool { active?.readOnly ?? true }
    /// Rows can be edited and deleted: a writable connection and a table with a primary key.
    var tableEditable: Bool { !readOnly && !(table?.page?.primaryKey.isEmpty ?? true) }
    /// Redis keys are added with commands, not rows.
    var canAddRows: Bool { tableEditable && active?.engine != .redis }

    func start() {
        guard !started else { return }; started = true; loading = true
        let epoch = privacyEpoch
        bridge.start { [weak self] result in
            guard let self, self.privacyEpoch == epoch else { return }
            if case .failure = result { self.started = false }
            self.received(result) { self.loadProfiles() }
        }
    }
    func loadProfiles() { send(["command": "listProfiles"]) { [weak self] value in
        self?.profiles = (value as? [[String: Any]] ?? []).map { Profile($0["profile"] as? [String: Any] ?? [:]) }.sorted { $0.name < $1.name }
    } }
    func save(_ draft: ProfileDraft, completion: @escaping (Bool) -> Void) {
        // Plain save never retains a password in Rust memory; clear any prior
        // in-memory password for this profile while preserving saved fields.
        var sanitized = draft
        sanitized.password = ""
        send(["command": "saveProfile", "input": sanitized.input]) { [weak self] _ in
            self?.loadProfiles()
            completion(true)
        } failure: { _ in completion(false) }
    }
    func saveAndConnect(_ draft: ProfileDraft, completion: @escaping (Bool) -> Void) {
        send(["command": "saveProfile", "input": draft.input]) { [weak self] value in
            guard let self, let object = value as? [String: Any] else { completion(false); return }
            let profile = Profile(object)
            self.profiles.removeAll { $0.id == profile.id }
            self.profiles.append(profile); self.profiles.sort { $0.name < $1.name }
            self.connect(profile) { [weak self] ok in
                if ok {
                    completion(true)
                } else {
                    // Release the in-memory password stored by saveProfile when connect fails.
                    self?.bridge.call(["command": "disconnect", "profile_id": profile.id]) { _ in }
                    completion(false)
                }
            }
        } failure: { _ in completion(false) }
    }
    /// Parses a connection URL with the desktop's Rust parser. Errors arrive as
    /// `.failure` for the form to show inline, not as the global alert.
    func parseConnectionURL(_ url: String, completion: @escaping @MainActor (Result<[String: Any], Error>) -> Void) {
        let epoch = privacyEpoch
        bridge.helper(["command": "parseConnectionUrl", "url": url]) { [weak self] result in
            guard let self, self.privacyEpoch == epoch else { return }
            completion(result.map { $0 as? [String: Any] ?? [:] })
        }
    }
    func test(_ draft: ProfileDraft, completion: @escaping (Bool) -> Void) {
        send(["command": "testProfile", "input": draft.input]) { _ in completion(true) } failure: { _ in completion(false) }
    }
    func delete(_ profile: Profile) { send(["command": "deleteProfile", "profile_id": profile.id]) { [weak self] _ in self?.loadProfiles() } }
    func connect(_ profile: Profile, completion: ((Bool) -> Void)? = nil) {
        guard !loading else { completion?(false); return }
        let doConnect: () -> Void = { [weak self] in
            guard let self else { completion?(false); return }
            self.send(["command": "connect", "profile_id": profile.id]) { [weak self] value in
                guard let self, let object = value as? [String: Any] else { completion?(false); return }
                let connected = (object["profile"] as? [String: Any]).map(Profile.init) ?? profile
                self.active = connected
                self.databases = (object["databases"] as? [[String: Any]] ?? []).filter { $0["isConnectable"] as? Bool ?? true }.compactMap { $0["name"] as? String }
                self.database = connected.database
                self.route = .workspace
                self.sql = connected.engine == .redis ? "PING" : "SELECT 1"
                self.lastExecuted = nil; self.queryGrid = GridData(); self.table = nil; self.showingTable = false; self.history = []; self.schema = []
                self.loadSchema()
                completion?(true)
            } failure: { _ in
                completion?(false)
            }
        }
        if let previousID = active?.id, previousID != profile.id {
            send(["command": "disconnect", "profile_id": previousID]) { [weak self] _ in
                if self?.active?.id == previousID {
                    self?.active = nil; self?.databases = []; self?.database = ""
                    self?.schema = []; self?.queryGrid = GridData(); self?.table = nil; self?.history = []
                    self?.showingTable = false; self?.lastExecuted = nil
                    self?.route = .connections
                }
                doConnect()
            } failure: { _ in
                doConnect()
            }
        } else {
            doConnect()
        }
    }
    func switchDatabase(_ name: String) {
        guard let active else { return }
        if table?.dirty == true { error = "Save or discard pending row changes before switching databases."; return }
        send(["command": "connectDatabase", "profile_id": active.id, "database": name]) { [weak self] _ in
            guard let self else { return }
            database = name; lastExecuted = nil; queryGrid = GridData(); table = nil; showingTable = false; history = []; schema = []
            loadSchema()
        }
    }
    func loadSchema() { guard let active else { return }; send(["command": "loadSchemaTree", "profile_id": active.id]) { [weak self] value in self?.schema = (value as? [[String: Any]] ?? []).map(SchemaItem.init) } }

    /// Runs one statement (the editor's execution target) with the desktop result limit.
    func run(_ statement: String) {
        guard let active, !statement.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return }
        send(["command": "query", "request": ["profileId": active.id, "sql": statement, "maxRows": maxQueryRows]]) { [weak self] value in
            self?.lastExecuted = statement; self?.queryGrid = GridData(query: value as? [String: Any] ?? [:])
        }
    }
    /// The connection's recent statements on this database, newest first.
    func loadHistory(_ completion: @escaping () -> Void) {
        guard let active else { return }
        send(["command": "listQueryHistory", "profile_id": active.id, "database": database, "limit": 100]) { [weak self] value in
            self?.history = value as? [[String: Any]] ?? []
            completion()
        }
    }

    /// Opens a table or key view; it replaces the open one once its first page loads.
    func browse(schema: String, table name: String) {
        if let table, table.schema == schema, table.table == name { showingTable = true; return }
        if table?.dirty == true { error = "Save or discard pending row changes before opening another table."; return }
        loadTable(TableState(schema: schema, table: name))
    }
    /// Loads `state`'s page with its paging, filters and sort.
    func loadTable(_ state: TableState? = nil) {
        guard let active, let state = state ?? table else { return }
        guard !state.dirty else { state.message = (pendingRefreshError, true); tableChanged(); return }
        if state.message?.error == false { state.message = nil }
        let request = state.request(profileID: active.id)
        state.requested = request
        send(["command": "loadTablePage", "request": request]) { [weak self] value in
            guard let self else { return }
            state.loaded(TablePage(value as? [String: Any] ?? [:]))
            if table !== state { table = state }
            showingTable = true
            tableChanged()
        } failure: { [weak self] _ in
            state.restoreLoaded(); self?.tableChanged()
        }
    }
    func tableChanged() { objectWillChange.send() }
    func showQuery() { showingTable = false }
    func showTable() { guard table != nil else { return }; showingTable = true }
    func previous() { page(-1) }
    func next() { page(1) }
    private func page(_ delta: Int) {
        guard let table, !table.dirty else { return }
        table.pageIndex = max(0, table.pageIndex + delta)
        loadTable()
    }
    func refresh() { if showingTable { loadTable() } else if let lastExecuted { run(lastExecuted) } }

    /// Writes the staged edits, deletes and new rows in one batch, then
    /// reloads the page so rows another writer changed show their current values.
    func applyChanges(_ completion: @escaping (Bool) -> Void) {
        guard let active, let state = table, state.dirty, !readOnly else { completion(false); return }
        let batch: [String: Any] = ["profileId": active.id, "database": database, "schema": state.schema,
                                    "table": state.table, "mutations": state.mutations]
        send(["command": "applyTableMutations", "batch": batch]) { [weak self] value in
            guard let self else { return }
            let reply = value as? [String: Any] ?? [:]
            let conflicts = (reply["conflicts"] as? [Any])?.count ?? 0
            let applied = (reply["applied"] as? NSNumber)?.intValue ?? 0
            state.discardAll()
            loadTable(state)
            let saved = "\(formatCount(applied)) \(applied == 1 ? "change" : "changes") saved."
            state.message = conflicts == 0 ? (saved, false)
                : ("\(applied > 0 ? saved + " " : "")\(formatCount(conflicts)) \(conflicts == 1 ? "row was" : "rows were") changed elsewhere and not saved; the table was refreshed.", true)
            tableChanged()
            completion(true)
        } failure: { _ in completion(false) }
    }

    /// Writes every row matching the table's filters and sort to a CSV file in
    /// the app's temporary directory, for the share sheet. `removeExports` deletes it.
    func exportTable(_ completion: @escaping (URL) -> Void) {
        guard let state = table, let page = state.page, let request = state.loaded else { return }
        guard !state.dirty else { state.message = (pendingExportError, true); tableChanged(); return }
        let safe = { (value: String) in String(value.map { "\\/:*?\"<>|".contains($0) ? "_" : $0 }) }
        let url = Self.exportDirectory.appending(path: "\(safe(state.schema)).\(safe(state.table)).csv")
        Self.removeExports()
        try? FileManager.default.createDirectory(at: Self.exportDirectory, withIntermediateDirectories: true)
        send(["command": "exportCsv", "request": request, "columns": page.columns.map(\.name), "path": url.path]) { _ in completion(url) }
    }
    static let exportDirectory = FileManager.default.temporaryDirectory.appending(path: "Exports", directoryHint: .isDirectory)
    static func removeExports() { try? FileManager.default.removeItem(at: exportDirectory) }

    func background() {
        privacyEpoch += 1; started = false; loading = false
        active = nil; sql = ""; lastExecuted = nil; queryGrid = GridData(); table = nil; showingTable = false; schema = []; databases = []; database = ""
        history = []; error = nil; route = .connections
        Self.removeExports()
        endDisposeBackgroundTask()
        let epoch = privacyEpoch
        disposeTaskID = UIApplication.shared.beginBackgroundTask(withName: "DisposeDatabaseSession") { [weak self] in
            Task { @MainActor [weak self] in self?.endDisposeBackgroundTask(ifEpoch: epoch) }
        }
        bridge.dispose { [weak self] in
            self?.endDisposeBackgroundTask(ifEpoch: epoch)
        }
    }
    private func endDisposeBackgroundTask(ifEpoch epoch: Int? = nil) {
        if let epoch, privacyEpoch != epoch { return }
        guard disposeTaskID != .invalid else { return }
        let id = disposeTaskID
        disposeTaskID = .invalid
        UIApplication.shared.endBackgroundTask(id)
    }
    func disconnect() { background(); start() }

    private func send(_ request: [String: Any], success: @escaping (Any) -> Void, failure: ((Error) -> Void)? = nil) {
        guard !loading else {
            failure?(BridgeError.message("Another request is already in progress."))
            return
        }
        let epoch = privacyEpoch
        loading = true; error = nil
        bridge.call(request) { [weak self] result in
            guard let self, self.privacyEpoch == epoch else { return }
            self.loading = false
            switch result { case .success(let value): success(value); case .failure(let error): self.error = error.localizedDescription; failure?(error) }
        }
    }
    private func received(_ result: Result<Void, Error>, success: () -> Void) { loading = false; if case .failure(let error) = result { self.error = error.localizedDescription } else { success() } }
}
