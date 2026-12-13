package com.dbm.nativeapp

import androidx.compose.runtime.Immutable
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.contentOrNull

const val TABLE_PAGE_SIZE = 25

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
    val truncated: Boolean = false, val durationMs: Long = 0)
/** `parseConnectionUrl` output; the URL's TLS mode is ignored because mobile always requires TLS. */
@Serializable data class ImportedConnection(val engine: String, val host: String, val port: Int, val username: String,
    val defaultDatabase: String, val tlsMode: String, val password: String? = null, val suggestedName: String)
@Serializable data class TablePage(val columns: List<String>, val rows: List<List<JsonElement>>, val offset: Int,
    val limit: Int, val hasMore: Boolean)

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
    val database: String = "", val password: String = "",
    // Connection URL import: the pasted text, its result line, and a one-shot focus request.
    val url: String = "", val urlFeedback: String? = null, val urlFailed: Boolean = false, val focusUrl: Boolean = false)

enum class Screen { Connections, Form, Query, Explorer, Browse }
data class UiState(val screen: Screen = Screen.Connections, val profiles: List<Profile> = emptyList(),
    val active: Profile? = null, val databases: List<DatabaseRef> = emptyList(),
    val database: String = "", val tree: List<SchemaNode> = emptyList(),
    val lastExecuted: String? = null,
    val queryGrid: GridData = GridData.Empty,
    val queryTruncated: Boolean = false,
    val queryStatus: String? = null,
    val tableGrid: GridData = GridData.Empty,
    val table: Pair<String, String>? = null, val offset: Int = 0, val hasMore: Boolean = false,
    val busy: Boolean = false, val error: String? = null, val message: String? = null)
