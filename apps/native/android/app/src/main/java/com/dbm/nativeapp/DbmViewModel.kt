package com.dbm.nativeapp

import android.app.Application
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import kotlinx.coroutines.*
import kotlinx.serialization.json.*

class DbmViewModel(application: Application, val demo: Boolean = false) : AndroidViewModel(application) {
    private val bridge = BridgeClient(application)
    var state by mutableStateOf(UiState()); private set
    var sql by mutableStateOf("SELECT 1"); private set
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
    /** Fills the form from a connection URL with the desktop's Rust parser, as desktop does. */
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
            val tls = if (imported.tlsMode == "required") "" else " Mobile always requires verified TLS."
            draft = d.copy(name = if (d.id == null && d.name.isBlank()) imported.suggestedName else d.name,
                engine = imported.engine, host = imported.host, port = imported.port.toString(), username = imported.username,
                database = imported.defaultDatabase, password = imported.password ?: "", url = "",
                urlFeedback = "Imported. Review the details, then save and connect.$tls", urlFailed = false)
        }
    }
    fun select(profile: Profile) {
        if (demo) connect(profile)
        else {
            formReturnScreen = state.screen
            draft = ProfileDraft(id = profile.id, name = profile.name,
                color = profile.color ?: "#4c9aff", engine = profile.engine, host = profile.host,
                port = profile.port.toString(), username = profile.username, database = profile.defaultDatabase)
            state = state.copy(screen = Screen.Form)
        }
    }
    fun cancelForm() { draft = ProfileDraft(); state = state.copy(screen = formReturnScreen, error = null, message = null) }
    fun editDraft(transform: (ProfileDraft) -> ProfileDraft) { if (!state.busy) draft = transform(draft) }
    private suspend fun input(includePassword: Boolean = true): JsonObject {
        val current = draft
        val port = validatePort(current.port)
        val roots = withContext(Dispatchers.IO) { bridge.writePlatformCaBundle() }
        return buildJsonObject {
            current.id?.let { put("id", it) }; put("name", current.name); put("color", current.color)
            put("engine", current.engine); put("host", current.host); put("port", port)
            put("username", current.username); put("defaultDatabase", current.database)
            put("password", if (includePassword) current.password else "")
            put("tlsMode", "required"); put("caCertPath", roots); put("readOnly", true)
        }
    }
    fun test() = launch { expected -> call(expected, buildJsonObject { put("command", "testProfile"); put("input", input()) }); state = state.copy(message = "Connection succeeded") }
    fun save(connectAfter: Boolean = false) = launch { expected ->
        val payload = input(includePassword = connectAfter)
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
        sql = if (profile.engine == "redis") "PING" else "SELECT 1"
        state = clearWorkspaceState(state).copy(
            screen = Screen.Query,
            active = workspace.profile,
            databases = workspace.databases,
            database = workspace.profile.defaultDatabase,
        )
        loadSchema(expected, profile.id)
    }
    private fun clearWorkspaceState(current: UiState): UiState = current.copy(
        active = null,
        databases = emptyList(),
        database = "",
        tree = emptyList(),
        lastExecuted = null,
        queryGrid = GridData.Empty,
        queryTruncated = false,
        queryStatus = null,
        tableGrid = GridData.Empty,
        table = null,
        offset = 0,
        hasMore = false,
    )
    private suspend fun loadSchema(expected: Long, id: String) {
        val tree: List<SchemaNode> = decode(expected, command("loadSchemaTree", id))
        state = state.copy(tree = tree)
    }
    fun refreshSchema() = launch { expected -> state.active?.let { loadSchema(expected, it.id) } }
    fun explorer() { state = state.copy(screen = Screen.Explorer) }
    fun selectDatabase(database: String) = launch { expected ->
        val p = state.active ?: return@launch
        call(expected, buildJsonObject { put("command", "connectDatabase"); put("profile_id", p.id); put("database", database) })
        state = state.copy(
            screen = Screen.Query,
            database = database,
            tree = emptyList(),
            lastExecuted = null,
            queryGrid = GridData.Empty,
            queryTruncated = false,
            queryStatus = null,
            tableGrid = GridData.Empty,
            table = null,
            offset = 0,
            hasMore = false,
        )
        loadSchema(expected, p.id)
    }
    fun updateSql(value: String) { if (!state.busy) sql = value }
    fun query() = query(sql)
    fun refreshQuery() { state.lastExecuted?.let { query(it) } }
    private fun query(sql: String) = launch { expected ->
        val p = state.active ?: return@launch
        if (sql.isBlank()) return@launch
        val result: QueryResult = decode(expected, buildJsonObject { put("command", "query"); putJsonObject("request") { put("profileId", p.id); put("sql", sql); put("maxRows", 1000) } })
        val grid = withContext(Dispatchers.IO) { formatGrid(result.columns.map { it.name }, result.rows) }
        checkEpoch(expected)
        state = state.copy(
            lastExecuted = sql,
            queryGrid = grid,
            queryTruncated = result.truncated,
            queryStatus = if (result.truncated) "Results truncated at 1,000 rows" else "${result.rows.size} rows · ${result.durationMs} ms",
        )
    }
    fun browse(schema: String, table: String, offset: Int = 0) = launch { expected ->
        val p = state.active ?: return@launch
        val page: TablePage = decode(expected, buildJsonObject { put("command", "loadTablePage"); putJsonObject("request") { put("profileId", p.id); put("schema", schema); put("table", table); put("offset", offset); put("limit", TABLE_PAGE_SIZE); putJsonArray("filters") {}; put("orderBy", JsonNull); put("includeTotal", false) } })
        val grid = withContext(Dispatchers.IO) { formatGrid(page.columns, page.rows) }
        checkEpoch(expected)
        state = state.copy(screen = Screen.Browse, table = schema to table, tableGrid = grid, offset = page.offset, hasMore = page.hasMore)
    }
    fun backToQuery() { state = state.copy(screen = Screen.Query) }
    fun showTable() { if (state.table != null) state = state.copy(screen = Screen.Browse) }
    fun disconnect() { background(); foreground() }
    fun background() {
        foreground = false
        started = false
        epoch++
        val token = ++closeToken
        sql = ""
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
