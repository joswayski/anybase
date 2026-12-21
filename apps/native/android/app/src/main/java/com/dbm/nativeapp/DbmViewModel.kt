package com.dbm.nativeapp

import android.app.Application
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.os.PersistableBundle
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.TextFieldValue
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import kotlinx.coroutines.*
import kotlinx.serialization.json.*
import java.io.File

private const val PENDING_REFRESH = "Apply or discard the pending changes before reloading."
private const val PENDING_EXPORT = "Apply or discard the pending changes before exporting."

class DbmViewModel(application: Application, val demo: Boolean = false) : AndroidViewModel(application) {
    private val bridge = BridgeClient(application)
    var state by mutableStateOf(UiState()); private set
    var editor by mutableStateOf(TextFieldValue("SELECT 1")); private set
    val sql get() = editor.text
    var draft by mutableStateOf(ProfileDraft()); private set
    private var epoch = 0L
    private var closeToken = 0L
    private var foreground = true
    private var started = false
    private var closing = false
    private var formReturnScreen = Screen.Connections

    init { start() }
    private fun start() {
        if (started || !foreground || closing) return
        started = true
        launch(onError = { started = false }) { expected -> bridge.open(demo); profiles(expected) }
    }
    private fun launch(onError: (() -> Unit)? = null, block: suspend (Long) -> Unit) {
        if (state.busy || !foreground) return
        val expected = epoch
        state = state.copy(busy = true, error = null, message = null)
        viewModelScope.launch {
            try { block(expected) }
            catch (e: CancellationException) { throw e }
            catch (e: Exception) {
                if (expected == epoch) {
                    onError?.invoke()
                    state = state.copy(error = e.message ?: "Operation failed")
                }
            }
            finally { if (expected == epoch) state = state.copy(busy = false) }
        }
    }
    private suspend fun call(expected: Long, request: JsonObject): JsonElement {
        checkEpoch(expected)
        val value = bridge.call(request)
        checkEpoch(expected)
        return value
    }
    private suspend inline fun <reified T> decode(expected: Long, request: JsonObject): T {
        checkEpoch(expected)
        val value: T = bridge.decode(request)
        checkEpoch(expected)
        return value
    }
    private fun checkEpoch(expected: Long) { if (expected != epoch) throw CancellationException("Session changed") }
    private suspend fun profiles(expected: Long) {
        val values: List<ProfileSummary> = decode(expected, command("listProfiles"))
        state = state.copy(profiles = values.map { it.profile })
    }
    fun add(importing: Boolean = false) { formReturnScreen = state.screen; draft = ProfileDraft(focusUrl = importing); state = state.copy(screen = Screen.Form) }
    /** Fills the form from a connection URL with the desktop's Rust parser, as desktop does, TLS setting included. */
    fun importUrl() {
        val text = draft.url.trim()
        if (text.isEmpty()) return
        launch { expected ->
            val imported: ImportedConnection = try {
                decode(expected, buildJsonObject { put("command", "parseConnectionUrl"); put("url", text) })
            } catch (e: CancellationException) { throw e } catch (e: Exception) {
                draft = draft.copy(urlFeedback = e.message ?: "Enter a valid connection URL.", urlFailed = true); return@launch
            }
            val d = draft
            draft = d.copy(name = if (d.id == null && d.name.isBlank()) imported.suggestedName else d.name,
                engine = imported.engine, host = imported.host, port = imported.port.toString(), username = imported.username,
                database = imported.defaultDatabase, password = imported.password ?: "", tlsMode = imported.tlsMode, url = "",
                urlFeedback = "Imported. Review the details, then save and connect.", urlFailed = false)
        }
    }
    fun select(profile: Profile) {
        if (demo) connect(profile)
        else {
            formReturnScreen = state.screen
            draft = ProfileDraft(id = profile.id, name = profile.name,
                color = profile.color ?: "#4c9aff", engine = profile.engine, host = profile.host,
                port = profile.port.toString(), username = profile.username, database = profile.defaultDatabase,
                readOnly = profile.readOnly, tlsMode = profile.tlsMode)
            state = state.copy(screen = Screen.Form)
        }
    }
    fun cancelForm() { draft = ProfileDraft(); state = state.copy(screen = formReturnScreen, error = null, message = null) }
    fun editDraft(transform: (ProfileDraft) -> ProfileDraft) { if (!state.busy) draft = transform(draft) }
    private suspend fun input(includePassword: Boolean = true): JsonObject {
        val current = draft
        val port = validatePort(current.port)
        // Required and Preferred TLS verify against the phone's trusted certificate authorities.
        val roots = if (current.tlsMode == "disabled") null else withContext(Dispatchers.IO) { bridge.writePlatformCaBundle() }
        return buildJsonObject {
            current.id?.let { put("id", it) }; put("name", current.name); put("color", current.color)
            put("engine", current.engine); put("host", current.host); put("port", port)
            put("username", current.username); put("defaultDatabase", current.database)
            put("password", if (includePassword) current.password else "")
            put("tlsMode", current.tlsMode); roots?.let { put("caCertPath", it) }; put("readOnly", current.readOnly)
        }
    }
    fun test() = launch { expected -> call(expected, buildJsonObject { put("command", "testProfile"); put("input", input()) }); state = state.copy(message = "Connection succeeded") }
    fun save(connectAfter: Boolean = false) = launch { expected ->
        val payload = input(includePassword = true)
        val profile: Profile = decode(expected, buildJsonObject { put("command", "saveProfile"); put("input", payload) })
        if (!connectAfter) {
            runCatching { call(expected, command("disconnect", profile.id)) }
                .onFailure { if (it is CancellationException) throw it }
            draft = ProfileDraft()
            if (state.active?.id == profile.id) {
                formReturnScreen = Screen.Connections
                state = clearWorkspaceState(state).copy(screen = Screen.Connections)
            } else {
                state = state.copy(screen = formReturnScreen)
            }
            profiles(expected)
            return@launch
        }
        draft = draft.copy(id = profile.id)
        profiles(expected)
        connect(
            expected = expected,
            profile = profile,
            onConnectSuccess = { draft = ProfileDraft() },
            onConnectFailure = {
                runCatching { call(expected, command("disconnect", profile.id)) }
                    .onFailure { if (it is CancellationException) throw it }
            },
        )
    }
    fun delete(id: String) = launch { expected -> call(expected, command("deleteProfile", id)); profiles(expected) }
    fun connect(profile: Profile) = launch { expected -> connect(expected, profile) }
    private suspend fun connect(
        expected: Long,
        profile: Profile,
        onConnectSuccess: (() -> Unit)? = null,
        onConnectFailure: (suspend () -> Unit)? = null,
    ) {
        val previousId = state.active?.id
        if (previousId != null && previousId != profile.id) {
            runCatching { call(expected, command("disconnect", previousId)) }
                .onFailure { if (it is CancellationException) throw it }
            formReturnScreen = Screen.Connections
            state = clearWorkspaceState(state)
        }
        val workspace: Workspace = try {
            decode(expected, command("connect", profile.id))
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            onConnectFailure?.invoke()
            throw e
        }
        onConnectSuccess?.invoke()
        editor = TextFieldValue(if (profile.engine == "redis") "PING" else "SELECT 1")
        state = clearWorkspaceState(state).copy(
            screen = Screen.Query,
            active = workspace.profile,
            databases = workspace.databases,
            database = workspace.profile.defaultDatabase,
        )
        loadSchema(expected, profile.id)
    }
    private fun clearWorkspaceState(current: UiState): UiState = clearResults(current).copy(
        active = null,
        databases = emptyList(),
        database = "",
    )
    /** What belongs to one database: its tree, results, table and open sheets. */
    private fun clearResults(current: UiState): UiState = current.copy(
        tree = emptyList(),
        lastExecuted = null,
        queryGrid = GridData.Empty,
        queryTruncated = false,
        queryStatus = null,
        confirmSql = null,
        history = null,
        tableView = null,
        review = null,
        share = null,
    )
    private suspend fun loadSchema(expected: Long, id: String) {
        val tree: List<SchemaNode> = decode(expected, command("loadSchemaTree", id))
        state = state.copy(tree = tree)
    }
    fun refreshSchema() = launch { expected -> state.active?.let { loadSchema(expected, it.id) } }
    fun explorer() { state = state.copy(screen = Screen.Explorer) }
    fun selectDatabase(database: String) {
        if (state.tableView?.dirty == true) { state = state.copy(error = "Apply or discard the pending changes to ${state.tableView?.table} first."); return }
        launch { expected ->
            val p = state.active ?: return@launch
            call(expected, buildJsonObject { put("command", "connectDatabase"); put("profile_id", p.id); put("database", database) })
            state = clearResults(state).copy(screen = Screen.Query, database = database)
            loadSchema(expected, p.id)
        }
    }

    // Query tab

    fun updateEditor(value: TextFieldValue) { if (!state.busy) editor = value }
    /** Runs the statement under the cursor, or the selection, as desktop's Run does. */
    fun query() {
        val value = editor
        launch { expected ->
            val p = state.active ?: return@launch
            val target = call(expected, buildJsonObject {
                put("command", "executionTarget"); put("engine", p.engine); put("text", value.text)
                put("selection_from", value.selection.min); put("selection_to", value.selection.max)
            })
            if (target is JsonNull) return@launch
            val sql = bridge.json.decodeFromJsonElement(ExecutionTarget.serializer(), target).sql
            confirmOrRun(expected, p, sql)
        }
    }
    fun refreshQuery() { val sql = state.lastExecuted ?: return; launch { expected -> state.active?.let { confirmOrRun(expected, it, sql) } } }
    fun confirmRun() {
        val sql = state.confirmSql ?: return
        state = state.copy(confirmSql = null)
        launch { expected -> state.active?.let { execute(expected, it, sql) } }
    }
    fun cancelRun() { state = state.copy(confirmSql = null) }
    private suspend fun confirmOrRun(expected: Long, p: Profile, sql: String) {
        val confirm = call(expected, buildJsonObject { put("command", "requiresConfirmation"); put("engine", p.engine); put("text", sql) })
        if (confirm.jsonPrimitive.boolean) state = state.copy(confirmSql = sql) else execute(expected, p, sql)
    }
    private suspend fun execute(expected: Long, p: Profile, sql: String) {
        val result: QueryResult = decode(expected, buildJsonObject { put("command", "query"); putJsonObject("request") { put("profileId", p.id); put("sql", sql); put("maxRows", QUERY_ROW_LIMIT) } })
        val grid = withContext(Dispatchers.IO) { formatGrid(result.columns.map { it.name }, result.rows) }
        checkEpoch(expected)
        val status = when {
            result.truncated -> "Results truncated at ${formatCount(QUERY_ROW_LIMIT.toLong())} rows"
            result.columns.isEmpty() && result.affectedRows != null -> "${plural(result.affectedRows, "row")} affected · ${result.durationMs} ms"
            else -> "${plural(result.rows.size.toLong(), "row")} · ${result.durationMs} ms"
        }
        state = state.copy(lastExecuted = sql, queryGrid = grid, queryTruncated = result.truncated, queryStatus = status)
    }
    fun openHistory() = launch { expected ->
        val p = state.active ?: return@launch
        val entries: List<HistoryEntry> = decode(expected, buildJsonObject {
            put("command", "listQueryHistory"); put("profile_id", p.id); put("database", state.database); put("limit", 100)
        })
        state = state.copy(history = entries)
    }
    fun closeHistory() { state = state.copy(history = null) }
    fun useHistory(sql: String) { editor = TextFieldValue(sql, TextRange(sql.length)); state = state.copy(history = null) }

    // Table tab

    fun browse(schema: String, table: String) {
        val current = state.tableView
        // The open table keeps its page, filters and staged changes, like an existing desktop tab.
        if (current?.schema == schema && current.table == table && current.page != null) { state = state.copy(screen = Screen.Browse); return }
        if (current?.dirty == true) { state = state.copy(error = "Apply or discard the pending changes to ${current.table} first."); return }
        loadTable(TableView(schema, table))
    }
    private fun loadTable(view: TableView, message: String? = null, isError: Boolean = false) = launch { expected ->
        val p = state.active ?: return@launch
        load(expected, p, view, message, isError)
    }
    /** Loads `view`'s page. A failed reload keeps the page shown, like macOS `restoreLoaded`. */
    private suspend fun load(expected: Long, p: Profile, view: TableView, message: String?, isError: Boolean) {
        val shown = state.tableView?.takeIf { it.schema == view.schema && it.table == view.table && it.page != null }
        val page: TablePage = try {
            decode(expected, buildJsonObject { put("command", "loadTablePage"); put("request", view.request(p.id)) })
        } catch (e: CancellationException) { throw e } catch (e: Exception) {
            if (shown == null) throw e
            state = state.copy(tableView = shown.copy(filters = view.filters, message = e.message ?: "Rows couldn't load.", messageIsError = true))
            return
        }
        val grid = withContext(Dispatchers.IO) { formatGrid(page.columns, page.rows) }
        checkEpoch(expected)
        val filters = view.filters.ifEmpty { page.columns.take(1).map { FilterDraft(it) } }
        state = state.copy(screen = Screen.Browse, tableView = view.copy(page = page, grid = grid,
            pageIndex = page.offset / page.limit.coerceAtLeast(1), filters = filters, selected = emptySet(),
            pending = emptyMap(), added = emptyList(), message = message, messageIsError = isError))
    }
    /** Runs `action` on the table unless staged changes would be lost (macOS `reloadIfClean`). */
    private fun clean(action: (TableView) -> Unit) {
        val view = state.tableView ?: return
        if (view.dirty) state = state.copy(tableView = view.copy(message = PENDING_REFRESH, messageIsError = true)) else action(view)
    }
    fun refreshTable() = clean { loadTable(it) }
    fun pageTable(delta: Int) = clean { loadTable(it.copy(pageIndex = (it.pageIndex + delta).coerceAtLeast(0))) }
    fun sortTable(column: String) = clean { v ->
        val current = v.effectiveOrder
        loadTable(v.copy(order = SortOrder(column, current?.column == column && !current.descending), pageIndex = 0))
    }
    fun applyTableQuery(filters: List<FilterDraft>, order: SortOrder?, limit: Int) = clean { v ->
        loadTable(v.copy(filters = filters, applied = appliedFilters(filters), order = order,
            limit = limit.coerceIn(1, TABLE_PAGE_SIZE), pageIndex = 0))
    }
    fun clearFilters() = clean { v -> loadTable(v.copy(filters = emptyList(), applied = emptyList(), pageIndex = 0)) }
    private fun updateTable(transform: (TableView) -> TableView) {
        if (state.busy) return
        state.tableView?.let { state = state.copy(tableView = transform(it)) }
    }
    fun toggleSelected(row: Int) = updateTable { it.copy(selected = if (row in it.selected) it.selected - row else it.selected + row) }
    fun clearSelection() = updateTable { it.copy(selected = emptySet()) }
    fun deleteSelected() = updateTable { it.toggleDelete(it.selected) }
    fun discardRow(row: Int) = updateTable { it.discard(row) }
    fun addRow() = updateTable { it.addRow() }
    fun discardChanges() = updateTable { it.copy(pending = emptyMap(), added = emptyList(), message = null) }
    fun dismissTableMessage() = updateTable { it.copy(message = null) }
    fun tableMessage(text: String) = updateTable { it.copy(message = text, messageIsError = true) }
    /** Parses the editor text for the column's type, as macOS `stage` does, then stages it. */
    fun stageCell(row: Int, column: Int, text: String) = launch { expected ->
        val view = state.tableView ?: return@launch
        val page = view.page ?: return@launch
        val original = view.staged(row)?.original?.getOrNull(column) ?: page.rows.getOrNull(row)?.getOrNull(column) ?: JsonNull
        val parsed = call(expected, buildJsonObject {
            put("command", "parseCell"); put("text", text); put("column", tableColumn(page, column)); put("original", original)
        })
        // The rows may have been replaced while parsing.
        val now = state.tableView ?: return@launch
        if (now.page === page) state = state.copy(tableView = now.stage(row, column, parsed))
    }
    private fun tableColumn(page: TablePage, column: Int): JsonObject {
        val name = page.columns[column]
        return page.metadata.columns.firstOrNull { it.columnName == name } ?: buildJsonObject {
            put("name", name); put("dataType", "text"); put("nullable", true); put("defaultValue", JsonNull); put("ordinal", column + 1)
        }
    }
    /** Lists what will change, with each edit's changed characters marked (macOS `ChangePreview`). */
    fun openReview() = launch { expected ->
        val view = state.tableView ?: return@launch
        val page = view.page ?: return@launch
        val items = ArrayList<ReviewItem>()
        for (row in view.pending.keys.sorted()) {
            val pending = view.pending.getValue(row)
            val title = keyLabel(page, pending, row)
            if (pending.deleted) { items += ReviewItem(row, ReviewItem.Kind.Delete, title, emptyList()); continue }
            val cells = page.columns.indices.filter { pending.changes[it] != pending.original[it] }.map { column ->
                val diff: InlineDiff = decode(expected, buildJsonObject {
                    put("command", "inlineDiff"); put("before", displayText(pending.original[column])); put("after", displayText(pending.changes[column]))
                })
                ReviewCell(page.columns[column], diff)
            }
            items += ReviewItem(row, ReviewItem.Kind.Edit, title, cells)
        }
        view.added.forEachIndexed { index, pending ->
            val cells = page.columns.indices.filter { pending.changes[it] !is JsonNull }
                .map { ReviewCell(page.columns[it], InlineDiff(added = displayText(pending.changes[it]))) }
            items += ReviewItem(view.pageRows + index, ReviewItem.Kind.Insert, "New row", cells)
        }
        state = state.copy(review = items)
    }
    fun closeReview() { state = state.copy(review = null) }
    fun discardFromReview(row: Int) {
        updateTable { it.discard(row) }
        if (state.tableView?.dirty == true) openReview() else state = state.copy(review = null)
    }
    /** Applies staged changes in one batch; conflicting rows are reported and the page reloads (macOS `saveChanges`). */
    fun applyChanges() = launch { expected ->
        val p = state.active ?: return@launch
        val view = state.tableView?.takeIf { it.dirty } ?: return@launch
        state = state.copy(review = null)
        val result: MutationResult = try {
            decode(expected, buildJsonObject {
                put("command", "applyTableMutations")
                putJsonObject("batch") {
                    put("profileId", p.id); put("database", state.database); put("schema", view.schema); put("table", view.table)
                    put("mutations", view.mutations())
                }
            })
        } catch (e: CancellationException) { throw e } catch (e: Exception) {
            state = state.copy(tableView = view.copy(message = e.message ?: "The changes weren't saved.", messageIsError = true))
            return@launch
        }
        val conflicts = result.conflicts.size
        val message = if (conflicts > 0) "${plural(conflicts.toLong(), "row conflict")}; the table was refreshed."
            else "${plural(result.applied.toLong(), "change")} saved."
        load(expected, p, view.copy(pending = emptyMap(), added = emptyList()), message, conflicts > 0)
    }
    /** Writes every row matching the filters and sort to a private cache file, then offers the share sheet. */
    fun exportCsv() {
        val view = state.tableView ?: return
        if (view.dirty) { updateTable { it.copy(message = PENDING_EXPORT, messageIsError = true) }; return }
        launch { expected ->
            val p = state.active ?: return@launch
            val page = view.page ?: return@launch
            val directory = File(getApplication<Application>().cacheDir, "exports")
            // Only the newest export stays on the phone.
            withContext(Dispatchers.IO) { directory.deleteRecursively(); directory.mkdirs() }
            val safe = { value: String -> value.map { if (it.isLetterOrDigit() || it in "-_.") it else '_' }.joinToString("") }
            val file = File(directory, "${safe(view.schema)}.${safe(view.table)}.csv")
            val result = call(expected, buildJsonObject {
                put("command", "exportCsv"); put("request", view.request(p.id))
                put("columns", JsonArray(page.columns.map(::JsonPrimitive))); put("path", file.absolutePath)
            })
            val rows = result.jsonObject["rows"]?.jsonPrimitive?.longOrNull ?: 0
            state = state.copy(share = file, tableView = state.tableView?.copy(message = "Exported ${plural(rows, "row")}.", messageIsError = false))
        }
    }
    fun shareShown() { state = state.copy(share = null) }
    /** Copies the selected rows, staged values included, as CSV with a header. */
    fun copySelected() = launch { expected ->
        val view = state.tableView ?: return@launch
        val page = view.page ?: return@launch
        val rows = view.selected.filter { view.staged(it)?.deleted != true }.sorted()
        if (rows.isEmpty()) return@launch
        val text = call(expected, buildJsonObject {
            put("command", "csv"); put("columns", JsonArray(page.columns.map(::JsonPrimitive)))
            put("rows", JsonArray(rows.map { JsonArray(view.values(it)) }))
        }).jsonPrimitive.content
        val clip = ClipData.newPlainText("Anybase rows", text)
        // Keeps the rows out of the keyboard's clipboard preview.
        clip.description.extras = PersistableBundle().apply { putBoolean("android.content.extra.IS_SENSITIVE", true) }
        (getApplication<Application>().getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager).setPrimaryClip(clip)
        state = state.copy(tableView = state.tableView?.copy(selected = emptySet(), message = "Copied ${plural(rows.size.toLong(), "row")} as CSV.", messageIsError = false))
    }

    fun backToQuery() { state = state.copy(screen = Screen.Query) }
    fun showTable() { if (state.tableView != null) state = state.copy(screen = Screen.Browse) }
    fun disconnect() { background(); foreground() }
    fun background() {
        foreground = false
        started = false
        epoch++
        val token = ++closeToken
        editor = TextFieldValue("")
        draft = ProfileDraft()
        state = UiState(busy = true)
        formReturnScreen = Screen.Connections
        closing = true
        viewModelScope.launch {
            bridge.close()
            if (token != closeToken) return@launch
            closing = false; state = UiState()
            if (foreground) start()
        }
    }
    fun foreground() {
        bridge.invalidateCaBundleCache()
        foreground = true
        if (!closing) start()
    }
    override fun onCleared() { epoch++; CoroutineScope(Dispatchers.IO).launch { bridge.close() } }
    private fun command(name: String, id: String? = null) = buildJsonObject { put("command", name); id?.let { put("profile_id", it) } }
}

internal fun formatCount(count: Long): String = java.text.NumberFormat.getIntegerInstance().format(count)
internal fun plural(count: Long, noun: String) = "${formatCount(count)} $noun${if (count == 1L) "" else "s"}"

/** Grid text for the review step: NULL, raw strings, JSON for everything else, capped like macOS. */
internal fun displayText(value: JsonElement): String {
    val text = when { value is JsonNull -> "NULL"; value is JsonPrimitive && value.isString -> value.content; else -> value.toString() }
    return if (text.length > 2_000) text.take(2_000) else text
}

/** Names a saved row by its primary key, such as `id = 3`. */
internal fun keyLabel(page: TablePage, pending: PendingRow, row: Int): String {
    val keys = page.metadata.primaryKey
    if (keys.isEmpty() || pending.primaryKey.size != keys.size) return "Row ${row + 1}"
    return keys.zip(pending.primaryKey).joinToString(", ") { (name, value) -> "$name = ${displayText(value)}" }
}
