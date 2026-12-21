use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::error::{AppError, AppResult};
use crate::export::RowSink;
use crate::models::{
    COUNTED_ROWS_LIMIT, CompletionCatalog, CompletionColumn, CompletionForeignKey, CompletionTable,
    ConnectionProfile, DatabaseEngine, DatabaseRef, EditableQueryResult, FilterCondition,
    FilterOperator, MutationBatch, MutationResult, OrderSpec, QueryColumn, QueryResponse,
    RowMutation, SchemaNode, TableColumn, TableMetadata, TablePage, TablePageRequest, TlsMode,
    build_editable_query_result, escape_like, is_editable_query_sql, is_mutating_sql, json_integer,
    json_unsigned, page_total,
};
use mysql_async::consts::ColumnType;
use mysql_async::prelude::Queryable;
use mysql_async::{
    Conn, Opts, OptsBuilder, Pool, PoolConstraints, PoolOpts, Row, SslOpts, Statement, TxOpts,
    Value,
};
use serde_json::Value as JsonValue;
use tokio::sync::Mutex;

const MAX_PAGE_SIZE: u32 = 1_000;
const DEFAULT_QUERY_ROWS: u32 = 10_000;
const SYSTEM_SCHEMAS: &[&str] = &["information_schema", "mysql", "performance_schema", "sys"];

pub struct MysqlSession {
    profile: ConnectionProfile,
    opts: Opts,
    pool: Pool,
    /// The SQL workbench keeps its own standalone connection (not returned to
    /// `pool`) so session state such as `USE`, user variables, and explicit
    /// transactions carries across statements without affecting pooled queries.
    workbench: Mutex<Option<Conn>>,
}

impl MysqlSession {
    pub async fn connect(profile: ConnectionProfile, password: Option<String>) -> AppResult<Self> {
        if profile.ssh.is_some() {
            return Err(AppError::Unsupported(
                "SSH tunneling is not supported for this connection".into(),
            ));
        }
        let (opts, pool) = connect_pool(&profile, password.as_deref()).await?;
        Ok(Self {
            profile,
            opts,
            pool,
            workbench: Mutex::new(None),
        })
    }

    pub fn profile(&self) -> &ConnectionProfile {
        &self.profile
    }

    pub(crate) async fn check_connection(&self) -> AppResult<()> {
        // Probe the retained workbench connection, not a different pooled one.
        let mut workbench = self.workbench.lock().await;
        if let Some(conn) = workbench.as_mut() {
            if let Err(error) = conn.ping().await {
                let error = AppError::from(error);
                if error.is_connection_lost() {
                    *workbench = None;
                }
                return Err(error);
            }
            Ok(())
        } else {
            // Opening a fresh standalone connection already proves reachability.
            *workbench = Some(Conn::new(self.opts.clone()).await.map_err(AppError::from)?);
            Ok(())
        }
    }

    /// Probes the connection pool used by table browsing and grid mutations
    /// without opening an unused standalone workbench connection.
    pub(crate) async fn check_pool(&self) -> AppResult<()> {
        let mut conn = self.conn().await?;
        conn.ping().await.map_err(AppError::from)
    }

    pub async fn close(&self) {
        if let Some(conn) = self.workbench.lock().await.take() {
            let _ = conn.disconnect().await;
        }
        let _ = self.pool.clone().disconnect().await;
    }

    async fn conn(&self) -> AppResult<Conn> {
        self.pool.get_conn().await.map_err(AppError::from)
    }

    pub async fn list_databases(&self) -> AppResult<Vec<DatabaseRef>> {
        let mut conn = self.conn().await?;
        let rows: Vec<Row> = conn
            .query("SELECT SCHEMA_NAME FROM information_schema.SCHEMATA ORDER BY SCHEMA_NAME")
            .await?;
        Ok(rows
            .into_iter()
            .filter_map(|row| string_cell(&row, 0))
            .map(|name| {
                let system = SYSTEM_SCHEMAS
                    .iter()
                    .any(|schema| schema.eq_ignore_ascii_case(&name));
                DatabaseRef {
                    name,
                    is_template: system,
                    is_connectable: true,
                }
            })
            .collect())
    }

    pub async fn schema_tree(&self) -> AppResult<Vec<SchemaNode>> {
        let mut conn = self.conn().await?;
        let database = if self.profile.default_database.is_empty() {
            current_database(&mut conn, &self.profile.default_database).await?
        } else {
            self.profile.default_database.clone()
        };
        let rows: Vec<Row> = conn
            .exec(
                "SELECT TABLE_NAME, TABLE_TYPE
                 FROM information_schema.TABLES
                 WHERE TABLE_SCHEMA = ?
                 ORDER BY TABLE_NAME",
                (&database,),
            )
            .await?;
        let children = rows
            .into_iter()
            .filter_map(|row| {
                let table = string_cell(&row, 0)?;
                let table_type = string_cell(&row, 1).unwrap_or_default();
                Some(SchemaNode {
                    name: table.clone(),
                    kind: if table_type.eq_ignore_ascii_case("VIEW")
                        || table_type.eq_ignore_ascii_case("SYSTEM VIEW")
                    {
                        "view".into()
                    } else {
                        "table".into()
                    },
                    schema: Some(database.clone()),
                    table: Some(table),
                    children: Vec::new(),
                })
            })
            .collect();
        Ok(vec![SchemaNode {
            name: database.clone(),
            kind: "schema".into(),
            schema: Some(database),
            table: None,
            children,
        }])
    }

    pub async fn completion_catalog(&self) -> AppResult<CompletionCatalog> {
        const MAX_COMPLETION_COLUMNS: u64 = 50_000;
        const MAX_COMPLETION_FKS: u64 = 10_000;
        let mut conn = self.conn().await?;
        let database = if self.profile.default_database.is_empty() {
            current_database(&mut conn, &self.profile.default_database).await?
        } else {
            self.profile.default_database.clone()
        };
        let table_rows: Vec<Row> = conn
            .exec(
                "SELECT TABLE_NAME, TABLE_TYPE
                 FROM information_schema.TABLES
                 WHERE TABLE_SCHEMA = ?
                 ORDER BY TABLE_NAME",
                (&database,),
            )
            .await?;
        let col_rows: Vec<Row> = conn
            .exec(
                "SELECT TABLE_NAME, COLUMN_NAME, COLUMN_TYPE
                 FROM information_schema.COLUMNS
                 WHERE TABLE_SCHEMA = ?
                 ORDER BY TABLE_NAME, ORDINAL_POSITION
                 LIMIT ?",
                (&database, MAX_COMPLETION_COLUMNS),
            )
            .await?;
        let fk_rows: Vec<Row> = conn
            .exec(
                "SELECT TABLE_SCHEMA, TABLE_NAME, CONSTRAINT_NAME, COLUMN_NAME,
                        REFERENCED_TABLE_SCHEMA, REFERENCED_TABLE_NAME, REFERENCED_COLUMN_NAME
                 FROM information_schema.KEY_COLUMN_USAGE
                 WHERE TABLE_SCHEMA = ?
                   AND REFERENCED_TABLE_NAME IS NOT NULL
                 ORDER BY TABLE_NAME, CONSTRAINT_NAME, ORDINAL_POSITION
                 LIMIT ?",
                (&database, MAX_COMPLETION_FKS),
            )
            .await
            .unwrap_or_default();

        let mut tables = Vec::with_capacity(table_rows.len());
        let mut table_index = HashMap::with_capacity(table_rows.len());
        for row in table_rows {
            let Some(name) = string_cell(&row, 0) else {
                continue;
            };
            let table_type = string_cell(&row, 1).unwrap_or_default();
            let idx = tables.len();
            table_index.insert(name.clone(), idx);
            tables.push(CompletionTable {
                schema: database.clone(),
                name,
                kind: if table_type.eq_ignore_ascii_case("VIEW")
                    || table_type.eq_ignore_ascii_case("SYSTEM VIEW")
                {
                    "view".into()
                } else {
                    "table".into()
                },
                columns: Vec::new(),
            });
        }
        for row in col_rows {
            let (Some(table), Some(name)) = (string_cell(&row, 0), string_cell(&row, 1)) else {
                continue;
            };
            let data_type = string_cell(&row, 2).unwrap_or_default();
            if let Some(&idx) = table_index.get(&table) {
                tables[idx]
                    .columns
                    .push(CompletionColumn { name, data_type });
            }
        }
        let mut foreign_keys: Vec<CompletionForeignKey> = Vec::new();
        let mut fk_index: HashMap<(String, String, String), usize> = HashMap::new();
        for row in fk_rows {
            let (
                Some(from_schema),
                Some(from_table),
                Some(constraint),
                Some(from_col),
                Some(to_schema),
                Some(to_table),
                Some(to_col),
            ) = (
                string_cell(&row, 0),
                string_cell(&row, 1),
                string_cell(&row, 2),
                string_cell(&row, 3),
                string_cell(&row, 4),
                string_cell(&row, 5),
                string_cell(&row, 6),
            )
            else {
                continue;
            };
            let key = (from_schema.clone(), from_table.clone(), constraint);
            if let Some(&idx) = fk_index.get(&key) {
                foreign_keys[idx].from_columns.push(from_col);
                foreign_keys[idx].to_columns.push(to_col);
            } else {
                let idx = foreign_keys.len();
                fk_index.insert(key, idx);
                foreign_keys.push(CompletionForeignKey {
                    from_schema,
                    from_table,
                    from_columns: vec![from_col],
                    to_schema,
                    to_table,
                    to_columns: vec![to_col],
                });
            }
        }
        Ok(CompletionCatalog {
            schemas: vec![database.clone()],
            default_schemas: vec![database],
            tables,
            foreign_keys,
        })
    }

    pub async fn table_metadata(&self, schema: &str, table: &str) -> AppResult<TableMetadata> {
        let mut conn = self.conn().await?;
        load_table_metadata(&mut conn, schema, table).await
    }

    pub async fn table_page(&self, request: &TablePageRequest) -> AppResult<TablePage> {
        self.table_page_counting(request, COUNTED_ROWS_LIMIT).await
    }

    /// [`Self::table_page`], counting rows exactly only up to `counted_limit`.
    async fn table_page_counting(
        &self,
        request: &TablePageRequest,
        counted_limit: u64,
    ) -> AppResult<TablePage> {
        // One pooled connection serves the metadata, the page, and the count.
        let mut conn = self.conn().await?;
        let (metadata, table_rows_estimate) =
            load_table_metadata_with_estimate(&mut conn, &request.schema, &request.table).await?;
        let limit = request.limit.clamp(1, MAX_PAGE_SIZE);
        let offset = request.offset;
        let selected_columns = metadata
            .columns
            .iter()
            .map(|column| quote_identifier(&column.name))
            .collect::<Vec<_>>();
        let table_name = qualified_name(&request.schema, &request.table)?;
        let (predicate, params) = build_predicate(&metadata, &request.filters)?;
        let order_by = build_order_by(&metadata, request.order_by.as_ref())?;
        let sql = format!(
            "SELECT {} FROM {table_name}{predicate}{order_by} LIMIT ? OFFSET ?",
            selected_columns.join(", "),
        );
        let mut page_params = Vec::with_capacity(params.len() + 2);
        page_params.extend(params.iter().cloned());
        page_params.push(Value::UInt(u64::from(limit + 1)));
        page_params.push(Value::UInt(u64::from(offset)));
        let include_total = request.include_total.unwrap_or(true);
        let (rows, counted) = if include_total && offset > 0 {
            let count_sql = format!(
                "SELECT COUNT(*) FROM \
                 (SELECT 1 FROM {table_name}{predicate} LIMIT {}) AS counted",
                counted_limit + 1
            );
            let page_fut = conn.exec::<Row, _, _>(sql, page_params);
            let count_fut = async {
                let mut count_conn = self.conn().await.ok()?;
                count_conn
                    .exec_first::<Value, _, _>(count_sql, params)
                    .await
                    .ok()
                    .flatten()
                    .and_then(value_as_u64)
            };
            let (rows, counted) = futures_util::future::join(page_fut, count_fut).await;
            (rows?, counted)
        } else {
            let rows: Vec<Row> = conn.exec(sql, page_params).await?;
            let has_more = rows.len() > usize::try_from(limit).unwrap_or(usize::MAX);
            let counted = if include_total {
                if offset == 0 && !has_more {
                    Some(rows.len() as u64)
                } else {
                    // Stop counting just past the limit instead of reading every row.
                    let count_sql = format!(
                        "SELECT COUNT(*) FROM \
                         (SELECT 1 FROM {table_name}{predicate} LIMIT {}) AS counted",
                        counted_limit + 1
                    );
                    conn.exec_first::<Value, _, _>(count_sql, params)
                        .await
                        .ok()
                        .flatten()
                        .and_then(value_as_u64)
                }
            } else {
                None
            };
            (rows, counted)
        };
        let has_more = rows.len() > usize::try_from(limit).unwrap_or(usize::MAX);
        let rows = rows
            .into_iter()
            .take(usize::try_from(limit).unwrap_or_default())
            .map(json_row)
            .collect::<Vec<_>>();
        // Past the limit, an unfiltered table shows the engine's row estimate
        // already fetched alongside metadata.
        let estimate = if counted.is_some_and(|counted| counted > counted_limit)
            && request.filters.is_empty()
        {
            table_rows_estimate
        } else {
            None
        };
        let (total_rows, total_is_estimate) = page_total(counted, estimate, counted_limit);
        let columns = metadata
            .columns
            .iter()
            .map(|column| column.name.clone())
            .collect();
        Ok(TablePage {
            metadata,
            columns,
            rows,
            total_rows,
            total_is_estimate,
            offset,
            limit,
            has_more,
        })
    }

    /// Streams every row matching `request`'s filters and order (its offset
    /// and limit are ignored) to `sink`, from one statement. Unlike paging,
    /// this needs no stable order, so tables without a primary key export
    /// each row exactly once.
    pub async fn export_rows(
        &self,
        request: &TablePageRequest,
        sink: &mut RowSink<'_>,
    ) -> AppResult<u64> {
        let mut conn = self.conn().await?;
        let metadata = load_table_metadata(&mut conn, &request.schema, &request.table).await?;
        let selected_columns = metadata
            .columns
            .iter()
            .map(|column| quote_identifier(&column.name))
            .collect::<Vec<_>>();
        let table_name = qualified_name(&request.schema, &request.table)?;
        let (predicate, params) = build_predicate(&metadata, &request.filters)?;
        let order_by = build_order_by(&metadata, request.order_by.as_ref())?;
        let sql = format!(
            "SELECT {} FROM {table_name}{predicate}{order_by}",
            selected_columns.join(", ")
        );
        let mut rows = conn.exec_iter(sql, params).await?;
        let mut written = 0;
        let mut buffer = Vec::with_capacity(metadata.columns.len());
        while let Some(row) = rows.next().await? {
            json_row_into(row, &mut buffer);
            sink(&buffer)?;
            written += 1;
        }
        Ok(written)
    }

    pub async fn run_query(&self, sql: &str, max_rows: Option<u32>) -> AppResult<QueryResponse> {
        let sql = sql.trim();
        if sql.is_empty() {
            return Err(AppError::InvalidInput("query is empty".into()));
        }
        if self.profile.read_only && is_mutating_statement(sql) {
            return Err(AppError::Unsupported("profile is read-only".into()));
        }
        let started = Instant::now();
        let max_rows = usize::try_from(
            max_rows
                .unwrap_or(DEFAULT_QUERY_ROWS)
                .clamp(1, DEFAULT_QUERY_ROWS),
        )
        .unwrap_or(usize::MAX);
        let mut workbench = self.workbench.lock().await;
        if workbench.is_none() {
            *workbench = Some(Conn::new(self.opts.clone()).await.map_err(AppError::from)?);
        }
        let conn = workbench
            .as_mut()
            .expect("workbench connection was just opened");
        let outcome = run_statements(conn, sql, max_rows).await;
        if outcome
            .as_ref()
            .is_err_and(|error| error.is_connection_lost())
        {
            // Open a fresh workbench connection next time instead of reusing a dead one.
            *workbench = None;
        }
        let duration_ms = started.elapsed().as_millis();
        match outcome? {
            StatementOutcome::Rows(column_meta, rows) => {
                let columns = column_meta
                    .iter()
                    .map(|column| QueryColumn {
                        name: column.name_str().into_owned(),
                        data_type: mysql_type_name(column.column_type()),
                    })
                    .collect::<Vec<_>>();
                let truncated = rows.len() > max_rows;
                let rows = rows
                    .into_iter()
                    .take(max_rows)
                    .map(json_row)
                    .collect::<Vec<_>>();
                drop(workbench);
                let editable = if !self.profile.read_only
                    && is_editable_query_sql(DatabaseEngine::Mysql, sql)
                {
                    self.resolve_editable_query(&column_meta, &rows).await
                } else {
                    None
                };
                Ok(QueryResponse {
                    columns,
                    row_count: rows.len(),
                    rows,
                    affected_rows: None,
                    duration_ms,
                    truncated,
                    notices: Vec::new(),
                    editable,
                })
            }
            StatementOutcome::Affected(affected_rows) => Ok(QueryResponse {
                columns: Vec::new(),
                rows: Vec::new(),
                row_count: 0,
                affected_rows: Some(affected_rows),
                duration_ms,
                truncated: false,
                notices: Vec::new(),
                editable: None,
            }),
        }
    }

    async fn resolve_editable_query(
        &self,
        column_meta: &[mysql_async::Column],
        rows: &[Vec<JsonValue>],
    ) -> Option<EditableQueryResult> {
        let mut target: Option<(String, String)> = None;
        for col in column_meta {
            let schema = col.schema_str();
            let table = col.org_table_str();
            if schema.is_empty() || table.is_empty() {
                continue;
            }
            match &target {
                None => target = Some((schema.into_owned(), table.into_owned())),
                Some((s, t)) if s == schema.as_ref() && t == table.as_ref() => {}
                Some(_) => return None,
            }
        }
        let (schema, table) = target?;
        let metadata = self.table_metadata(&schema, &table).await.ok()?;
        let mapping = column_meta
            .iter()
            .map(|col| {
                let org_name = col.org_name_str();
                if col.schema_str().as_ref() != schema
                    || col.org_table_str().as_ref() != table
                    || org_name.is_empty()
                {
                    return None;
                }
                metadata
                    .columns
                    .iter()
                    .position(|c| c.name.eq_ignore_ascii_case(org_name.as_ref()))
            })
            .collect();
        build_editable_query_result(metadata, mapping, rows)
    }

    pub async fn apply_mutations(&self, batch: &MutationBatch) -> AppResult<MutationResult> {
        if self.profile.read_only {
            return Err(AppError::Unsupported("profile is read-only".into()));
        }
        let mut conn = self.conn().await?;
        let metadata = load_table_metadata(&mut conn, &batch.schema, &batch.table).await?;
        if metadata.primary_key.is_empty() {
            return Err(AppError::Unsupported(
                "only tables with a primary key can be edited".into(),
            ));
        }
        let table_name = qualified_name(&batch.schema, &batch.table)?;
        // Validate all predicates before opening a transaction so an invalid
        // later key never executes earlier writes.
        let predicates = batch
            .mutations
            .iter()
            .map(|mutation| {
                if mutation.inserted {
                    Ok((String::new(), Vec::new()))
                } else {
                    mutation_predicate(&metadata, mutation)
                }
            })
            .collect::<AppResult<Vec<_>>>()?;
        let mut tx = conn.start_transaction(TxOpts::default()).await?;
        let mut prepared: HashMap<String, Statement> = HashMap::new();
        let mut applied = 0;
        let mut conflicts = Vec::new();
        for (mutation, (predicate, predicate_params)) in batch.mutations.iter().zip(predicates) {
            let (statement, params) = if mutation.inserted {
                let mut names = Vec::new();
                let mut params = Vec::new();
                for (column, value) in metadata.columns.iter().zip(&mutation.changes) {
                    if !value.is_null() {
                        names.push(quote_identifier(&column.name));
                        params.push(mysql_param(value, &column.data_type));
                    }
                }
                (
                    format!(
                        "INSERT INTO {table_name} ({}) VALUES ({})",
                        names.join(", "),
                        vec!["?"; names.len()].join(", ")
                    ),
                    params,
                )
            } else if mutation.deleted {
                (
                    format!("DELETE FROM {table_name} WHERE {predicate}"),
                    predicate_params,
                )
            } else {
                let mut assignments = Vec::new();
                let mut params = Vec::new();
                for (index, column) in metadata.columns.iter().enumerate() {
                    if metadata.primary_key.iter().any(|key| key == &column.name)
                        || mutation.original.get(index) == mutation.changes.get(index)
                    {
                        continue;
                    }
                    if let Some(value) = mutation.changes.get(index) {
                        assignments.push(format!("{} = ?", quote_identifier(&column.name)));
                        params.push(mysql_param(value, &column.data_type));
                    }
                }
                if assignments.is_empty() {
                    continue;
                }
                params.extend(predicate_params);
                (
                    format!(
                        "UPDATE {table_name} SET {} WHERE {predicate}",
                        assignments.join(", ")
                    ),
                    params,
                )
            };
            let stmt = if let Some(stmt) = prepared.get(&statement) {
                stmt.clone()
            } else {
                match tx.prep(&statement).await {
                    Ok(stmt) => {
                        prepared.insert(statement, stmt.clone());
                        stmt
                    }
                    Err(error) => {
                        let _ = tx.rollback().await;
                        return Err(error.into());
                    }
                }
            };
            if let Err(error) = tx.exec_drop(&stmt, params).await {
                let _ = tx.rollback().await;
                return Err(error.into());
            }
            if tx.affected_rows() == 0 {
                conflicts.push(mutation.primary_key.clone());
            } else {
                applied += 1;
            }
        }
        tx.commit().await?;
        Ok(MutationResult { applied, conflicts })
    }
}

enum StatementOutcome {
    Rows(Vec<mysql_async::Column>, Vec<Row>),
    Affected(u64),
}

/// Runs one or more statements and reports the last result set, matching what a
/// SQL console shows after a script finishes.
async fn run_statements(
    conn: &mut Conn,
    sql: &str,
    max_rows: usize,
) -> AppResult<StatementOutcome> {
    let single_statement = crate::sql_text::is_single_statement(DatabaseEngine::Mysql, sql);
    let mut result = conn.query_iter(sql).await?;
    loop {
        let columns = result
            .columns()
            .filter(|columns| !columns.is_empty())
            .map(|columns| columns.to_vec());
        let affected_rows = result.affected_rows();
        let mut rows = Vec::new();
        // Keep one extra row to detect truncation. For a single statement we
        // can skip decoding discarded rows past the cap via drop_result(); for
        // scripts we drain every set so later statements and errors still run.
        while let Some(row) = result.next().await? {
            if rows.len() <= max_rows {
                rows.push(row);
                if single_statement && rows.len() > max_rows {
                    result.drop_result().await?;
                    return Ok(match columns {
                        Some(columns) => StatementOutcome::Rows(columns, rows),
                        None => StatementOutcome::Affected(affected_rows),
                    });
                }
            }
        }
        // `next` already advanced to the next set. A pending final UPDATE has
        // Some(empty) columns even though is_empty() reports true (no rows).
        if result.columns().is_none() {
            // Missing columns can also mean a deferred server error. Consume it
            // now rather than returning success and failing the next query.
            result.drop_result().await?;
            return Ok(match columns {
                Some(columns) => StatementOutcome::Rows(columns, rows),
                None => StatementOutcome::Affected(affected_rows),
            });
        }
    }
}

async fn connect_pool(
    profile: &ConnectionProfile,
    password: Option<&str>,
) -> AppResult<(Opts, Pool)> {
    if matches!(profile.tls_mode, TlsMode::Disabled) {
        let opts = base_opts(profile, password, None);
        let pool = Pool::new(opts.clone());
        if let Err(error) = probe_pool(&pool).await {
            let _ = pool.disconnect().await;
            return Err(error.into());
        }
        return Ok((opts, pool));
    }
    let ssl_opts = Some(ssl_opts(profile)?);
    let opts = base_opts(profile, password, ssl_opts);
    let pool = Pool::new(opts.clone());
    match probe_pool(&pool).await {
        Ok(()) => Ok((opts, pool)),
        Err(tls_error)
            if matches!(profile.tls_mode, TlsMode::Preferred)
                && plaintext_fallback_may_help(&tls_error) =>
        {
            let _ = pool.disconnect().await;
            let fallback_opts = base_opts(profile, password, None);
            let fallback = Pool::new(fallback_opts.clone());
            match probe_pool(&fallback).await {
                Ok(()) => Ok((fallback_opts, fallback)),
                Err(plain_error) => {
                    let _ = fallback.disconnect().await;
                    // A server answer (bad password, unknown database)
                    // explains the failure on its own.
                    Err(if matches!(plain_error, mysql_async::Error::Server(_)) {
                        plain_error.into()
                    } else {
                        AppError::Database(format!(
                            "{}; plaintext fallback also failed: {}",
                            database_message(tls_error),
                            database_message(plain_error)
                        ))
                    })
                }
            }
        }
        Err(error) => {
            let _ = pool.disconnect().await;
            Err(error.into())
        }
    }
}

async fn probe_pool(pool: &Pool) -> Result<(), mysql_async::Error> {
    let _conn = pool.get_conn().await?;
    Ok(())
}

fn database_message(error: mysql_async::Error) -> String {
    match AppError::from(error) {
        AppError::Database(message) => message,
        other => other.to_string(),
    }
}

/// Whether a failed TLS attempt for a Preferred profile is worth retrying
/// without TLS. Server answers such as authentication failures would only fail
/// again, and an unreachable or refusing host would double the wait. TLS
/// failures, a server without TLS support, and servers that drop the
/// connection during TLS negotiation may still accept plaintext.
fn plaintext_fallback_may_help(error: &mysql_async::Error) -> bool {
    match error {
        mysql_async::Error::Io(mysql_async::IoError::Tls(_)) => true,
        mysql_async::Error::Io(mysql_async::IoError::Io(error)) => {
            error
                .get_ref()
                .is_some_and(|inner| inner.downcast_ref::<rustls::Error>().is_some())
                || matches!(
                    error.kind(),
                    std::io::ErrorKind::UnexpectedEof
                        | std::io::ErrorKind::ConnectionReset
                        | std::io::ErrorKind::ConnectionAborted
                        | std::io::ErrorKind::BrokenPipe
                )
        }
        mysql_async::Error::Driver(
            mysql_async::DriverError::NoClientSslFlagFromServer
            | mysql_async::DriverError::ConnectionClosed,
        ) => true,
        _ => false,
    }
}

fn base_opts(
    profile: &ConnectionProfile,
    password: Option<&str>,
    ssl_opts: Option<SslOpts>,
) -> Opts {
    let constraints = PoolConstraints::new(1, 4).unwrap_or_default();
    // Pooled connections only run stateless metadata, SELECT, and committed
    // mutation transactions (workbench uses its own standalone Conn), so
    // keeping reset_connection=false avoids COM_RESET_CONNECTION RTTs and
    // preserves server-side prepared statements.
    let setup = if profile.read_only {
        vec!["SET SESSION TRANSACTION READ ONLY"]
    } else {
        Vec::new()
    };
    OptsBuilder::default()
        .ip_or_hostname(profile.host.clone())
        .tcp_port(profile.port)
        .user(Some(profile.username.clone()))
        .pass(password.map(ToOwned::to_owned))
        .db_name(Some(profile.default_database.clone()))
        .prefer_socket(false)
        // Report rows matched, not rows changed: saving an edit that leaves
        // the stored value as it was (1.50 to 1.5) is not a conflict.
        .client_found_rows(true)
        .tcp_keepalive(Some(Duration::from_secs(60)))
        .setup(setup)
        .pool_opts(
            PoolOpts::default()
                .with_constraints(constraints)
                .with_reset_connection(false),
        )
        .ssl_opts(ssl_opts)
        .into()
}

fn ssl_opts(profile: &ConnectionProfile) -> AppResult<SslOpts> {
    crate::tls::ensure_crypto_provider();
    let mut opts = SslOpts::default();
    if let Some(path) = profile.ca_cert_path.as_deref() {
        opts = opts.with_root_certs(vec![std::path::PathBuf::from(path).into()]);
    } else if matches!(profile.tls_mode, TlsMode::Preferred) {
        opts = opts
            .with_danger_accept_invalid_certs(true)
            .with_danger_skip_domain_validation(true);
    }
    Ok(opts)
}

/// Columns and primary key in one query. Primary key positions come from a
/// join on the PRIMARY index, so a unique NOT NULL index is not mistaken for
/// it (as `COLUMN_KEY = 'PRI'` would be).
async fn load_table_metadata(
    conn: &mut Conn,
    schema: &str,
    table: &str,
) -> AppResult<TableMetadata> {
    load_table_metadata_with_estimate(conn, schema, table)
        .await
        .map(|(metadata, _)| metadata)
}

async fn load_table_metadata_with_estimate(
    conn: &mut Conn,
    schema: &str,
    table: &str,
) -> AppResult<(TableMetadata, Option<u64>)> {
    let rows: Vec<Row> = conn
        .exec(
            "SELECT c.ORDINAL_POSITION, c.COLUMN_NAME, c.COLUMN_TYPE, c.IS_NULLABLE,
                    c.COLUMN_DEFAULT, s.SEQ_IN_INDEX, t.TABLE_ROWS
             FROM information_schema.COLUMNS c
             LEFT JOIN information_schema.STATISTICS s
               ON s.TABLE_SCHEMA = ? AND s.TABLE_NAME = ? AND s.INDEX_NAME = 'PRIMARY'
              AND s.COLUMN_NAME = c.COLUMN_NAME
             LEFT JOIN information_schema.TABLES t
               ON t.TABLE_SCHEMA = c.TABLE_SCHEMA AND t.TABLE_NAME = c.TABLE_NAME
             WHERE c.TABLE_SCHEMA = ? AND c.TABLE_NAME = ?
             ORDER BY c.ORDINAL_POSITION",
            (schema, table, schema, table),
        )
        .await?;
    if rows.is_empty() {
        return Err(AppError::InvalidInput(format!(
            "table {schema}.{table} was not found"
        )));
    }
    let table_rows = rows[0].as_ref(6).cloned().and_then(value_as_u64);
    let mut primary_key = Vec::new();
    let columns = rows
        .into_iter()
        .map(|row| {
            let column = TableColumn {
                ordinal: i32_cell(&row, 0).unwrap_or(0),
                name: string_cell(&row, 1).unwrap_or_default(),
                data_type: string_cell(&row, 2).unwrap_or_else(|| "text".into()),
                nullable: string_cell(&row, 3)
                    .is_some_and(|value| value.eq_ignore_ascii_case("YES")),
                default_value: string_cell(&row, 4),
            };
            if let Some(position) = i32_cell(&row, 5) {
                primary_key.push((position, column.name.clone()));
            }
            column
        })
        .collect::<Vec<_>>();
    primary_key.sort();
    Ok((
        TableMetadata {
            schema: schema.to_owned(),
            table: table.to_owned(),
            columns,
            primary_key: primary_key.into_iter().map(|(_, name)| name).collect(),
            has_xmin: false,
        },
        table_rows,
    ))
}

async fn current_database(conn: &mut Conn, fallback: &str) -> AppResult<String> {
    let value: Option<Value> = conn.query_first("SELECT DATABASE()").await?;
    Ok(value
        .and_then(value_as_string)
        .unwrap_or_else(|| fallback.to_owned()))
}

fn quote_identifier(identifier: &str) -> String {
    format!("`{}`", identifier.replace('`', "``"))
}

/// Whether a read-only profile must refuse `sql`: any statement starts with a
/// writing keyword or would switch the session back to read-write. Comments
/// and quoted text are ignored. The server-side read-only session still
/// rejects writes this cannot recognize.
fn is_mutating_statement(sql: &str) -> bool {
    is_mutating_sql(DatabaseEngine::Mysql, sql)
}

fn qualified_name(schema: &str, table: &str) -> AppResult<String> {
    if schema.contains('\0') || table.contains('\0') {
        return Err(AppError::InvalidInput(
            "identifier contains a NUL byte".into(),
        ));
    }
    Ok(format!(
        "{}.{}",
        quote_identifier(schema),
        quote_identifier(table)
    ))
}

fn build_predicate(
    metadata: &TableMetadata,
    filters: &[FilterCondition],
) -> AppResult<(String, Vec<Value>)> {
    if filters.is_empty() {
        return Ok((String::new(), Vec::new()));
    }
    let mut clauses = Vec::with_capacity(filters.len());
    let mut params = Vec::new();
    for filter in filters {
        let Some(column_meta) = metadata
            .columns
            .iter()
            .find(|column| column.name == filter.column)
        else {
            return Err(AppError::InvalidInput(format!(
                "unknown filter column {}",
                filter.column
            )));
        };
        let data_type = column_meta.data_type.as_str();
        let column = quote_identifier(&filter.column);
        let text_column = format!("CAST({column} AS CHAR)");
        let value = filter.value.as_deref().unwrap_or_default();
        let mut bind = |value: String, typed: bool| {
            // Integer and binary columns bind with their native types on
            // non-LIKE filters so large 64-bit IDs avoid MySQL's
            // string-to-double comparison and indexes work.
            params.push(if typed {
                mysql_param(&JsonValue::String(value), data_type)
            } else {
                Value::from(value)
            });
            "?"
        };
        let clause = match filter.operator {
            FilterOperator::Equals => format!("{column} <=> {}", bind(value.to_owned(), true)),
            FilterOperator::NotEquals => {
                format!("NOT ({column} <=> {})", bind(value.to_owned(), true))
            }
            FilterOperator::Contains => format!(
                "{text_column} LIKE {} ESCAPE '!'",
                bind(format!("%{}%", escape_like(value)), false)
            ),
            FilterOperator::StartsWith => format!(
                "{text_column} LIKE {} ESCAPE '!'",
                bind(format!("{}%", escape_like(value)), false)
            ),
            FilterOperator::EndsWith => format!(
                "{text_column} LIKE {} ESCAPE '!'",
                bind(format!("%{}", escape_like(value)), false)
            ),
            FilterOperator::GreaterThan => format!("{column} > {}", bind(value.to_owned(), true)),
            FilterOperator::GreaterThanOrEqual => {
                format!("{column} >= {}", bind(value.to_owned(), true))
            }
            FilterOperator::LessThan => format!("{column} < {}", bind(value.to_owned(), true)),
            FilterOperator::LessThanOrEqual => {
                format!("{column} <= {}", bind(value.to_owned(), true))
            }
            FilterOperator::In | FilterOperator::NotIn => {
                let values = filter_list(value)?;
                let placeholders = values
                    .into_iter()
                    .map(|value| bind(value.to_owned(), true))
                    .collect::<Vec<_>>()
                    .join(", ");
                let negation = if matches!(filter.operator, FilterOperator::NotIn) {
                    "NOT "
                } else {
                    ""
                };
                format!("{column} {negation}IN ({placeholders})")
            }
            FilterOperator::IsNull => format!("{column} IS NULL"),
            FilterOperator::IsNotNull => format!("{column} IS NOT NULL"),
        };
        clauses.push(clause);
    }
    Ok((format!(" WHERE {}", clauses.join(" AND ")), params))
}

fn build_order_by(metadata: &TableMetadata, order_by: Option<&OrderSpec>) -> AppResult<String> {
    let mut clauses = Vec::new();
    if let Some(order_by) = order_by {
        if !metadata
            .columns
            .iter()
            .any(|column| column.name == order_by.column)
        {
            return Err(AppError::InvalidInput(format!(
                "unknown order column {}",
                order_by.column
            )));
        }
        clauses.push(format!(
            "{} {}",
            quote_identifier(&order_by.column),
            if order_by.descending { "DESC" } else { "ASC" }
        ));
    }
    clauses.extend(
        metadata
            .primary_key
            .iter()
            .filter(|column| match order_by {
                Some(order) => order.column.as_str() != column.as_str(),
                None => true,
            })
            .map(|column| format!("{} ASC", quote_identifier(column))),
    );
    if clauses.is_empty() {
        Ok(String::new())
    } else {
        Ok(format!(" ORDER BY {}", clauses.join(", ")))
    }
}

fn filter_list(value: &str) -> AppResult<Vec<&str>> {
    let values = value
        .split(',')
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .collect::<Vec<_>>();
    if values.is_empty() {
        return Err(AppError::InvalidInput(
            "IN filters require one or more comma-separated values".into(),
        ));
    }
    Ok(values)
}

fn mutation_predicate(
    metadata: &TableMetadata,
    mutation: &RowMutation,
) -> AppResult<(String, Vec<Value>)> {
    if mutation.primary_key.len() != metadata.primary_key.len() {
        return Err(AppError::InvalidInput(
            "primary key values do not match table".into(),
        ));
    }
    if mutation.primary_key.iter().any(JsonValue::is_null) {
        return Err(AppError::InvalidInput(
            "primary key values cannot be NULL".into(),
        ));
    }
    let mut clauses = Vec::new();
    let mut params = Vec::new();
    for (column, value) in metadata.primary_key.iter().zip(&mutation.primary_key) {
        let data_type = metadata
            .columns
            .iter()
            .find(|candidate| &candidate.name == column)
            .map_or("", |candidate| candidate.data_type.as_str());
        clauses.push(format!("{} <=> ?", quote_identifier(column)));
        params.push(mysql_param(value, data_type));
    }
    Ok((clauses.join(" AND "), params))
}

/// Converts an edited or key value to a statement parameter. Integer columns
/// get integer parameters even when the UI sent a string (large IDs arrive as
/// strings), because MySQL compares an integer column with a string as a double
/// and could match the wrong row.
fn mysql_param(value: &JsonValue, data_type: &str) -> Value {
    match value {
        JsonValue::Null => Value::NULL,
        JsonValue::Bool(value) => Value::Int(i64::from(*value)),
        JsonValue::Number(number) => number
            .as_i64()
            .map(Value::Int)
            .or_else(|| number.as_u64().map(Value::UInt))
            .or_else(|| number.as_f64().map(Value::Double))
            .unwrap_or_else(|| Value::from(number.to_string())),
        JsonValue::String(text) => {
            if is_binary_type(data_type)
                && let Some(bytes) = decode_hex_literal(text)
            {
                return Value::Bytes(bytes);
            }
            if is_integer_type(data_type) {
                if let Ok(integer) = text.parse::<i64>() {
                    return Value::Int(integer);
                }
                if let Ok(integer) = text.parse::<u64>() {
                    return Value::UInt(integer);
                }
            }
            let lower_type = data_type.trim().to_ascii_lowercase();
            if lower_type == "bool"
                || lower_type == "boolean"
                || lower_type.starts_with("tinyint(1)")
            {
                if text.eq_ignore_ascii_case("true") {
                    return Value::Int(1);
                }
                if text.eq_ignore_ascii_case("false") {
                    return Value::Int(0);
                }
            }
            Value::from(text.as_str())
        }
        JsonValue::Array(_) | JsonValue::Object(_) => Value::from(value.to_string()),
    }
}

fn is_integer_type(data_type: &str) -> bool {
    has_type_name(
        data_type,
        &[
            "tinyint",
            "smallint",
            "mediumint",
            "int",
            "bigint",
            "integer",
            "bit",
        ],
    )
}

/// Column types whose values are bytes, displayed as `\x` hex when they are
/// not UTF-8 text.
fn is_binary_type(data_type: &str) -> bool {
    has_type_name(
        data_type,
        &[
            "binary",
            "varbinary",
            "tinyblob",
            "blob",
            "mediumblob",
            "longblob",
        ],
    )
}

fn has_type_name(data_type: &str, names: &[&str]) -> bool {
    let data_type = data_type.trim_start().to_ascii_lowercase();
    names.iter().any(|prefix| {
        data_type
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(['(', ' ']))
    })
}

fn json_row(row: Row) -> Vec<JsonValue> {
    let mut out = Vec::with_capacity(row.len());
    json_row_into(row, &mut out);
    out
}

fn json_row_into(row: Row, out: &mut Vec<JsonValue>) {
    out.clear();
    let columns = row.columns();
    let values = row.unwrap();
    out.reserve(values.len());
    for (index, value) in values.into_iter().enumerate() {
        let column = columns.get(index);
        let binary = column.is_some_and(is_binary_column);
        let column_type = column.map(mysql_async::Column::column_type);
        let cell = match (value, column_type) {
            // BIT arrives as big-endian bytes; show the number it holds.
            (Value::Bytes(bytes), Some(ColumnType::MYSQL_TYPE_BIT)) if bytes.len() <= 8 => {
                json_unsigned(
                    bytes
                        .iter()
                        .fold(0, |number, byte| number << 8 | u64::from(*byte)),
                )
            }
            // Only DATE drops the time: a DATETIME or TIMESTAMP at midnight
            // reads like its neighbours.
            (Value::Date(year, month, day, 0, 0, 0, 0), Some(column_type))
                if !matches!(
                    column_type,
                    ColumnType::MYSQL_TYPE_DATE | ColumnType::MYSQL_TYPE_NEWDATE
                ) =>
            {
                JsonValue::String(format!("{year:04}-{month:02}-{day:02} 00:00:00"))
            }
            (value, _) => json_cell_owned(value, binary),
        };
        out.push(cell);
    }
}

fn json_cell_owned(value: Value, binary: bool) -> JsonValue {
    match value {
        // Binary values are shown as text only when they read as text. Control
        // bytes (as in packed UUIDs) and text that would read as a `\x` hex
        // literal are shown in hex, so editing them binds the same bytes back.
        Value::Bytes(bytes) if binary && !shows_as_text(&bytes) => {
            JsonValue::String(hex_prefixed(&bytes))
        }
        value => value_from_mysql_owned(value),
    }
}

#[cfg(test)]
fn json_cell(value: &Value, binary: bool) -> JsonValue {
    json_cell_owned(value.clone(), binary)
}

/// BINARY, VARBINARY, and BLOB result columns: string types in the binary
/// character set (63), whose values are shown as text or `\x` hex.
fn is_binary_column(column: &mysql_async::Column) -> bool {
    const BINARY_CHARSET: u16 = 63;
    column.character_set() == BINARY_CHARSET
        && matches!(
            column.column_type(),
            ColumnType::MYSQL_TYPE_STRING
                | ColumnType::MYSQL_TYPE_VAR_STRING
                | ColumnType::MYSQL_TYPE_VARCHAR
                | ColumnType::MYSQL_TYPE_TINY_BLOB
                | ColumnType::MYSQL_TYPE_MEDIUM_BLOB
                | ColumnType::MYSQL_TYPE_LONG_BLOB
                | ColumnType::MYSQL_TYPE_BLOB
        )
}

fn shows_as_text(bytes: &[u8]) -> bool {
    std::str::from_utf8(bytes).is_ok_and(|text| {
        !is_hex_literal(text)
            && !text
                .chars()
                .any(|character| character.is_control() && !matches!(character, '\t' | '\n' | '\r'))
    })
}

fn is_hex_literal(text: &str) -> bool {
    let Some(digits) = text.strip_prefix("\\x") else {
        return false;
    };
    let bytes = digits.as_bytes();
    bytes.len().is_multiple_of(2) && bytes.iter().all(u8::is_ascii_hexdigit)
}

/// Decodes the `\x0a1b...` form used to display binary values that are not
/// UTF-8 text.
fn decode_hex_literal(text: &str) -> Option<Vec<u8>> {
    let digits = text.strip_prefix("\\x")?.as_bytes();
    if !digits.len().is_multiple_of(2) {
        return None;
    }
    let mut out = Vec::with_capacity(digits.len() / 2);
    for pair in digits.chunks_exact(2) {
        let high = char::from(pair[0]).to_digit(16)?;
        let low = char::from(pair[1]).to_digit(16)?;
        out.push(u8::try_from(high * 16 + low).ok()?);
    }
    Some(out)
}

fn value_from_mysql_owned(value: Value) -> JsonValue {
    match value {
        Value::NULL => JsonValue::Null,
        Value::Bytes(bytes) => match String::from_utf8(bytes) {
            Ok(text) => JsonValue::String(text),
            Err(error) => JsonValue::String(hex_prefixed(error.as_bytes())),
        },
        Value::Int(value) => json_integer(value),
        Value::UInt(value) => json_unsigned(value),
        // Round-trip through the shortest f32 text so 0.1 does not become 0.10000000149.
        Value::Float(value) => serde_json::Number::from_f64(crate::postgres::widen_f32(value))
            .map(JsonValue::Number)
            .unwrap_or(JsonValue::Null),
        Value::Double(value) => serde_json::Number::from_f64(value)
            .map(JsonValue::Number)
            .unwrap_or(JsonValue::Null),
        Value::Date(year, month, day, hour, minute, second, micros) => {
            if hour == 0 && minute == 0 && second == 0 && micros == 0 {
                JsonValue::String(format!("{year:04}-{month:02}-{day:02}"))
            } else if micros == 0 {
                JsonValue::String(format!(
                    "{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02}"
                ))
            } else {
                JsonValue::String(format!(
                    "{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02}.{micros:06}"
                ))
            }
        }
        Value::Time(negative, days, hour, minute, second, micros) => {
            // MySQL TIME values span -838:59:59 to 838:59:59; show them in that form.
            let sign = if negative { "-" } else { "" };
            let hours = u64::from(days) * 24 + u64::from(hour);
            if micros == 0 {
                JsonValue::String(format!("{sign}{hours:02}:{minute:02}:{second:02}"))
            } else {
                JsonValue::String(format!(
                    "{sign}{hours:02}:{minute:02}:{second:02}.{micros:06}"
                ))
            }
        }
    }
}

#[cfg(test)]
fn value_from_mysql(value: &Value) -> JsonValue {
    value_from_mysql_owned(value.clone())
}

fn value_as_string(value: Value) -> Option<String> {
    match value {
        Value::NULL => None,
        Value::Bytes(bytes) => String::from_utf8(bytes).ok(),
        other => Some(other.as_sql(false).trim_matches('\'').to_owned()),
    }
}

fn value_as_u64(value: Value) -> Option<u64> {
    match value {
        Value::Int(value) => u64::try_from(value).ok(),
        Value::UInt(value) => Some(value),
        Value::Bytes(bytes) => String::from_utf8(bytes).ok()?.parse().ok(),
        _ => None,
    }
}

fn string_cell(row: &Row, index: usize) -> Option<String> {
    match row.as_ref(index)? {
        Value::NULL => None,
        Value::Bytes(bytes) => std::str::from_utf8(bytes).ok().map(str::to_owned),
        other => Some(other.as_sql(false).trim_matches('\'').to_owned()),
    }
}

fn i32_cell(row: &Row, index: usize) -> Option<i32> {
    match row.as_ref(index)? {
        Value::Int(value) => i32::try_from(*value).ok(),
        Value::UInt(value) => i32::try_from(*value).ok(),
        Value::Bytes(bytes) => String::from_utf8_lossy(bytes).parse().ok(),
        _ => None,
    }
}

fn mysql_type_name(column_type: ColumnType) -> String {
    match column_type {
        ColumnType::MYSQL_TYPE_DECIMAL | ColumnType::MYSQL_TYPE_NEWDECIMAL => "decimal".into(),
        ColumnType::MYSQL_TYPE_TINY => "tinyint".into(),
        ColumnType::MYSQL_TYPE_SHORT => "smallint".into(),
        ColumnType::MYSQL_TYPE_LONG => "int".into(),
        ColumnType::MYSQL_TYPE_FLOAT => "float".into(),
        ColumnType::MYSQL_TYPE_DOUBLE => "double".into(),
        ColumnType::MYSQL_TYPE_NULL => "null".into(),
        ColumnType::MYSQL_TYPE_TIMESTAMP | ColumnType::MYSQL_TYPE_TIMESTAMP2 => "timestamp".into(),
        ColumnType::MYSQL_TYPE_LONGLONG => "bigint".into(),
        ColumnType::MYSQL_TYPE_INT24 => "mediumint".into(),
        ColumnType::MYSQL_TYPE_DATE | ColumnType::MYSQL_TYPE_NEWDATE => "date".into(),
        ColumnType::MYSQL_TYPE_TIME | ColumnType::MYSQL_TYPE_TIME2 => "time".into(),
        ColumnType::MYSQL_TYPE_DATETIME | ColumnType::MYSQL_TYPE_DATETIME2 => "datetime".into(),
        ColumnType::MYSQL_TYPE_YEAR => "year".into(),
        ColumnType::MYSQL_TYPE_VARCHAR | ColumnType::MYSQL_TYPE_VAR_STRING => "varchar".into(),
        ColumnType::MYSQL_TYPE_BIT => "bit".into(),
        ColumnType::MYSQL_TYPE_JSON => "json".into(),
        ColumnType::MYSQL_TYPE_TINY_BLOB => "tinyblob".into(),
        ColumnType::MYSQL_TYPE_MEDIUM_BLOB => "mediumblob".into(),
        ColumnType::MYSQL_TYPE_LONG_BLOB => "longblob".into(),
        ColumnType::MYSQL_TYPE_BLOB => "blob".into(),
        ColumnType::MYSQL_TYPE_STRING => "char".into(),
        ColumnType::MYSQL_TYPE_GEOMETRY => "geometry".into(),
        other => format!("{other:?}"),
    }
}

fn hex_prefixed(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(2 + bytes.len() * 2);
    out.push_str("\\x");
    for &byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifiers_use_mysql_quoting() {
        assert_eq!(quote_identifier("user`name"), "`user``name`");
    }

    #[test]
    fn predicates_use_null_safe_equals_and_like() {
        let metadata = TableMetadata {
            schema: "app".into(),
            table: "users".into(),
            columns: vec![
                TableColumn {
                    name: "id".into(),
                    data_type: "int".into(),
                    nullable: false,
                    default_value: None,
                    ordinal: 1,
                },
                TableColumn {
                    name: "email".into(),
                    data_type: "varchar".into(),
                    nullable: false,
                    default_value: None,
                    ordinal: 2,
                },
            ],
            primary_key: vec!["id".into()],
            has_xmin: false,
        };
        let predicate = build_predicate(
            &metadata,
            &[
                FilterCondition {
                    column: "id".into(),
                    operator: FilterOperator::Equals,
                    value: Some("10".into()),
                },
                FilterCondition {
                    column: "email".into(),
                    operator: FilterOperator::Contains,
                    value: Some("ex.com".into()),
                },
            ],
        )
        .expect("predicate");
        assert_eq!(
            predicate,
            (
                " WHERE `id` <=> ? AND CAST(`email` AS CHAR) LIKE ? ESCAPE '!'".to_owned(),
                vec![Value::Int(10), Value::from("%ex.com%")]
            )
        );
    }

    #[test]
    fn mutations_match_primary_keys_without_xmin() {
        let metadata = TableMetadata {
            schema: "app".into(),
            table: "users".into(),
            columns: vec![TableColumn {
                name: "id".into(),
                data_type: "int".into(),
                nullable: false,
                default_value: None,
                ordinal: 1,
            }],
            primary_key: vec!["id".into()],
            has_xmin: false,
        };
        let predicate = mutation_predicate(
            &metadata,
            &RowMutation {
                original: vec![JsonValue::from(1)],
                changes: vec![JsonValue::from(1)],
                primary_key: vec![JsonValue::from(1)],
                xmin: None,
                deleted: false,
                inserted: false,
            },
        )
        .expect("predicate");
        assert_eq!(predicate, ("`id` <=> ?".to_owned(), vec![Value::Int(1)]));
    }

    #[test]
    fn integer_keys_bind_as_integers_even_when_sent_as_strings() {
        assert_eq!(
            mysql_param(&JsonValue::from("1234567890123456789"), "bigint unsigned"),
            Value::Int(1_234_567_890_123_456_789)
        );
        assert_eq!(
            mysql_param(
                &JsonValue::from("18446744073709551615"),
                "bigint(20) unsigned"
            ),
            Value::UInt(u64::MAX)
        );
        assert_eq!(
            mysql_param(&JsonValue::from("007"), "varchar(10)"),
            Value::from("007")
        );
        assert_eq!(mysql_param(&JsonValue::Null, "int"), Value::NULL);
        assert_eq!(
            mysql_param(&JsonValue::from("true"), "tinyint(1)"),
            Value::Int(1)
        );
        assert_eq!(
            mysql_param(&JsonValue::from("false"), "tinyint(1)"),
            Value::Int(0)
        );
        assert_eq!(
            mysql_param(&JsonValue::from("TRUE"), "boolean"),
            Value::Int(1)
        );
        assert!(!is_integer_type("interval"));
        assert!(is_integer_type("int(11)"));
    }

    #[test]
    fn values_with_backslashes_and_quotes_are_bound_not_inlined() {
        let metadata = TableMetadata {
            schema: "app".into(),
            table: "files".into(),
            columns: vec![TableColumn {
                name: "path".into(),
                data_type: "varchar(255)".into(),
                nullable: false,
                default_value: None,
                ordinal: 1,
            }],
            primary_key: Vec::new(),
            has_xmin: false,
        };
        let (predicate, params) = build_predicate(
            &metadata,
            &[FilterCondition {
                column: "path".into(),
                operator: FilterOperator::In,
                value: Some("C:\\temp\\, it's".into()),
            }],
        )
        .expect("predicate");
        assert_eq!(predicate, " WHERE `path` IN (?, ?)");
        assert_eq!(params, vec![Value::from("C:\\temp\\"), Value::from("it's")]);
    }

    #[test]
    fn preferred_tls_falls_back_only_when_plaintext_may_help() {
        use mysql_async::{DriverError, Error, IoError, ServerError};
        use std::io::{Error as StdIoError, ErrorKind};
        assert!(plaintext_fallback_may_help(&Error::Driver(
            DriverError::NoClientSslFlagFromServer
        )));
        assert!(plaintext_fallback_may_help(&Error::Io(IoError::Io(
            StdIoError::from(ErrorKind::ConnectionReset)
        ))));
        assert!(!plaintext_fallback_may_help(&Error::Io(IoError::Io(
            StdIoError::from(ErrorKind::ConnectionRefused)
        ))));
        assert!(!plaintext_fallback_may_help(&Error::Io(IoError::Io(
            StdIoError::from(ErrorKind::TimedOut)
        ))));
        assert!(!plaintext_fallback_may_help(&Error::Server(ServerError {
            code: 1045,
            message: "Access denied for user 'root'@'localhost'".into(),
            state: "28000".into(),
        })));
    }

    #[test]
    fn read_only_detection_skips_comments_and_checks_every_statement() {
        assert!(is_mutating_statement("/* hidden */ DELETE FROM files"));
        assert!(is_mutating_statement(
            "# note\nREPLACE INTO files VALUES (1)"
        ));
        assert!(is_mutating_statement(
            "SELECT 1; UPDATE files SET path = ''"
        ));
        assert!(is_mutating_statement("SET SESSION TRANSACTION READ WRITE"));
        assert!(is_mutating_statement("SET transaction_read_only = 0"));
        assert!(is_mutating_statement("START TRANSACTION READ WRITE"));
        assert!(!is_mutating_statement("SELECT 'delete'; SHOW TABLES"));
        assert!(!is_mutating_statement("START TRANSACTION READ ONLY"));
    }

    #[test]
    fn binary_values_bind_their_displayed_hex_as_bytes() {
        assert_eq!(
            mysql_param(&JsonValue::from("\\x00ff10"), "binary(16)"),
            Value::Bytes(vec![0x00, 0xff, 0x10])
        );
        assert_eq!(
            mysql_param(&JsonValue::from("\\xDEADbeef"), "varbinary(255)"),
            Value::Bytes(vec![0xde, 0xad, 0xbe, 0xef])
        );
        assert_eq!(
            mysql_param(&JsonValue::from("\\x"), "longblob"),
            Value::Bytes(Vec::new())
        );
        // Plain text, odd-length, or non-hex input is bound as typed.
        assert_eq!(
            mysql_param(&JsonValue::from("hello"), "blob"),
            Value::from("hello")
        );
        assert_eq!(
            mysql_param(&JsonValue::from("\\x0"), "blob"),
            Value::from("\\x0")
        );
        assert_eq!(
            mysql_param(&JsonValue::from("\\xzz"), "blob"),
            Value::from("\\xzz")
        );
        // Text columns never decode.
        assert_eq!(
            mysql_param(&JsonValue::from("\\x00ff"), "varchar(20)"),
            Value::from("\\x00ff")
        );
        assert!(is_binary_type("binary(16)"));
        assert!(is_binary_type("BLOB"));
        assert!(!is_binary_type("binary_thing"));
        assert!(!is_binary_type("varchar(16)"));
    }

    #[test]
    fn binary_cells_round_trip_through_their_display_form() {
        let binary = mysql_async::Column::new(ColumnType::MYSQL_TYPE_STRING).with_character_set(63);
        let text =
            mysql_async::Column::new(ColumnType::MYSQL_TYPE_VAR_STRING).with_character_set(255);
        assert!(is_binary_column(&binary));
        assert!(!is_binary_column(&text));
        for bytes in [
            vec![0xde, 0xad, 0xbe, 0xef],
            b"\\x41".to_vec(),
            b"plain".to_vec(),
            vec![0x01, 0x02, 0x03, 0x04],
            b"padded\0\0".to_vec(),
        ] {
            let JsonValue::String(shown) = json_cell(&Value::Bytes(bytes.clone()), true) else {
                panic!("binary values are shown as text");
            };
            assert_eq!(
                mysql_param(&JsonValue::String(shown.clone()), "varbinary(16)"),
                Value::Bytes(bytes.clone()),
                "{shown}"
            );
        }
        // Text columns keep showing such text as typed.
        assert_eq!(
            json_cell(&Value::Bytes(b"\\x41".to_vec()), false),
            JsonValue::String("\\x41".into())
        );
    }

    #[test]
    fn time_values_use_total_hours() {
        assert_eq!(
            value_from_mysql(&Value::Time(true, 1, 2, 3, 4, 0)),
            JsonValue::String("-26:03:04".into())
        );
        assert_eq!(value_from_mysql(&Value::Float(0.1)), serde_json::json!(0.1));
    }

    /// Live checks against a real server. Set `DBM_TEST_MYSQL_PORT` to the port of
    /// a local MySQL or MariaDB that lets `root` in from 127.0.0.1 without a password.
    mod live {
        use super::*;
        use crate::models::DatabaseEngine;
        use chrono::Utc;
        use uuid::Uuid;

        fn profile(database: &str, read_only: bool) -> Option<ConnectionProfile> {
            let port = std::env::var("DBM_TEST_MYSQL_PORT").ok()?.parse().ok()?;
            let now = Utc::now();
            Some(ConnectionProfile {
                id: Uuid::new_v4(),
                name: "test-mysql".into(),
                color: None,
                engine: DatabaseEngine::Mysql,
                host: "127.0.0.1".into(),
                port,
                username: "root".into(),
                default_database: database.into(),
                tls_mode: TlsMode::Disabled,
                ca_cert_path: None,
                ssh: None,
                read_only,
                open_on_startup: true,
                created_at: now,
                updated_at: now,
            })
        }

        #[tokio::test]
        async fn workbench_recovers_idle_connections_without_resetting_healthy_sessions() {
            use crate::models::QueryRequest;
            use crate::state::AppState;

            let Some(mut profile) = profile("mysql", false) else {
                return;
            };
            let directory = tempfile::tempdir().unwrap();
            let state = AppState::mobile(&directory.path().join("state.sqlite3")).unwrap();
            let id = profile.id;
            let observer = MysqlSession::connect(profile.clone(), None).await.unwrap();
            let database = format!("dbm_idle_{}", id.simple());
            observer
                .run_query(&format!("CREATE DATABASE {database}"), None)
                .await
                .unwrap();
            profile.default_database = database.clone();
            state.connect(profile).await.unwrap();
            let run = |sql: &str| {
                state.run_query(QueryRequest {
                    profile_id: id,
                    sql: sql.into(),
                    max_rows: Some(10),
                })
            };
            run("CREATE TABLE idle_writes (n INT); SET @kept = 73; BEGIN; INSERT INTO idle_writes VALUES (19)")
                .await
                .unwrap();
            assert_eq!(
                run("SELECT n, @kept FROM idle_writes").await.unwrap().rows,
                vec![vec![JsonValue::from("19"), JsonValue::from("73")]]
            );
            run("ROLLBACK").await.unwrap();
            assert!(
                run("SELECT n FROM idle_writes")
                    .await
                    .unwrap()
                    .rows
                    .is_empty()
            );
            let connection_id = run("SELECT CONNECTION_ID()").await.unwrap().rows[0][0]
                .as_str()
                .unwrap()
                .to_owned();
            observer
                .run_query(&format!("KILL CONNECTION {connection_id}"), None)
                .await
                .unwrap();
            assert_eq!(
                run("INSERT INTO idle_writes VALUES (41)")
                    .await
                    .unwrap()
                    .affected_rows,
                Some(1)
            );
            assert_eq!(
                run("SELECT n, DATABASE() FROM idle_writes")
                    .await
                    .unwrap()
                    .rows,
                vec![vec![
                    JsonValue::from("41"),
                    JsonValue::from(database.clone())
                ]]
            );
            state.disconnect(id).await;
            observer
                .run_query(&format!("DROP DATABASE {database}"), None)
                .await
                .unwrap();
            observer.close().await;
        }

        #[tokio::test]
        async fn capped_queries_drain_scripts_and_preserve_result_boundaries() {
            let Some(profile) = profile("mysql", false) else {
                return;
            };
            let session = MysqlSession::connect(profile, None).await.expect("connect");
            session
                .run_query(
                    "CREATE TEMPORARY TABLE query_cap (n INT PRIMARY KEY);
                 INSERT INTO query_cap VALUES (1), (2), (3), (4)",
                    None,
                )
                .await
                .expect("fixture");
            for (count, truncated) in [(2, false), (3, false), (4, true)] {
                let response = session
                    .run_query(
                        &format!("SELECT n FROM query_cap WHERE n <= {count} ORDER BY n"),
                        Some(3),
                    )
                    .await
                    .expect("capped query");
                let expected = (1..=count.min(3))
                    .map(|n| vec![JsonValue::from(n.to_string())])
                    .collect::<Vec<_>>();
                assert_eq!(response.rows, expected);
                assert_eq!(response.truncated, truncated);
            }
            // Expand without requiring vendor-specific sequence generators.
            for step in 0..13 {
                session
                    .run_query(
                        &format!(
                            "INSERT INTO query_cap SELECT n + {} FROM query_cap",
                            4 << step,
                        ),
                        None,
                    )
                    .await
                    .expect("expand fixture");
            }
            {
                let mut conn = session.workbench.lock().await;
                let outcome = run_statements(
                    conn.as_mut().expect("connection"),
                    "SELECT n FROM query_cap ORDER BY n",
                    3,
                )
                .await
                .expect("bounded result");
                let StatementOutcome::Rows(_, rows) = outcome else {
                    panic!("expected rows");
                };
                assert_eq!(
                    rows.len(),
                    4,
                    "retain only the cap plus a truncation sentinel"
                );
                assert_eq!(rows[3].get::<i32, _>(0), Some(4));
            }
            let response = session
                .run_query("SELECT n FROM query_cap; SELECT 42 AS answer", Some(3))
                .await
                .expect("script after large result");
            assert_eq!(response.rows, vec![vec![JsonValue::from("42")]]);
            assert_eq!(response.columns[0].name, "answer");
            assert!(!response.truncated);
            let response = session
                .run_query(
                    "SELECT n FROM query_cap; SELECT 42 AS empty WHERE false",
                    Some(3),
                )
                .await
                .expect("empty final set");
            assert_eq!(response.columns[0].name, "empty");
            assert!(response.rows.is_empty());
            assert_eq!(response.affected_rows, None);
            let response = session
                .run_query(
                    "SELECT n FROM query_cap; UPDATE query_cap SET n = n + 100000 WHERE n <= 2",
                    Some(3),
                )
                .await
                .expect("final update");
            assert!(response.columns.is_empty());
            assert_eq!(response.affected_rows, Some(2));
            assert!(!response.truncated);
            let response = session
                .run_query(
                    "SELECT n FROM query_cap; UPDATE query_cap SET n = 0 WHERE n < 0",
                    Some(3),
                )
                .await
                .expect("final update matching no rows");
            assert!(response.columns.is_empty());
            assert_eq!(response.affected_rows, Some(0));
            let response = session
                .run_query(
                    "UPDATE query_cap SET n = 0 WHERE n < 0; SELECT 9 AS nine",
                    Some(3),
                )
                .await
                .expect("select after update");
            assert_eq!(response.rows, vec![vec![JsonValue::from("9")]]);
            assert_eq!(response.affected_rows, None);
            assert!(
                session
                    .run_query(
                        "SELECT n FROM query_cap; SELECT missing_column FROM query_cap",
                        Some(3),
                    )
                    .await
                    .is_err(),
                "errors after the cap must not be discarded"
            );
            let response = session
                .run_query("SELECT 7 AS recovered", Some(3))
                .await
                .expect("connection remains usable");
            assert_eq!(response.rows, vec![vec![JsonValue::from("7")]]);
            session.close().await;
        }

        #[tokio::test]
        async fn large_tables_are_counted_to_a_limit_then_estimated() {
            let Some(admin) = profile("mysql", false) else {
                return;
            };
            let database = format!("dbm_test_{}", Uuid::new_v4().simple());
            let admin = MysqlSession::connect(admin, None).await.expect("connect");
            admin
                .run_query(&format!("CREATE DATABASE {database}"), None)
                .await
                .expect("create database");
            let session = MysqlSession::connect(profile(&database, false).expect("profile"), None)
                .await
                .expect("connect to test database");
            let values = (1..=50)
                .map(|n| format!("({n}, {})", n % 2))
                .collect::<Vec<_>>()
                .join(", ");
            for sql in [
                "CREATE TABLE counted_rows (id INT PRIMARY KEY, bucket INT)".to_owned(),
                format!("INSERT INTO counted_rows VALUES {values}"),
                "ANALYZE TABLE counted_rows".to_owned(),
            ] {
                session.run_query(&sql, None).await.expect("fixture");
            }
            let request = |column: Option<(&str, &str)>| TablePageRequest {
                profile_id: Uuid::nil(),
                schema: database.clone(),
                table: "counted_rows".into(),
                offset: 0,
                limit: 5,
                filters: column
                    .into_iter()
                    .map(|(column, value)| FilterCondition {
                        column: column.into(),
                        operator: FilterOperator::Equals,
                        value: Some(value.into()),
                    })
                    .collect(),
                order_by: None,
                include_total: Some(true),
            };

            // Past the limit, the whole table shows the engine's estimate,
            // which InnoDB does not promise is exact.
            let page = session
                .table_page_counting(&request(None), 10)
                .await
                .expect("page");
            assert_eq!((page.rows.len(), page.has_more), (5, true));
            assert!(page.total_is_estimate);
            assert!(page.total_rows.is_some_and(|rows| rows > 10), "{page:?}");

            for (filter, limit, expected) in [
                // Up to the limit, counts are exact.
                (None, 50, (Some(50), false)),
                (Some(("id", "3")), 10, (Some(1), false)),
                (Some(("bucket", "0")), 25, (Some(25), false)),
                // A filtered count past the limit is unknown.
                (Some(("bucket", "0")), 24, (None, false)),
            ] {
                let page = session
                    .table_page_counting(&request(filter), limit)
                    .await
                    .expect("page");
                assert_eq!(
                    (page.total_rows, page.total_is_estimate),
                    expected,
                    "{filter:?} counted to {limit}"
                );
            }

            session.close().await;
            admin
                .run_query(&format!("DROP DATABASE {database}"), None)
                .await
                .expect("cleanup");
            admin.close().await;
        }

        #[tokio::test]
        async fn binary_keys_and_values_round_trip_through_edits() {
            let Some(admin) = profile("mysql", false) else {
                return;
            };
            let database = format!("dbm_test_{}", Uuid::new_v4().simple());
            let admin = MysqlSession::connect(admin, None).await.expect("connect");
            admin
                .run_query(&format!("CREATE DATABASE {database}"), None)
                .await
                .expect("create database");
            let session = MysqlSession::connect(profile(&database, false).expect("profile"), None)
                .await
                .expect("connect to test database");
            session
                .run_query(
                    "CREATE TABLE blobs (
                         tag VARCHAR(10) NOT NULL,
                         id BINARY(4) NOT NULL,
                         data VARBINARY(16),
                         note VARCHAR(20),
                         PRIMARY KEY (id, tag),
                         UNIQUE KEY (note)
                     );
                     INSERT INTO blobs VALUES
                         ('a', X'DEADBEEF', X'00FF', '\\\\x00ff'),
                         ('b', X'01020304', X'5C783431', 'plain')",
                    None,
                )
                .await
                .expect("fixture");
            let request = |filters| TablePageRequest {
                profile_id: Uuid::nil(),
                schema: database.clone(),
                table: "blobs".into(),
                offset: 0,
                limit: 10,
                filters,
                order_by: None,
                include_total: Some(true),
            };
            let page = session
                .table_page(&request(Vec::new()))
                .await
                .expect("page");
            assert_eq!(page.metadata.primary_key, vec!["id", "tag"]);
            let rows = page.rows.clone();
            assert_eq!(rows[0][1], JsonValue::from("\\x01020304"));
            assert_eq!(rows[1][1], JsonValue::from("\\xdeadbeef"));
            assert_eq!(rows[1][2], JsonValue::from("\\x00ff"));
            // Binary text that looks like the hex form is shown in hex too.
            assert_eq!(rows[0][2], JsonValue::from("\\x5c783431"));
            // Text columns are never decoded.
            assert_eq!(rows[1][3], JsonValue::from("\\x00ff"));

            let filtered = session
                .table_page(&request(vec![FilterCondition {
                    column: "id".into(),
                    operator: FilterOperator::Equals,
                    value: Some("\\xDEADBEEF".into()),
                }]))
                .await
                .expect("filter by displayed hex");
            assert_eq!(filtered.total_rows, Some(1));

            let mut changes = rows[1].clone();
            changes[2] = JsonValue::from("\\xcafe");
            let result = session
                .apply_mutations(&MutationBatch {
                    profile_id: Uuid::nil(),
                    database: database.clone(),
                    schema: database.clone(),
                    table: "blobs".into(),
                    mutations: vec![
                        RowMutation {
                            original: rows[1].clone(),
                            changes,
                            primary_key: vec![rows[1][1].clone(), rows[1][0].clone()],
                            xmin: None,
                            deleted: false,
                            inserted: false,
                        },
                        RowMutation {
                            original: rows[0].clone(),
                            changes: rows[0].clone(),
                            primary_key: vec![rows[0][1].clone(), rows[0][0].clone()],
                            xmin: None,
                            deleted: true,
                            inserted: false,
                        },
                    ],
                })
                .await
                .expect("mutations");
            assert_eq!((result.applied, result.conflicts.len()), (2, 0));
            let stored = session
                .run_query("SELECT HEX(id), HEX(data) FROM blobs", None)
                .await
                .expect("select");
            assert_eq!(
                stored.rows,
                vec![vec![JsonValue::from("DEADBEEF"), JsonValue::from("CAFE")]]
            );

            session.close().await;
            admin
                .run_query(&format!("DROP DATABASE {database}"), None)
                .await
                .expect("cleanup");
            admin.close().await;
        }

        #[tokio::test]
        async fn edits_keep_backslashes_large_ids_and_workbench_state() {
            let Some(admin) = profile("mysql", false) else {
                return;
            };
            let database = format!("dbm_test_{}", Uuid::new_v4().simple());
            let admin = MysqlSession::connect(admin, None).await.expect("connect");
            admin
                .run_query(&format!("CREATE DATABASE {database}"), None)
                .await
                .expect("create database");
            let session = MysqlSession::connect(profile(&database, false).expect("profile"), None)
                .await
                .expect("connect to test database");
            session
                .run_query(
                    "CREATE TABLE files (
                         id BIGINT UNSIGNED PRIMARY KEY,
                         path VARCHAR(255) NOT NULL,
                         elapsed TIME,
                         ratio FLOAT
                     )",
                    None,
                )
                .await
                .expect("create table");
            session
                .run_query(
                    "INSERT INTO files VALUES
                         (9007199254740993, 'C:\\\\temp\\\\', '26:03:04', 0.1),
                         (9007199254740992, 'other', '00:00:01', 1.5)",
                    None,
                )
                .await
                .expect("insert");

            let request = TablePageRequest {
                profile_id: Uuid::nil(),
                schema: database.clone(),
                table: "files".into(),
                offset: 0,
                limit: 10,
                filters: vec![FilterCondition {
                    column: "path".into(),
                    operator: FilterOperator::Equals,
                    value: Some("C:\\temp\\".into()),
                }],
                order_by: None,
                include_total: Some(true),
            };
            let page = session.table_page(&request).await.expect("filtered page");
            assert_eq!(
                page.total_rows,
                Some(1),
                "backslashes are matched literally"
            );
            let row = &page.rows[0];
            assert_eq!(row[0], JsonValue::String("9007199254740993".into()));
            assert_eq!(row[1], JsonValue::String("C:\\temp\\".into()));
            assert_eq!(row[2], JsonValue::String("26:03:04".into()));
            assert_eq!(row[3], serde_json::json!(0.1));

            let mut changes = row.clone();
            changes[1] = JsonValue::String("D:\\it's\\".into());
            let result = session
                .apply_mutations(&MutationBatch {
                    profile_id: Uuid::nil(),
                    database: database.clone(),
                    schema: database.clone(),
                    table: "files".into(),
                    mutations: vec![RowMutation {
                        original: row.clone(),
                        changes,
                        primary_key: vec![row[0].clone()],
                        xmin: None,
                        deleted: false,
                        inserted: false,
                    }],
                })
                .await
                .expect("mutation");
            assert_eq!(result.applied, 1);
            let paths = session
                .run_query("SELECT id, path FROM files ORDER BY id", None)
                .await
                .expect("select");
            assert_eq!(
                paths.rows,
                vec![
                    vec![
                        JsonValue::String("9007199254740992".into()),
                        JsonValue::String("other".into())
                    ],
                    vec![
                        JsonValue::String("9007199254740993".into()),
                        JsonValue::String("D:\\it's\\".into())
                    ],
                ],
                "only the edited row changed"
            );

            session
                .run_query("SET @dbm_answer = 42", None)
                .await
                .expect("set variable");
            let answer = session
                .run_query("SELECT @dbm_answer AS answer", None)
                .await
                .expect("read variable");
            assert_eq!(answer.rows, vec![vec![JsonValue::String("42".into())]]);

            let script = session
                .run_query("SELECT 1; SELECT 2 AS two", None)
                .await
                .expect("script");
            assert_eq!(script.columns[0].name, "two");

            let reader = MysqlSession::connect(profile(&database, true).expect("profile"), None)
                .await
                .expect("connect read-only");
            let error = reader
                .run_query("/* hidden */ DELETE FROM files", None)
                .await
                .expect_err("read-only session rejects writes");
            let message = error.to_string().to_ascii_lowercase();
            assert!(
                message.contains("read only") || message.contains("read-only"),
                "{error}"
            );
            let error = reader
                .run_query("SET SESSION TRANSACTION READ WRITE", None)
                .await
                .expect_err("read-only profiles cannot switch the session to read-write");
            assert!(error.to_string().contains("read-only"), "{error}");
            reader.close().await;

            session.close().await;
            admin
                .run_query(&format!("DROP DATABASE {database}"), None)
                .await
                .expect("cleanup");
            admin.close().await;
        }

        #[tokio::test]
        async fn unchanged_edits_are_not_conflicts_and_bit_and_midnight_values_read_back() {
            let Some(admin) = profile("mysql", false) else {
                return;
            };
            let database = format!("dbm_test_{}", Uuid::new_v4().simple());
            let admin = MysqlSession::connect(admin, None).await.expect("connect");
            admin
                .run_query(&format!("CREATE DATABASE {database}"), None)
                .await
                .expect("create database");
            let session = MysqlSession::connect(profile(&database, false).expect("profile"), None)
                .await
                .expect("connect to test database");
            session
                .run_query(
                    "CREATE TABLE prices (
                         id INT PRIMARY KEY,
                         price DECIMAL(10,2),
                         flags BIT(8),
                         day DATE,
                         seen DATETIME
                     )",
                    None,
                )
                .await
                .expect("create table");
            session
                .run_query(
                    "INSERT INTO prices VALUES
                         (1, 1.50, b'01000001', '2024-01-01', '2024-01-01 00:00:00')",
                    None,
                )
                .await
                .expect("insert");
            let request = TablePageRequest {
                profile_id: Uuid::nil(),
                schema: database.clone(),
                table: "prices".into(),
                offset: 0,
                limit: 10,
                filters: Vec::new(),
                order_by: None,
                include_total: Some(false),
            };
            let page = session.table_page(&request).await.expect("page");
            let row = page.rows[0].clone();
            assert_eq!(row[2], serde_json::json!(65), "BIT shows its number");
            assert_eq!(row[3], JsonValue::String("2024-01-01".into()));
            assert_eq!(
                row[4],
                JsonValue::String("2024-01-01 00:00:00".into()),
                "a DATETIME at midnight keeps its time"
            );
            let workbench = session
                .run_query("SELECT flags, seen FROM prices", None)
                .await
                .expect("select");
            assert_eq!(workbench.rows[0][0], serde_json::json!(65));

            // 1.5 is what the column already holds, so the server changes
            // nothing; the row still matched and is not a conflict.
            let mut changes = row.clone();
            changes[1] = JsonValue::String("1.5".into());
            let result = session
                .apply_mutations(&MutationBatch {
                    profile_id: Uuid::nil(),
                    database: database.clone(),
                    schema: database.clone(),
                    table: "prices".into(),
                    mutations: vec![RowMutation {
                        original: row.clone(),
                        changes,
                        primary_key: vec![row[0].clone()],
                        xmin: None,
                        deleted: false,
                        inserted: false,
                    }],
                })
                .await
                .expect("mutation");
            assert_eq!((result.applied, result.conflicts.len()), (1, 0));
            let page = session.table_page(&request).await.expect("page");
            let mut flagged = page.rows[0].clone();
            flagged[2] = JsonValue::String("66".into());
            let result = session
                .apply_mutations(&MutationBatch {
                    profile_id: Uuid::nil(),
                    database: database.clone(),
                    schema: database.clone(),
                    table: "prices".into(),
                    mutations: vec![RowMutation {
                        original: page.rows[0].clone(),
                        changes: flagged,
                        primary_key: vec![row[0].clone()],
                        xmin: None,
                        deleted: false,
                        inserted: false,
                    }],
                })
                .await
                .expect("mutation");
            assert_eq!((result.applied, result.conflicts.len()), (1, 0));
            let page = session.table_page(&request).await.expect("page");
            assert_eq!(
                page.rows[0][2],
                serde_json::json!(66),
                "BIT saves as a number"
            );

            session.close().await;
            admin
                .run_query(&format!("DROP DATABASE {database}"), None)
                .await
                .expect("cleanup");
            admin.close().await;
        }

        #[tokio::test]
        async fn inserts_fill_defaults_and_report_auto_increment_rows() {
            let Some(admin) = profile("mysql", false) else {
                return;
            };
            let database = format!("dbm_test_{}", Uuid::new_v4().simple());
            let admin = MysqlSession::connect(admin, None).await.expect("connect");
            admin
                .run_query(&format!("CREATE DATABASE {database}"), None)
                .await
                .expect("create database");
            let session = MysqlSession::connect(profile(&database, false).expect("profile"), None)
                .await
                .expect("connect to test database");
            session
                .run_query(
                    "CREATE TABLE notes (
                         id BIGINT AUTO_INCREMENT PRIMARY KEY,
                         label VARCHAR(20) NOT NULL DEFAULT 'untitled',
                         body TEXT
                     )",
                    None,
                )
                .await
                .expect("create table");
            let insert = |values: Vec<JsonValue>| RowMutation {
                original: vec![JsonValue::Null; 3],
                changes: values,
                primary_key: Vec::new(),
                xmin: None,
                deleted: false,
                inserted: true,
            };
            let result = session
                .apply_mutations(&MutationBatch {
                    profile_id: Uuid::nil(),
                    database: database.clone(),
                    schema: database.clone(),
                    table: "notes".into(),
                    mutations: vec![
                        insert(vec![
                            JsonValue::Null,
                            JsonValue::from("first"),
                            JsonValue::from("a\\b"),
                        ]),
                        insert(vec![JsonValue::from("9"), JsonValue::Null, JsonValue::Null]),
                        insert(vec![JsonValue::Null; 3]),
                    ],
                })
                .await
                .expect("inserts");
            assert_eq!((result.applied, result.conflicts.len()), (3, 0));
            let rows = session
                .run_query("SELECT id, label, body FROM notes ORDER BY id", None)
                .await
                .expect("select")
                .rows;
            assert_eq!(
                rows,
                vec![
                    vec![
                        serde_json::json!("1"),
                        serde_json::json!("first"),
                        serde_json::json!("a\\b")
                    ],
                    vec![
                        serde_json::json!("9"),
                        serde_json::json!("untitled"),
                        JsonValue::Null
                    ],
                    vec![
                        serde_json::json!("10"),
                        serde_json::json!("untitled"),
                        JsonValue::Null
                    ],
                ]
            );
            admin
                .run_query(&format!("DROP DATABASE {database}"), None)
                .await
                .expect("cleanup");
            admin.close().await;
        }
    }
}
