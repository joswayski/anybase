import Foundation

enum Engine: String, CaseIterable, Codable, Identifiable {
    case postgres, mysql, redis
    var id: String { rawValue }
    var title: String { self == .postgres ? "PostgreSQL" : self == .mysql ? "MySQL" : "Redis" }
    var defaultPort: Int { self == .postgres ? 5432 : self == .mysql ? 3306 : 6379 }
    var defaultDatabase: String { self == .postgres ? "postgres" : self == .mysql ? "mysql" : "0" }
}

/// How a connection uses TLS, as on desktop.
enum TlsMode: String, CaseIterable {
    case required, preferred, disabled
    var title: String { rawValue.capitalized }
}

struct Profile: Identifiable, Equatable {
    let id: String
    var name, color, host, username, database: String
    var port: Int
    var engine: Engine
    var readOnly: Bool
    var tlsMode: TlsMode
    init(_ json: [String: Any]) {
        id = json["id"] as? String ?? ""
        name = json["name"] as? String ?? "Unnamed"
        color = json["color"] as? String ?? "#4c9aff"
        host = json["host"] as? String ?? ""
        username = json["username"] as? String ?? ""
        database = json["defaultDatabase"] as? String ?? ""
        port = (json["port"] as? NSNumber)?.intValue ?? 0
        engine = Engine(rawValue: json["engine"] as? String ?? "") ?? .postgres
        readOnly = json["readOnly"] as? Bool ?? false
        tlsMode = TlsMode(rawValue: json["tlsMode"] as? String ?? "") ?? .preferred
    }
}

struct ProfileDraft {
    var id: String?
    var name = "", color = "#4c9aff", host = "localhost", username = "", database = "postgres", password = ""
    var port = 5432
    var engine = Engine.postgres
    var readOnly = false
    var tlsMode = TlsMode.required
    init() {}
    init(_ profile: Profile) {
        id = profile.id; name = profile.name; color = profile.color; host = profile.host
        username = profile.username; database = profile.database; port = profile.port; engine = profile.engine
        readOnly = profile.readOnly; tlsMode = profile.tlsMode
    }
    mutating func select(_ next: Engine) { engine = next; port = next.defaultPort; database = next.defaultDatabase }
    /// Fills the draft from a `parseConnectionUrl` result, as desktop does,
    /// including the URL's TLS mode. A new connection without a name takes the
    /// suggested one.
    mutating func apply(imported json: [String: Any]) {
        if id == nil && name.trimmingCharacters(in: .whitespaces).isEmpty { name = json["suggestedName"] as? String ?? "" }
        engine = Engine(rawValue: json["engine"] as? String ?? "") ?? engine
        host = json["host"] as? String ?? ""
        port = (json["port"] as? NSNumber)?.intValue ?? engine.defaultPort
        username = json["username"] as? String ?? ""
        database = json["defaultDatabase"] as? String ?? engine.defaultDatabase
        password = json["password"] as? String ?? ""
        if let mode = TlsMode(rawValue: json["tlsMode"] as? String ?? "") { tlsMode = mode }
    }
    var input: [String: Any] {
        var value: [String: Any] = ["name": name, "color": color, "engine": engine.rawValue, "host": host,
            "port": port, "username": username, "defaultDatabase": database, "password": password,
            "readOnly": readOnly, "tlsMode": tlsMode.rawValue, "caCertPath": NSNull()]
        if let id { value["id"] = id }
        return value
    }
}

struct SchemaItem: Identifiable {
    struct ID: Hashable {
        let kind: String
        let schema: String?
        let table: String?
        let name: String
    }
    let id: ID
    let name, kind: String
    let schema, table: String?
    let children: [SchemaItem]?
    init(_ json: [String: Any]) {
        name = json["name"] as? String ?? ""; kind = json["kind"] as? String ?? ""
        schema = json["schema"] as? String; table = json["table"] as? String
        id = ID(kind: kind, schema: schema, table: table, name: name)
        let items = (json["children"] as? [[String: Any]] ?? []).map(Self.init)
        children = items.isEmpty ? nil : items
    }
}

/// The desktop limits: query results stop at 10,000 rows; table pages default to 200.
let maxQueryRows = 10_000
let maxPreviewRows = 200

/// A query result.
struct GridData {
    let id = UUID()
    var columns: [String] = [], rows: [[Any]] = [], truncated = false
    /// Set once a statement has run: rows a write changed, and server notices.
    var ran = false, affectedRows: Int?, notices: [String] = []
    init() {}
    init(query json: [String: Any]) {
        columns = (json["columns"] as? [[String: Any]] ?? []).map { $0["name"] as? String ?? "" }
        rows = json["rows"] as? [[Any]] ?? []
        truncated = json["truncated"] as? Bool ?? false
        ran = true
        affectedRows = (json["affectedRows"] as? NSNumber)?.intValue
        notices = json["notices"] as? [String] ?? []
    }
    /// "3 rows affected", like the desktop query status.
    var affectedText: String? { affectedRows.map { "\(formatCount($0)) \($0 == 1 ? "row" : "rows") affected" } }
}

struct Column {
    private static let numericNames: Set<String> = [
        "smallint", "integer", "bigint", "tinyint", "mediumint", "bigserial", "smallserial",
        "numeric", "decimal", "real", "double", "money",
    ]
    let raw: [String: Any]
    let name: String
    let dataType: String
    let nullable: Bool
    let hasDefault: Bool
    let numeric: Bool

    init(raw: [String: Any]) {
        self.raw = raw
        name = raw["name"] as? String ?? ""
        dataType = raw["dataType"] as? String ?? ""
        nullable = raw["nullable"] as? Bool ?? false
        hasDefault = raw["defaultValue"] is String
        let word = dataType.lowercased().split(whereSeparator: { !($0.isLetter || $0.isNumber || $0 == "_") }).first.map(String.init) ?? ""
        numeric = Self.numericNames.contains(word) || ["int", "serial", "float"].contains { base in
            word == base || (word.hasPrefix(base) && word.count == base.count + 1 && word.last!.isNumber)
        }
    }
}

struct TablePage {
    let id = UUID()
    let columns: [Column]
    let primaryKey: [String]
    let rows: [[Any]]
    let total: Int?
    let offset: Int
    let limit: Int
    let hasMore: Bool

    init(_ raw: [String: Any]) {
        let metadata = raw["metadata"] as? [String: Any] ?? [:]
        var columns = (metadata["columns"] as? [[String: Any]] ?? []).map(Column.init)
        if columns.isEmpty { columns = (raw["columns"] as? [String] ?? []).map { Column(raw: ["name": $0, "dataType": "", "nullable": true]) } }
        self.columns = columns
        primaryKey = metadata["primaryKey"] as? [String] ?? []
        rows = raw["rows"] as? [[Any]] ?? []
        total = (raw["totalRows"] as? NSNumber)?.intValue
        offset = (raw["offset"] as? NSNumber)?.intValue ?? 0
        limit = max(1, (raw["limit"] as? NSNumber)?.intValue ?? maxPreviewRows)
        hasMore = raw["hasMore"] as? Bool ?? false
    }
}

/// A staged change to one row: an edit, a delete, or a new row.
final class PendingRow {
    let original: [Any]
    var changes: [Any]
    let primaryKey: [Any]
    let xmin: Any
    var deleted = false
    let inserted: Bool

    init(page: TablePage, row: [Any]) {
        let count = page.columns.count
        var padded = Array(row.prefix(count))
        if padded.count < count { padded.append(contentsOf: Array(repeating: NSNull() as Any, count: count - padded.count)) }
        original = padded
        changes = padded
        primaryKey = page.primaryKey.compactMap { key in
            page.columns.firstIndex(where: { $0.name == key }).map { padded[$0] }
        }
        // PostgreSQL pages carry each row's `xmin` after the columns.
        xmin = row.count > count ? (row[count] as? String).map { $0 as Any } ?? NSNull() : NSNull()
        inserted = false
    }

    /// A new row: every column starts NULL, which inserts its default.
    init(newRowFor page: TablePage) {
        original = Array(repeating: NSNull(), count: page.columns.count)
        changes = original
        primaryKey = []
        xmin = NSNull()
        inserted = true
    }

    var edited: Bool { !inserted && !deleted && !jsonEqual(changes, original) }

    var json: [String: Any] {
        ["original": original, "changes": changes, "primaryKey": primaryKey, "xmin": xmin, "deleted": deleted, "inserted": inserted]
    }
}

struct FilterDraft {
    var column: String
    var operatorName = "contains"
    var value = ""
}

let filterOperators: [(String, String)] = [
    ("equals", "Equals"), ("notEquals", "Does not equal"), ("contains", "Contains"),
    ("startsWith", "Starts with"), ("endsWith", "Ends with"), ("greaterThan", "Greater than"),
    ("greaterThanOrEqual", "Greater than or equal"), ("lessThan", "Less than"),
    ("lessThanOrEqual", "Less than or equal"), ("in", "In list"), ("notIn", "Not in list"),
    ("isNull", "Is null"), ("isNotNull", "Is not null"),
]

func filterNeedsValue(_ name: String) -> Bool { name != "isNull" && name != "isNotNull" }

let pendingRefreshError = "Save or discard pending row changes before refreshing."
let pendingExportError = "Save or discard pending row changes before exporting."

/// One open table or Redis key view: its page, paging, filters, sort, and
/// staged changes. Mirrors macOS `TableState`; new rows follow the page's rows.
final class TableState {
    let schema: String, table: String
    var page: TablePage?
    /// The request that produced `page`, restored when a later load fails.
    var loaded: [String: Any]?
    var requested: [String: Any]?
    var pageIndex = 0
    var limit = maxPreviewRows
    var filters: [FilterDraft] = []
    var applied: [[String: Any]] = []
    var order: (column: String, descending: Bool)?
    var pending: [Int: PendingRow] = [:]
    var inserts: [PendingRow] = []
    var selected = Set<Int>()
    var selecting = false
    /// Inline result or error above the grid.
    var message: (text: String, error: Bool)?
    /// Bumped whenever the rows or their staged state change.
    private(set) var revision = 0

    init(schema: String, table: String) { self.schema = schema; self.table = table }

    func changed() { revision &+= 1 }

    var rowCount: Int { (page?.rows.count ?? 0) + inserts.count }
    var dirty: Bool { !pending.isEmpty || !inserts.isEmpty }
    var changeCount: Int { pending.count + inserts.count }
    var deletedCount: Int { pending.values.filter(\.deleted).count }
    var editedCount: Int { pending.count - deletedCount }

    func pendingRow(_ row: Int) -> PendingRow? {
        let count = page?.rows.count ?? 0
        return row < count ? pending[row] : inserts.indices.contains(row - count) ? inserts[row - count] : nil
    }

    func isPrimaryKey(_ column: Int) -> Bool {
        guard let page, page.columns.indices.contains(column) else { return false }
        return page.primaryKey.contains(page.columns[column].name)
    }

    /// Edits need a primary key; existing rows keep their key, new rows set every column.
    func canEdit(row: Int, column: Int, readOnly: Bool) -> Bool {
        guard !readOnly, let page, !page.primaryKey.isEmpty, page.columns.indices.contains(column), row < rowCount else { return false }
        if let pending = pendingRow(row) {
            if pending.inserted { return true }
            if pending.deleted { return false }
        }
        return !isPrimaryKey(column)
    }

    var effectiveOrder: (column: String, descending: Bool)? {
        if let order { return order }
        guard let key = page?.primaryKey.first else { return nil }
        return (key, false)
    }

    func request(profileID: String) -> [String: Any] {
        [
            "profileId": profileID, "schema": schema, "table": table,
            "offset": pageIndex * limit, "limit": limit, "filters": applied,
            "orderBy": order.map { ["column": $0.column, "descending": $0.descending] as Any } ?? NSNull(),
            "includeTotal": true,
        ]
    }

    func loaded(_ page: TablePage) {
        pageIndex = page.offset / page.limit
        if filters.isEmpty, let first = page.columns.first { filters = [FilterDraft(column: first.name)] }
        loaded = requested
        requested = nil
        selected = []
        pending = [:]
        inserts = []
        self.page = page
        changed()
    }

    func restoreLoaded() {
        requested = nil
        guard let request = loaded else { pageIndex = 0; return }
        limit = max(1, (request["limit"] as? NSNumber)?.intValue ?? maxPreviewRows)
        pageIndex = ((request["offset"] as? NSNumber)?.intValue ?? 0) / limit
        applied = request["filters"] as? [[String: Any]] ?? []
        if let order = request["orderBy"] as? [String: Any] {
            self.order = (order["column"] as? String ?? "", order["descending"] as? Bool ?? false)
        } else {
            order = nil
        }
    }

    func values(_ row: Int) -> [Any] {
        if let changes = pendingRow(row)?.changes { return changes }
        guard let page, page.rows.indices.contains(row) else { return [] }
        return Array(page.rows[row].prefix(page.columns.count))
    }

    func value(row: Int, column: Int) -> Any {
        let values = values(row)
        return values.indices.contains(column) ? values[column] : NSNull()
    }

    func original(row: Int, column: Int) -> Any {
        if let pending = pendingRow(row) { return pending.original.indices.contains(column) ? pending.original[column] : NSNull() }
        return value(row: row, column: column)
    }

    /// Parses `text` for the column and stages it; false when nothing changed.
    @discardableResult
    func stage(row: Int, column: Int, text: String) -> Bool {
        guard let page, page.columns.indices.contains(column), row < rowCount else { return false }
        let existing = pendingRow(row)
        let pendingRow = existing ?? PendingRow(page: page, row: page.rows[row])
        guard pendingRow.changes.indices.contains(column) else { return false }
        let parsed = Helpers.parseCell(text, column: page.columns[column], original: pendingRow.original[column])
        if jsonValuesEqual(pendingRow.changes[column], parsed) { return false }
        pendingRow.changes[column] = parsed
        if !pendingRow.inserted {
            pending[row] = pendingRow.deleted || !jsonEqual(pendingRow.changes, pendingRow.original) ? pendingRow : nil
        }
        changed()
        return true
    }

    /// Adds an empty new row after the page's rows; returns its row index.
    @discardableResult
    func addRow() -> Int? {
        guard let page else { return nil }
        inserts.append(PendingRow(newRowFor: page))
        changed()
        return rowCount - 1
    }

    /// Stages deletion of `rows`, or restores them when all are already
    /// staged. A new row is removed instead.
    func toggleDelete(_ rows: [Int]) {
        guard let page else { return }
        let count = page.rows.count
        let existing = rows.filter { $0 < count }
        let restore = !existing.isEmpty && existing.allSatisfy { pending[$0]?.deleted == true }
        for row in existing {
            if restore {
                guard let pendingRow = pending[row] else { continue }
                pendingRow.deleted = false
                if jsonEqual(pendingRow.changes, pendingRow.original) { pending[row] = nil }
            } else {
                let pendingRow = pending[row] ?? PendingRow(page: page, row: page.rows[row])
                pendingRow.deleted = true
                pending[row] = pendingRow
            }
        }
        for index in rows.filter({ $0 >= count }).map({ $0 - count }).sorted(by: >) where inserts.indices.contains(index) {
            inserts.remove(at: index)
        }
        selected = []
        changed()
    }

    /// Drops one row's staged change. Like the desktop, undoing a delete keeps the row's edits.
    func discard(_ row: Int) {
        let count = page?.rows.count ?? 0
        if row >= count {
            if inserts.indices.contains(row - count) { inserts.remove(at: row - count) }
        } else if let pendingRow = pending[row] {
            if pendingRow.deleted, !jsonEqual(pendingRow.changes, pendingRow.original) {
                pendingRow.deleted = false
            } else {
                pending[row] = nil
            }
        }
        selected = []
        changed()
    }

    func discardAll() {
        pending = [:]
        inserts = []
        selected = []
        if let text = message?.text, text == pendingRefreshError || text == pendingExportError { message = nil }
        changed()
    }

    /// Edits and deletes in row order, then new rows, as `applyTableMutations` takes them.
    var mutations: [[String: Any]] {
        pending.keys.sorted().compactMap { pending[$0]?.json } + inserts.map(\.json)
    }

    /// The primary key of a row as "id = 3", for the review list.
    func keySummary(_ row: Int) -> String {
        guard let page else { return "" }
        return page.primaryKey.compactMap { key in
            page.columns.firstIndex { $0.name == key }.map { "\(key) = \(display(original(row: row, column: $0)))" }
        }.joined(separator: ", ")
    }
}

/// A stable key for comparing JSON values (numbers, booleans, strings, null).
func jsonKey(_ value: Any) -> String {
    if value is NSNull { return "null" }
    if let data = try? JSONSerialization.data(withJSONObject: value, options: [.fragmentsAllowed, .sortedKeys, .withoutEscapingSlashes]),
       let text = String(data: data, encoding: .utf8) { return text }
    return String(describing: value)
}

func jsonValuesEqual(_ left: Any, _ right: Any) -> Bool {
    if left is NSNull { return right is NSNull }
    if right is NSNull { return false }
    if let l = left as? String, let r = right as? String { return l == r }
    if let l = left as? NSNumber, let r = right as? NSNumber {
        let lBool = CFGetTypeID(l) == CFBooleanGetTypeID(), rBool = CFGetTypeID(r) == CFBooleanGetTypeID()
        if lBool != rBool { return false }
        return lBool ? l.boolValue == r.boolValue : l.isEqual(to: r)
    }
    return jsonKey(left) == jsonKey(right)
}

func jsonEqual(_ left: [Any], _ right: [Any]) -> Bool {
    left.count == right.count && zip(left, right).allSatisfy(jsonValuesEqual)
}

/// The core rules macOS reaches through `dbm_bridge_helper_call`.
enum Helpers {
    /// The statement under the cursor, or the selection. Offsets are UTF-16, as `NSRange` uses.
    static func executionTarget(engine: Engine, text: String, selection: NSRange) -> String? {
        let reply = Bridge.helper([
            "command": "executionTarget", "engine": engine.rawValue, "text": text,
            "selection_from": selection.location, "selection_to": NSMaxRange(selection),
        ])
        guard case .success(let value) = reply, let target = value as? [String: Any],
              let sql = target["sql"] as? String, !sql.allSatisfy(\.isWhitespace) else { return nil }
        return sql
    }

    static func requiresConfirmation(engine: Engine, text: String) -> Bool {
        guard case .success(let value) = Bridge.helper(["command": "requiresConfirmation", "engine": engine.rawValue, "text": text]) else { return false }
        return value as? Bool ?? false
    }

    static func parseCell(_ text: String, column: Column, original: Any) -> Any {
        guard case .success(let value) = Bridge.helper(["command": "parseCell", "text": text, "column": column.raw, "original": original]) else { return text }
        return value
    }

    /// The common prefix and suffix of two values and what changed between.
    static func inlineDiff(before: String, after: String) -> (prefix: String, removed: String, added: String, suffix: String) {
        guard case .success(let value) = Bridge.helper(["command": "inlineDiff", "before": before, "after": after]),
              let diff = value as? [String: Any] else { return ("", before, after, "") }
        return (diff["prefix"] as? String ?? "", diff["removed"] as? String ?? "", diff["added"] as? String ?? "", diff["suffix"] as? String ?? "")
    }

    static func csv(columns: [String], rows: [[Any]]) -> Result<String, Error> {
        Bridge.helper(["command": "csv", "columns": columns, "rows": rows]).map { $0 as? String ?? "" }
    }

    /// Matches `dbm_core::cell_values::editable_text` without a bridge call.
    static func editableText(_ value: Any) -> String {
        if value is NSNull { return "" }
        if let text = value as? String { return text }
        if let number = value as? NSNumber {
            if CFGetTypeID(number) == CFBooleanGetTypeID() { return number.boolValue ? "true" : "false" }
            let code = UInt8(bitPattern: number.objCType.pointee)
            if code == UInt8(ascii: "d") || code == UInt8(ascii: "f") { return "\(number.doubleValue)" }
            return number.stringValue
        }
        return jsonKey(value)
    }
}

/// Text values above 64 KiB are previewed, not edited in place, as on macOS.
/// Returns a size like "1.0 MiB".
func largeValueSize(_ value: Any?) -> String? {
    guard let text = value as? String else { return nil }
    let bytes = text.utf8.count
    guard bytes > 64 * 1024 else { return nil }
    return bytes >= 1024 * 1024 ? String(format: "%.1f MiB", Double(bytes) / 1_048_576) : "\(bytes / 1024) KiB"
}

private let countFormatter: NumberFormatter = {
    let formatter = NumberFormatter()
    formatter.numberStyle = .decimal
    return formatter
}()

/// A count with grouping separators.
func formatCount(_ value: Int) -> String { countFormatter.string(from: NSNumber(value: value)) ?? String(value) }

func display(_ value: Any) -> String {
    if value is NSNull { return "NULL" }
    if let string = value as? String { return string }
    if let number = value as? NSNumber {
        if CFGetTypeID(number) == CFBooleanGetTypeID() { return number.boolValue ? "true" : "false" }
        let code = UInt8(bitPattern: number.objCType.pointee)
        if code == UInt8(ascii: "d") || code == UInt8(ascii: "f") {
            let double = number.doubleValue
            if double.isFinite, double == double.rounded(), abs(double) < 1e15 { return String(Int64(double)) }
            return "\(double)"
        }
        return number.stringValue
    }
    return jsonKey(value)
}
