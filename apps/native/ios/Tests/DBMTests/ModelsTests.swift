import XCTest
import UIKit
@testable import DBM

final class ModelsTests: XCTestCase {
    func testBundledFontsUseRegisteredPostScriptNames() {
        for name in ["PaperMono-Regular", "PaperMono-Bold"] {
            XCTAssertEqual(UIFont(name: name, size: 15)?.familyName, "Paper Mono", name)
        }
    }
    func testAppMetadataPreservesNativeDisplayAndPrivateNetworkUsage() {
        XCTAssertNotNil(Bundle.main.object(forInfoDictionaryKey: "UILaunchScreen") as? [String: Any])
        let networkUsage = Bundle.main.object(forInfoDictionaryKey: "NSLocalNetworkUsageDescription") as? String
        XCTAssertEqual(networkUsage, "Anybase connects directly to the databases you configure on your private network.")
    }
    func testNewConnectionsAreWritableWithRequiredTLS() {
        var draft = ProfileDraft(); draft.password = "secret"
        XCTAssertEqual(draft.input["readOnly"] as? Bool, false)
        XCTAssertEqual(draft.input["tlsMode"] as? String, "required")
        XCTAssertTrue(draft.input["caCertPath"] is NSNull)
    }
    func testEditingKeepsTheSavedReadOnlyAndTLSChoices() {
        let saved = Profile(["id": "p", "name": "Reports", "engine": "mysql", "readOnly": true, "tlsMode": "disabled"])
        XCTAssertTrue(saved.readOnly)
        let draft = ProfileDraft(saved)
        XCTAssertEqual(draft.input["readOnly"] as? Bool, true)
        XCTAssertEqual(draft.input["tlsMode"] as? String, "disabled")
    }
    func testURLImportKeepsTheURLsTLSMode() {
        var draft = ProfileDraft()
        draft.apply(imported: ["engine": "postgres", "host": "db", "tlsMode": "preferred"])
        XCTAssertEqual(draft.tlsMode, .preferred)
        draft.apply(imported: ["engine": "postgres", "host": "db"])
        XCTAssertEqual(draft.tlsMode, .preferred, "a URL without a TLS mode leaves the choice alone")
    }
    func testQueryColumnsAreObjectsAndTableFallbackIsStrings() {
        XCTAssertEqual(GridData(query: ["columns": [["name": "id"]], "rows": [[1]]]).columns, ["id"])
        XCTAssertEqual(TablePage(["columns": ["key"], "rows": [["a"]]]).columns.map(\.name), ["key"])
    }

    /// A loaded `public.users` page: integer key, nullable text, defaulted text; PostgreSQL rows carry `xmin` last.
    private func usersTable() -> TableState {
        let state = TableState(schema: "public", table: "users")
        state.loaded(TablePage([
            "metadata": ["primaryKey": ["id"], "columns": [
                ["name": "id", "dataType": "integer", "nullable": false, "defaultValue": "nextval('users_id_seq')", "ordinal": 1],
                ["name": "email", "dataType": "text", "nullable": true, "defaultValue": NSNull(), "ordinal": 2],
                ["name": "plan", "dataType": "text", "nullable": false, "defaultValue": "'free'", "ordinal": 3],
            ]],
            "rows": [[1, "ada@example.test", "pro", "701"], [2, NSNull(), "free", "702"]],
            "totalRows": 2, "offset": 0, "limit": 200, "hasMore": false,
        ]))
        return state
    }

    func testStagedEditsDeletesAndNewRowsBecomeOneBatch() throws {
        let state = usersTable()
        XCTAssertFalse(state.canEdit(row: 0, column: 0, readOnly: false), "existing keys stay put")
        XCTAssertFalse(state.canEdit(row: 0, column: 1, readOnly: true))
        XCTAssertTrue(state.stage(row: 0, column: 1, text: "ada@new.test"))
        XCTAssertFalse(state.stage(row: 0, column: 1, text: "ada@new.test"), "the same text is not a second change")
        state.toggleDelete([1])
        let added = try XCTUnwrap(state.addRow())
        XCTAssertEqual(added, 2)
        XCTAssertTrue(state.canEdit(row: added, column: 0, readOnly: false), "new rows can set their key")
        XCTAssertTrue(state.stage(row: added, column: 0, text: "42"))
        XCTAssertEqual(state.changeCount, 3)
        XCTAssertEqual(state.rowCount, 3)

        let batch = state.mutations
        XCTAssertEqual(batch.count, 3)
        XCTAssertEqual(batch[0]["changes"] as? [AnyHashable], [1, "ada@new.test", "pro"])
        XCTAssertEqual(batch[0]["original"] as? [AnyHashable], [1, "ada@example.test", "pro"])
        XCTAssertEqual(batch[0]["xmin"] as? String, "701", "edits keep the row version for conflicts")
        XCTAssertEqual(batch[0]["primaryKey"] as? [AnyHashable], [1])
        XCTAssertEqual(batch[1]["deleted"] as? Bool, true)
        XCTAssertEqual(batch[1]["primaryKey"] as? [AnyHashable], [2])
        XCTAssertEqual(batch[2]["inserted"] as? Bool, true)
        let inserted = try XCTUnwrap(batch[2]["changes"] as? [Any])
        XCTAssertEqual(inserted[0] as? Int, 42, "parseCell turns integer text into a number")
        XCTAssertTrue(inserted[1] is NSNull && inserted[2] is NSNull, "untouched columns stay NULL and take their defaults")
        XCTAssertTrue(try JSONSerialization.data(withJSONObject: ["mutations": batch]).count > 0)
    }

    func testUndoingAStagedDeleteKeepsItsEditsAndDeletingANewRowRemovesIt() {
        let state = usersTable()
        state.stage(row: 0, column: 2, text: "team")
        state.toggleDelete([0])
        XCTAssertEqual(state.deletedCount, 1)
        state.discard(0)
        XCTAssertEqual(state.pending[0]?.deleted, false)
        XCTAssertEqual(state.value(row: 0, column: 2) as? String, "team")
        state.stage(row: 0, column: 2, text: "pro")
        XCTAssertTrue(state.pending.isEmpty, "editing back to the loaded value drops the change")

        let added = state.addRow()!
        state.toggleDelete([added])
        XCTAssertTrue(state.inserts.isEmpty)
        XCTAssertFalse(state.dirty)
    }

    func testClearingANullableCellStagesNull() {
        let state = usersTable()
        XCTAssertTrue(state.stage(row: 0, column: 1, text: ""))
        XCTAssertTrue(state.value(row: 0, column: 1) is NSNull)
        XCTAssertFalse(state.stage(row: 1, column: 1, text: ""), "NULL is already NULL")
    }

    func testSchemaIdentitySurvivesRefreshAndDistinguishesSchemas() {
        let json: [String: Any] = ["name": "public", "kind": "schema", "schema": "public", "children": [
            ["name": "users", "kind": "table", "schema": "public", "table": "users"]
        ]]
        let original = SchemaItem(json)
        let refreshed = SchemaItem(json)
        XCTAssertEqual(original.id, refreshed.id)
        XCTAssertEqual(original.children?.first?.id, refreshed.children?.first?.id)
        XCTAssertTrue(Set([original.id]).contains(refreshed.id))
        var updated = json
        updated["children"] = [["name": "orders", "kind": "table", "schema": "public", "table": "orders"]]
        XCTAssertEqual(original.id, SchemaItem(updated).id)
        let privateUsers = SchemaItem(["name": "users", "kind": "table", "schema": "private", "table": "users"])
        XCTAssertNotEqual(original.children?.first?.id, privateUsers.id)
    }
    func testEngineDefaults() { var draft = ProfileDraft(); draft.select(.redis); XCTAssertEqual(draft.port, 6379); XCTAssertEqual(draft.database, "0") }

    @MainActor func testReusedGridRowsDropAStagedDeletesStrikethrough() throws {
        let row = RowView()
        row.configure(index: 0, content: GridRowContent(values: ["gone"], mark: .deleted), columns: ["c"], rightAligned: [false])
        row.prepareForReuse()
        row.configure(index: 1, content: GridRowContent(values: ["kept"]), columns: ["c"], rightAligned: [false])
        let cell = try XCTUnwrap(row.subviews.compactMap { $0 as? GridCell }.first)
        XCTAssertEqual(cell.attributedText?.string, "kept")
        XCTAssertEqual(cell.attributedText?.attribute(.strikethroughStyle, at: 0, effectiveRange: nil) as? Int ?? 0, 0)
    }

    @MainActor func testQueryTruncationUsesMetadataAndStaysOnQueryTab() throws {
        XCTAssertTrue(GridData(query: ["rows": [[73]], "truncated": true]).truncated)
        XCTAssertFalse(GridData(query: ["rows": [[73]]]).truncated)
        let rows: [[Any]] = (1...10_000).map { [$0, "User \($0)"] }
        XCTAssertFalse(GridData(query: ["rows": rows, "truncated": false]).truncated)
        let model = AppModel()
        model.route = .workspace
        model.active = Profile(["id": "00000000-0000-0000-0000-000000000001", "name": "Production", "color": "#ff9f43", "engine": "postgres", "defaultDatabase": "warehouse"])
        model.database = "warehouse"
        model.sql = "SELECT id, full_name FROM public.users"
        model.queryGrid = GridData(query: ["columns": [["name": "id"], ["name": "full_name"]], "rows": rows, "truncated": true])
        XCTAssertTrue(model.queryGrid.truncated)
        try retainWorkbench(model, named: "iphone-truncated-query-results")
        model.table = usersTable()
        model.showTable()
        XCTAssertTrue(model.showingTable)
        model.showQuery()
        XCTAssertFalse(model.showingTable)
        XCTAssertTrue(model.queryGrid.truncated)
    }

    @MainActor func testWorkbenchTabsKeepSeparateResultsAndTablePage() {
        let model = AppModel()
        model.sql = "SELECT full_name, paid_total FROM report"
        model.queryGrid = GridData(query: ["columns": [["name": "full_name"], ["name": "paid_total"]], "rows": [["Maya", 73]]])
        let table = usersTable()
        table.stage(row: 0, column: 1, text: "kept@example.test")
        model.table = table
        model.showTable()
        model.showQuery()
        XCTAssertEqual(model.sql, "SELECT full_name, paid_total FROM report")
        XCTAssertEqual(model.queryGrid.columns, ["full_name", "paid_total"])
        model.showTable()
        XCTAssertTrue(model.table === table)
        XCTAssertEqual(table.value(row: 0, column: 1) as? String, "kept@example.test", "staged edits survive switching tabs")
    }

    @MainActor func testBackgroundClearsBothRetainedTabsAndExports() throws {
        let model = AppModel()
        model.sql = "SELECT private_value"
        model.queryGrid = GridData(query: ["columns": [["name": "private_value"]], "rows": [["query secret"]]])
        model.table = usersTable()
        model.history = [["sql": "SELECT private_value"]]
        model.showTable()
        try FileManager.default.createDirectory(at: AppModel.exportDirectory, withIntermediateDirectories: true)
        let export = AppModel.exportDirectory.appending(path: "public.users.csv")
        try Data("id\n1".utf8).write(to: export)
        model.background()
        XCTAssertEqual(model.sql, "")
        XCTAssertTrue(model.queryGrid.rows.isEmpty)
        XCTAssertNil(model.table)
        XCTAssertTrue(model.history.isEmpty)
        XCTAssertFalse(model.showingTable)
        XCTAssertEqual(model.route, .connections)
        XCTAssertFalse(FileManager.default.fileExists(atPath: export.path))
    }

    @MainActor private func retainWorkbench(_ model: AppModel, named name: String) throws {
        // The test host can still be connecting its scene when the first tests run.
        let deadline = Date().addingTimeInterval(5)
        while UIApplication.shared.connectedScenes.isEmpty, Date() < deadline { RunLoop.main.run(until: Date().addingTimeInterval(0.05)) }
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let previous = scene.windows.first { $0.isKeyWindow }
        let window = UIWindow(windowScene: scene)
        window.frame = scene.coordinateSpace.bounds
        window.overrideUserInterfaceStyle = .dark
        window.rootViewController = RootViewController(model: model)
        window.makeKeyAndVisible()
        defer { window.isHidden = true; previous?.makeKey() }
        window.layoutIfNeeded()
        let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
            XCTAssertTrue(window.drawHierarchy(in: window.bounds, afterScreenUpdates: true))
        }
        let attachment = XCTAttachment(image: image)
        attachment.name = name; attachment.lifetime = .keepAlways
        add(attachment)
    }
}
