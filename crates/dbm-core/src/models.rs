use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::error::{AppError, AppResult};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DatabaseEngine {
    #[default]
    Postgres,
    Mysql,
    Redis,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TlsMode {
    Disabled,
    #[default]
    Preferred,
    Required,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SshConfig {
    pub host: String,
    pub port: u16,
    pub username: String,
    pub private_key_path: Option<String>,
    pub use_agent: bool,
    pub password_auth: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionProfile {
    pub id: Uuid,
    pub name: String,
    pub color: Option<String>,
    #[serde(default)]
    pub engine: DatabaseEngine,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub default_database: String,
    pub tls_mode: TlsMode,
    pub ca_cert_path: Option<String>,
    pub ssh: Option<SshConfig>,
    pub read_only: bool,
    #[serde(default = "default_open_on_startup")]
    pub open_on_startup: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl ConnectionProfile {
    pub fn validate(&self) -> AppResult<()> {
        if self.name.is_empty() || self.host.is_empty() {
            return Err(AppError::InvalidInput(
                "name, host, and username are required".into(),
            ));
        }
        if self.engine != DatabaseEngine::Redis && self.username.is_empty() {
            return Err(AppError::InvalidInput(
                "name, host, and username are required".into(),
            ));
        }
        if self.engine == DatabaseEngine::Redis {
            parse_redis_database(&self.default_database)?;
        } else if self.default_database.is_empty() {
            return Err(AppError::InvalidInput("database is required".into()));
        }
        if self.port == 0 {
            return Err(AppError::InvalidInput(
                "port must be between 1 and 65535".into(),
            ));
        }
        Ok(())
    }
}

/// Largest integer a JavaScript number represents exactly (`Number.MAX_SAFE_INTEGER`).
const MAX_SAFE_JSON_INTEGER: u64 = (1 << 53) - 1;

/// Serializes an integer for the UI, falling back to a string when a JavaScript
/// number would round it (for example, 64-bit snowflake IDs).
pub fn json_integer(value: i64) -> Value {
    if value.unsigned_abs() <= MAX_SAFE_JSON_INTEGER {
        Value::from(value)
    } else {
        Value::String(value.to_string())
    }
}

pub fn json_unsigned(value: u64) -> Value {
    if value <= MAX_SAFE_JSON_INTEGER {
        Value::from(value)
    } else {
        Value::String(value.to_string())
    }
}

/// Escapes `LIKE` wildcards so filters match the user's text literally. Pair
/// the pattern with `ESCAPE '!'`, which behaves the same in PostgreSQL and MySQL.
pub fn escape_like(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for character in value.chars() {
        if matches!(character, '!' | '%' | '_') {
            escaped.push('!');
        }
        escaped.push(character);
    }
    escaped
}

/// Streams the lowercased words of each statement in a PostgreSQL or MySQL
/// script without allocating `Vec<char>` or materializing every token.
/// `on_word(word, starts_statement)` is called for each token and may return
/// `true` to stop scanning early. When `inspect_strings` is false, quoted
/// literal contents are skipped in O(bytes) without copying into `string_buf`.
fn scan_sql_words(
    engine: DatabaseEngine,
    sql: &str,
    inspect_strings: bool,
    mut on_word: impl FnMut(&str, bool) -> bool,
) {
    const READ_ONLY_LEN: usize = b"read_only".len();
    const MAX_STRING_CAPTURE: usize = 256;

    let mysql = engine == DatabaseEngine::Mysql;
    let bytes = sql.as_bytes();
    let mut index = 0usize;
    let mut starts_statement = true;
    let mut word = String::new();
    let mut string_buf = String::new();

    let next_char = |at: usize| -> Option<(char, usize)> {
        let &byte = bytes.get(at)?;
        if byte < 0x80 {
            Some((byte as char, 1))
        } else {
            sql.get(at..)?.chars().next().map(|ch| (ch, ch.len_utf8()))
        }
    };

    while index < bytes.len() {
        let Some((character, char_len)) = next_char(index) else {
            break;
        };
        if character.is_alphanumeric() || character == '_' || (character == '$' && !word.is_empty())
        {
            if character.is_ascii() {
                word.push(character.to_ascii_lowercase());
            } else {
                word.extend(character.to_lowercase());
            }
            index += char_len;
            continue;
        }
        let escape_string = !mysql && character == '\'' && word == "e";
        if escape_string {
            word.clear();
        }
        if !word.is_empty() {
            let stop = on_word(&word, starts_statement);
            word.clear();
            starts_statement = false;
            if stop {
                return;
            }
        }
        let next = bytes.get(index + char_len).copied();
        match character {
            ';' => {
                starts_statement = true;
                index += 1;
            }
            '-' if next == Some(b'-')
                && (!mysql
                    || next_char(index + 2)
                        .is_none_or(|(after, _)| after.is_whitespace() || after.is_control())) =>
            {
                index += 2;
                while index < bytes.len() && bytes[index] != b'\n' {
                    index += 1;
                }
            }
            '#' if mysql => {
                index += 1;
                while index < bytes.len() && bytes[index] != b'\n' {
                    index += 1;
                }
            }
            '/' if next == Some(b'*') => {
                let b2 = bytes.get(index + 2).copied();
                let b3 = bytes.get(index + 3).copied();
                let executable =
                    mysql && (b2 == Some(b'!') || (b2 == Some(b'M') && b3 == Some(b'!')));
                if executable {
                    // MySQL and MariaDB run the text of `/*!50000 ... */`. Skip
                    // the marker and version; `*/` is then plain punctuation.
                    index += if b2 == Some(b'M') { 4 } else { 3 };
                    while bytes.get(index).is_some_and(u8::is_ascii_digit) {
                        index += 1;
                    }
                    continue;
                }
                // PostgreSQL block comments nest; MySQL's do not.
                let mut depth = 0usize;
                while index < bytes.len() {
                    if bytes[index] == b'/' && bytes.get(index + 1) == Some(&b'*') {
                        depth += 1;
                        index += 2;
                        if mysql {
                            depth = 1;
                        }
                    } else if bytes[index] == b'*' && bytes.get(index + 1) == Some(&b'/') {
                        depth -= 1;
                        index += 2;
                        if depth == 0 {
                            break;
                        }
                    } else {
                        index += 1;
                    }
                }
            }
            '\'' | '"' | '`' => {
                let quote = character;
                let quote_byte = quote as u8;
                let backslash_escapes = escape_string || (mysql && quote != '`');
                let is_string = quote == '\'' || (mysql && quote == '"');
                let is_quoted_ident = (!mysql && quote == '"') || (mysql && quote == '`');
                let inspect_contents = inspect_strings && (is_string || is_quoted_ident);
                string_buf.clear();
                let mut overflowed = false;
                let mut tail = [0u8; READ_ONLY_LEN];
                let mut tail_len = 0usize;
                let mut push_inspected = |ch: char| {
                    if !overflowed {
                        if string_buf.len() + ch.len_utf8() <= MAX_STRING_CAPTURE {
                            string_buf.push(ch);
                        } else {
                            overflowed = true;
                            for b in string_buf.trim_end().bytes() {
                                if tail_len < READ_ONLY_LEN {
                                    tail[tail_len] = b;
                                    tail_len += 1;
                                } else {
                                    tail.copy_within(1.., 0);
                                    tail[READ_ONLY_LEN - 1] = b;
                                }
                            }
                            string_buf.clear();
                        }
                    }
                    if overflowed && !ch.is_whitespace() {
                        let mut enc = [0u8; 4];
                        for &b in ch.encode_utf8(&mut enc).as_bytes() {
                            if tail_len < READ_ONLY_LEN {
                                tail[tail_len] = b;
                                tail_len += 1;
                            } else {
                                tail.copy_within(1.., 0);
                                tail[READ_ONLY_LEN - 1] = b;
                            }
                        }
                    }
                };
                index += 1;
                if !inspect_contents {
                    while index < bytes.len() {
                        let byte = bytes[index];
                        if backslash_escapes && byte == b'\\' {
                            index += 1;
                            if let Some((_, elen)) = next_char(index) {
                                index += elen;
                            }
                        } else if byte == quote_byte {
                            if bytes.get(index + 1) == Some(&quote_byte) {
                                index += 2;
                            } else {
                                index += 1;
                                break;
                            }
                        } else {
                            index += 1;
                        }
                    }
                } else {
                    while index < bytes.len() {
                        let Some((current, len)) = next_char(index) else {
                            break;
                        };
                        if backslash_escapes && current == '\\' {
                            index += 1;
                            if let Some((escaped, elen)) = next_char(index) {
                                push_inspected(escaped);
                                index += elen;
                            }
                        } else if current == quote {
                            if bytes.get(index + 1) == Some(&quote_byte) {
                                push_inspected(quote);
                                index += 2;
                            } else {
                                index += 1;
                                break;
                            }
                        } else {
                            push_inspected(current);
                            index += len;
                        }
                    }
                }
                let stop = if !inspect_contents {
                    let mut q = [0u8; 4];
                    on_word(quote.encode_utf8(&mut q), starts_statement)
                } else if overflowed {
                    if tail_len == READ_ONLY_LEN && tail.eq_ignore_ascii_case(b"read_only") {
                        on_word("read_only", starts_statement)
                    } else {
                        let mut q = [0u8; 4];
                        on_word(quote.encode_utf8(&mut q), starts_statement)
                    }
                } else {
                    let trimmed = string_buf.trim();
                    let trimmed_bytes = trimmed.as_bytes();
                    let emitted_read_only = trimmed_bytes.len() >= READ_ONLY_LEN
                        && trimmed_bytes[trimmed_bytes.len() - READ_ONLY_LEN..]
                            .eq_ignore_ascii_case(b"read_only");
                    if emitted_read_only {
                        let lowered = trimmed.to_lowercase();
                        on_word(&lowered, starts_statement)
                    } else {
                        let mut q = [0u8; 4];
                        on_word(quote.encode_utf8(&mut q), starts_statement)
                    }
                };
                starts_statement = false;
                if stop {
                    return;
                }
            }
            '$' if !mysql && next.is_none_or(|b| !b.is_ascii_digit()) => {
                // A PostgreSQL dollar-quote delimiter such as `$$` or `$body$`.
                // Its body stays visible so `DO` blocks are checked too.
                let mut end = index + 1;
                while let Some((tag, tlen)) = next_char(end) {
                    if tag.is_alphanumeric() || tag == '_' {
                        end += tlen;
                    } else {
                        break;
                    }
                }
                index = if bytes.get(end) == Some(&b'$') {
                    end + 1
                } else {
                    index + 1
                };
            }
            _ => index += char_len,
        }
    }
    if !word.is_empty() {
        let _ = on_word(&word, starts_statement);
    }
}

/// Whether a read-only profile must refuse `sql`: any statement starts with a
/// writing keyword or would switch the session back to read-write.
pub(crate) fn is_mutating_sql(engine: DatabaseEngine, sql: &str) -> bool {
    let mysql = engine == DatabaseEngine::Mysql;
    let mut mutating = false;
    let mut prev_read = false;
    let mut prev_reset_or_discard = false;
    let mut changes_setting = false;
    let mut saw_read_only = false;

    scan_sql_words(engine, sql, true, |word, starts_statement| {
        if starts_statement {
            prev_read = false;
            prev_reset_or_discard = false;
            changes_setting = false;
            saw_read_only = false;
            if matches!(
                word,
                "insert"
                    | "update"
                    | "delete"
                    | "alter"
                    | "drop"
                    | "truncate"
                    | "create"
                    | "grant"
                    | "revoke"
            ) || (mysql && word == "replace")
            {
                mutating = true;
                return true;
            }
        }
        if (prev_read && word == "write") || (prev_reset_or_discard && word == "all") {
            mutating = true;
            return true;
        }
        if matches!(word, "set" | "reset" | "set_config") {
            changes_setting = true;
        }
        if word.ends_with("read_only") {
            saw_read_only = true;
        }
        if changes_setting && saw_read_only {
            mutating = true;
            return true;
        }
        prev_read = word == "read";
        prev_reset_or_discard = matches!(word, "reset" | "discard");
        false
    });
    mutating
}

/// The lowercased words of each statement in a PostgreSQL or MySQL script,
/// for the read-only profile guard tests.
#[cfg(test)]
pub(crate) fn sql_statement_words(engine: DatabaseEngine, sql: &str) -> Vec<Vec<String>> {
    let mut statements: Vec<Vec<String>> = Vec::new();
    scan_sql_words(engine, sql, true, |word, starts_statement| {
        if starts_statement || statements.is_empty() {
            statements.push(Vec::new());
        }
        if let Some(current) = statements.last_mut() {
            current.push(word.to_owned());
        }
        false
    });
    statements
}

/// Whether a statement would undo the server-side read-only mode of a
/// read-only profile's session, letting later statements write:
/// `BEGIN READ WRITE`, `SET SESSION CHARACTERISTICS AS TRANSACTION READ WRITE`,
/// `SET transaction_read_only = 0`, `RESET ALL`, `DISCARD ALL`, or
/// `set_config('default_transaction_read_only', ...)`.
#[cfg(test)]
pub(crate) fn reenables_writes(words: &[String]) -> bool {
    let pair = |first: &str, second: &str| {
        words
            .windows(2)
            .any(|pair| pair[0] == first && pair[1] == second)
    };
    let changes_setting = words
        .iter()
        .any(|word| matches!(word.as_str(), "set" | "reset" | "set_config"));
    pair("read", "write")
        || pair("reset", "all")
        || pair("discard", "all")
        || (changes_setting && words.iter().any(|word| word.ends_with("read_only")))
}

pub fn parse_redis_database(value: &str) -> AppResult<i64> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(AppError::InvalidInput(
            "Redis database index is required".into(),
        ));
    }
    let db = trimmed.parse::<i64>().map_err(|_| {
        AppError::InvalidInput("Redis database must be a non-negative integer".into())
    })?;
    if db < 0 {
        return Err(AppError::InvalidInput(
            "Redis database must be a non-negative integer".into(),
        ));
    }
    Ok(db)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveProfileInput {
    pub id: Option<Uuid>,
    pub name: String,
    pub color: Option<String>,
    #[serde(default)]
    pub engine: DatabaseEngine,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub default_database: String,
    #[serde(default)]
    pub tls_mode: TlsMode,
    pub ca_cert_path: Option<String>,
    pub ssh: Option<SshConfig>,
    #[serde(default)]
    pub read_only: bool,
    #[serde(default = "default_open_on_startup")]
    pub open_on_startup: bool,
    pub password: Option<String>,
}

fn default_open_on_startup() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileSummary {
    pub profile: ConnectionProfile,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DatabaseRef {
    pub name: String,
    pub is_template: bool,
    pub is_connectable: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceInfo {
    pub profile: ConnectionProfile,
    pub databases: Vec<DatabaseRef>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SchemaNode {
    pub name: String,
    pub kind: String,
    pub schema: Option<String>,
    pub table: Option<String>,
    pub children: Vec<SchemaNode>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TableColumn {
    pub name: String,
    pub data_type: String,
    pub nullable: bool,
    pub default_value: Option<String>,
    pub ordinal: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TableMetadata {
    pub schema: String,
    pub table: String,
    pub columns: Vec<TableColumn>,
    pub primary_key: Vec<String>,
    pub has_xmin: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompletionColumn {
    pub name: String,
    pub data_type: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompletionTable {
    pub schema: String,
    pub name: String,
    /// `"table"`, `"view"`, or `"key"` (for Redis).
    pub kind: String,
    pub columns: Vec<CompletionColumn>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompletionForeignKey {
    pub from_schema: String,
    pub from_table: String,
    pub from_columns: Vec<String>,
    pub to_schema: String,
    pub to_table: String,
    pub to_columns: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompletionCatalog {
    pub schemas: Vec<String>,
    /// Unqualified resolution order (PostgreSQL `search_path`, active MySQL database).
    pub default_schemas: Vec<String>,
    pub tables: Vec<CompletionTable>,
    #[serde(default)]
    pub foreign_keys: Vec<CompletionForeignKey>,
}

impl CompletionCatalog {
    /// Seeds a completion catalog from the sidebar schema tree (schemas,
    /// tables/views, or Redis keys) before or without column metadata.
    pub fn from_schema_tree(nodes: &[SchemaNode]) -> Self {
        let mut schemas = Vec::new();
        let mut tables = Vec::new();
        fn visit(
            nodes: &[SchemaNode],
            schemas: &mut Vec<String>,
            tables: &mut Vec<CompletionTable>,
        ) {
            for node in nodes {
                match node.kind.as_str() {
                    "schema" => {
                        if let Some(schema) = &node.schema
                            && schema != "keys"
                            && !schemas.contains(schema)
                        {
                            schemas.push(schema.clone());
                        }
                    }
                    "table" | "view" | "key" => {
                        if let (Some(schema), Some(table)) = (&node.schema, &node.table) {
                            if schema == "keys" && table == "all" {
                                continue;
                            }
                            tables.push(CompletionTable {
                                schema: schema.clone(),
                                name: table.clone(),
                                kind: node.kind.clone(),
                                columns: Vec::new(),
                            });
                        }
                    }
                    _ => {}
                }
                visit(&node.children, schemas, tables);
            }
        }
        visit(nodes, &mut schemas, &mut tables);
        let default_schemas = if schemas.iter().any(|s| s == "public") {
            vec!["public".to_owned()]
        } else {
            schemas.first().cloned().into_iter().collect()
        };
        Self {
            schemas,
            default_schemas,
            tables,
            foreign_keys: Vec::new(),
        }
    }

    /// Updates or inserts one table's columns from an already-loaded [`TableMetadata`].
    pub fn merge_table_metadata(&mut self, metadata: &TableMetadata) {
        let columns: Vec<CompletionColumn> = metadata
            .columns
            .iter()
            .map(|c| CompletionColumn {
                name: c.name.clone(),
                data_type: c.data_type.clone(),
            })
            .collect();
        if let Some(existing) = self
            .tables
            .iter_mut()
            .find(|t| t.schema == metadata.schema && t.name == metadata.table)
        {
            existing.columns = columns;
            return;
        }
        if !self.schemas.contains(&metadata.schema) {
            self.schemas.push(metadata.schema.clone());
        }
        self.tables.push(CompletionTable {
            schema: metadata.schema.clone(),
            name: metadata.table.clone(),
            kind: "table".into(),
            columns,
        });
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FilterOperator {
    Equals,
    NotEquals,
    Contains,
    StartsWith,
    EndsWith,
    GreaterThan,
    GreaterThanOrEqual,
    LessThan,
    LessThanOrEqual,
    In,
    NotIn,
    IsNull,
    IsNotNull,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FilterCondition {
    pub column: String,
    pub operator: FilterOperator,
    pub value: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrderSpec {
    pub column: String,
    pub descending: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TablePageRequest {
    pub profile_id: Uuid,
    pub schema: String,
    pub table: String,
    pub offset: u32,
    pub limit: u32,
    pub filters: Vec<FilterCondition>,
    pub order_by: Option<OrderSpec>,
    pub include_total: Option<bool>,
}

/// The most rows a table page counts exactly. Counting every row of a large
/// table on each page, sort, and filter kept the page waiting for the count.
pub const COUNTED_ROWS_LIMIT: u64 = 100_000;

/// A row count for a table page: exact up to `limit` (the adapters pass
/// [`COUNTED_ROWS_LIMIT`]), else `estimate` when it is plausible, else
/// unknown. Returns the total and whether it is an estimate.
pub fn page_total(counted: Option<u64>, estimate: Option<u64>, limit: u64) -> (Option<u64>, bool) {
    match counted {
        Some(counted) if counted <= limit => (Some(counted), false),
        // More rows than the limit were just seen, so a smaller estimate is
        // stale (never analyzed, or the table grew).
        Some(_) => match estimate.filter(|estimate| *estimate > limit) {
            Some(estimate) => (Some(estimate), true),
            None => (None, false),
        },
        None => (None, false),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TablePage {
    pub metadata: TableMetadata,
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Value>>,
    /// Rows matching the filters, when known. SQL tables are counted only up
    /// to [`COUNTED_ROWS_LIMIT`]; beyond it this is the database's estimate
    /// for an unfiltered table, or `None`.
    pub total_rows: Option<u64>,
    /// `total_rows` is an estimate, to be shown as "~N".
    #[serde(default)]
    pub total_is_estimate: bool,
    pub offset: u32,
    pub limit: u32,
    pub has_more: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RowMutation {
    pub original: Vec<Value>,
    pub changes: Vec<Value>,
    pub primary_key: Vec<Value>,
    pub xmin: Option<String>,
    pub deleted: bool,
    /// A new row for a PostgreSQL or MySQL table: every non-NULL value in
    /// `changes` is inserted, primary key included, and columns left NULL take
    /// their default. `original`, `primary_key` and `xmin` are unused.
    #[serde(default)]
    pub inserted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MutationBatch {
    pub profile_id: Uuid,
    /// The database the table was opened on, captured before queueing a write.
    pub database: String,
    pub schema: String,
    pub table: String,
    pub mutations: Vec<RowMutation>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MutationResult {
    pub applied: usize,
    pub conflicts: Vec<Vec<Value>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueryRequest {
    pub profile_id: Uuid,
    pub sql: String,
    pub max_rows: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueryColumn {
    pub name: String,
    pub data_type: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EditableQueryResult {
    /// Metadata for the single backing table whose rows the query returned.
    pub metadata: TableMetadata,
    /// For each column in [`QueryResponse::columns`], the index into
    /// `metadata.columns` when that result column maps unambiguously to a real
    /// column of the backing table, or `None` for computed or duplicate columns.
    pub column_mapping: Vec<Option<usize>>,
}

impl EditableQueryResult {
    /// Whether result column `result_col` is part of the backing table's primary key.
    pub fn is_primary_key_result_column(&self, result_col: usize) -> bool {
        self.column_mapping
            .get(result_col)
            .copied()
            .flatten()
            .and_then(|table_col| self.metadata.columns.get(table_col))
            .is_some_and(|col| self.metadata.primary_key.contains(&col.name))
    }

    /// Whether result column `result_col` maps to a writable non-PK table column.
    pub fn is_editable_result_column(&self, result_col: usize) -> bool {
        if self.metadata.primary_key.is_empty() {
            return false;
        }
        self.column_mapping
            .get(result_col)
            .copied()
            .flatten()
            .and_then(|table_col| self.metadata.columns.get(table_col))
            .is_some_and(|col| !self.metadata.primary_key.contains(&col.name))
    }

    /// Builds a [`TablePage`] shaped to the query's displayed columns so the
    /// table grid, inline editor, row inspector, and staged-change preview can
    /// edit the query's rows directly.
    pub fn synthetic_table_page(
        &self,
        columns: &[QueryColumn],
        rows: Vec<Vec<Value>>,
    ) -> TablePage {
        let mut synthetic_columns = Vec::with_capacity(columns.len());
        let mut primary_key = Vec::with_capacity(self.metadata.primary_key.len());
        for (index, qcol) in columns.iter().enumerate() {
            let mapped = self
                .column_mapping
                .get(index)
                .copied()
                .flatten()
                .and_then(|table_col| self.metadata.columns.get(table_col));
            let col = match mapped {
                Some(table_col) => TableColumn {
                    name: qcol.name.clone(),
                    data_type: table_col.data_type.clone(),
                    nullable: table_col.nullable,
                    default_value: table_col.default_value.clone(),
                    ordinal: (index + 1) as i32,
                },
                None => TableColumn {
                    name: qcol.name.clone(),
                    data_type: qcol.data_type.clone(),
                    nullable: true,
                    default_value: None,
                    ordinal: (index + 1) as i32,
                },
            };
            synthetic_columns.push(col);
        }
        for pk_name in &self.metadata.primary_key {
            if let Some(table_col) = self
                .metadata
                .columns
                .iter()
                .position(|c| &c.name == pk_name)
                && let Some(res_col) = self
                    .column_mapping
                    .iter()
                    .position(|mapped| *mapped == Some(table_col))
                && let Some(qcol) = columns.get(res_col)
            {
                primary_key.push(qcol.name.clone());
            }
        }
        let row_count = rows.len();
        TablePage {
            metadata: TableMetadata {
                schema: self.metadata.schema.clone(),
                table: self.metadata.table.clone(),
                columns: synthetic_columns,
                primary_key,
                has_xmin: false,
            },
            columns: columns.iter().map(|c| c.name.clone()).collect(),
            rows,
            total_rows: Some(row_count as u64),
            total_is_estimate: false,
            offset: 0,
            limit: (row_count as u32).max(1),
            has_more: false,
        }
    }

    /// Maps a staged edit in query-result column order into a [`RowMutation`]
    /// in backing-table column order. Unselected table columns keep identical
    /// `Null` values in both `original` and `changes`, so `apply_mutations`
    /// only updates columns that actually changed.
    pub fn to_row_mutation(
        &self,
        original: &[Value],
        changes: &[Value],
        deleted: bool,
    ) -> RowMutation {
        let len = self.metadata.columns.len();
        let mut table_original = vec![Value::Null; len];
        let mut table_changes = vec![Value::Null; len];
        for (res_col, mapped) in self.column_mapping.iter().enumerate() {
            if let Some(table_col) = *mapped
                && table_col < len
            {
                table_original[table_col] = original.get(res_col).cloned().unwrap_or(Value::Null);
                table_changes[table_col] = changes.get(res_col).cloned().unwrap_or(Value::Null);
            }
        }
        let primary_key = self
            .metadata
            .primary_key
            .iter()
            .filter_map(|pk_name| {
                self.metadata
                    .columns
                    .iter()
                    .position(|c| &c.name == pk_name)
                    .map(|table_col| table_original[table_col].clone())
            })
            .collect();
        RowMutation {
            original: table_original,
            changes: table_changes,
            primary_key,
            xmin: None,
            deleted,
            inserted: false,
        }
    }
}

/// Whether `sql` is a single read-only query (`SELECT`, `TABLE`, or non-mutating
/// `WITH`) whose returned rows can safely be edited against their source table.
pub(crate) fn is_editable_query_sql(engine: DatabaseEngine, sql: &str) -> bool {
    let mut statement_count = 0usize;
    let mut valid = true;
    scan_sql_words(engine, sql, false, |word, starts_statement| {
        if starts_statement {
            statement_count += 1;
            if statement_count > 1 || !matches!(word, "select" | "table" | "with") {
                valid = false;
                return true;
            }
        } else if matches!(word, "insert" | "update" | "delete" | "merge") {
            valid = false;
            return true;
        }
        false
    });
    statement_count == 1 && valid
}

/// Validates that a single-table query result includes all primary key columns,
/// has no NULL or duplicate primary key values across its returned rows, and
/// clears mappings for duplicated non-PK columns so edits stay unambiguous.
pub(crate) fn build_editable_query_result(
    metadata: TableMetadata,
    mut column_mapping: Vec<Option<usize>>,
    rows: &[Vec<Value>],
) -> Option<EditableQueryResult> {
    if metadata.primary_key.is_empty() {
        return None;
    }
    let mut counts = vec![0usize; metadata.columns.len()];
    for table_col in column_mapping.iter().flatten() {
        if let Some(slot) = counts.get_mut(*table_col) {
            *slot += 1;
        }
    }
    let pk_table_cols: Vec<usize> = metadata
        .primary_key
        .iter()
        .map(|pk_name| metadata.columns.iter().position(|c| &c.name == pk_name))
        .collect::<Option<Vec<_>>>()?;
    let mut pk_res_cols = Vec::with_capacity(pk_table_cols.len());
    for &pk_table_col in &pk_table_cols {
        let res_col = column_mapping
            .iter()
            .position(|mapped| *mapped == Some(pk_table_col))?;
        pk_res_cols.push(res_col);
    }
    for mapping in &mut column_mapping {
        if let Some(table_col) = *mapping
            && counts.get(table_col).copied().unwrap_or(0) > 1
            && !pk_table_cols.contains(&table_col)
        {
            *mapping = None;
        }
    }
    // Every returned row must have a non-NULL, unique primary key tuple (guards
    // against LEFT JOIN NULL rows and 1-to-many JOIN duplicates). Hash and
    // compare borrowed row slices directly so 10k-row SELECTs allocate zero
    // per-row Vecs or JSON strings.
    #[derive(Clone, Copy)]
    struct RowPk<'a> {
        row: &'a [Value],
        cols: &'a [usize],
    }

    fn hash_json_value<H: std::hash::Hasher>(value: &Value, state: &mut H) {
        use std::hash::Hash;
        std::mem::discriminant(value).hash(state);
        match value {
            Value::Null => {}
            Value::Bool(b) => b.hash(state),
            Value::Number(n) => n.hash(state),
            Value::String(s) => s.hash(state),
            Value::Array(items) => {
                items.len().hash(state);
                for item in items {
                    hash_json_value(item, state);
                }
            }
            Value::Object(map) => {
                map.len().hash(state);
                for (k, v) in map {
                    k.hash(state);
                    hash_json_value(v, state);
                }
            }
        }
    }

    impl PartialEq for RowPk<'_> {
        fn eq(&self, other: &Self) -> bool {
            self.cols.iter().all(|&col| self.row[col] == other.row[col])
        }
    }

    impl Eq for RowPk<'_> {}

    impl std::hash::Hash for RowPk<'_> {
        fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
            for &col in self.cols {
                hash_json_value(&self.row[col], state);
            }
        }
    }

    let mut seen_pks = std::collections::HashSet::with_capacity(rows.len());
    for row in rows {
        for &res_col in &pk_res_cols {
            let value = row.get(res_col)?;
            if value.is_null() {
                return None;
            }
        }
        if !seen_pks.insert(RowPk {
            row,
            cols: &pk_res_cols,
        }) {
            return None;
        }
    }
    Some(EditableQueryResult {
        metadata,
        column_mapping,
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueryResponse {
    pub columns: Vec<QueryColumn>,
    pub rows: Vec<Vec<Value>>,
    pub row_count: usize,
    pub affected_rows: Option<u64>,
    pub duration_ms: u128,
    pub truncated: bool,
    pub notices: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub editable: Option<EditableQueryResult>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueryHistoryEntry {
    pub id: Uuid,
    pub profile_id: Uuid,
    pub database: String,
    pub sql: String,
    pub executed_at: DateTime<Utc>,
    pub duration_ms: u128,
    pub success: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reenables(engine: DatabaseEngine, sql: &str) -> bool {
        sql_statement_words(engine, sql)
            .iter()
            .any(|words| reenables_writes(words))
    }

    #[test]
    fn statement_words_skip_comments_and_literals() {
        assert_eq!(
            sql_statement_words(
                DatabaseEngine::Postgres,
                "/* a /* nested */ note */ SELECT 'x;y' AS \"read write\"; -- tail\n DELETE FROM t"
            ),
            vec![vec!["select", "'", "as", "\""], vec!["delete", "from", "t"],]
        );
        assert_eq!(
            sql_statement_words(DatabaseEngine::Mysql, "# note\nSELECT 1--1, 'it\\'s'"),
            vec![vec!["select", "1", "1", "'"]]
        );
        assert_eq!(
            sql_statement_words(DatabaseEngine::Postgres, "SELECT E'\\'; DELETE'"),
            vec![vec!["select", "'"]]
        );
    }

    #[test]
    fn read_only_guard_catches_statements_that_reenable_writes() {
        use DatabaseEngine::{Mysql, Postgres};
        for sql in [
            "BEGIN READ WRITE",
            "begin   isolation level serializable,\n read\twrite",
            "START TRANSACTION READ WRITE",
            "SET SESSION CHARACTERISTICS AS TRANSACTION READ WRITE",
            "SET TRANSACTION READ /* sneaky */ WRITE",
            "SET default_transaction_read_only = off",
            "set session default_transaction_read_only to false",
            "SET LOCAL transaction_read_only = off",
            "RESET default_transaction_read_only",
            "RESET ALL",
            "DISCARD ALL",
            "SELECT 1; RESET ALL",
            "SELECT set_config('default_transaction_read_only', 'off', false)",
            "DO $$ BEGIN SET SESSION CHARACTERISTICS AS TRANSACTION READ WRITE; END $$",
            "/* note */ discard all",
            "SET \"default_transaction_read_only\" = off",
        ] {
            assert!(reenables(Postgres, sql), "{sql}");
        }
        for sql in [
            "SET SESSION TRANSACTION READ WRITE",
            "SET transaction_read_only = 0",
            "SET @@session.transaction_read_only = OFF",
            "SET @@SESSION.`transaction_read_only` = 0",
            "SET SESSION tx_read_only = 0",
            "START TRANSACTION READ WRITE",
            "/*!40101 SET SESSION TRANSACTION READ WRITE */",
            "SELECT 1; SET transaction_read_only=0",
        ] {
            assert!(reenables(Mysql, sql), "{sql}");
        }
        for (engine, sql) in [
            (Postgres, "SELECT * FROM users"),
            (Postgres, "SHOW default_transaction_read_only"),
            (Postgres, "SELECT current_setting('transaction_read_only')"),
            (
                Postgres,
                "SET SESSION CHARACTERISTICS AS TRANSACTION READ ONLY",
            ),
            (Postgres, "BEGIN READ ONLY"),
            (Postgres, "SELECT 'read write' -- read write\n"),
            (Postgres, "SET search_path = app"),
            (Mysql, "SELECT @@transaction_read_only"),
            (Mysql, "SET @x = 1"),
            (Mysql, "START TRANSACTION READ ONLY"),
            (Mysql, "SELECT 1 # read write"),
        ] {
            assert!(!reenables(engine, sql), "{sql}");
        }
    }

    #[test]
    fn large_integers_stay_exact_for_javascript() {
        assert_eq!(json_integer(42), Value::from(42));
        assert_eq!(
            json_integer(-9_007_199_254_740_991),
            Value::from(-9_007_199_254_740_991_i64)
        );
        assert_eq!(
            json_integer(1_234_567_890_123_456_789),
            Value::String("1234567890123456789".into())
        );
        assert_eq!(
            json_unsigned(u64::MAX),
            Value::String("18446744073709551615".into())
        );
    }

    #[test]
    fn page_totals_are_exact_up_to_the_limit_then_estimated_or_unknown() {
        // The count stops one past the limit, so `limit + 1` means "more".
        assert_eq!(page_total(Some(100), Some(7), 100), (Some(100), false));
        assert_eq!(page_total(Some(101), Some(5_000), 100), (Some(5_000), true));
        // A filtered table has no estimate; a stale one would undercount.
        assert_eq!(page_total(Some(101), None, 100), (None, false));
        assert_eq!(page_total(Some(101), Some(100), 100), (None, false));
        // Not counted (the caller did not ask, or the count failed).
        assert_eq!(page_total(None, Some(5_000), 100), (None, false));
    }

    #[test]
    fn like_wildcards_are_escaped() {
        assert_eq!(escape_like("100%_off!"), "100!%!_off!!");
        assert_eq!(escape_like("plain"), "plain");
    }

    #[test]
    fn editable_query_sql_allows_single_reads_and_rejects_writes_and_scripts() {
        use DatabaseEngine::{Mysql, Postgres};
        for sql in [
            "SELECT * FROM spaces WHERE name = 'Exploration Space'",
            "select id, name from spaces order by id desc limit 20;",
            "/* comment */ SELECT id, name FROM spaces WHERE id = 1",
            "TABLE spaces",
            "WITH active AS (SELECT * FROM spaces WHERE deleted_at IS NULL) SELECT * FROM active",
        ] {
            assert!(is_editable_query_sql(Postgres, sql), "{sql}");
            assert!(is_editable_query_sql(Mysql, sql), "{sql}");
        }
        for sql in [
            "DELETE FROM spaces WHERE id = 1 RETURNING *",
            "UPDATE spaces SET name = 'x' WHERE id = 1 RETURNING *",
            "INSERT INTO spaces (name) VALUES ('x') RETURNING *",
            "WITH d AS (DELETE FROM spaces WHERE id = 1 RETURNING *) SELECT * FROM d",
            "SELECT * FROM spaces; SELECT * FROM users;",
            "SHOW search_path",
        ] {
            assert!(!is_editable_query_sql(Postgres, sql), "{sql}");
        }
    }

    #[test]
    fn editable_query_result_validates_pk_and_maps_sparse_mutations() {
        use serde_json::json;
        let metadata = TableMetadata {
            schema: "public".into(),
            table: "spaces".into(),
            columns: vec![
                TableColumn {
                    name: "id".into(),
                    data_type: "bigint".into(),
                    nullable: false,
                    default_value: None,
                    ordinal: 1,
                },
                TableColumn {
                    name: "external_id".into(),
                    data_type: "text".into(),
                    nullable: false,
                    default_value: None,
                    ordinal: 2,
                },
                TableColumn {
                    name: "name".into(),
                    data_type: "text".into(),
                    nullable: false,
                    default_value: None,
                    ordinal: 3,
                },
            ],
            primary_key: vec!["id".into()],
            has_xmin: true,
        };
        // Missing PK column is rejected.
        assert!(
            build_editable_query_result(
                metadata.clone(),
                vec![Some(2)],
                &[vec![json!("Exploration Space")]]
            )
            .is_none()
        );
        // Duplicate PK rows (e.g. 1-to-many join) are rejected.
        assert!(
            build_editable_query_result(
                metadata.clone(),
                vec![Some(0), Some(2)],
                &[vec![json!(89), json!("A")], vec![json!(89), json!("B")]]
            )
            .is_none()
        );
        // NULL PK (e.g. LEFT JOIN) is rejected.
        assert!(
            build_editable_query_result(
                metadata.clone(),
                vec![Some(0), Some(2)],
                &[vec![Value::Null, json!("A")]]
            )
            .is_none()
        );
        // Aliased/reordered subset with a computed column succeeds.
        let rows = vec![vec![
            json!("Exploration Space"),
            json!(89),
            json!("EXPLORATION SPACE"),
        ]];
        let editable =
            build_editable_query_result(metadata, vec![Some(2), Some(0), None], &rows).unwrap();
        assert!(editable.is_editable_result_column(0));
        assert!(!editable.is_editable_result_column(1));
        assert!(editable.is_primary_key_result_column(1));
        assert!(!editable.is_editable_result_column(2));

        let qcols = vec![
            QueryColumn {
                name: "title".into(),
                data_type: "text".into(),
            },
            QueryColumn {
                name: "space_id".into(),
                data_type: "int8".into(),
            },
            QueryColumn {
                name: "upper_title".into(),
                data_type: "text".into(),
            },
        ];
        let page = editable.synthetic_table_page(&qcols, rows.clone());
        assert_eq!(page.metadata.primary_key, vec!["space_id"]);
        assert_eq!(page.metadata.columns[0].name, "title");
        assert_eq!(page.metadata.columns[1].data_type, "bigint");

        let mutation = editable.to_row_mutation(
            &rows[0],
            &[
                json!("Renamed Space"),
                json!(89),
                json!("EXPLORATION SPACE"),
            ],
            false,
        );
        assert_eq!(mutation.primary_key, vec![json!(89)]);
        assert_eq!(
            mutation.original,
            vec![json!(89), Value::Null, json!("Exploration Space")]
        );
        assert_eq!(
            mutation.changes,
            vec![json!(89), Value::Null, json!("Renamed Space")]
        );
        assert_eq!(mutation.xmin, None);
    }
}
