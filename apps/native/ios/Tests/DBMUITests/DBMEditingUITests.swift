import XCTest

/// Editing, review, history, confirmation and CSV flows. The demo refuses
/// saves, so `testLivePostgresAppliesChangesAndReportsConflicts` applies
/// against a real local PostgreSQL when the runner gets its port.
@MainActor
final class DBMEditingUITests: XCTestCase {
    override func setUp() { continueAfterFailure = false }

    func testDemoTableStagesEditsDeletesAndNewRowsForReview() {
        let app = launchDemo()
        openTable(app, schema: "public", table: "users")
        XCTAssertTrue(app.staticTexts["Rows 1–40 of 40"].waitForExistence(timeout: 10))
        // A short page keeps every staged row on screen.
        app.buttons["table-filters"].tap()
        let perPage = app.textFields["rows-per-page"]
        XCTAssertTrue(perPage.waitForExistence(timeout: 5))
        perPage.tap(); perPage.typeText(String(repeating: XCUIKeyboardKey.delete.rawValue, count: 3) + "8")
        app.buttons["apply-filters"].tap()
        XCTAssertTrue(app.staticTexts["Rows 1–8 of 40"].waitForExistence(timeout: 10))

        edit(app, row: 1, column: 1, to: "maya@new.example")
        let first = app.otherElements["result-row-1"]
        XCTAssertTrue(first.label.contains("edited") && first.label.contains("email: maya@new.example"), first.label)

        app.otherElements["result-row-2"].press(forDuration: 1.2)
        app.buttons["Delete row"].tap()
        XCTAssertTrue(app.otherElements["result-row-2"].label.contains("staged for deletion"))

        app.buttons["add-row"].tap()
        XCTAssertTrue(app.otherElements["result-row-9"].waitForExistence(timeout: 5))
        XCTAssertTrue(app.otherElements["result-row-9"].label.contains("new row"))
        edit(app, row: 9, column: 1, to: "new@example.test")
        XCTAssertTrue(app.staticTexts["3 pending changes"].waitForExistence(timeout: 5))
        XCTAssertFalse(app.buttons["Next"].isEnabled, "paging waits until changes are applied or discarded")
        retainScreenshot(named: "iphone-table-staged")

        app.buttons["review-changes"].tap()
        XCTAssertTrue(app.staticTexts["Review changes"].waitForExistence(timeout: 5))
        XCTAssertTrue(app.buttons["Apply 3 changes"].exists)
        XCTAssertTrue(app.otherElements["email after: maya@new.example"].exists)
        retainScreenshot(named: "iphone-review-changes")

        app.buttons["apply-changes"].tap()
        let alert = app.alerts["Anybase"]
        XCTAssertTrue(alert.waitForExistence(timeout: 5))
        XCTAssertTrue(alert.staticTexts["Saving is off in the demo. Your staged edits are still here."].exists)
        alert.buttons["OK"].tap()
        XCTAssertTrue(app.staticTexts["Review changes"].exists, "a refused apply keeps the review open")
        app.buttons["discard-all"].tap()
        expectation(for: NSPredicate(format: "exists == false"), evaluatedWith: app.staticTexts["pending-title"])
        waitForExpectations(timeout: 5)
        XCTAssertFalse(app.otherElements["result-row-1"].label.contains("edited"))
        XCTAssertFalse(app.otherElements["result-row-9"].exists)
    }

    func testWritesAskFirstAndHistoryLoadsAStatement() {
        let app = launchDemo()
        connectProduction(app)
        replaceEditorText(app, length: "SELECT 1".count, with: "DELETE FROM users")
        app.buttons["run-query"].tap()
        let confirm = app.alerts["Run this query?"]
        XCTAssertTrue(confirm.waitForExistence(timeout: 5))
        XCTAssertTrue(confirm.buttons["Run anyway"].exists)
        retainScreenshot(named: "iphone-run-confirmation")
        confirm.buttons["Cancel"].tap()

        app.buttons["query-history"].tap()
        let entry = app.buttons["history-row-1"]
        XCTAssertTrue(entry.waitForExistence(timeout: 10))
        retainScreenshot(named: "iphone-query-history")
        let sql = entry.label.hasPrefix("Failed: ") ? String(entry.label.dropFirst("Failed: ".count)) : entry.label
        entry.tap()
        expectation(for: NSPredicate(format: "value == %@", sql), evaluatedWith: app.textViews["query-editor"])
        waitForExpectations(timeout: 5)
    }

    func testCopySelectedRowsAndShareACSVExport() {
        let app = launchDemo()
        openTable(app, schema: "public", table: "users")
        XCTAssertTrue(app.staticTexts["Rows 1–40 of 40"].waitForExistence(timeout: 10))
        app.buttons["select-rows"].tap()
        tapCell(app, row: 1, column: 0)
        tapCell(app, row: 3, column: 0)
        XCTAssertTrue(app.staticTexts["2 selected"].waitForExistence(timeout: 5))
        app.buttons["copy-selected"].tap()
        XCTAssertTrue(app.staticTexts["Copied 2 selected rows as CSV."].waitForExistence(timeout: 5))
        retainScreenshot(named: "iphone-rows-copied")
        app.buttons["select-rows"].tap()

        app.buttons["table-more"].tap()
        app.buttons["Export all rows (40)"].tap()
        let share = NSPredicate { _, _ in
            app.otherElements["ActivityListView"].exists || app.navigationBars["UIActivityContentView"].exists
                || app.buttons["Save to Files"].exists || app.cells["Save to Files"].exists
        }
        XCTAssertEqual(XCTWaiter.wait(for: [XCTNSPredicateExpectation(predicate: share, object: nil)], timeout: 15), .completed)
        sleep(1)
        retainScreenshot(named: "iphone-share-csv")
    }

    /// Needs a local PostgreSQL that trusts `postgres` on 127.0.0.1 without
    /// TLS, with this table (re-create it before each run):
    ///
    ///     CREATE TABLE public.anybase_ios_ui (id serial PRIMARY KEY, label text NOT NULL, note text DEFAULT 'fresh');
    ///     INSERT INTO public.anybase_ios_ui (label) VALUES ('alpha'), ('beta'), ('gamma');
    ///
    /// Run with `TEST_RUNNER_DBM_TEST_POSTGRES_PORT=<port>`.
    func testLivePostgresAppliesChangesAndReportsConflicts() throws {
        guard let port = ProcessInfo.processInfo.environment["DBM_TEST_POSTGRES_PORT"] else {
            throw XCTSkip("Set TEST_RUNNER_DBM_TEST_POSTGRES_PORT to a local PostgreSQL port.")
        }
        let app = XCUIApplication()
        app.launch()
        XCTAssertTrue(app.buttons["add-connection"].waitForExistence(timeout: 10))
        app.buttons["add-connection"].tap()
        XCTAssertTrue(app.staticTexts["New connection"].waitForExistence(timeout: 5))
        let name = app.textFields["name"]; name.tap(); name.typeText("Local PostgreSQL")
        let host = app.textFields["host"]; host.tap(); host.typeText(String(repeating: XCUIKeyboardKey.delete.rawValue, count: 12) + "127.0.0.1")
        let portField = app.textFields["port"]; portField.tap(); portField.typeText(String(repeating: XCUIKeyboardKey.delete.rawValue, count: 6) + port)
        let username = app.textFields["username"]; username.tap(); username.typeText("postgres")
        app.staticTexts["Database engine"].tap()
        app.swipeUp()
        app.segmentedControls["tls-mode"].buttons["Disabled"].tap()
        app.buttons["form-connect"].tap()
        XCTAssertTrue(app.textViews["query-editor"].waitForExistence(timeout: 15))

        app.buttons["explorer"].tap()
        app.buttons["schema-item-public"].tap()
        app.buttons["schema-item-anybase_ios_ui"].tap()
        XCTAssertTrue(app.staticTexts["Rows 1–3 of 3"].waitForExistence(timeout: 10))

        edit(app, row: 1, column: 1, to: "alpha edited")
        app.otherElements["result-row-3"].press(forDuration: 1.2)
        app.buttons["Delete row"].tap()
        app.buttons["add-row"].tap()
        edit(app, row: 4, column: 1, to: "delta")
        app.buttons["review-changes"].tap()
        app.buttons["apply-changes"].tap()
        let message = app.staticTexts["table-message"]
        expectation(for: NSPredicate(format: "label == %@", "3 changes saved."), evaluatedWith: message)
        waitForExpectations(timeout: 10)
        XCTAssertTrue(app.staticTexts["Rows 1–3 of 3"].exists)
        XCTAssertTrue(app.otherElements["result-row-1"].label.contains("label: alpha edited"))
        let inserted = app.otherElements["result-row-3"].label
        XCTAssertTrue(inserted.contains("label: delta") && inserted.contains("note: fresh"), "a new row's empty columns take their defaults: \(inserted)")
        retainScreenshot(named: "iphone-live-applied")

        // Someone else changes row 2 after it loaded: its staged edit conflicts.
        edit(app, row: 2, column: 1, to: "beta edited")
        app.buttons["SQL"].tap()
        replaceEditorText(app, length: "SELECT 1".count, with: "UPDATE anybase_ios_ui SET note = 'elsewhere' WHERE id = 2")
        app.buttons["run-query"].tap()
        if app.alerts["Run this query?"].waitForExistence(timeout: 2) { app.alerts["Run this query?"].buttons["Run anyway"].tap() }
        expectation(for: NSPredicate(format: "label == %@", "1 row affected"), evaluatedWith: app.staticTexts["rows-label"])
        waitForExpectations(timeout: 10)
        retainScreenshot(named: "iphone-live-write-ran")
        app.buttons["anybase_ios_ui"].tap()
        XCTAssertTrue(app.staticTexts["1 pending change"].waitForExistence(timeout: 5))
        app.buttons["review-changes"].tap()
        app.buttons["apply-changes"].tap()
        expectation(for: NSPredicate(format: "label CONTAINS %@", "1 row was changed elsewhere and not saved"), evaluatedWith: message)
        waitForExpectations(timeout: 10)
        let conflicted = app.otherElements["result-row-2"].label
        XCTAssertTrue(conflicted.contains("label: beta,") && conflicted.contains("note: elsewhere"), conflicted)
        retainScreenshot(named: "iphone-live-conflict")
    }

    // MARK: Helpers

    private func launchDemo() -> XCUIApplication {
        let app = XCUIApplication()
        app.launchEnvironment["DBM_DEMO"] = "1"
        app.launch()
        return app
    }

    private func connectProduction(_ app: XCUIApplication) {
        XCTAssertTrue(app.staticTexts["Production"].waitForExistence(timeout: 10))
        app.buttons["connect-00000000-0000-0000-0000-000000000001"].tap()
        XCTAssertTrue(app.textViews["query-editor"].waitForExistence(timeout: 10))
    }

    private func openTable(_ app: XCUIApplication, schema: String, table: String) {
        connectProduction(app)
        app.buttons["explorer"].tap()
        let folder = app.buttons["schema-item-\(schema)"]
        XCTAssertTrue(folder.waitForExistence(timeout: 5))
        folder.tap()
        app.buttons["schema-item-\(table)"].tap()
    }

    private func replaceEditorText(_ app: XCUIApplication, length: Int, with text: String) {
        let editor = app.textViews["query-editor"]
        editor.coordinate(withNormalizedOffset: CGVector(dx: 0.95, dy: 0)).withOffset(CGVector(dx: 0, dy: 18)).tap()
        editor.typeText(String(repeating: XCUIKeyboardKey.delete.rawValue, count: length) + text)
        expectation(for: NSPredicate(format: "value == %@", text), evaluatedWith: editor)
        waitForExpectations(timeout: 10)
    }

    private func tapCell(_ app: XCUIApplication, row: Int, column: Int) {
        let element = app.otherElements["result-row-\(row)"]
        XCTAssertTrue(element.waitForExistence(timeout: 5))
        element.coordinate(withNormalizedOffset: CGVector(dx: 0, dy: 0.5)).withOffset(CGVector(dx: 166 * CGFloat(column) + 60, dy: 0)).tap()
    }

    private func edit(_ app: XCUIApplication, row: Int, column: Int, to text: String) {
        tapCell(app, row: row, column: column)
        let value = app.textViews["cell-value"]
        XCTAssertTrue(value.waitForExistence(timeout: 5))
        value.typeText(text)
        app.buttons["stage-change"].tap()
        expectation(for: NSPredicate(format: "exists == false"), evaluatedWith: value)
        waitForExpectations(timeout: 5)
    }

    private func retainScreenshot(named name: String) {
        let screenshot = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
        screenshot.name = name
        screenshot.lifetime = .keepAlways
        add(screenshot)
    }
}
