package com.dbm.nativeapp

import androidx.compose.runtime.Immutable
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.Transient
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.addJsonObject
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import kotlinx.serialization.json.putJsonArray
import kotlinx.serialization.json.putJsonObject
import kotlinx.serialization.json.contentOrNull

/** Rows per table page, as the desktop's default preview limit. */
const val TABLE_PAGE_SIZE = 200
/** The desktop's query result cap; the core never returns more. */
const val QUERY_ROW_LIMIT = 10_000

@Serializable data class Profile(val id: String, val name: String, val color: String? = null, val engine: String,
    val host: String, val port: Int, val username: String, val defaultDatabase: String, val tlsMode: String,
    val caCertPath: String? = null, val readOnly: Boolean)
@Serializable data class ProfileSummary(val profile: Profile)
@Serializable data class DatabaseRef(val name: String, val isTemplate: Boolean = false, val isConnectable: Boolean = true)
@Serializable data class Workspace(val profile: Profile, val databases: List<DatabaseRef>)
@Serializable data class SchemaNode(val name: String, val kind: String, val schema: String? = null,
    val table: String? = null, val children: List<SchemaNode> = emptyList())
@Serializable data class QueryColumn(val name: String)
@Serializable data class QueryResult(val columns: List<QueryColumn> = emptyList(), val rows: List<List<JsonElement>> = emptyList(),
    val truncated: Boolean = false, val durationMs: Long = 0, val affectedRows: Long? = null)
/** `parseConnectionUrl` output. */
@Serializable data class ImportedConnection(val engine: String, val host: String, val port: Int, val username: String,
    val defaultDatabase: String, val tlsMode: String, val password: String? = null, val suggestedName: String)
/** Table columns stay raw JSON so `parseCell` gets the core's own column. */
@Serializable data class TableMetadata(val columns: List<JsonObject> = emptyList(), val primaryKey: List<String> = emptyList(),
    val hasXmin: Boolean = false)
@Serializable data class TablePage(val metadata: TableMetadata = TableMetadata(), @SerialName("columns") val resultColumns: List<String>,
    val rows: List<List<JsonElement>>, val totalRows: Long? = null, val totalIsEstimate: Boolean = false,
    val offset: Int, val limit: Int, val hasMore: Boolean) {
    /** The table's columns, as macOS reads them. PostgreSQL rows end with a hidden `__dbm_xmin` value after these. */
    @Transient val columns: List<String> = metadata.columns.map { it.columnName }.ifEmpty { resultColumns.filter { it != "__dbm_xmin" } }
}
@Serializable data class MutationResult(val applied: Int = 0, val conflicts: List<JsonElement> = emptyList())
@Serializable data class HistoryEntry(val id: String, val sql: String, val executedAt: String = "",
    val durationMs: Long = 0, val success: Boolean = true)
@Serializable data class ExecutionTarget(val from: Int, val to: Int, val sql: String, val kind: String = "")
@Serializable data class InlineDiff(val prefix: String = "", val removed: String = "", val added: String = "", val suffix: String = "")

internal val JsonObject.columnName get() = (this["name"] as? JsonPrimitive)?.contentOrNull ?: ""
internal val JsonObject.columnType get() = (this["dataType"] as? JsonPrimitive)?.contentOrNull ?: ""
internal val JsonObject.columnNullable get() = (this["nullable"] as? JsonPrimitive)?.booleanOrNull ?: true

@Immutable
data class GridData(
    val columns: List<String> = emptyList(),
    val rows: List<List<String>> = emptyList(),
) {
    companion object {
        val Empty = GridData()
    }
}

private fun appendJsonPreview(element: JsonElement, sb: StringBuilder, limit: Int) {
    if (sb.length >= limit) return
    when (element) {
        is JsonNull -> sb.append("null")
        is JsonPrimitive -> {
            val raw = element.toString()
            val room = limit - sb.length
            if (raw.length <= room) sb.append(raw) else sb.append(raw, 0, room)
        }
        is JsonArray -> {
            sb.append('[')
            for (i in element.indices) {
                if (sb.length >= limit) break
                if (i > 0) sb.append(',')
                appendJsonPreview(element[i], sb, limit)
            }
            if (sb.length < limit) sb.append(']')
        }
        is JsonObject -> {
            sb.append('{')
            var first = true
            for ((k, v) in element) {
                if (sb.length >= limit) break
                if (!first) sb.append(',')
                first = false
                val encodedKey = JsonPrimitive(k).toString()
                val room = limit - sb.length
                if (encodedKey.length <= room) sb.append(encodedKey) else {
                    sb.append(encodedKey, 0, room)
                    break
                }
                if (sb.length >= limit) break
                sb.append(':')
                appendJsonPreview(v, sb, limit)
            }
            if (sb.length < limit) sb.append('}')
        }
    }
}

internal fun cellText(value: JsonElement?): String {
    val raw = when {
        value == null || value is JsonNull -> "NULL"
        value is JsonPrimitive -> value.contentOrNull ?: value.toString()
        else -> {
            val sb = StringBuilder(64)
            appendJsonPreview(value, sb, 200)
            sb.toString()
        }
    }
    val preview = if (raw.length > 200) raw.take(200) else raw
    return if ('\n' in preview) preview.replace('\n', ' ') else preview
}

internal fun formatGrid(columns: List<String>, rows: List<List<JsonElement>>): GridData {
    val colCount = columns.size
    val formattedRows = ArrayList<List<String>>(rows.size)
    for (row in rows) {
        val cells = ArrayList<String>(colCount)
        for (index in 0 until colCount) {
            cells.add(cellText(row.getOrNull(index)))
        }
        formattedRows.add(cells)
    }
    return GridData(columns = columns, rows = formattedRows)
}

internal fun validatePort(raw: String): Int {
    val port = raw.trim().toIntOrNull()
    require(port != null && port in 1..65535) { "Port must be between 1 and 65535" }
    return port
}

internal data class VisibleSchemaRow(val key: String, val node: SchemaNode, val depth: Int, val expanded: Boolean)

internal fun flattenSchema(
    nodes: List<SchemaNode>,
    filter: String,
    collapsed: Set<String>,
): List<VisibleSchemaRow> {
    val normalizedFilter = if (filter.isBlank()) "" else filter
    val out = ArrayList<VisibleSchemaRow>()
    flattenSchemaInto(nodes, normalizedFilter, collapsed, 0, "", out)
    return out
}

private fun anyDescendantMatches(nodes: List<SchemaNode>, filter: String): Boolean {
    for (node in nodes) {
        if (node.name.contains(filter, ignoreCase = true) || anyDescendantMatches(node.children, filter)) {
            return true
        }
    }
    return false
}

private fun flattenSchemaInto(
    nodes: List<SchemaNode>,
    filter: String,
    collapsed: Set<String>,
    depth: Int,
    parentPath: String,
    out: MutableList<VisibleSchemaRow>,
): Boolean {
    val filtering = filter.isNotEmpty()
    var anyEmitted = false
    for (node in nodes) {
        val path = "$parentPath/${node.kind}:${node.schema ?: ""}:${node.table ?: ""}:${node.name}"
        val selfMatches = !filtering || node.name.contains(filter, ignoreCase = true)
        val isExpanded = node.table == null && (filtering || path !in collapsed)
        if (selfMatches) {
            out.add(VisibleSchemaRow(path, node, depth, isExpanded))
            anyEmitted = true
            if (isExpanded) {
                flattenSchemaInto(node.children, "", collapsed, depth + 1, path, out)
            }
        } else if (isExpanded && node.children.isNotEmpty()) {
            val placeholderIndex = out.size
            out.add(VisibleSchemaRow(path, node, depth, true))
            if (flattenSchemaInto(node.children, filter, collapsed, depth + 1, path, out)) {
                anyEmitted = true
            } else {
                out.removeAt(placeholderIndex)
            }
        } else if (!isExpanded && node.children.isNotEmpty() && anyDescendantMatches(node.children, filter)) {
            out.add(VisibleSchemaRow(path, node, depth, false))
            anyEmitted = true
        }
    }
    return anyEmitted
}

data class ProfileDraft(val id: String? = null, val name: String = "", val color: String = "#4c9aff",
    val engine: String = "postgres", val host: String = "", val port: String = "5432", val username: String = "",
    val database: String = "", val password: String = "", val readOnly: Boolean = false, val tlsMode: String = "required",
    // Connection URL import: the pasted text, its result line, and a one-shot focus request.
    val url: String = "", val urlFeedback: String? = null, val urlFailed: Boolean = false, val focusUrl: Boolean = false)

/** Matches `dbm_core::cell_values::editable_text`: the text an editor starts with. */
internal fun editableText(value: JsonElement): String = when {
    value is JsonNull -> ""
    value is JsonPrimitive && value.isString -> value.content
    else -> value.toString()
}

/** A staged change to one row, in the shape `applyTableMutations` takes (macOS `PendingRow`). */
@Immutable
data class PendingRow(val original: List<JsonElement>, val changes: List<JsonElement>, val primaryKey: List<JsonElement> = emptyList(),
    val xmin: JsonElement = JsonNull, val deleted: Boolean = false, val inserted: Boolean = false) {
    fun json() = buildJsonObject {
        put("original", JsonArray(original)); put("changes", JsonArray(changes)); put("primaryKey", JsonArray(primaryKey))
        put("xmin", xmin); put("deleted", deleted); put("inserted", inserted)
    }
    companion object {
        fun from(page: TablePage, row: List<JsonElement>): PendingRow {
            val count = page.columns.size
            val padded = List(count) { row.getOrNull(it) ?: JsonNull }
            val key = page.metadata.primaryKey.mapNotNull { name -> page.columns.indexOf(name).takeIf { it >= 0 }?.let { padded[it] } }
            val xmin = row.getOrNull(count)?.takeIf { it is JsonPrimitive && it.isString } ?: JsonNull
            return PendingRow(padded, padded, key, xmin)
        }
    }
}

data class FilterDraft(val column: String, val operator: String = "contains", val value: String = "")
data class SortOrder(val column: String, val descending: Boolean)

val FilterOperators = listOf("equals" to "Equals", "notEquals" to "Does not equal", "contains" to "Contains",
    "startsWith" to "Starts with", "endsWith" to "Ends with", "greaterThan" to "Greater than",
    "greaterThanOrEqual" to "Greater than or equal", "lessThan" to "Less than", "lessThanOrEqual" to "Less than or equal",
    "in" to "In list", "notIn" to "Not in list", "isNull" to "Is null", "isNotNull" to "Is not null")
fun filterNeedsValue(operator: String) = operator != "isNull" && operator != "isNotNull"

/**
 * One table or Redis key view, as macOS `TableState`: its page, paging, filters, sort, selection and
 * staged changes. Grid rows are the page's rows, then rows added on the phone.
 */
@Immutable
data class TableView(
    val schema: String, val table: String,
    val page: TablePage? = null, val grid: GridData = GridData.Empty,
    val limit: Int = TABLE_PAGE_SIZE, val pageIndex: Int = 0,
    val filters: List<FilterDraft> = emptyList(), val applied: List<FilterDraft> = emptyList(),
    val order: SortOrder? = null,
    val selected: Set<Int> = emptySet(),
    val pending: Map<Int, PendingRow> = emptyMap(),
    val added: List<PendingRow> = emptyList(),
    val message: String? = null, val messageIsError: Boolean = false,
) {
    val pageRows get() = page?.rows?.size ?: 0
    val rowCount get() = pageRows + added.size
    val changeCount get() = pending.size + added.size
    val dirty get() = changeCount > 0
    val effectiveOrder get() = order ?: page?.metadata?.primaryKey?.firstOrNull()?.let { SortOrder(it, false) }

    fun staged(row: Int): PendingRow? = if (row < pageRows) pending[row] else added.getOrNull(row - pageRows)
    fun values(row: Int): List<JsonElement> = staged(row)?.changes ?: page?.rows?.getOrNull(row)?.let { r ->
        List(page.columns.size) { r.getOrNull(it) ?: JsonNull } } ?: emptyList()

    /** Key columns are fixed on saved rows; a new row sets them. */
    fun canEdit(row: Int, column: Int, readOnly: Boolean): Boolean {
        val page = page ?: return false
        if (readOnly || page.metadata.primaryKey.isEmpty() || column !in page.columns.indices) return false
        val pending = staged(row)
        if (pending?.deleted == true) return false
        return pending?.inserted == true || page.columns[column] !in page.metadata.primaryKey
    }

    /** Stages a parsed cell value; an edit back to the original drops the staged row (macOS `stage`). */
    fun stage(row: Int, column: Int, value: JsonElement): TableView {
        val page = page ?: return this
        if (row >= pageRows) {
            val index = row - pageRows
            val current = added.getOrNull(index) ?: return this
            return copy(added = added.toMutableList().also { it[index] = current.copy(changes = current.changes.replaced(column, value)) })
        }
        val source = page.rows.getOrNull(row) ?: return this
        val existing = pending[row]
        val base = existing ?: PendingRow.from(page, source)
        if (column !in base.changes.indices || base.changes[column] == value) return this
        val next = base.copy(changes = base.changes.replaced(column, value))
        return if (!next.deleted && next.changes == next.original) copy(pending = pending - row)
        else copy(pending = pending + (row to next))
    }

    /** Stages `rows` for deletion, or restores them when all are already staged (macOS `toggleDelete`). */
    fun toggleDelete(rows: Collection<Int>): TableView {
        val page = page ?: return this
        val saved = rows.filter { it < pageRows }
        val newRows = rows.filter { it >= pageRows }.map { it - pageRows }.toSet()
        val restore = saved.isNotEmpty() && saved.all { pending[it]?.deleted == true }
        val next = pending.toMutableMap()
        for (row in saved) {
            if (restore) {
                val restored = next[row]?.copy(deleted = false) ?: continue
                if (restored.changes == restored.original) next.remove(row) else next[row] = restored
            } else {
                next[row] = (next[row] ?: PendingRow.from(page, page.rows[row])).copy(deleted = true)
            }
        }
        return copy(pending = next, added = added.filterIndexed { index, _ -> index !in newRows }, selected = emptySet())
    }

    /** Undoes one row's change; undoing a delete keeps its edits (macOS `discardPending`). */
    fun discard(row: Int): TableView {
        if (row >= pageRows) return copy(added = added.filterIndexed { index, _ -> index != row - pageRows })
        val current = pending[row] ?: return this
        return if (current.deleted && current.changes != current.original) copy(pending = pending + (row to current.copy(deleted = false)))
        else copy(pending = pending - row)
    }

    fun addRow(): TableView {
        val count = page?.columns?.size ?: return this
        val empty = List<JsonElement>(count) { JsonNull }
        return copy(added = added + PendingRow(empty, empty, inserted = true))
    }

    fun mutations() = JsonArray(pending.keys.sorted().mapNotNull { pending[it]?.json() } + added.map { it.json() })

    fun request(profileId: String) = buildJsonObject {
        put("profileId", profileId); put("schema", schema); put("table", table)
        put("offset", pageIndex * limit); put("limit", limit)
        putJsonArray("filters") {
            applied.forEach { f -> addJsonObject {
                put("column", f.column); put("operator", f.operator)
                if (filterNeedsValue(f.operator)) put("value", f.value) else put("value", JsonNull)
            } }
        }
        val o = order
        if (o == null) put("orderBy", JsonNull) else putJsonObject("orderBy") { put("column", o.column); put("descending", o.descending) }
        put("includeTotal", true)
    }
}

private fun <T> List<T>.replaced(index: Int, value: T) = toMutableList().also { it[index] = value }

/** Filters with a column and, where the operator needs one, a value (macOS `applyFilters`). */
internal fun appliedFilters(drafts: List<FilterDraft>) = drafts.mapNotNull { f ->
    val value = f.value.trim()
    if (f.column.isEmpty() || (filterNeedsValue(f.operator) && value.isEmpty())) null else f.copy(value = value)
}

/** One staged row as the review step lists it. */
data class ReviewItem(val row: Int, val kind: Kind, val title: String, val cells: List<ReviewCell>) {
    enum class Kind { Edit, Delete, Insert }
}
data class ReviewCell(val column: String, val diff: InlineDiff)

enum class Screen { Connections, Form, Query, Explorer, Browse }
data class UiState(val screen: Screen = Screen.Connections, val profiles: List<Profile> = emptyList(),
    val active: Profile? = null, val databases: List<DatabaseRef> = emptyList(),
    val database: String = "", val tree: List<SchemaNode> = emptyList(),
    val lastExecuted: String? = null,
    val queryGrid: GridData = GridData.Empty,
    val queryTruncated: Boolean = false,
    val queryStatus: String? = null,
    /** A statement waiting for "Run anyway". */
    val confirmSql: String? = null,
    /** Query history while its sheet is open. */
    val history: List<HistoryEntry>? = null,
    val tableView: TableView? = null,
    /** The staged changes while the review sheet is open. */
    val review: List<ReviewItem>? = null,
    /** An exported CSV waiting for the share sheet. */
    val share: java.io.File? = null,
    val busy: Boolean = false, val error: String? = null, val message: String? = null)
