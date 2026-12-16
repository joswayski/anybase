import AppKit

func dictionary(_ value: Any?) -> [String: Any] { value as? [String: Any] ?? [:] }
func array(_ value: Any?) -> [[String: Any]] { value as? [[String: Any]] ?? [] }
func string(_ value: Any?) -> String { value as? String ?? "" }
func int(_ value: Any?) -> Int { (value as? NSNumber)?.intValue ?? 0 }
func optionalInt(_ value: Any?) -> Int? { (value as? NSNumber)?.intValue }
func bool(_ value: Any?) -> Bool { (value as? NSNumber)?.boolValue ?? false }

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
        let lBool = CFGetTypeID(l) == CFBooleanGetTypeID()
        let rBool = CFGetTypeID(r) == CFBooleanGetTypeID()
        if lBool != rBool { return false }
        return lBool ? l.boolValue == r.boolValue : l.isEqual(to: r)
    }
    return jsonKey(left) == jsonKey(right)
}

func jsonEqual(_ left: [Any], _ right: [Any]) -> Bool {
    left.count == right.count && zip(left, right).allSatisfy(jsonValuesEqual)
}

/// Grid text: NULL, raw strings, JSON for everything else.
func displayValue(_ value: Any) -> String {
    if value is NSNull { return "NULL" }
    if let text = value as? String { return text }
    if let number = value as? NSNumber {
        if CFGetTypeID(number) == CFBooleanGetTypeID() {
            return number.boolValue ? "true" : "false"
        }
        // JSONSerialization writes doubles with 17 significant digits
        // (17169.849999999999); print the shortest form, like JavaScript.
        let code = UInt8(bitPattern: number.objCType.pointee)
        guard code == UInt8(ascii: "d") || code == UInt8(ascii: "f") else { return number.stringValue }
        let double = number.doubleValue
        if double.isFinite, double == double.rounded(), abs(double) < 1e15 { return String(Int64(double)) }
        return "\(double)"
    }
    return jsonKey(value)
}

enum Engine: String {
    case postgres, mysql, redis
    var label: String {
        switch self {
        case .postgres: return "PostgreSQL"
        case .mysql: return "MySQL"
        case .redis: return "Redis"
        }
    }
    var presetName: String { "Local \(label)" }
    var presetUser: String {
        switch self {
        case .postgres: return "postgres"
        case .mysql: return "root"
        case .redis: return "default"
        }
    }
    var defaults: (port: Int, database: String) {
        switch self {
        case .postgres: return (5432, "postgres")
        case .mysql: return (3306, "mysql")
        case .redis: return (6379, "0")
        }
    }
    var urlPlaceholder: String {
        switch self {
        case .postgres: return "postgresql://user:password@host:5432/database"
        case .mysql: return "mysql://user:password@host:3306/database"
        case .redis: return "redis://default:password@host:6379/0"
        }
    }
}

struct Profile {
    let raw: [String: Any]
    let color: NSColor

    init(raw: [String: Any]) {
        self.raw = raw
        let hex = raw["color"] as? String ?? Graphite.defaultConnectionColor
        self.color = NSColor(css: hex) ?? Graphite.accent
    }

    var id: String { string(raw["id"]) }
    var name: String { string(raw["name"]) }
    var engine: Engine { Engine(rawValue: string(raw["engine"])) ?? .postgres }
    var host: String { string(raw["host"]) }
    var port: Int { int(raw["port"]) }
    var username: String { string(raw["username"]) }
    var database: String { string(raw["defaultDatabase"]) }
    var colorHex: String { raw["color"] as? String ?? Graphite.defaultConnectionColor }
    var readOnly: Bool { bool(raw["readOnly"]) }
    var openOnStartup: Bool { raw["openOnStartup"] as? Bool ?? true }
    var tlsMode: String { string(raw["tlsMode"]).isEmpty ? "preferred" : string(raw["tlsMode"]) }
    var caCertPath: String { string(raw["caCertPath"]) }
    var subtitle: String { "\(engine.label) · \(username.isEmpty ? host : "\(username)@\(host)")" }
    var target: String {
        let base = "\(host):\(port)/\(database)"
        return username.isEmpty ? base : "\(username)@\(base)"
    }
}

final class SchemaNode {
    let raw: [String: Any]
    let children: [SchemaNode]
    init(_ raw: [String: Any]) {
        self.raw = raw
        children = array(raw["children"]).map(SchemaNode.init)
    }
    private init(raw: [String: Any], children: [SchemaNode]) {
        self.raw = raw
        self.children = children
    }
    var name: String { string(raw["name"]) }
    var kind: String { string(raw["kind"]) }
    var schema: String? { raw["schema"] as? String }
    var table: String? { raw["table"] as? String }
    var isLeaf: Bool { schema != nil && table != nil }

    /// Keeps nodes whose name contains `query` plus the branches leading to them.
    static func filter(_ nodes: [SchemaNode], _ query: String) -> [SchemaNode] {
        let query = query.trimmingCharacters(in: .whitespaces).lowercased()
        guard !query.isEmpty else { return nodes }
        return filterNormalized(nodes, query)
    }

    private static func filterNormalized(_ nodes: [SchemaNode], _ query: String) -> [SchemaNode] {
        nodes.compactMap { node in
            if node.name.lowercased().contains(query) { return node }
            let children = filterNormalized(node.children, query)
            guard !children.isEmpty else { return nil }
            return SchemaNode(raw: node.raw, children: children)
        }
    }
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
    let numeric: Bool

    init(raw: [String: Any]) {
        self.raw = raw
        let name = string(raw["name"])
        let dataType = string(raw["dataType"])
        self.name = name
        self.dataType = dataType
        self.nullable = bool(raw["nullable"])
        self.numeric = Self.isNumeric(dataType)
    }

    private static func isNumeric(_ dataType: String) -> Bool {
        let word = dataType.lowercased().split(whereSeparator: { !($0.isLetter || $0.isNumber || $0 == "_") }).first.map(String.init) ?? ""
        if numericNames.contains(word) { return true }
        for base in ["int", "serial", "float"] where word == base || (word.hasPrefix(base) && word.count == base.count + 1 && word.last!.isNumber) {
            return true
        }
        return false
    }
}

struct TablePage {
    let columns: [Column]
    let primaryKey: [String]
    let rows: [[Any]]
    let total: Int?
    let offset: Int
    let limit: Int
    let hasMore: Bool

    init(_ raw: [String: Any]) {
        let metadata = dictionary(raw["metadata"])
        columns = array(metadata["columns"]).map(Column.init)
        primaryKey = metadata["primaryKey"] as? [String] ?? []
        rows = raw["rows"] as? [[Any]] ?? []
        total = optionalInt(raw["totalRows"])
        offset = int(raw["offset"])
        limit = max(1, int(raw["limit"]))
        hasMore = bool(raw["hasMore"])
    }
}

final class PendingRow {
    let original: [Any]
    var changes: [Any]
    let primaryKey: [Any]
    let xmin: Any
    var deleted = false

    init(page: TablePage, row: [Any]) {
        let count = page.columns.count
        var padded = Array(row.prefix(count))
        if padded.count < count {
            padded.append(contentsOf: Array(repeating: NSNull() as Any, count: count - padded.count))
        }
        original = padded
        changes = padded
        primaryKey = page.primaryKey.compactMap { key in
            page.columns.firstIndex(where: { $0.name == key }).map { index in
                padded.indices.contains(index) ? padded[index] : NSNull()
            }
        }
        xmin = row.count > count ? (row[count] as? String).map { $0 as Any } ?? NSNull() : NSNull()
    }

    /// A staged edit saved before an update's restart (`Session`).
    init(json: [String: Any]) {
        original = json["original"] as? [Any] ?? []
        changes = json["changes"] as? [Any] ?? original
        primaryKey = json["primaryKey"] as? [Any] ?? []
        xmin = json["xmin"] ?? NSNull()
        deleted = bool(json["deleted"])
    }

    var json: [String: Any] {
        ["original": original, "changes": changes, "primaryKey": primaryKey, "xmin": xmin, "deleted": deleted]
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

let maxPreviewRows = 200

struct EditableQueryResult {
    let schema: String
    let table: String
    let tableColumns: [Column]
    let primaryKey: [String]
    /// For each displayed query result column, its index in `tableColumns` or `nil`.
    let columnMapping: [Int?]

    init?(raw: [String: Any]) {
        guard !raw.isEmpty else { return nil }
        let metadata = dictionary(raw["metadata"])
        let schema = string(metadata["schema"])
        let table = string(metadata["table"])
        let columns = array(metadata["columns"]).map(Column.init)
        let primaryKey = metadata["primaryKey"] as? [String] ?? []
        guard !schema.isEmpty, !table.isEmpty, !primaryKey.isEmpty,
              let rawMapping = raw["columnMapping"] as? [Any] else { return nil }
        self.schema = schema
        self.table = table
        self.tableColumns = columns
        self.primaryKey = primaryKey
        self.columnMapping = rawMapping.map { ($0 as? NSNumber)?.intValue }
    }

    func isPrimaryKeyResultColumn(_ resultColumn: Int) -> Bool {
        guard columnMapping.indices.contains(resultColumn),
              let tableCol = columnMapping[resultColumn],
              tableColumns.indices.contains(tableCol) else { return false }
        return primaryKey.contains(tableColumns[tableCol].name)
    }

    func isEditableResultColumn(_ resultColumn: Int) -> Bool {
        guard !primaryKey.isEmpty,
              columnMapping.indices.contains(resultColumn),
              let tableCol = columnMapping[resultColumn],
              tableColumns.indices.contains(tableCol) else { return false }
        return !primaryKey.contains(tableColumns[tableCol].name)
    }

    func syntheticTablePage(columns qcols: [[String: Any]], rows: [[Any]]) -> TablePage {
        var syntheticColumns: [[String: Any]] = []
        for (index, qcol) in qcols.enumerated() {
            let name = string(qcol["name"])
            if columnMapping.indices.contains(index),
               let tableCol = columnMapping[index],
               tableColumns.indices.contains(tableCol) {
                var col = tableColumns[tableCol].raw
                col["name"] = name
                col["ordinal"] = index + 1
                syntheticColumns.append(col)
            } else {
                syntheticColumns.append([
                    "name": name,
                    "dataType": string(qcol["dataType"]),
                    "nullable": true,
                    "defaultValue": NSNull(),
                    "ordinal": index + 1,
                ])
            }
        }
        var syntheticPK: [String] = []
        for pkName in primaryKey {
            if let tableCol = tableColumns.firstIndex(where: { $0.name == pkName }),
               let resCol = columnMapping.firstIndex(where: { $0 == tableCol }),
               qcols.indices.contains(resCol) {
                syntheticPK.append(string(qcols[resCol]["name"]))
            }
        }
        let rawPage: [String: Any] = [
            "metadata": [
                "schema": schema,
                "table": table,
                "columns": syntheticColumns,
                "primaryKey": syntheticPK,
                "hasXmin": false,
            ],
            "columns": qcols.map { string($0["name"]) },
            "rows": rows,
            "totalRows": rows.count,
            "totalIsEstimate": false,
            "offset": 0,
            "limit": max(1, rows.count),
            "hasMore": false,
        ]
        return TablePage(rawPage)
    }

    func mutationJSON(pending: PendingRow) -> [String: Any] {
        var tableOriginal: [Any] = Array(repeating: NSNull(), count: tableColumns.count)
        var tableChanges: [Any] = Array(repeating: NSNull(), count: tableColumns.count)
        for (resCol, mapped) in columnMapping.enumerated() {
            guard let tableCol = mapped, tableColumns.indices.contains(tableCol) else { continue }
            tableOriginal[tableCol] = pending.original.indices.contains(resCol) ? pending.original[resCol] : NSNull()
            tableChanges[tableCol] = pending.changes.indices.contains(resCol) ? pending.changes[resCol] : NSNull()
        }
        let pkValues: [Any] = primaryKey.compactMap { pkName in
            tableColumns.firstIndex(where: { $0.name == pkName }).map { tableOriginal[$0] }
        }
        return [
            "original": tableOriginal,
            "changes": tableChanges,
            "primaryKey": pkValues,
            "xmin": NSNull(),
            "deleted": pending.deleted,
        ]
    }
}

final class TableState {
    var page: TablePage?
    /// The request that produced `page`, restored when a later load fails.
    var loaded: [String: Any]?
    var requested: [String: Any]?
    var loading = false
    var pageIndex = 0
    var limit = maxPreviewRows
    var filters: [FilterDraft] = []
    var applied: [[String: Any]] = []
    var order: (column: String, descending: Bool)?
    var selected = IndexSet()
    var pending: [Int: PendingRow] = [:] { didSet { dataRevision &+= 1 } }
    private(set) var dataRevision: UInt64 = 0
    var inspectorOpen = true
    /// Column indexes collapsed to a narrow strip.
    var collapsedColumns = Set<Int>() { didSet { if collapsedColumns != oldValue { dataRevision &+= 1 } } }
    /// A column was dragged away from its default width.
    var columnsResized = false
    /// Inline error, notice, or export result above the grid.
    var message: InlineMessage?
    /// Present when this state backs an editable custom SQL query result rather
    /// than a paginated `TablePageRequest`.
    var queryEdit: EditableQueryResult?
    var queryTruncated = false
    var queryNotices: [String] = []

    var isQueryResult: Bool { queryEdit != nil }

    static func fromQueryResult(_ result: [String: Any], edit: EditableQueryResult, previous: TableState?) -> TableState {
        let state = TableState()
        let qcols = array(result["columns"])
        let rows = result["rows"] as? [[Any]] ?? []
        let page = edit.syntheticTablePage(columns: qcols, rows: rows)
        let sameShape = previous?.isQueryResult == true && previous?.page?.columns.map(\.name) == page.columns.map(\.name)
        state.page = page
        state.queryEdit = edit
        state.queryTruncated = bool(result["truncated"])
        state.queryNotices = result["notices"] as? [String] ?? []
        state.inspectorOpen = sameShape ? (previous?.inspectorOpen ?? false) : false
        state.collapsedColumns = sameShape ? (previous?.collapsedColumns ?? []) : []
        return state
    }

    func isPrimaryKeyColumn(_ column: Int) -> Bool {
        if let queryEdit { return queryEdit.isPrimaryKeyResultColumn(column) }
        guard let page, page.columns.indices.contains(column) else { return false }
        return page.primaryKey.contains(page.columns[column].name)
    }

    func isEditableColumn(_ column: Int, readOnly: Bool) -> Bool {
        guard !readOnly, let page, !page.primaryKey.isEmpty else { return false }
        if let queryEdit { return queryEdit.isEditableResultColumn(column) }
        guard page.columns.indices.contains(column) else { return false }
        return !page.primaryKey.contains(page.columns[column].name)
    }

    var dirty: Bool { !pending.isEmpty }

    var effectiveOrder: (column: String, descending: Bool)? {
        if let order { return order }
        guard let key = page?.primaryKey.first else { return nil }
        return (key, false)
    }

    func request(profileID: String, schema: String, table: String) -> [String: Any] {
        [
            "profileId": profileID, "schema": schema, "table": table,
            "offset": pageIndex * limit, "limit": limit, "filters": applied,
            "orderBy": order.map { ["column": $0.column, "descending": $0.descending] as Any } ?? NSNull(),
            "includeTotal": true,
        ]
    }

    func loaded(_ page: TablePage) {
        loading = false
        pageIndex = page.offset / page.limit
        if filters.isEmpty, let first = page.columns.first { filters = [FilterDraft(column: first.name)] }
        loaded = requested
        requested = nil
        selected = IndexSet()
        self.page = page
        dataRevision &+= 1
    }

    func restoreLoaded() {
        loading = false
        requested = nil
        guard let request = loaded else { pageIndex = 0; return }
        limit = max(1, int(request["limit"]))
        pageIndex = int(request["offset"]) / limit
        applied = request["filters"] as? [[String: Any]] ?? []
        if let order = request["orderBy"] as? [String: Any] {
            self.order = (string(order["column"]), bool(order["descending"]))
        } else {
            order = nil
        }
    }

    /// Paging, filters, sort, and staged edits, as an update's restart saves them.
    var sessionPage: [String: Any] {
        [
            "index": pageIndex, "limit": limit, "filters": applied,
            "order": order.map { ["column": $0.column, "descending": $0.descending] as Any } ?? NSNull(),
            "pending": pending.keys.sorted().compactMap { pending[$0]?.json },
        ]
    }

    /// A table view with a saved page's paging, filters, and sort; its edits
    /// are put back once the page loads.
    convenience init(sessionPage page: [String: Any]) {
        self.init()
        limit = max(1, optionalInt(page["limit"]) ?? maxPreviewRows)
        pageIndex = int(page["index"])
        applied = page["filters"] as? [[String: Any]] ?? []
        filters = applied.map { filter in
            var draft = FilterDraft(column: string(filter["column"]))
            draft.operatorName = string(filter["operator"])
            draft.value = string(filter["value"])
            return draft
        }
        if let order = page["order"] as? [String: Any] {
            self.order = (string(order["column"]), bool(order["descending"]))
        }
    }

    func values(_ row: Int) -> [Any] {
        if let changes = pending[row]?.changes { return changes }
        guard let page, page.rows.indices.contains(row) else { return [] }
        return Array(page.rows[row].prefix(page.columns.count))
    }

    func value(row: Int, column: Int) -> Any {
        if let changes = pending[row]?.changes {
            return changes.indices.contains(column) ? changes[column] : NSNull()
        }
        guard let page, page.rows.indices.contains(row), column < page.columns.count,
              page.rows[row].indices.contains(column) else { return NSNull() }
        return page.rows[row][column]
    }

    @discardableResult
    func stage(row: Int, column: Int, text: String) -> Bool {
        guard let page, page.rows.indices.contains(row), page.columns.indices.contains(column),
              page.rows[row].indices.contains(column) else { return false }
        let existing = pending[row]
        let pendingRow = existing ?? PendingRow(page: page, row: page.rows[row])
        guard pendingRow.original.indices.contains(column), pendingRow.changes.indices.contains(column) else { return false }
        let parsed = Helpers.parseCell(text, column: page.columns[column], original: pendingRow.original[column])
        if jsonValuesEqual(pendingRow.changes[column], parsed) { return false }
        pendingRow.changes[column] = parsed
        if !pendingRow.deleted && jsonEqual(pendingRow.changes, pendingRow.original) {
            guard existing != nil else { return false }
            pending[row] = nil
        } else {
            pending[row] = pendingRow
        }
        return true
    }

    /// Stages deletion of `rows`, or restores them when all are already staged.
    /// Like the desktop's `discardPendingRow`: undoing a delete keeps the
    /// row's edits; otherwise the staged change is dropped.
    func discardPending(_ row: Int) {
        guard let pendingRow = pending[row] else { return }
        if pendingRow.deleted, !jsonEqual(pendingRow.changes, pendingRow.original) {
            pendingRow.deleted = false
            dataRevision &+= 1
        } else {
            pending[row] = nil
        }
    }

    func toggleDelete(_ rows: [Int]) {
        guard let page else { return }
        let restore = rows.allSatisfy { pending[$0]?.deleted == true }
        for row in rows where page.rows.indices.contains(row) {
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
        dataRevision &+= 1
    }

    var copyableRowCount: Int {
        let count = page?.rows.count ?? 0
        let deleted = pending.reduce(0) { $0 + ($1.key < count && $1.value.deleted ? 1 : 0) }
        return max(0, count - deleted)
    }

    var copyableRows: [Int] {
        (0..<(page?.rows.count ?? 0)).filter { pending[$0]?.deleted != true }
    }

    func csv(_ rows: [Int]) -> String {
        guard let page else { return "" }
        return Helpers.csv(columns: page.columns.map(\.name), rows: rows.map(values))
    }
}

enum TabKind { case query, table }

final class WorkTab {
    let id = UUID()
    let profileID: String
    let kind: TabKind
    var title: String
    var schema = "", table = ""
    var sql = ""
    var selection = NSRange(location: 0, length: 0)
    var lastExecuted: String?
    /// A `SELECT * FROM table` result shown in the editable table viewer.
    var embedded: (schema: String, table: String)?
    /// Inline error under the editor, like the desktop query view.
    var queryError: InlineMessage?
    var result: [String: Any]? { didSet { resultID = UUID() } }
    /// Shrunk to a narrow pill in the tab strip until selected again.
    var collapsed = false
    private(set) var resultID = UUID()
    var tableState: TableState?

    init(profileID: String, kind: TabKind, title: String) {
        self.profileID = profileID
        self.kind = kind
        self.title = title
    }

    var target: (schema: String, table: String)? {
        if kind == .table { return (schema, table) }
        if let embedded { return embedded }
        return tableState?.queryEdit.map { ($0.schema, $0.table) }
    }

    var dirty: Bool { tableState?.dirty ?? false }
}

/// Shared core rules reached through `dbm_bridge_helper_call`.
enum Helpers {
    struct Target {
        let range: NSRange
        let sql: String
        let selection: Bool
    }

    static func executionTarget(engine: Engine, text: String, selection: NSRange) -> Target? {
        let reply = Bridge.helper([
            "command": "executionTarget", "engine": engine.rawValue, "text": text,
            "selection_from": selection.location, "selection_to": NSMaxRange(selection),
        ])
        guard case .success(let value) = reply, let target = value as? [String: Any] else { return nil }
        let from = int(target["from"]), to = int(target["to"])
        return Target(range: NSRange(location: from, length: to - from), sql: string(target["sql"]),
                      selection: string(target["kind"]) == "selection")
    }

    static func highlight(engine: Engine, text: String) -> [(NSRange, String)] {
        guard case .success(let value) = Bridge.helper(["command": "highlight", "engine": engine.rawValue, "text": text]) else { return [] }
        return array(value).map { token in
            let from = int(token["from"]), to = int(token["to"])
            return (NSRange(location: from, length: to - from), string(token["kind"]))
        }
    }

    /// The common prefix and suffix of two values and what changed between.
    static func inlineDiff(before: String, after: String) -> (prefix: String, removed: String, added: String, suffix: String) {
        guard case .success(let value) = Bridge.helper(["command": "inlineDiff", "before": before, "after": after]) else {
            return ("", before, after, "")
        }
        let diff = dictionary(value)
        return (string(diff["prefix"]), string(diff["removed"]), string(diff["added"]), string(diff["suffix"]))
    }

    struct CompletionItem {
        let label: String
        let insertText: String
        let kind: String
        let detail: String
    }

    struct CompletionResult {
        let replaceRange: NSRange
        let items: [CompletionItem]
    }

    static func completions(engine: Engine, prefix: String) -> [String] {
        guard case .success(let value) = Bridge.helper(["command": "completions", "engine": engine.rawValue, "prefix": prefix]) else { return [] }
        return value as? [String] ?? []
    }

    static func completeSql(profileID: String?, engine: Engine, text: String, cursor: Int, explicit: Bool) -> CompletionResult? {
        var payload: [String: Any] = [
            "command": "completeSql",
            "engine": engine.rawValue,
            "text": text,
            "cursor": cursor,
            "explicit": explicit,
        ]
        if let profileID { payload["profile_id"] = profileID }
        guard case .success(let value) = Bridge.helper(payload),
              let dict = value as? [String: Any] else { return nil }
        let from = int(dict["replaceFrom"])
        let to = int(dict["replaceTo"])
        let items = array(dict["items"]).map { item in
            CompletionItem(
                label: string(item["label"]),
                insertText: string(item["insertText"]),
                kind: string(item["kind"]),
                detail: string(item["detail"])
            )
        }
        guard !items.isEmpty else { return nil }
        return CompletionResult(replaceRange: NSRange(location: from, length: max(0, to - from)), items: items)
    }

    static func requiresConfirmation(engine: Engine, text: String) -> Bool {
        guard case .success(let value) = Bridge.helper(["command": "requiresConfirmation", "engine": engine.rawValue, "text": text]) else { return false }
        return bool(value)
    }

    static func resolveFullTableSelect(_ text: String, tree: [SchemaNode]) -> (schema: String, table: String)? {
        guard case .success(let value) = Bridge.helper(["command": "resolveFullTableSelect", "text": text, "tree": tree.map(\.raw)]),
              let target = value as? [String: Any] else { return nil }
        return (string(target["schema"]), string(target["table"]))
    }

    static func parseCell(_ text: String, column: Column, original: Any) -> Any {
        guard case .success(let value) = Bridge.helper(["command": "parseCell", "text": text, "column": column.raw, "original": original]) else { return text }
        return value
    }

    /// Matches `dbm_core::cell_values::editable_text` locally without an FFI roundtrip.
    static func editableText(_ value: Any) -> String {
        if value is NSNull { return "" }
        if let text = value as? String { return text }
        if let number = value as? NSNumber {
            if CFGetTypeID(number) == CFBooleanGetTypeID() {
                return number.boolValue ? "true" : "false"
            }
            let code = UInt8(bitPattern: number.objCType.pointee)
            if code == UInt8(ascii: "d") || code == UInt8(ascii: "f") {
                return "\(number.doubleValue)"
            }
            return number.stringValue
        }
        return jsonKey(value)
    }

    /// Match the core CSV format locally: a loaded query result can exceed
    /// the bridge's 1 MiB request limit even with the 10,000-row safety cap.
    static func csv(columns: [String], rows: [[Any]]) -> String {
        var out = ""
        out.reserveCapacity((rows.count + 1) * max(1, columns.count) * 16)
        func appendField(_ text: String, first: Bool) {
            if !first { out.append(",") }
            // CSV delimiters are scalars, even when CRLF is one grapheme.
            if text.unicodeScalars.contains(where: { $0 == "\"" || $0 == "," || $0 == "\r" || $0 == "\n" }) {
                out.append("\"")
                out.append(text.replacingOccurrences(of: "\"", with: "\"\"", options: .literal))
                out.append("\"")
            } else {
                out.append(text)
            }
        }
        for (i, col) in columns.enumerated() {
            appendField(col, first: i == 0)
        }
        for row in rows {
            out.append("\n")
            let count = min(row.count, columns.count)
            for i in 0..<count {
                appendField(displayValue(row[i]), first: i == 0)
            }
        }
        return out
    }

    static func parseConnectionURL(_ url: String) -> Result<[String: Any], Error> {
        Bridge.helper(["command": "parseConnectionUrl", "url": url]).map { dictionary($0) }
    }
}

/// Text values above 64 KiB are previewed, not edited in place: laying out
/// megabytes in a text field is slow. Returns a size like "1.0 MiB".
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

/// A count with grouping separators, like the desktop's `toLocaleString()`.
func formatCount(_ value: Int) -> String {
    countFormatter.string(from: NSNumber(value: value)) ?? String(value)
}
