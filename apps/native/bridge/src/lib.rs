//! In-process C ABI for native hosts.
//!
//! A session pointer is owned by its caller until [`dbm_bridge_session_free`].
//! Calls on one session may come from different threads concurrently, but
//! freeing a session concurrently with a call is invalid. Response pointers are
//! UTF-8, NUL-terminated allocations owned by this library; each non-null
//! response must be passed exactly once to [`dbm_bridge_response_free`].

use std::borrow::Cow;
use std::collections::HashMap;
#[cfg(test)]
use std::ffi::CStr;
use std::ffi::{CString, c_char};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr;
use std::sync::{Arc, LazyLock, Mutex, RwLock};
use std::time::Duration;

use dbm_core::{
    cell_values::{editable_text, parse_cell_input},
    connection_url::parse_connection_url,
    demo::{self, DemoStore, profile_from_input},
    export::{export_csv, export_table},
    models::{
        CompletionCatalog, DatabaseEngine, MutationBatch, QueryRequest, SaveProfileInput,
        SchemaNode, TableColumn, TableMetadata, TablePageRequest, TlsMode, WorkspaceInfo,
    },
    session::DbSession,
    sql_complete::{CompletionItem, complete as complete_sql},
    sql_text::{
        ExecutionKind, TokenKind, Utf16Offsets, byte_to_utf16, completions, csv_document,
        describe_schema_refresh, execution_target, highlight, inline_diff, requires_confirmation,
        resolve_full_table_select, utf16_to_byte,
    },
    state::AppState,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

const MAX_REQUEST_BYTES: usize = 1_048_576;
/// Session-free helpers are pure functions over the request. Some carry a
/// whole schema tree or script (`SELECT *` resolution, highlighting), so they
/// accept far more.
const MAX_HELPER_REQUEST_BYTES: usize = 256 * 1_048_576;

#[derive(Serialize)]
struct OkEnvelope<T> {
    ok: bool,
    value: T,
}

#[derive(Serialize)]
struct ErrorEnvelope<'a> {
    ok: bool,
    error: &'a str,
}

#[derive(Serialize)]
struct ExportedRows {
    rows: u64,
}

#[derive(Serialize)]
struct Utf16ExecutionTarget {
    from: usize,
    to: usize,
    sql: String,
    kind: ExecutionKind,
}

#[derive(Serialize)]
struct ResolvedTable {
    schema: String,
    table: String,
}

#[derive(Serialize)]
struct Utf16Token {
    from: usize,
    to: usize,
    kind: TokenKind,
}

#[derive(Serialize)]
struct SchemaRefreshSummary {
    changed: bool,
    message: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CatalogSummary {
    tables: usize,
    columns: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Utf16CompletionResult {
    replace_from: usize,
    replace_to: usize,
    items: Vec<CompletionItem>,
}

/// Cached schema/column catalogs keyed by profile ID so keystroke completions
/// run entirely in Rust without serializing the catalog across the C ABI.
static COMPLETION_CATALOGS: LazyLock<RwLock<HashMap<Uuid, Arc<CompletionCatalog>>>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));

fn set_completion_catalog(profile_id: Uuid, catalog: CompletionCatalog) -> CatalogSummary {
    let summary = CatalogSummary {
        tables: catalog.tables.len(),
        columns: catalog.tables.iter().map(|t| t.columns.len()).sum(),
    };
    if let Ok(mut guard) = COMPLETION_CATALOGS.write() {
        guard.insert(profile_id, Arc::new(catalog));
    }
    summary
}

fn seed_completion_catalog_from_tree(profile_id: Uuid, tree: &[SchemaNode]) {
    if let Ok(mut guard) = COMPLETION_CATALOGS.write()
        && !guard.contains_key(&profile_id)
    {
        guard.insert(
            profile_id,
            Arc::new(CompletionCatalog::from_schema_tree(tree)),
        );
    }
}

fn merge_completion_table_metadata(profile_id: Uuid, metadata: &TableMetadata) {
    if let Ok(mut guard) = COMPLETION_CATALOGS.write()
        && let Some(existing) = guard.get_mut(&profile_id)
    {
        let mut updated = (**existing).clone();
        updated.merge_table_metadata(metadata);
        *existing = Arc::new(updated);
    }
}

fn clear_completion_catalog(profile_id: Uuid) {
    if let Ok(mut guard) = COMPLETION_CATALOGS.write() {
        guard.remove(&profile_id);
    }
}

fn get_completion_catalog(profile_id: Uuid) -> Option<Arc<CompletionCatalog>> {
    COMPLETION_CATALOGS
        .read()
        .ok()
        .and_then(|guard| guard.get(&profile_id).cloned())
}

fn ok_json<T: Serialize>(value: T) -> Result<Vec<u8>, String> {
    serde_json::to_vec(&OkEnvelope { ok: true, value }).map_err(message)
}

/// Rows written so far by each running export, keyed by destination path,
/// so a host can show progress through the session-free helper call while
/// the export holds its session.
static EXPORT_PROGRESS: LazyLock<Mutex<HashMap<String, u64>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn set_export_progress(path: &str, rows: Option<u64>) {
    if let Ok(mut progress) = EXPORT_PROGRESS.lock() {
        match rows {
            Some(rows) => {
                if let Some(slot) = progress.get_mut(path) {
                    *slot = rows;
                } else {
                    progress.insert(path.to_owned(), rows);
                }
            }
            None => {
                progress.remove(path);
            }
        }
    }
}

struct ExportProgressGuard<'a> {
    path: &'a str,
}

impl<'a> ExportProgressGuard<'a> {
    fn start(path: &'a str) -> Self {
        set_export_progress(path, Some(0));
        Self { path }
    }
}

impl Drop for ExportProgressGuard<'_> {
    fn drop(&mut self) {
        set_export_progress(self.path, None);
    }
}

/// Runs the shared exporter while recording progress for `path`.
async fn export_with_progress<F, Fut, E>(
    path: &str,
    columns: &[String],
    request: &TablePageRequest,
    mut load: F,
) -> Result<Vec<u8>, String>
where
    F: FnMut(TablePageRequest) -> Fut,
    Fut: std::future::Future<Output = Result<dbm_core::models::TablePage, E>>,
    E: std::fmt::Display,
{
    let _guard = ExportProgressGuard::start(path);
    // Each page request starts at the number of rows already written.
    let result = export_csv(std::path::Path::new(path), columns, request, |page| {
        set_export_progress(path, Some(u64::from(page.offset)));
        load(page)
    })
    .await;
    ok_json(ExportedRows { rows: result? })
}

#[derive(Deserialize)]
#[serde(tag = "command", rename_all = "camelCase", deny_unknown_fields)]
enum Request {
    ListProfiles {},
    SaveProfile {
        input: SaveProfileInput,
    },
    DeleteProfile {
        profile_id: Uuid,
    },
    /// Connects with the form's settings (or the saved password) and closes.
    TestProfile {
        input: SaveProfileInput,
    },
    ConnectionUrl {
        input: SaveProfileInput,
        include_password: bool,
    },
    Connect {
        profile_id: Uuid,
    },
    ConnectDatabase {
        profile_id: Uuid,
        database: String,
    },
    Disconnect {
        profile_id: Uuid,
    },
    ListDatabases {
        profile_id: Uuid,
    },
    LoadSchemaTree {
        profile_id: Uuid,
    },
    LoadCompletionCatalog {
        profile_id: Uuid,
    },
    LoadTablePage {
        request: TablePageRequest,
    },
    Query {
        request: QueryRequest,
    },
    ListQueryHistory {
        profile_id: Uuid,
        database: String,
        limit: Option<u32>,
    },
    ApplyTableMutations {
        batch: MutationBatch,
    },
    /// Streams every row matching `request`'s filters and order to `path`.
    ExportCsv {
        request: TablePageRequest,
        columns: Vec<String>,
        path: String,
    },
    /// Rows written so far by the export to `path`, or null when none runs.
    ExportProgress {
        path: String,
    },
    // Editor and grid helpers shared with the other hosts. They touch no
    // database. Offsets are UTF-16 code units, as `NSString` uses.
    ExecutionTarget {
        engine: DatabaseEngine,
        text: String,
        selection_from: usize,
        selection_to: usize,
    },
    RequiresConfirmation {
        engine: DatabaseEngine,
        text: String,
    },
    ResolveFullTableSelect {
        text: String,
        tree: Vec<SchemaNode>,
    },
    Highlight {
        engine: DatabaseEngine,
        text: String,
    },
    ParseCell {
        text: String,
        column: TableColumn,
        original: Value,
    },
    EditableText {
        value: Value,
    },
    Csv {
        columns: Vec<String>,
        rows: Vec<Vec<Value>>,
    },
    ParseConnectionUrl {
        url: String,
    },
    FormatConnectionUrl {
        input: SaveProfileInput,
        show_password: bool,
    },
    InlineDiff {
        before: String,
        after: String,
    },
    Completions {
        engine: DatabaseEngine,
        prefix: String,
    },
    CompleteSql {
        profile_id: Option<Uuid>,
        engine: DatabaseEngine,
        text: String,
        cursor: usize,
        #[serde(default)]
        explicit: bool,
    },
    DescribeSchemaRefresh {
        previous: Vec<SchemaNode>,
        next: Vec<SchemaNode>,
        kind: String,
    },
    // Self-updates from the latest release. They block on the
    // network, so hosts call them off the main thread.
    /// This build's channel number, or null for development builds.
    #[cfg(feature = "desktop-updater")]
    UpdateCurrent {},
    /// A newer signed build for this platform, or null.
    #[cfg(feature = "desktop-updater")]
    UpdateCheck {},
    /// Downloads and verifies `update` into `directory`; returns the file path.
    #[cfg(feature = "desktop-updater")]
    UpdateDownload {
        update: dbm_update::Available,
        directory: String,
    },
    /// Highlighted releases built after `after` up to this build, grouped by
    /// UTC day, newest first (What's new).
    #[cfg(feature = "desktop-updater")]
    WhatsNew {
        after: u64,
    },
}

#[derive(Deserialize)]
struct CommandTag<'a> {
    #[serde(borrow)]
    command: Cow<'a, str>,
}

/// Fast O(1) peek when `"command"` is the first key in the JSON object,
/// avoiding a full second scan over multi-megabyte request payloads.
/// Falls back to `serde_json` if `"command"` is escaped or appears later.
fn peek_first_command(bytes: &[u8]) -> Option<&str> {
    let skip_ws = |mut i: usize| {
        while i < bytes.len() && matches!(bytes[i], b' ' | b'\t' | b'\r' | b'\n') {
            i += 1;
        }
        i
    };
    let mut i = skip_ws(0);
    if bytes.get(i) != Some(&b'{') {
        return None;
    }
    i = skip_ws(i + 1);
    const KEY: &[u8] = b"\"command\"";
    if !bytes.get(i..)?.starts_with(KEY) {
        return None;
    }
    i = skip_ws(i + KEY.len());
    if bytes.get(i) != Some(&b':') {
        return None;
    }
    i = skip_ws(i + 1);
    if bytes.get(i) != Some(&b'"') {
        return None;
    }
    let start = i + 1;
    let mut end = start;
    while end < bytes.len() {
        let b = bytes[end];
        if b == b'"' {
            return std::str::from_utf8(&bytes[start..end]).ok();
        }
        if b == b'\\' || b < 0x20 {
            return None;
        }
        end += 1;
    }
    None
}

/// Deserializes a bridge request without buffering large payloads (`csv`,
/// `highlight`, `executionTarget`, `resolveFullTableSelect`,
/// `describeSchemaRefresh`, `applyTableMutations`, `query`) into an
/// intermediate `serde::Content` tree.
fn parse_request(bytes: &[u8]) -> Result<Request, serde_json::Error> {
    let command: Cow<'_, str> = match peek_first_command(bytes) {
        Some(cmd) => Cow::Borrowed(cmd),
        None => serde_json::from_slice::<CommandTag<'_>>(bytes)?.command,
    };
    match command.as_ref() {
        "highlight" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Wire {
                #[serde(rename = "command")]
                _command: serde::de::IgnoredAny,
                engine: DatabaseEngine,
                text: String,
            }
            let wire: Wire = serde_json::from_slice(bytes)?;
            Ok(Request::Highlight {
                engine: wire.engine,
                text: wire.text,
            })
        }
        "executionTarget" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Wire {
                #[serde(rename = "command")]
                _command: serde::de::IgnoredAny,
                engine: DatabaseEngine,
                text: String,
                selection_from: usize,
                selection_to: usize,
            }
            let wire: Wire = serde_json::from_slice(bytes)?;
            Ok(Request::ExecutionTarget {
                engine: wire.engine,
                text: wire.text,
                selection_from: wire.selection_from,
                selection_to: wire.selection_to,
            })
        }
        "csv" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Wire {
                #[serde(rename = "command")]
                _command: serde::de::IgnoredAny,
                columns: Vec<String>,
                rows: Vec<Vec<Value>>,
            }
            let wire: Wire = serde_json::from_slice(bytes)?;
            Ok(Request::Csv {
                columns: wire.columns,
                rows: wire.rows,
            })
        }
        "resolveFullTableSelect" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Wire {
                #[serde(rename = "command")]
                _command: serde::de::IgnoredAny,
                text: String,
                tree: Vec<SchemaNode>,
            }
            let wire: Wire = serde_json::from_slice(bytes)?;
            Ok(Request::ResolveFullTableSelect {
                text: wire.text,
                tree: wire.tree,
            })
        }
        "describeSchemaRefresh" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Wire {
                #[serde(rename = "command")]
                _command: serde::de::IgnoredAny,
                previous: Vec<SchemaNode>,
                next: Vec<SchemaNode>,
                kind: String,
            }
            let wire: Wire = serde_json::from_slice(bytes)?;
            Ok(Request::DescribeSchemaRefresh {
                previous: wire.previous,
                next: wire.next,
                kind: wire.kind,
            })
        }
        "applyTableMutations" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Wire {
                #[serde(rename = "command")]
                _command: serde::de::IgnoredAny,
                batch: MutationBatch,
            }
            let wire: Wire = serde_json::from_slice(bytes)?;
            Ok(Request::ApplyTableMutations { batch: wire.batch })
        }
        "query" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Wire {
                #[serde(rename = "command")]
                _command: serde::de::IgnoredAny,
                request: QueryRequest,
            }
            let wire: Wire = serde_json::from_slice(bytes)?;
            Ok(Request::Query {
                request: wire.request,
            })
        }
        "completeSql" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Wire {
                #[serde(rename = "command")]
                _command: serde::de::IgnoredAny,
                profile_id: Option<Uuid>,
                engine: DatabaseEngine,
                text: String,
                cursor: usize,
                #[serde(default)]
                explicit: bool,
            }
            let wire: Wire = serde_json::from_slice(bytes)?;
            Ok(Request::CompleteSql {
                profile_id: wire.profile_id,
                engine: wire.engine,
                text: wire.text,
                cursor: wire.cursor,
                explicit: wire.explicit,
            })
        }
        "requiresConfirmation" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Wire {
                #[serde(rename = "command")]
                _command: serde::de::IgnoredAny,
                engine: DatabaseEngine,
                text: String,
            }
            let wire: Wire = serde_json::from_slice(bytes)?;
            Ok(Request::RequiresConfirmation {
                engine: wire.engine,
                text: wire.text,
            })
        }
        "inlineDiff" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Wire {
                #[serde(rename = "command")]
                _command: serde::de::IgnoredAny,
                before: String,
                after: String,
            }
            let wire: Wire = serde_json::from_slice(bytes)?;
            Ok(Request::InlineDiff {
                before: wire.before,
                after: wire.after,
            })
        }
        "parseCell" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Wire {
                #[serde(rename = "command")]
                _command: serde::de::IgnoredAny,
                text: String,
                column: TableColumn,
                original: Value,
            }
            let wire: Wire = serde_json::from_slice(bytes)?;
            Ok(Request::ParseCell {
                text: wire.text,
                column: wire.column,
                original: wire.original,
            })
        }
        "editableText" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Wire {
                #[serde(rename = "command")]
                _command: serde::de::IgnoredAny,
                value: Value,
            }
            let wire: Wire = serde_json::from_slice(bytes)?;
            Ok(Request::EditableText { value: wire.value })
        }
        "exportCsv" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Wire {
                #[serde(rename = "command")]
                _command: serde::de::IgnoredAny,
                request: TablePageRequest,
                columns: Vec<String>,
                path: String,
            }
            let wire: Wire = serde_json::from_slice(bytes)?;
            Ok(Request::ExportCsv {
                request: wire.request,
                columns: wire.columns,
                path: wire.path,
            })
        }
        _ => serde_json::from_slice(bytes),
    }
}

enum Backend {
    Live(AppState),
    Mobile(AppState),
    Demo(Mutex<DemoStore>),
}

/// Opaque session type. Its contents are private to Rust.
/// `backend` is declared before `runtime` so open database clients drop while
/// the Tokio runtime is still alive.
pub struct DbmBridgeSession {
    backend: Backend,
    runtime: tokio::runtime::Runtime,
}

impl Drop for DbmBridgeSession {
    fn drop(&mut self) {
        if let Backend::Live(state) | Backend::Mobile(state) = &self.backend {
            let _ = self.runtime.block_on(tokio::time::timeout(
                Duration::from_secs(2),
                state.close_all(),
            ));
        }
    }
}

/// Keep mobile capabilities in the core boundary, not just hidden UI controls.
async fn dispatch_mobile(state: &AppState, request: Request) -> Result<Vec<u8>, String> {
    match &request {
        Request::SaveProfile { input } | Request::TestProfile { input } => {
            if !input.read_only || input.tls_mode != TlsMode::Required || input.ssh.is_some() {
                return Err("mobile connections require read-only mode and verified TLS; SSH is not supported".into());
            }
        }
        Request::Connect { profile_id } => {
            let profile = state.profile(*profile_id).map_err(message)?;
            if !profile.read_only || profile.tls_mode != TlsMode::Required {
                return Err("mobile connections require read-only mode and verified TLS".into());
            }
            let session = state.connect(profile.clone()).await.map_err(message)?;
            let databases = match session.list_databases().await {
                Ok(databases) => databases,
                Err(error) => {
                    state.disconnect(*profile_id).await;
                    return Err(message(error));
                }
            };
            return ok_json(WorkspaceInfo { profile, databases });
        }
        Request::ConnectDatabase { profile_id, .. } => {
            let profile = state.profile(*profile_id).map_err(message)?;
            if !profile.read_only || profile.tls_mode != TlsMode::Required {
                return Err("mobile connections require read-only mode and verified TLS".into());
            }
        }
        Request::Disconnect { profile_id } => {
            state.disconnect(*profile_id).await;
            state
                .credentials
                .delete_password(*profile_id)
                .map_err(message)?;
            return ok_json(Value::Null);
        }
        Request::ListProfiles {}
        | Request::DeleteProfile { .. }
        | Request::ListDatabases { .. }
        | Request::LoadSchemaTree { .. }
        | Request::LoadTablePage { .. }
        | Request::Query { .. }
        | Request::ListQueryHistory { .. }
        // Pure parsing for the form's URL import; it touches no database or storage.
        | Request::ParseConnectionUrl { .. } => {}
        _ => return Err("operation is unavailable in the read-only mobile app".into()),
    }
    dispatch(state, clamp_mobile_request(request)).await
}

/// Mobile query results are capped at 1,000 rows (docs/mobile.md).
const MOBILE_QUERY_ROWS: u32 = 1_000;
/// Mobile table and key pages show 25 rows.
const MOBILE_PAGE_ROWS: u32 = 25;

/// Applies the mobile row caps here, so a client cannot ask for more.
fn clamp_mobile_request(request: Request) -> Request {
    match request {
        Request::Query { mut request } => {
            request.max_rows = Some(
                request
                    .max_rows
                    .unwrap_or(MOBILE_QUERY_ROWS)
                    .clamp(1, MOBILE_QUERY_ROWS),
            );
            Request::Query { request }
        }
        Request::LoadTablePage { mut request } => {
            request.limit = request.limit.clamp(1, MOBILE_PAGE_ROWS);
            Request::LoadTablePage { request }
        }
        other => other,
    }
}

async fn dispatch(state: &AppState, request: Request) -> Result<Vec<u8>, String> {
    match request {
        Request::ConnectionUrl {
            input,
            include_password,
        } => ok_json(
            state
                .connection_url(&input, include_password)
                .map_err(message)?,
        ),
        Request::ListProfiles {} => ok_json(state.profile_summaries().map_err(message)?),
        Request::SaveProfile { input } => {
            let profile = state.save_profile(input).map_err(message)?;
            clear_completion_catalog(profile.id);
            state.disconnect(profile.id).await;
            ok_json(profile)
        }
        Request::TestProfile { input } => {
            let profile = profile_from_input(&input).map_err(message)?;
            let password = match input.password {
                Some(password) => Some(password),
                None => input
                    .id
                    .map(|id| state.credentials.get_password(id))
                    .transpose()
                    .map_err(message)?
                    .flatten(),
            };
            let session = DbSession::connect(profile, password)
                .await
                .map_err(message)?;
            session.close().await;
            ok_json(Value::Null)
        }
        Request::DeleteProfile { profile_id } => {
            clear_completion_catalog(profile_id);
            state.disconnect(profile_id).await;
            state
                .credentials
                .delete_password(profile_id)
                .map_err(message)?;
            state.store.delete_profile(profile_id).map_err(message)?;
            state.prune_lifecycle(profile_id);
            ok_json(Value::Null)
        }
        Request::Connect { profile_id } => {
            let profile = state.profile(profile_id).map_err(message)?;
            let session = state.connect(profile.clone()).await.map_err(message)?;
            let databases = match session.list_databases().await {
                Ok(databases) => databases,
                Err(error) => {
                    state.disconnect(profile_id).await;
                    return Err(message(error));
                }
            };
            ok_json(WorkspaceInfo { profile, databases })
        }
        Request::ConnectDatabase {
            profile_id,
            database,
        } => {
            clear_completion_catalog(profile_id);
            let session = state
                .connect_database(profile_id, &database)
                .await
                .map_err(message)?;
            let profile = session.profile().clone();
            let databases = session.list_databases().await.map_err(message)?;
            ok_json(WorkspaceInfo { profile, databases })
        }
        Request::Disconnect { profile_id } => {
            clear_completion_catalog(profile_id);
            state.disconnect(profile_id).await;
            ok_json(Value::Null)
        }
        Request::ListDatabases { profile_id } => ok_json(
            state
                .with_session_retry(profile_id, |session| async move {
                    session.list_databases().await
                })
                .await
                .map_err(message)?,
        ),
        Request::LoadSchemaTree { profile_id } => {
            let tree = state
                .with_session_retry(
                    profile_id,
                    |session| async move { session.schema_tree().await },
                )
                .await
                .map_err(message)?;
            seed_completion_catalog_from_tree(profile_id, &tree);
            ok_json(tree)
        }
        Request::LoadCompletionCatalog { profile_id } => {
            let catalog = state
                .with_session_retry(profile_id, |session| async move {
                    session.completion_catalog().await
                })
                .await
                .map_err(message)?;
            ok_json(set_completion_catalog(profile_id, catalog))
        }
        Request::LoadTablePage { request } => {
            let page = state
                .with_session_retry(request.profile_id, |session| {
                    let request = &request;
                    async move { session.table_page(request).await }
                })
                .await
                .map_err(message)?;
            merge_completion_table_metadata(request.profile_id, &page.metadata);
            ok_json(page)
        }
        Request::Query { mut request } => {
            request.max_rows = Some(request.max_rows.unwrap_or(10_000).clamp(1, 10_000));
            ok_json(state.run_query(request).await.map_err(message)?)
        }
        Request::ListQueryHistory {
            profile_id,
            database,
            limit,
        } => ok_json(
            state
                .store
                .list_history(profile_id, &database, limit.unwrap_or(100).clamp(1, 500))
                .map_err(message)?,
        ),
        Request::ApplyTableMutations { batch } => {
            ok_json(state.apply_mutations(&batch).await.map_err(message)?)
        }
        Request::ExportCsv {
            request,
            columns,
            path,
        } => {
            let _guard = ExportProgressGuard::start(&path);
            let progress = |rows: u64| set_export_progress(&path, Some(rows));
            let result = export_table(
                state,
                std::path::Path::new(&path),
                &columns,
                &request,
                &progress,
            )
            .await;
            ok_json(ExportedRows { rows: result? })
        }
        helper => helper_value(helper),
    }
}

/// Editor and grid helpers that touch no database, for live and demo sessions.
fn helper_value(request: Request) -> Result<Vec<u8>, String> {
    match request {
        Request::ExecutionTarget {
            engine,
            text,
            selection_from,
            selection_to,
        } => {
            let from = utf16_to_byte(&text, selection_from);
            let to = utf16_to_byte(&text, selection_to);
            let target =
                execution_target(engine, &text, from, to).map(|target| Utf16ExecutionTarget {
                    from: byte_to_utf16(&text, target.from),
                    to: byte_to_utf16(&text, target.to),
                    sql: target.sql,
                    kind: target.kind,
                });
            ok_json(target)
        }
        Request::RequiresConfirmation { engine, text } => {
            ok_json(requires_confirmation(engine, &text))
        }
        Request::ResolveFullTableSelect { text, tree } => {
            let resolved = resolve_full_table_select(&text, &tree)
                .map(|(schema, table)| ResolvedTable { schema, table });
            ok_json(resolved)
        }
        Request::Highlight { engine, text } => {
            // Tokens come back in order, so each offset is counted on from the
            // previous one. Counting each from the start of the text made a
            // long script quadratic on every keystroke.
            let mut utf16 = Utf16Offsets::new(&text);
            let tokens: Vec<Utf16Token> = highlight(engine, &text)
                .into_iter()
                .map(|token| Utf16Token {
                    from: utf16.at(token.from),
                    to: utf16.at(token.to),
                    kind: token.kind,
                })
                .collect();
            ok_json(tokens)
        }
        Request::ParseCell {
            text,
            column,
            original,
        } => ok_json(parse_cell_input(&text, &column, &original)),
        Request::EditableText { value } => ok_json(editable_text(&value)),
        Request::Csv { columns, rows } => ok_json(csv_document(&columns, &rows)),
        Request::ParseConnectionUrl { url } => ok_json(parse_connection_url(&url)?),
        Request::FormatConnectionUrl {
            input,
            show_password,
        } => ok_json(dbm_core::connection_url::display_connection_url(
            &input,
            show_password,
        )?),
        Request::ExportProgress { path } => ok_json(
            EXPORT_PROGRESS
                .lock()
                .ok()
                .and_then(|progress| progress.get(&path).copied()),
        ),
        Request::Completions { engine, prefix } => ok_json(completions(engine, &prefix)),
        Request::CompleteSql {
            profile_id,
            engine,
            text,
            cursor,
            explicit,
        } => {
            let byte_cursor = utf16_to_byte(&text, cursor);
            let catalog = profile_id.and_then(get_completion_catalog);
            let result = complete_sql(engine, &text, byte_cursor, catalog.as_deref(), explicit)
                .map(|result| Utf16CompletionResult {
                    replace_from: byte_to_utf16(&text, result.replace_from),
                    replace_to: byte_to_utf16(&text, result.replace_to),
                    items: result.items,
                });
            ok_json(result)
        }
        Request::InlineDiff { before, after } => ok_json(inline_diff(&before, &after)),
        #[cfg(feature = "desktop-updater")]
        Request::UpdateCurrent {} => ok_json(dbm_update::current_build()),
        #[cfg(feature = "desktop-updater")]
        Request::UpdateCheck {} => {
            let Some(current) = dbm_update::current_build() else {
                return ok_json(Value::Null);
            };
            ok_json(dbm_update::check(current)?)
        }
        #[cfg(feature = "desktop-updater")]
        Request::UpdateDownload { update, directory } => {
            let path = dbm_update::download(&update, std::path::Path::new(&directory))?;
            ok_json(path.to_string_lossy().into_owned())
        }
        #[cfg(feature = "desktop-updater")]
        Request::WhatsNew { after } => {
            let Some(current) = dbm_update::current_build() else {
                return ok_json([(); 0]);
            };
            ok_json(dbm_update::days(&dbm_update::history()?, after, current))
        }
        Request::DescribeSchemaRefresh {
            previous,
            next,
            kind,
        } => {
            let (changed, message) = describe_schema_refresh(&previous, &next, &kind);
            ok_json(SchemaRefreshSummary { changed, message })
        }
        _ => Err("unsupported native request".into()),
    }
}

/// Answers from the in-memory fixture. Exports and saves are refused.
fn dispatch_demo(store: &mut DemoStore, request: Request) -> Result<Vec<u8>, String> {
    match request {
        Request::ConnectionUrl {
            input,
            include_password,
        } => ok_json(dbm_core::connection_url::format_connection_url(
            &input,
            if include_password {
                input.password.as_deref()
            } else {
                None
            },
        )?),
        Request::ListProfiles {} => ok_json(store.profile_summaries()),
        Request::SaveProfile { input } => ok_json(store.save_profile(&input).map_err(message)?),
        Request::DeleteProfile { profile_id } => {
            clear_completion_catalog(profile_id);
            store.delete_profile(profile_id);
            ok_json(Value::Null)
        }
        Request::TestProfile { input } => {
            profile_from_input(&input).map_err(message)?;
            ok_json(Value::Null)
        }
        Request::Connect { profile_id } => {
            ok_json(store.workspace(profile_id, None).map_err(message)?)
        }
        Request::ConnectDatabase {
            profile_id,
            database,
        } => {
            clear_completion_catalog(profile_id);
            ok_json(
                store
                    .workspace(profile_id, Some(&database))
                    .map_err(message)?,
            )
        }
        Request::Disconnect { profile_id } => {
            clear_completion_catalog(profile_id);
            ok_json(Value::Null)
        }
        Request::ListDatabases { profile_id } => {
            ok_json(store.databases(profile_id).map_err(message)?)
        }
        Request::LoadSchemaTree { profile_id } => {
            let tree = store.schema_tree(profile_id);
            seed_completion_catalog_from_tree(profile_id, &tree);
            ok_json(tree)
        }
        Request::LoadCompletionCatalog { profile_id } => ok_json(set_completion_catalog(
            profile_id,
            store.completion_catalog(profile_id),
        )),
        Request::LoadTablePage { request } => {
            let page = demo::table_page(&request);
            merge_completion_table_metadata(request.profile_id, &page.metadata);
            ok_json(page)
        }
        Request::Query { request } => ok_json(store.run_query(&request)),
        Request::ListQueryHistory {
            profile_id, limit, ..
        } => ok_json(store.history(profile_id, limit.unwrap_or(100) as usize)),
        Request::ApplyTableMutations { .. } => Err(store.apply_mutations().unwrap_err()),
        Request::ExportCsv { .. } => unreachable!("demo exports run on the session runtime"),
        helper => helper_value(helper),
    }
}

fn message(error: impl std::fmt::Display) -> String {
    error.to_string()
}

fn response_bytes(mut bytes: Vec<u8>) -> *mut c_char {
    // JSON escapes embedded NULs, so appending one forms a valid C string
    // without allocating a second buffer.
    bytes.push(0);
    CString::from_vec_with_nul(bytes).map_or(ptr::null_mut(), CString::into_raw)
}

fn owned_string(value: impl Into<Vec<u8>>) -> *mut c_char {
    CString::new(value).map_or(ptr::null_mut(), CString::into_raw)
}

fn error_response(error: impl std::fmt::Display) -> *mut c_char {
    let text = error.to_string();
    serde_json::to_vec(&ErrorEnvelope {
        ok: false,
        error: &text,
    })
    .map_or(ptr::null_mut(), response_bytes)
}

/// Creates a session. On failure returns null and writes an owned error response
/// to `error_out` when it is non-null. Free that response with
/// `dbm_bridge_response_free`.
///
/// # Safety
///
/// When non-null, `error_out` must point to writable pointer storage.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dbm_bridge_session_create(
    error_out: *mut *mut c_char,
) -> *mut DbmBridgeSession {
    unsafe {
        create_session(error_out, || {
            AppState::new().map(Backend::Live).map_err(message)
        })
    }
}

/// Creates a TLS-required, read-only session with host-managed metadata storage
/// and session-only passwords. `path` is an absolute UTF-8 SQLite file path.
/// Its parent must exist; the host controls sandbox protection and backup policy.
///
/// # Safety
///
/// `path` must address `length` readable bytes. A non-null `error_out` must point
/// to writable pointer storage. Errors and sessions have the usual ABI ownership.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dbm_bridge_mobile_session_create(
    path: *const u8,
    length: usize,
    error_out: *mut *mut c_char,
) -> *mut DbmBridgeSession {
    unsafe {
        create_session(error_out, || {
            if path.is_null() || length == 0 || length > MAX_REQUEST_BYTES {
                return Err("invalid mobile storage path".into());
            }
            let bytes = std::slice::from_raw_parts(path, length);
            let path =
                std::str::from_utf8(bytes).map_err(|_| "mobile storage path must be UTF-8")?;
            let path = std::path::Path::new(path);
            if !path.is_absolute() {
                return Err("mobile storage path must be absolute".into());
            }
            AppState::mobile(path).map(Backend::Mobile).map_err(message)
        })
    }
}

unsafe fn create_session(
    error_out: *mut *mut c_char,
    create: impl FnOnce() -> Result<Backend, String>,
) -> *mut DbmBridgeSession {
    if !error_out.is_null() {
        // SAFETY: The ABI contract requires a writable pointer when non-null.
        unsafe { *error_out = ptr::null_mut() };
    }
    let result = catch_unwind(AssertUnwindSafe(|| {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .map_err(message)?;
        let backend = create()?;
        Ok::<_, String>(Box::new(DbmBridgeSession { runtime, backend }))
    }));
    match result {
        Ok(Ok(session)) => Box::into_raw(session),
        Ok(Err(error)) => {
            if !error_out.is_null() {
                unsafe { *error_out = owned_string(error) };
            }
            ptr::null_mut()
        }
        Err(_) => {
            if !error_out.is_null() {
                unsafe { *error_out = owned_string("native bridge initialization panicked") };
            }
            ptr::null_mut()
        }
    }
}

/// Creates a session backed by the in-memory demo fixture. It never reads
/// local profiles or credentials, touches the network, or writes to disk.
/// Free it with `dbm_bridge_session_free`. Returns null only if the runtime
/// cannot start.
#[unsafe(no_mangle)]
pub extern "C" fn dbm_bridge_demo_session_create() -> *mut DbmBridgeSession {
    catch_unwind(|| {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .ok()?;
        Some(Box::into_raw(Box::new(DbmBridgeSession {
            runtime,
            backend: Backend::Demo(Mutex::new(DemoStore::new())),
        })))
    })
    .ok()
    .flatten()
    .unwrap_or(ptr::null_mut())
}

/// Executes one JSON request. `request` need not be NUL terminated; `length`
/// is its exact byte count. The returned owned response is never auto-replayed.
///
/// # Safety
///
/// `session` must be null or a live pointer returned by create. `request` must
/// address `length` readable bytes. The session may not be freed during a call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dbm_bridge_session_call(
    session: *mut DbmBridgeSession,
    request: *const u8,
    length: usize,
) -> *mut c_char {
    catch_unwind(AssertUnwindSafe(|| {
        if session.is_null() {
            return error_response("native bridge session is null");
        }
        if request.is_null() {
            return error_response("native bridge request is null");
        }
        if length > MAX_REQUEST_BYTES {
            return error_response("native request exceeds 1 MiB limit");
        }
        // SAFETY: The caller guarantees `length` readable bytes for non-null `request`.
        let bytes = unsafe { std::slice::from_raw_parts(request, length) };
        let Ok(request) = parse_request(bytes) else {
            return error_response("invalid native request");
        };
        // SAFETY: Null was rejected and the caller keeps the session alive for this call.
        let session = unsafe { &*session };
        let result = match &session.backend {
            Backend::Live(state) => session.runtime.block_on(dispatch(state, request)),
            Backend::Mobile(state) => session.runtime.block_on(dispatch_mobile(state, request)),
            Backend::Demo(store) => match request {
                // Demo exports stream the fixture to the chosen file, as the
                // other hosts' demo mode does. No DemoStore state is touched.
                Request::ExportCsv {
                    request,
                    columns,
                    path,
                } => session.runtime.block_on(export_with_progress(
                    &path,
                    &columns,
                    &request,
                    |page| std::future::ready(Ok::<_, String>(demo::table_page(&page))),
                )),
                request => {
                    let Ok(mut store) = store.lock() else {
                        return error_response("native bridge session is unavailable");
                    };
                    dispatch_demo(&mut store, request)
                }
            },
        };
        match result {
            Ok(bytes) => response_bytes(bytes),
            Err(error) => error_response(error),
        }
    }))
    .unwrap_or_else(|_| error_response("native bridge call panicked"))
}

/// Runs one editor or grid helper request (`executionTarget`, `highlight`,
/// `requiresConfirmation`, `resolveFullTableSelect`, `parseCell`,
/// `editableText`, `csv`, `parseConnectionUrl`) without a session. These
/// touch no database or storage, so the UI thread may call this directly
/// while a session call is running. Free the response as usual.
///
/// # Safety
///
/// `request` must address `length` readable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dbm_bridge_helper_call(request: *const u8, length: usize) -> *mut c_char {
    catch_unwind(AssertUnwindSafe(|| {
        if request.is_null() {
            return error_response("native bridge request is null");
        }
        if length > MAX_HELPER_REQUEST_BYTES {
            return error_response("native helper request exceeds 256 MiB limit");
        }
        // SAFETY: The caller guarantees `length` readable bytes for non-null `request`.
        let bytes = unsafe { std::slice::from_raw_parts(request, length) };
        let Ok(request) = parse_request(bytes) else {
            return error_response("invalid native request");
        };
        match helper_value(request) {
            Ok(bytes) => response_bytes(bytes),
            Err(error) => error_response(error),
        }
    }))
    .unwrap_or_else(|_| error_response("native bridge call panicked"))
}

/// Frees a session. Null is accepted. No call may be active concurrently.
///
/// # Safety
///
/// `session` must be null or a live, not-previously-freed pointer from create.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dbm_bridge_session_free(session: *mut DbmBridgeSession) {
    if !session.is_null() {
        let _ = catch_unwind(AssertUnwindSafe(|| {
            // SAFETY: The pointer was returned by create and is freed exactly once.
            drop(unsafe { Box::from_raw(session) });
        }));
    }
}

/// Frees a response returned by this library. Null is accepted.
///
/// # Safety
///
/// `response` must be null or a not-previously-freed pointer returned by this library.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dbm_bridge_response_free(response: *mut c_char) {
    if !response.is_null() {
        // SAFETY: The pointer came from CString::into_raw and is freed exactly once.
        drop(unsafe { CString::from_raw(response) });
    }
}

#[cfg(test)]
fn response_json(pointer: *mut c_char) -> Value {
    assert!(!pointer.is_null());
    let value = unsafe { serde_json::from_slice(CStr::from_ptr(pointer).to_bytes()).unwrap() };
    unsafe { dbm_bridge_response_free(pointer) };
    value
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn mobile_profiles_persist_but_credentials_do_not_and_capabilities_fail_closed() {
        let directory = std::env::temp_dir().join(format!("dbm-mobile-{}-é", Uuid::new_v4()));
        std::fs::create_dir(&directory).unwrap();
        let path = directory.join("profiles.sqlite3");
        let bytes = path.to_str().unwrap().as_bytes();
        let mut error = ptr::null_mut();
        let session =
            unsafe { dbm_bridge_mobile_session_create(bytes.as_ptr(), bytes.len(), &mut error) };
        assert!(!session.is_null());
        assert!(error.is_null());
        let call = |request: Value| {
            let bytes = request.to_string().into_bytes();
            response_json(unsafe { dbm_bridge_session_call(session, bytes.as_ptr(), bytes.len()) })
        };
        let input = json!({"name":"Phone 🦀", "host":"db.invalid", "port":5432,
            "username":"reader", "defaultDatabase":"app", "readOnly":true,
            "tlsMode":"required", "password":"fixture-session-password"});
        for (field, value) in [("readOnly", json!(false)), ("tlsMode", json!("preferred"))] {
            let mut unsafe_input = input.clone();
            unsafe_input[field] = value;
            assert_eq!(
                call(json!({"command":"saveProfile", "input":unsafe_input}))["ok"],
                false
            );
            assert_eq!(
                call(json!({"command":"testProfile", "input":unsafe_input}))["ok"],
                false
            );
        }
        let saved = call(json!({"command":"saveProfile", "input":input}));
        assert_eq!(saved["ok"], true);
        let id: Uuid = serde_json::from_value(saved["value"]["id"].clone()).unwrap();
        {
            let Backend::Mobile(state) = &unsafe { &*session }.backend else {
                panic!("expected mobile backend")
            };
            assert_eq!(
                state.credentials.get_password(id).unwrap().as_deref(),
                Some("fixture-session-password")
            );
        }
        let summaries = call(json!({"command":"listProfiles"}));
        assert_eq!(summaries["value"][0]["profile"]["name"], "Phone 🦀");
        assert!(summaries["value"][0]["profile"].get("password").is_none());
        let imported = call(
            json!({"command":"parseConnectionUrl", "url":"mysql://reader:pw@db.example.com:3307/shop"}),
        );
        assert_eq!(imported["ok"], true);
        assert_eq!(imported["value"]["engine"], "mysql");
        assert_eq!(imported["value"]["port"], 3307);
        assert_eq!(imported["value"]["password"], "pw");
        assert_eq!(
            call(json!({"command":"parseConnectionUrl", "url":"ftp://x"}))["ok"],
            false
        );
        assert_eq!(
            call(
                json!({"command":"exportCsv", "path":directory.join("must-not-exist.csv"),
            "columns":["id"], "request":{"profileId":id,"schema":"public","table":"items",
            "offset":0,"limit":50,"filters":[],"orderBy":null,"includeTotal":false}})
            )["ok"],
            false
        );
        assert!(!directory.join("must-not-exist.csv").exists());
        assert_eq!(
            call(
                json!({"command":"applyTableMutations", "batch":{"profileId":id,
            "database":"app","schema":"public","table":"items","mutations":[]}})
            )["ok"],
            false
        );
        assert_eq!(
            call(json!({"command":"disconnect","profile_id":id}))["ok"],
            true
        );
        {
            let Backend::Mobile(state) = &unsafe { &*session }.backend else {
                panic!("expected mobile backend")
            };
            assert!(state.credentials.get_password(id).unwrap().is_none());
        }
        unsafe { dbm_bridge_session_free(session) };
        let reopened = AppState::mobile(&path).unwrap();
        assert_eq!(reopened.profile(id).unwrap().name, "Phone 🦀");
        assert!(reopened.credentials.get_password(id).unwrap().is_none());
        let disk = std::fs::read(&path).unwrap();
        assert!(
            !disk
                .windows(b"fixture-session-password".len())
                .any(|window| window == b"fixture-session-password")
        );
        drop(reopened);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn mobile_requests_are_clamped_to_the_documented_row_caps() {
        let id = Uuid::new_v4();
        let query = |max_rows: Value| {
            let request = serde_json::from_value(json!({"command": "query",
                "request": {"profileId": id, "sql": "SELECT 1", "maxRows": max_rows}}))
            .unwrap();
            match clamp_mobile_request(request) {
                Request::Query { request } => request.max_rows,
                _ => panic!("expected a query"),
            }
        };
        assert_eq!(query(json!(10_000)), Some(1_000));
        assert_eq!(query(Value::Null), Some(1_000));
        assert_eq!(query(json!(0)), Some(1));
        assert_eq!(query(json!(200)), Some(200));
        let page = |limit: u32| {
            let request = serde_json::from_value(json!({"command": "loadTablePage",
                "request": {"profileId": id, "schema": "public", "table": "items",
                    "offset": 50, "limit": limit, "filters": [], "orderBy": null}}))
            .unwrap();
            match clamp_mobile_request(request) {
                Request::LoadTablePage { request } => (request.offset, request.limit),
                _ => panic!("expected a table page"),
            }
        };
        assert_eq!(page(500), (50, 25));
        assert_eq!(page(25), (50, 25));
        assert_eq!(page(10), (50, 10));
        assert_eq!(page(0), (50, 1));
    }

    #[test]
    fn mobile_constructor_rejects_invalid_paths_without_desktop_fallback() {
        for path in [
            b"relative.sqlite3".as_slice(),
            b"\xff".as_slice(),
            b"".as_slice(),
        ] {
            let mut error = ptr::null_mut();
            let session =
                unsafe { dbm_bridge_mobile_session_create(path.as_ptr(), path.len(), &mut error) };
            assert!(session.is_null());
            assert!(!error.is_null());
            unsafe { dbm_bridge_response_free(error) };
        }
    }

    #[test]
    fn connection_url_helper_separates_masked_preview_from_full_copy() {
        for (show_password, expected) in [
            (
                false,
                "postgresql://me:*******@db.local:5432/app?sslmode=require",
            ),
            (
                true,
                "postgresql://me:p%40ss@db.local:5432/app?sslmode=require",
            ),
        ] {
            let request: Request = serde_json::from_value(json!({
                "command": "formatConnectionUrl", "show_password": show_password,
                "input": { "name": "Test", "host": "db.local", "port": 5432,
                    "username": "me", "defaultDatabase": "app", "password": "p@ss",
                    "tlsMode": "required" }
            }))
            .unwrap();
            let envelope: Value = serde_json::from_slice(&helper_value(request).unwrap()).unwrap();
            assert_eq!(envelope["ok"], true);
            assert_eq!(envelope["value"], Value::String(expected.into()));
        }
    }

    #[test]
    fn null_arguments_return_owned_errors_and_null_frees_are_safe() {
        let reply = unsafe { dbm_bridge_session_call(ptr::null_mut(), ptr::null(), 0) };
        assert_eq!(
            response_json(reply)["error"],
            "native bridge session is null"
        );
        unsafe {
            dbm_bridge_session_free(ptr::null_mut());
            dbm_bridge_response_free(ptr::null_mut());
        }
    }

    #[test]
    fn demo_completion_catalog_powers_complete_sql_with_utf16_offsets() {
        let mut store = DemoStore::new();
        let profile_id = store.profiles()[0].id;
        let load = dispatch_demo(&mut store, Request::LoadCompletionCatalog { profile_id })
            .expect("load completion catalog");
        let load_json: Value = serde_json::from_slice(&load).unwrap();
        assert_eq!(load_json["ok"], true);
        assert!(load_json["value"]["tables"].as_u64().unwrap() > 0);
        assert!(load_json["value"]["columns"].as_u64().unwrap() > 0);

        // Include a 4-byte emoji before the dot to verify UTF-16 offset conversion.
        let sql = "SELECT '😀', u. FROM users u";
        let cursor_utf16 = sql[..sql.find("u.").unwrap() + 2].encode_utf16().count();
        let bytes = serde_json::to_vec(&json!({
            "command": "completeSql",
            "profile_id": profile_id,
            "engine": "postgres",
            "text": sql,
            "cursor": cursor_utf16,
            "explicit": false
        }))
        .unwrap();
        let request = parse_request(&bytes).expect("parse completeSql");
        let reply: Value = serde_json::from_slice(&helper_value(request).unwrap()).unwrap();
        assert_eq!(reply["ok"], true);
        assert_eq!(reply["value"]["replaceFrom"], cursor_utf16);
        assert_eq!(reply["value"]["replaceTo"], cursor_utf16);
        let items = reply["value"]["items"].as_array().unwrap();
        assert!(
            items
                .iter()
                .any(|item| item["label"] == "email" && item["detail"] == "text")
        );

        clear_completion_catalog(profile_id);
    }
}
