//! Schema-aware SQL and Redis completion shared by all desktop editors.
//!
//! Operates purely on in-memory text and [`CompletionCatalog`] with zero
//! network I/O so keystrokes stay instantaneous. Offsets are UTF-8 byte
//! offsets into the editor text.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::models::{CompletionCatalog, CompletionColumn, CompletionTable, DatabaseEngine};
use crate::sql_text::{
    REDIS_COMMANDS, Range, SQL_KEYWORDS, Segment, floor_char_boundary, statement_ranges,
    visit_sql_segments,
};

const MAX_DOT_ITEMS: usize = 100;
const MAX_GENERAL_ITEMS: usize = 50;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CompletionKind {
    Column,
    Table,
    View,
    Schema,
    Alias,
    Keyword,
    Function,
    Key,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompletionItem {
    /// Text shown in the popup list (e.g. `"email"`, `"users"`, `"SELECT"`).
    pub label: String,
    /// Text inserted into the editor (quoted if needed).
    pub insert_text: String,
    pub kind: CompletionKind,
    /// Right-aligned metadata (e.g. `"text"`, `"timestamptz"`, `"table"`, `"u · bigint"`).
    pub detail: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompletionResult {
    /// UTF-8 byte offset where replacement begins.
    pub replace_from: usize,
    /// UTF-8 byte offset where replacement ends (usually the cursor).
    pub replace_to: usize,
    pub items: Vec<CompletionItem>,
}

/// Computes schema-aware completions at `cursor` (a UTF-8 byte offset).
///
/// - When `explicit` is `true` (Ctrl+Space), returns candidates even for an
///   empty prefix or an already-complete identifier/keyword.
/// - When `explicit` is `false` (typing), triggers immediately after `.`, on
///   1+ characters directly in a table/insert-column position, or on 2+
///   characters elsewhere, suppressing alias positions and exact matches so
///   pressing Enter still inserts a newline.
pub fn complete(
    engine: DatabaseEngine,
    text: &str,
    cursor: usize,
    catalog: Option<&CompletionCatalog>,
    explicit: bool,
) -> Option<CompletionResult> {
    let cursor = floor_char_boundary(text, cursor);
    if engine == DatabaseEngine::Redis {
        return complete_redis(text, cursor, catalog, explicit);
    }
    complete_sql(engine, text, cursor, catalog, explicit)
}

// ---- Redis completion ------------------------------------------------------

fn complete_redis(
    text: &str,
    cursor: usize,
    catalog: Option<&CompletionCatalog>,
    explicit: bool,
) -> Option<CompletionResult> {
    let bytes = text.as_bytes();
    let line_start = bytes[..cursor]
        .iter()
        .rposition(|&b| b == b'\n')
        .map_or(0, |pos| pos + 1);
    let before = &text[line_start..cursor];
    // Split off the current argument token (after the last unquoted whitespace).
    let token_start_rel = before
        .rfind(|c: char| c.is_ascii_whitespace())
        .map_or(0, |idx| idx + 1);
    let prefix = &before[token_start_rel..];
    let prior = before[..token_start_rel].trim();
    let replace_from = line_start + token_start_rel;

    if prior.is_empty() {
        // First word on the line: Redis commands.
        if !explicit && prefix.len() < 2 {
            return None;
        }
        let lower = prefix.to_ascii_lowercase();
        let start = REDIS_COMMANDS.partition_point(|&word| word < lower.as_str());
        if !explicit && REDIS_COMMANDS.get(start) == Some(&lower.as_str()) {
            return None;
        }
        let keep_lower = !prefix.is_empty() && prefix.bytes().all(|b| !b.is_ascii_uppercase());
        let items: Vec<CompletionItem> = REDIS_COMMANDS[start..]
            .iter()
            .take_while(|word| word.starts_with(&lower))
            .take(MAX_GENERAL_ITEMS)
            .map(|word| {
                let text = if keep_lower {
                    (*word).to_owned()
                } else {
                    word.to_ascii_uppercase()
                };
                CompletionItem {
                    label: text.clone(),
                    insert_text: text,
                    kind: CompletionKind::Keyword,
                    detail: "command".into(),
                }
            })
            .collect();
        return (!items.is_empty()).then_some(CompletionResult {
            replace_from,
            replace_to: cursor,
            items,
        });
    }

    // Argument position: suggest scanned Redis keys.
    let catalog = catalog?;
    if !explicit && prefix.is_empty() {
        return None;
    }
    let lower = prefix.to_ascii_lowercase();
    let mut scored: Vec<(u8, usize, CompletionItem)> = catalog
        .tables
        .iter()
        .filter(|entry| entry.kind == "key")
        .enumerate()
        .filter_map(|(idx, entry)| {
            let rank = match_rank(&entry.name, &lower)?;
            let insert_text = if entry.name.chars().any(char::is_whitespace) {
                format!("\"{}\"", entry.name.replace('"', "\\\""))
            } else {
                entry.name.clone()
            };
            Some((
                rank,
                idx,
                CompletionItem {
                    label: entry.name.clone(),
                    insert_text,
                    kind: CompletionKind::Key,
                    detail: entry.schema.clone(),
                },
            ))
        })
        .collect();
    scored.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| a.2.label.len().cmp(&b.2.label.len()))
            .then_with(|| a.1.cmp(&b.1))
    });
    let items: Vec<CompletionItem> = scored
        .into_iter()
        .take(MAX_GENERAL_ITEMS)
        .map(|(_, _, item)| item)
        .collect();
    if !explicit && is_exact_single_match(&items, prefix) {
        return None;
    }
    (!items.is_empty()).then_some(CompletionResult {
        replace_from,
        replace_to: cursor,
        items,
    })
}

// ---- SQL lexer & token model -----------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
enum TokKind {
    Word { text: String, lower: String },
    QuotedIdent(String),
    Number,
    Dot,
    Comma,
    LParen,
    RParen,
    Operator(String),
}

#[derive(Clone, Debug)]
struct SqlToken {
    from: usize,
    to: usize,
    kind: TokKind,
}

impl SqlToken {
    fn ident_name(&self) -> Option<&str> {
        match &self.kind {
            TokKind::Word { text, .. } => Some(text.as_str()),
            TokKind::QuotedIdent(name) => Some(name.as_str()),
            _ => None,
        }
    }

    fn lower_word(&self) -> Option<&str> {
        match &self.kind {
            TokKind::Word { lower, .. } => Some(lower.as_str()),
            _ => None,
        }
    }

    fn is_word(&self, kw: &str) -> bool {
        self.lower_word() == Some(kw)
    }
}

/// Tokenizes one SQL statement. Returns `None` if `cursor` lies inside a
/// comment or string literal (where completion should never open).
fn tokenize_statement(
    engine: DatabaseEngine,
    text: &str,
    stmt: Range,
    cursor: usize,
) -> Option<Vec<SqlToken>> {
    let slice = &text[stmt.from..stmt.to];
    let rel_cursor = cursor.saturating_sub(stmt.from);
    let mut blocked = false;
    let mut tokens = Vec::new();
    let bytes = slice.as_bytes();

    visit_sql_segments(engine, slice, |kind, seg| {
        if blocked {
            return;
        }
        match kind {
            Segment::Comment | Segment::Literal => {
                if seg.from < rel_cursor && rel_cursor < seg.to {
                    blocked = true;
                } else if rel_cursor == seg.to && seg.to == slice.len() {
                    // Unterminated comment or literal running to EOF.
                    if is_unterminated_segment(engine, kind, &slice[seg.from..seg.to]) {
                        blocked = true;
                    }
                }
            }
            Segment::QuotedIdentifier => {
                let raw = &slice[seg.from..seg.to];
                let decoded = decode_quoted_identifier(raw);
                tokens.push(SqlToken {
                    from: stmt.from + seg.from,
                    to: stmt.from + seg.to,
                    kind: TokKind::QuotedIdent(decoded),
                });
            }
            Segment::Code => {
                let mut i = seg.from;
                while i < seg.to {
                    let b = bytes[i];
                    if b.is_ascii_whitespace() {
                        i += 1;
                    } else if b.is_ascii_alphabetic() || b == b'_' || b >= 0x80 {
                        let start = i;
                        i += slice[i..].chars().next().map_or(1, char::len_utf8);
                        while i < seg.to {
                            let c = slice[i..].chars().next().unwrap();
                            if c.is_alphanumeric() || c == '_' || c == '$' {
                                i += c.len_utf8();
                            } else {
                                break;
                            }
                        }
                        let word = &slice[start..i];
                        tokens.push(SqlToken {
                            from: stmt.from + start,
                            to: stmt.from + i,
                            kind: TokKind::Word {
                                text: word.to_owned(),
                                lower: word.to_ascii_lowercase(),
                            },
                        });
                    } else if b.is_ascii_digit() {
                        let start = i;
                        i += 1;
                        while i < seg.to && (bytes[i].is_ascii_digit() || bytes[i] == b'_') {
                            i += 1;
                        }
                        if i < seg.to
                            && bytes[i] == b'.'
                            && bytes.get(i + 1).is_some_and(u8::is_ascii_digit)
                        {
                            i += 1;
                            while i < seg.to && bytes[i].is_ascii_digit() {
                                i += 1;
                            }
                        }
                        tokens.push(SqlToken {
                            from: stmt.from + start,
                            to: stmt.from + i,
                            kind: TokKind::Number,
                        });
                    } else if b == b'.' {
                        tokens.push(SqlToken {
                            from: stmt.from + i,
                            to: stmt.from + i + 1,
                            kind: TokKind::Dot,
                        });
                        i += 1;
                    } else if b == b',' {
                        tokens.push(SqlToken {
                            from: stmt.from + i,
                            to: stmt.from + i + 1,
                            kind: TokKind::Comma,
                        });
                        i += 1;
                    } else if b == b'(' {
                        tokens.push(SqlToken {
                            from: stmt.from + i,
                            to: stmt.from + i + 1,
                            kind: TokKind::LParen,
                        });
                        i += 1;
                    } else if b == b')' {
                        tokens.push(SqlToken {
                            from: stmt.from + i,
                            to: stmt.from + i + 1,
                            kind: TokKind::RParen,
                        });
                        i += 1;
                    } else {
                        let start = i;
                        // Group multi-character SQL operators (`->>`, `->`, `::`, `!=`, `<>`, `<=`, `>=`, `||`).
                        if b == b'-' && bytes.get(i + 1) == Some(&b'>') {
                            i += if bytes.get(i + 2) == Some(&b'>') {
                                3
                            } else {
                                2
                            };
                        } else if matches!(
                            (b, bytes.get(i + 1).copied()),
                            (b':', Some(b':'))
                                | (b'!', Some(b'='))
                                | (b'<', Some(b'>'))
                                | (b'<', Some(b'='))
                                | (b'>', Some(b'='))
                                | (b'|', Some(b'|'))
                        ) {
                            i += 2;
                        } else {
                            i += slice[i..].chars().next().map_or(1, char::len_utf8);
                        }
                        tokens.push(SqlToken {
                            from: stmt.from + start,
                            to: stmt.from + i,
                            kind: TokKind::Operator(slice[start..i].to_owned()),
                        });
                    }
                }
            }
        }
    });

    if blocked { None } else { Some(tokens) }
}

fn is_unterminated_segment(engine: DatabaseEngine, kind: Segment, raw: &str) -> bool {
    match kind {
        Segment::Comment => {
            if raw.starts_with("--") || (engine == DatabaseEngine::Mysql && raw.starts_with('#')) {
                // Line comment running to EOF without trailing newline.
                !raw.ends_with('\n')
            } else if raw.starts_with("/*") {
                !raw.ends_with("*/") || raw.len() < 4
            } else {
                false
            }
        }
        Segment::Literal => {
            let first = raw.as_bytes().first().copied();
            match first {
                Some(b'\'' | b'"') => raw.len() < 2 || raw.as_bytes().last() != first.as_ref(),
                Some(b'$') => {
                    // Dollar-quoted string: must have matching closing tag after the opening tag.
                    if let Some(tag_end) = raw[1..].find('$') {
                        let tag = &raw[..=tag_end + 1];
                        raw.len() < tag.len() * 2 || !raw[tag.len()..].ends_with(tag)
                    } else {
                        false
                    }
                }
                _ => false,
            }
        }
        _ => false,
    }
}

fn decode_quoted_identifier(raw: &str) -> String {
    let mut chars = raw.chars();
    let Some(quote) = chars.next() else {
        return String::new();
    };
    let mut out = String::with_capacity(raw.len());
    let mut iter = chars.peekable();
    while let Some(c) = iter.next() {
        if c == quote {
            if iter.peek() == Some(&quote) {
                iter.next();
                out.push(quote);
            } else {
                break;
            }
        } else {
            out.push(c);
        }
    }
    out
}

// ---- Statement scope extraction (CTEs, subqueries, tables, aliases) --------

#[derive(Clone, Debug)]
struct TableBinding {
    schema: Option<String>,
    table: String,
    alias: Option<String>,
    /// Inline columns for a derived table / subquery alias (`FROM (SELECT ...) sub`).
    inline_columns: Option<Vec<CompletionColumn>>,
    depth: usize,
    /// Byte offset where this table reference starts in the SQL text.
    token_from: usize,
}

#[derive(Clone, Debug)]
struct CteDef {
    name: String,
    columns: Vec<CompletionColumn>,
}

#[derive(Clone, Debug, Default)]
struct StatementScope {
    ctes: Vec<CteDef>,
    bindings: Vec<TableBinding>,
    cursor_depth: usize,
}

fn is_alias_stopper(lower: &str) -> bool {
    matches!(
        lower,
        "where"
            | "join"
            | "inner"
            | "left"
            | "right"
            | "full"
            | "cross"
            | "natural"
            | "outer"
            | "on"
            | "using"
            | "group"
            | "order"
            | "having"
            | "limit"
            | "offset"
            | "fetch"
            | "for"
            | "union"
            | "intersect"
            | "except"
            | "window"
            | "returning"
            | "set"
            | "values"
            | "select"
            | "from"
            | "into"
            | "update"
            | "delete"
            | "insert"
            | "with"
            | "and"
            | "or"
            | "not"
            | "as"
            | "lateral"
            | "only"
            | "do"
            | "conflict"
            | "default"
            | "when"
            | "then"
            | "else"
            | "end"
            | "case"
    )
}

fn extract_scope(
    tokens: &[SqlToken],
    cursor: usize,
    catalog: Option<&CompletionCatalog>,
) -> StatementScope {
    let mut scope = StatementScope::default();

    // Compute parenthesis depth at cursor and for each token.
    let mut depths = Vec::with_capacity(tokens.len());
    let mut depth = 0usize;
    let mut cursor_depth = 0usize;
    let mut cursor_depth_set = false;
    for tok in tokens {
        if !cursor_depth_set && tok.from >= cursor {
            cursor_depth = depth;
            cursor_depth_set = true;
        }
        match tok.kind {
            TokKind::LParen => {
                depths.push(depth);
                depth += 1;
            }
            TokKind::RParen => {
                depth = depth.saturating_sub(1);
                depths.push(depth);
            }
            _ => depths.push(depth),
        }
    }
    if !cursor_depth_set {
        cursor_depth = depth;
    }
    scope.cursor_depth = cursor_depth;

    // 1. Parse leading WITH [RECURSIVE] CTEs at depth 0.
    parse_ctes(tokens, &depths, catalog, &mut scope.ctes);

    // 2. Collect table bindings across the statement.
    parse_bindings(tokens, &depths, &scope.ctes, catalog, &mut scope.bindings);

    scope
}

fn parse_ctes(
    tokens: &[SqlToken],
    depths: &[usize],
    catalog: Option<&CompletionCatalog>,
    ctes: &mut Vec<CteDef>,
) {
    let mut i = 0;
    if !tokens.first().is_some_and(|t| t.is_word("with")) {
        return;
    }
    i += 1;
    if tokens.get(i).is_some_and(|t| t.is_word("recursive")) {
        i += 1;
    }
    while i < tokens.len() {
        let Some(name) = tokens[i].ident_name().map(str::to_owned) else {
            break;
        };
        i += 1;
        let mut explicit_cols: Option<Vec<CompletionColumn>> = None;
        // Optional explicit column list: `cte_name (col1, col2)`
        if tokens.get(i).is_some_and(|t| t.kind == TokKind::LParen) {
            let mut cols = Vec::new();
            i += 1;
            while i < tokens.len() && tokens[i].kind != TokKind::RParen {
                if let Some(col) = tokens[i].ident_name() {
                    cols.push(CompletionColumn {
                        name: col.to_owned(),
                        data_type: String::new(),
                    });
                }
                i += 1;
            }
            if i < tokens.len() {
                i += 1; // skip ')'
            }
            if !cols.is_empty() {
                explicit_cols = Some(cols);
            }
        }
        if !tokens.get(i).is_some_and(|t| t.is_word("as")) {
            break;
        }
        i += 1;
        // Optional `[NOT] MATERIALIZED` (PostgreSQL).
        if tokens.get(i).is_some_and(|t| t.is_word("not")) {
            i += 1;
        }
        if tokens.get(i).is_some_and(|t| t.is_word("materialized")) {
            i += 1;
        }
        if !tokens.get(i).is_some_and(|t| t.kind == TokKind::LParen) {
            break;
        }
        let body_start = i + 1;
        let open_depth = depths[i];
        i += 1;
        while i < tokens.len() && !(tokens[i].kind == TokKind::RParen && depths[i] == open_depth) {
            i += 1;
        }
        let body_end = i;
        if i < tokens.len() {
            i += 1; // skip ')'
        }
        let columns = explicit_cols.unwrap_or_else(|| {
            infer_select_columns(
                &tokens[body_start..body_end],
                &depths[body_start..body_end],
                open_depth + 1,
                ctes,
                catalog,
            )
        });
        ctes.push(CteDef { name, columns });

        if tokens.get(i).is_some_and(|t| t.kind == TokKind::Comma) {
            i += 1;
        } else {
            break;
        }
    }
}

/// Infers output columns from a `SELECT ... FROM ...` token slice at `base_depth`.
fn infer_select_columns(
    tokens: &[SqlToken],
    depths: &[usize],
    base_depth: usize,
    ctes: &[CteDef],
    catalog: Option<&CompletionCatalog>,
) -> Vec<CompletionColumn> {
    let Some(select_idx) = tokens
        .iter()
        .enumerate()
        .position(|(idx, tok)| depths[idx] == base_depth && tok.is_word("select"))
    else {
        return Vec::new();
    };
    let mut from_idx = tokens.len();
    for (idx, tok) in tokens.iter().enumerate().skip(select_idx + 1) {
        if depths[idx] == base_depth
            && (tok.is_word("from")
                || tok.is_word("where")
                || tok.is_word("union")
                || tok.is_word("intersect")
                || tok.is_word("except"))
        {
            from_idx = idx;
            break;
        }
    }
    let mut inner_bindings = Vec::new();
    parse_bindings(tokens, depths, ctes, catalog, &mut inner_bindings);

    let mut items_start = select_idx + 1;
    if tokens
        .get(items_start)
        .is_some_and(|t| t.is_word("distinct") || t.is_word("all"))
    {
        items_start += 1;
    }
    // Split projection list by top-level commas.
    let mut columns = Vec::new();
    let mut seg_start = items_start;
    let mut idx = items_start;
    while idx <= from_idx {
        let at_end =
            idx == from_idx || (depths[idx] == base_depth && tokens[idx].kind == TokKind::Comma);
        if at_end {
            let expr = &tokens[seg_start..idx];
            if !expr.is_empty() {
                extract_projected_column(expr, &inner_bindings, ctes, catalog, &mut columns);
            }
            seg_start = idx + 1;
        }
        idx += 1;
    }
    columns
}

fn extract_projected_column(
    expr: &[SqlToken],
    bindings: &[TableBinding],
    ctes: &[CteDef],
    catalog: Option<&CompletionCatalog>,
    out: &mut Vec<CompletionColumn>,
) {
    // Handle `*` or `alias.*`
    if expr.len() == 1 && matches!(&expr[0].kind, TokKind::Operator(op) if op == "*") {
        for binding in bindings {
            out.extend(resolve_binding_columns(binding, ctes, catalog));
        }
        return;
    }
    if expr.len() == 3
        && expr[1].kind == TokKind::Dot
        && matches!(&expr[2].kind, TokKind::Operator(op) if op == "*")
        && let Some(qual) = expr[0].ident_name()
    {
        if let Some(binding) = find_binding(bindings, qual) {
            out.extend(resolve_binding_columns(binding, ctes, catalog));
        }
        return;
    }
    // Check trailing `AS alias`
    if expr.len() >= 3
        && expr[expr.len() - 2].is_word("as")
        && let Some(alias) = expr[expr.len() - 1].ident_name()
    {
        let data_type = lookup_expr_column_type(&expr[..expr.len() - 2], bindings, ctes, catalog);
        out.push(CompletionColumn {
            name: alias.to_owned(),
            data_type,
        });
        return;
    }
    // Single `col` or `qual.col`
    if expr.len() == 1
        && let Some(col) = expr[0].ident_name()
    {
        let data_type = lookup_expr_column_type(expr, bindings, ctes, catalog);
        out.push(CompletionColumn {
            name: col.to_owned(),
            data_type,
        });
        return;
    }
    if expr.len() == 3
        && expr[1].kind == TokKind::Dot
        && let Some(col) = expr[2].ident_name()
    {
        let data_type = lookup_expr_column_type(expr, bindings, ctes, catalog);
        out.push(CompletionColumn {
            name: col.to_owned(),
            data_type,
        });
        return;
    }
    // Trailing bare alias after a parenthesized or complex expression, e.g. `count(*) total`
    if expr.len() >= 2
        && let Some(alias) = expr[expr.len() - 1].ident_name()
        && expr[expr.len() - 1]
            .lower_word()
            .is_none_or(|w| !is_alias_stopper(w))
        && matches!(
            expr[expr.len() - 2].kind,
            TokKind::RParen | TokKind::Word { .. } | TokKind::QuotedIdent(_)
        )
    {
        out.push(CompletionColumn {
            name: alias.to_owned(),
            data_type: String::new(),
        });
    }
}

fn lookup_expr_column_type(
    expr: &[SqlToken],
    bindings: &[TableBinding],
    ctes: &[CteDef],
    catalog: Option<&CompletionCatalog>,
) -> String {
    if expr.len() == 3
        && expr[1].kind == TokKind::Dot
        && let (Some(qual), Some(col)) = (expr[0].ident_name(), expr[2].ident_name())
        && let Some(binding) = find_binding(bindings, qual)
    {
        return resolve_binding_columns(binding, ctes, catalog)
            .into_iter()
            .find(|c| c.name.eq_ignore_ascii_case(col))
            .map(|c| c.data_type)
            .unwrap_or_default();
    }
    if expr.len() == 1
        && let Some(col) = expr[0].ident_name()
    {
        for binding in bindings {
            if let Some(found) = resolve_binding_columns(binding, ctes, catalog)
                .into_iter()
                .find(|c| c.name.eq_ignore_ascii_case(col))
            {
                return found.data_type;
            }
        }
    }
    String::new()
}

fn parse_bindings(
    tokens: &[SqlToken],
    depths: &[usize],
    ctes: &[CteDef],
    catalog: Option<&CompletionCatalog>,
    out: &mut Vec<TableBinding>,
) {
    let mut i = 0;
    while i < tokens.len() {
        let tok = &tokens[i];
        let kw = tok.lower_word();
        let is_table_intro = match kw {
            Some("from" | "join") => true,
            Some("into") => {
                i > 0
                    && (tokens[i - 1].is_word("insert")
                        || tokens[i - 1].is_word("replace")
                        || tokens[i - 1].is_word("merge"))
            }
            Some("update") => {
                // Skip `FOR UPDATE`, `ON UPDATE`, `DO UPDATE`
                i == 0
                    || !matches!(
                        tokens[i - 1].lower_word(),
                        Some("for" | "on" | "do" | "before" | "after" | "of")
                    )
            }
            _ => false,
        };
        if !is_table_intro {
            i += 1;
            continue;
        }
        let clause_depth = depths[i];
        let allow_comma_list = matches!(kw, Some("from" | "update"));
        i += 1;

        loop {
            // Optional `ONLY` or `LATERAL`
            while tokens
                .get(i)
                .is_some_and(|t| t.is_word("only") || t.is_word("lateral"))
            {
                i += 1;
            }
            if i >= tokens.len() || depths[i] < clause_depth {
                break;
            }
            // Derived table: `FROM (SELECT ...) [AS] alias`
            if tokens[i].kind == TokKind::LParen {
                let binding_from = tokens[i].from;
                let open_depth = depths[i];
                let body_start = i + 1;
                i += 1;
                while i < tokens.len()
                    && !(tokens[i].kind == TokKind::RParen && depths[i] == open_depth)
                {
                    i += 1;
                }
                let body_end = i;
                if i < tokens.len() {
                    i += 1; // skip ')'
                }
                let alias = parse_optional_alias(tokens, &mut i);
                if let Some(alias_name) = alias {
                    let cols = infer_select_columns(
                        &tokens[body_start..body_end],
                        &depths[body_start..body_end],
                        open_depth + 1,
                        ctes,
                        catalog,
                    );
                    out.push(TableBinding {
                        schema: None,
                        table: alias_name.clone(),
                        alias: Some(alias_name),
                        inline_columns: Some(cols),
                        depth: clause_depth,
                        token_from: binding_from,
                    });
                }
            } else if let Some(first) = tokens[i].ident_name() {
                if tokens[i].lower_word().is_some_and(is_alias_stopper) {
                    break;
                }
                let binding_from = tokens[i].from;
                let (schema, table) = if tokens.get(i + 1).is_some_and(|t| t.kind == TokKind::Dot)
                    && let Some(second) = tokens.get(i + 2).and_then(SqlToken::ident_name)
                {
                    let s = first.to_owned();
                    let t = second.to_owned();
                    i += 3;
                    (Some(s), t)
                } else {
                    let t = first.to_owned();
                    i += 1;
                    (None, t)
                };
                // Skip function-call table sources like `unnest(...)`
                if tokens.get(i).is_some_and(|t| t.kind == TokKind::LParen) && kw != Some("into") {
                    let open_depth = depths[i];
                    i += 1;
                    while i < tokens.len()
                        && !(tokens[i].kind == TokKind::RParen && depths[i] == open_depth)
                    {
                        i += 1;
                    }
                    if i < tokens.len() {
                        i += 1;
                    }
                }
                let alias = if kw == Some("into") {
                    None
                } else {
                    parse_optional_alias(tokens, &mut i)
                };
                out.push(TableBinding {
                    schema,
                    table,
                    alias,
                    inline_columns: None,
                    depth: clause_depth,
                    token_from: binding_from,
                });
            } else {
                break;
            }

            if allow_comma_list
                && tokens
                    .get(i)
                    .is_some_and(|t| t.kind == TokKind::Comma && depths[i] == clause_depth)
            {
                i += 1;
                continue;
            }
            break;
        }
    }
}

fn parse_optional_alias(tokens: &[SqlToken], i: &mut usize) -> Option<String> {
    if tokens.get(*i).is_some_and(|t| t.is_word("as")) {
        if let Some(name) = tokens.get(*i + 1).and_then(SqlToken::ident_name) {
            *i += 2;
            return Some(name.to_owned());
        }
        return None;
    }
    let tok = tokens.get(*i)?;
    let name = tok.ident_name()?;
    if tok.lower_word().is_some_and(is_alias_stopper) {
        return None;
    }
    *i += 1;
    Some(name.to_owned())
}

// ---- SQL completion core ---------------------------------------------------

fn complete_sql(
    engine: DatabaseEngine,
    text: &str,
    cursor: usize,
    catalog: Option<&CompletionCatalog>,
    explicit: bool,
) -> Option<CompletionResult> {
    let ranges = statement_ranges(engine, text);
    let stmt = ranges
        .iter()
        .copied()
        .find(|r| cursor < r.to)
        .or_else(|| ranges.last().copied())
        .unwrap_or(Range {
            from: 0,
            to: text.len(),
        });

    let tokens = tokenize_statement(engine, text, stmt, cursor)?;

    // Identify the partial identifier immediately before the cursor (if any).
    let (replace_from, prefix, prev_token_end) = extract_prefix_at_cursor(&tokens, text, cursor);
    let scope = extract_scope(&tokens, cursor, catalog);

    // Tokens strictly before `replace_from`.
    let before_tokens = &tokens[..prev_token_end];

    // Check for dot-qualified completion: `a.b.<prefix>|` or `a.<prefix>|`.
    if let Some(qual) = detect_dot_qualifier(before_tokens, text, replace_from) {
        return complete_dot_qualified(
            engine,
            qual,
            prefix,
            replace_from,
            cursor,
            &scope,
            catalog,
            explicit,
        );
    }

    // Unqualified completion: determine clause context.
    let trailing_inline_space = before_tokens.last().is_some_and(|last| {
        let gap = &text[last.to..replace_from];
        !gap.is_empty() && matches!(gap.as_bytes().last(), Some(b' ' | b'\t'))
    });
    let context = detect_clause_context(before_tokens, &scope);
    complete_unqualified(
        engine,
        context,
        prefix,
        replace_from,
        cursor,
        trailing_inline_space,
        &scope,
        catalog,
        explicit,
    )
}

/// Returns `(replace_from, prefix, index_of_first_token_not_strictly_before_replace_from)`.
fn extract_prefix_at_cursor<'a>(
    tokens: &[SqlToken],
    text: &'a str,
    cursor: usize,
) -> (usize, &'a str, usize) {
    // Check if the cursor is at the end of or inside a Word token.
    for (idx, tok) in tokens.iter().enumerate() {
        if tok.from < cursor && cursor <= tok.to {
            if matches!(tok.kind, TokKind::Word { .. }) {
                return (tok.from, &text[tok.from..cursor], idx);
            }
            if matches!(tok.kind, TokKind::QuotedIdent(_)) {
                return (tok.from, &text[tok.from..cursor], idx);
            }
            return (cursor, "", idx + 1);
        }
        if tok.from >= cursor {
            return (cursor, "", idx);
        }
    }
    (cursor, "", tokens.len())
}

#[derive(Debug)]
enum DotQualifier<'a> {
    Single(&'a str),
    Double(&'a str, &'a str),
}

fn detect_dot_qualifier<'a>(
    before: &'a [SqlToken],
    text: &str,
    replace_from: usize,
) -> Option<DotQualifier<'a>> {
    let last = before.last()?;
    if last.kind != TokKind::Dot {
        return None;
    }
    // Only allow whitespace between `.` and `replace_from` if empty (standard `u.` or `u.col`).
    if !text[last.to..replace_from].trim().is_empty() {
        return None;
    }
    let qual1 = before.len().checked_sub(2).and_then(|i| before.get(i))?;
    let name1 = qual1.ident_name()?;
    // Reject numeric prefixes like `3.` (already excluded by `ident_name`, double-checked).
    if before.len() >= 4
        && before[before.len() - 3].kind == TokKind::Dot
        && let Some(name0) = before[before.len() - 4].ident_name()
    {
        return Some(DotQualifier::Double(name0, name1));
    }
    Some(DotQualifier::Single(name1))
}

#[allow(clippy::too_many_arguments)]
fn complete_dot_qualified(
    engine: DatabaseEngine,
    qualifier: DotQualifier<'_>,
    prefix: &str,
    replace_from: usize,
    cursor: usize,
    scope: &StatementScope,
    catalog: Option<&CompletionCatalog>,
    explicit: bool,
) -> Option<CompletionResult> {
    let lower_prefix = prefix.to_ascii_lowercase();
    let mut items = Vec::new();

    match qualifier {
        DotQualifier::Double(schema, table) => {
            if let Some(catalog) = catalog
                && let Some(tbl) = find_catalog_table(catalog, Some(schema), table)
            {
                items = rank_columns(engine, &tbl.columns, &lower_prefix, None);
            }
        }
        DotQualifier::Single(qual) => {
            // 1. Table binding in scope (preferring cursor depth, then enclosing depths).
            if let Some(binding) = find_binding_for_depth(&scope.bindings, qual, scope.cursor_depth)
            {
                let cols = resolve_binding_columns(binding, &scope.ctes, catalog);
                items = rank_columns(engine, &cols, &lower_prefix, None);
            }
            // 2. Schema name in catalog -> tables and views in that schema.
            if items.is_empty()
                && let Some(catalog) = catalog
                && catalog.schemas.iter().any(|s| s.eq_ignore_ascii_case(qual))
            {
                let mut tables: Vec<(u8, usize, CompletionItem)> = catalog
                    .tables
                    .iter()
                    .filter(|t| t.schema.eq_ignore_ascii_case(qual))
                    .enumerate()
                    .filter_map(|(idx, t)| {
                        let rank = match_rank(&t.name, &lower_prefix)?;
                        Some((
                            rank,
                            idx,
                            CompletionItem {
                                label: t.name.clone(),
                                insert_text: format_identifier(engine, &t.name),
                                kind: if t.kind == "view" {
                                    CompletionKind::View
                                } else {
                                    CompletionKind::Table
                                },
                                detail: t.kind.clone(),
                            },
                        ))
                    })
                    .collect();
                tables.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
                items = tables
                    .into_iter()
                    .take(MAX_DOT_ITEMS)
                    .map(|(_, _, item)| item)
                    .collect();
            }
            // 3. Fallback: direct CTE name or catalog table name (even before FROM is typed).
            if items.is_empty() {
                if let Some(cte) = scope
                    .ctes
                    .iter()
                    .find(|c| c.name.eq_ignore_ascii_case(qual))
                {
                    items = rank_columns(engine, &cte.columns, &lower_prefix, None);
                } else if let Some(catalog) = catalog
                    && let Some(tbl) = find_catalog_table(catalog, None, qual)
                {
                    items = rank_columns(engine, &tbl.columns, &lower_prefix, None);
                }
            }
        }
    }

    if !explicit && !prefix.is_empty() && is_exact_single_match(&items, prefix) {
        return None;
    }

    (!items.is_empty()).then_some(CompletionResult {
        replace_from,
        replace_to: cursor,
        items,
    })
}

#[derive(Debug)]
enum ClauseContext {
    InsertColumns {
        schema: Option<String>,
        table: String,
    },
    /// Immediately after `JOIN` (suggests FK/inferred join clauses + tables).
    JoinTable,
    /// Immediately after `JOIN <table> [alias] ON` (suggests FK/inferred join conditions).
    JoinOn {
        on_from: usize,
    },
    Table,
    Alias,
    Column,
    General,
}

fn detect_clause_context(before: &[SqlToken], scope: &StatementScope) -> ClauseContext {
    // Check `INSERT INTO [schema.]table ( ... |`
    if let Some((schema, table)) = detect_insert_column_list(before) {
        return ClauseContext::InsertColumns { schema, table };
    }

    let Some(last) = before.last() else {
        return ClauseContext::General;
    };

    // Immediately after `AS` -> user is naming an alias.
    if last.is_word("as") {
        return ClauseContext::Alias;
    }

    // Immediately after `JOIN` (or `JOIN ONLY` / `JOIN LATERAL`) -> JoinTable position.
    if last.is_word("join")
        || (matches!(last.lower_word(), Some("only" | "lateral"))
            && before.len() >= 2
            && before[before.len() - 2].is_word("join"))
    {
        return ClauseContext::JoinTable;
    }

    // Immediately after `ON` following a `JOIN <table> [alias]` -> JoinOn position.
    if last.is_word("on") && is_join_on_clause(before) {
        return ClauseContext::JoinOn { on_from: last.from };
    }

    // Immediately after a table-introducing keyword -> Table position.
    if matches!(
        last.lower_word(),
        Some("from" | "into" | "update" | "truncate" | "table" | "only" | "lateral")
    ) {
        return ClauseContext::Table;
    }

    // Walk backwards at the same paren depth to find the enclosing clause keyword.
    let mut paren = 0i32;
    let mut saw_ident_after_clause = false;
    let mut saw_comma_at_level = false;
    for tok in before.iter().rev() {
        match tok.kind {
            TokKind::RParen => {
                paren += 1;
                continue;
            }
            TokKind::LParen => {
                if paren == 0 {
                    // Inside a parenthesized expression like `COUNT(|)` or `WHERE (|)`
                    return if !scope.bindings.is_empty() {
                        ClauseContext::Column
                    } else {
                        ClauseContext::General
                    };
                }
                paren -= 1;
                continue;
            }
            _ if paren > 0 => continue,
            TokKind::Comma => {
                saw_comma_at_level = true;
                continue;
            }
            _ => {}
        }

        if let Some(kw) = tok.lower_word() {
            match kw {
                "from" | "join" => {
                    // `FROM a, |` -> Table position
                    if last.kind == TokKind::Comma {
                        return ClauseContext::Table;
                    }
                    // `FROM users |` (single ident after FROM/JOIN, no comma after it) -> Alias position
                    if saw_ident_after_clause && !saw_comma_at_level {
                        return ClauseContext::Alias;
                    }
                    if saw_ident_after_clause && saw_comma_at_level {
                        return ClauseContext::Alias;
                    }
                    return ClauseContext::Table;
                }
                "update" | "into" => {
                    if saw_ident_after_clause {
                        return ClauseContext::Alias;
                    }
                    return ClauseContext::Table;
                }
                "select" | "where" | "on" | "and" | "or" | "not" | "having" | "group" | "order"
                | "by" | "set" | "returning" | "when" | "then" | "else" | "case" | "distinct"
                | "using" | "between" | "in" | "like" | "ilike" | "is" => {
                    return ClauseContext::Column;
                }
                "limit" | "offset" | "values" => {
                    return ClauseContext::General;
                }
                _ => {}
            }
        }
        if tok.ident_name().is_some() {
            saw_ident_after_clause = true;
        }
    }

    if !scope.bindings.is_empty() {
        ClauseContext::Column
    } else {
        ClauseContext::General
    }
}

fn is_join_on_clause(before: &[SqlToken]) -> bool {
    let mut paren = 0i32;
    let mut saw_table = false;
    for tok in before[..before.len().saturating_sub(1)].iter().rev() {
        match tok.kind {
            TokKind::RParen => {
                paren += 1;
                saw_table = true;
                continue;
            }
            TokKind::LParen => {
                if paren == 0 {
                    return false;
                }
                paren -= 1;
                continue;
            }
            _ if paren > 0 => continue,
            _ => {}
        }
        if let Some(kw) = tok.lower_word() {
            match kw {
                "join" => return saw_table,
                "select" | "from" | "where" | "on" | "group" | "order" | "having" | "limit"
                | "set" | "values" | "conflict" | "delete" | "update" => return false,
                _ => {}
            }
        }
        if tok.ident_name().is_some() {
            saw_table = true;
        }
    }
    false
}

fn detect_insert_column_list(before: &[SqlToken]) -> Option<(Option<String>, String)> {
    // Look for an unclosed `(` preceded by `INSERT INTO [schema.]table`.
    let mut paren = 0i32;
    let mut open_idx = None;
    for (idx, tok) in before.iter().enumerate().rev() {
        match tok.kind {
            TokKind::RParen => paren += 1,
            TokKind::LParen => {
                if paren == 0 {
                    open_idx = Some(idx);
                    break;
                }
                paren -= 1;
            }
            _ => {}
        }
    }
    let open = open_idx?;
    if open < 2 {
        return None;
    }
    // Check `[schema.]table` right before `(`.
    let (schema, table, target_start) = if open >= 4
        && before[open - 2].kind == TokKind::Dot
        && let (Some(s), Some(t)) = (before[open - 3].ident_name(), before[open - 1].ident_name())
    {
        (Some(s.to_owned()), t.to_owned(), open - 3)
    } else if let Some(t) = before[open - 1].ident_name() {
        (None, t.to_owned(), open - 1)
    } else {
        return None;
    };
    if target_start >= 2
        && before[target_start - 1].is_word("into")
        && (before[target_start - 2].is_word("insert")
            || before[target_start - 2].is_word("replace"))
    {
        return Some((schema, table));
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn complete_unqualified(
    engine: DatabaseEngine,
    context: ClauseContext,
    prefix: &str,
    replace_from: usize,
    cursor: usize,
    trailing_inline_space: bool,
    scope: &StatementScope,
    catalog: Option<&CompletionCatalog>,
    explicit: bool,
) -> Option<CompletionResult> {
    let lower_prefix = prefix.to_ascii_lowercase();

    match context {
        ClauseContext::Alias => {
            // Never auto-hijack short aliases like `FROM users u` or `AS text`.
            if !explicit && prefix.len() < 2 {
                return None;
            }
            // In alias position, only suggest clause keywords (e.g. `WHERE`, `JOIN`, `LEFT`, `ON`, `ORDER`, `GROUP`).
            let items =
                matching_keywords(prefix, &lower_prefix, CLAUSE_KEYWORDS_AFTER_TABLE, explicit);
            (!items.is_empty()).then_some(CompletionResult {
                replace_from,
                replace_to: cursor,
                items,
            })
        }
        ClauseContext::InsertColumns { schema, table } => {
            if !explicit && prefix.is_empty() {
                return None;
            }
            let catalog = catalog?;
            let tbl = find_catalog_table(catalog, schema.as_deref(), &table)?;
            let items = rank_columns(engine, &tbl.columns, &lower_prefix, None);
            if !explicit && is_exact_single_match(&items, prefix) {
                return None;
            }
            (!items.is_empty()).then_some(CompletionResult {
                replace_from,
                replace_to: cursor,
                items,
            })
        }
        ClauseContext::JoinTable => {
            if !explicit && prefix.is_empty() && !trailing_inline_space {
                return None;
            }
            complete_join_table(
                engine,
                prefix,
                &lower_prefix,
                replace_from,
                cursor,
                scope,
                catalog,
                explicit,
            )
        }
        ClauseContext::JoinOn { on_from } => {
            if !explicit && prefix.is_empty() && !trailing_inline_space {
                return None;
            }
            complete_join_on(
                engine,
                on_from,
                prefix,
                &lower_prefix,
                replace_from,
                cursor,
                scope,
                catalog,
                explicit,
            )
        }
        ClauseContext::Table => {
            if !explicit && prefix.is_empty() && !trailing_inline_space {
                return None;
            }
            complete_table_list(
                engine,
                prefix,
                &lower_prefix,
                replace_from,
                cursor,
                scope,
                catalog,
                explicit,
                Vec::new(),
            )
        }
        ClauseContext::Column => {
            if !explicit && prefix.len() < 2 {
                return None;
            }
            // Exact keyword dismissal when `!explicit` and no schema identifier matches better.
            let mut scored: Vec<(u8, u8, usize, CompletionItem)> = Vec::new();
            let mut seen = HashSet::new();

            // Active bindings visible at cursor_depth (innermost first).
            let visible = visible_bindings(&scope.bindings, scope.cursor_depth);
            let multi_table = visible.len() > 1;

            // 1. Aliases / table names in scope
            for (b_idx, binding) in visible.iter().enumerate() {
                let display = binding.alias.as_deref().unwrap_or(&binding.table);
                if let Some(rank) = match_rank(display, &lower_prefix)
                    && seen.insert(format!("alias:{}", display.to_ascii_lowercase()))
                {
                    let detail = if binding.alias.is_some() {
                        binding.table.clone()
                    } else {
                        "table".into()
                    };
                    scored.push((
                        0,
                        rank,
                        b_idx,
                        CompletionItem {
                            label: display.to_owned(),
                            insert_text: format_identifier(engine, display),
                            kind: CompletionKind::Alias,
                            detail,
                        },
                    ));
                }
            }

            // 2. Columns from tables in scope
            for binding in &visible {
                let owner = binding.alias.as_deref().unwrap_or(&binding.table);
                let cols = resolve_binding_columns(binding, &scope.ctes, catalog);
                for (c_idx, col) in cols.iter().enumerate() {
                    if let Some(rank) = match_rank(&col.name, &lower_prefix) {
                        let key = if multi_table {
                            format!(
                                "col:{}:{}",
                                owner.to_ascii_lowercase(),
                                col.name.to_ascii_lowercase()
                            )
                        } else {
                            format!("col:{}", col.name.to_ascii_lowercase())
                        };
                        if seen.insert(key) {
                            let detail =
                                format_column_detail(&col.data_type, multi_table.then_some(owner));
                            scored.push((
                                1,
                                rank,
                                c_idx,
                                CompletionItem {
                                    label: col.name.clone(),
                                    insert_text: format_identifier(engine, &col.name),
                                    kind: CompletionKind::Column,
                                    detail,
                                },
                            ));
                        }
                    }
                }
            }

            // 3. SQL keywords
            for (k_idx, item) in matching_keywords(prefix, &lower_prefix, SQL_KEYWORDS, explicit)
                .into_iter()
                .enumerate()
            {
                if seen.insert(format!("kw:{}", item.label.to_ascii_lowercase())) {
                    scored.push((2, 0, k_idx, item));
                }
            }

            // 4. Common SQL functions
            for (f_idx, item) in matching_functions(prefix, &lower_prefix, explicit)
                .into_iter()
                .enumerate()
            {
                if seen.insert(format!("fn:{}", item.label.to_ascii_lowercase())) {
                    scored.push((3, 0, f_idx, item));
                }
            }

            // 5. Tables from catalog when no bindings are in scope yet
            if visible.is_empty()
                && let Some(catalog) = catalog
            {
                for (t_idx, tbl) in catalog.tables.iter().enumerate() {
                    if let Some(rank) = match_rank(&tbl.name, &lower_prefix)
                        && seen.insert(format!("tbl:{}", tbl.name.to_ascii_lowercase()))
                    {
                        scored.push((
                            4,
                            rank,
                            t_idx,
                            CompletionItem {
                                label: tbl.name.clone(),
                                insert_text: format_identifier(engine, &tbl.name),
                                kind: if tbl.kind == "view" {
                                    CompletionKind::View
                                } else {
                                    CompletionKind::Table
                                },
                                detail: tbl.kind.clone(),
                            },
                        ));
                    }
                }
            }

            scored.sort_by(|a, b| {
                a.1.cmp(&b.1)
                    .then_with(|| a.0.cmp(&b.0))
                    .then_with(|| a.2.cmp(&b.2))
            });
            let items: Vec<CompletionItem> = scored
                .into_iter()
                .take(MAX_GENERAL_ITEMS)
                .map(|(_, _, _, item)| item)
                .collect();

            if !explicit && is_exact_unqualified_dismissal(&items, prefix) {
                return None;
            }
            (!items.is_empty()).then_some(CompletionResult {
                replace_from,
                replace_to: cursor,
                items,
            })
        }
        ClauseContext::General => {
            if !explicit && prefix.len() < 2 {
                return None;
            }
            let mut items = matching_keywords(prefix, &lower_prefix, SQL_KEYWORDS, explicit);
            let mut seen: HashSet<String> = items
                .iter()
                .map(|item| item.label.to_ascii_lowercase())
                .collect();
            if let Some(catalog) = catalog {
                for tbl in &catalog.tables {
                    if match_rank(&tbl.name, &lower_prefix) == Some(0)
                        && seen.insert(tbl.name.to_ascii_lowercase())
                    {
                        items.push(CompletionItem {
                            label: tbl.name.clone(),
                            insert_text: format_identifier(engine, &tbl.name),
                            kind: if tbl.kind == "view" {
                                CompletionKind::View
                            } else {
                                CompletionKind::Table
                            },
                            detail: tbl.kind.clone(),
                        });
                    }
                }
            }
            items.truncate(MAX_GENERAL_ITEMS);
            if !explicit && is_exact_unqualified_dismissal(&items, prefix) {
                return None;
            }
            (!items.is_empty()).then_some(CompletionResult {
                replace_from,
                replace_to: cursor,
                items,
            })
        }
    }
}

// ---- JOIN / ON / FROM table completion helpers -----------------------------

#[derive(Clone, Debug)]
struct JoinCondition {
    /// Formatted `left_qual.col = right_qual.col [AND ...]` expression.
    clause: String,
    /// `0` = declared FK, `1` = exact `_id` match, `2` = suffix `_id` match.
    tier: u8,
}

#[allow(clippy::too_many_arguments)]
fn complete_join_table(
    engine: DatabaseEngine,
    prefix: &str,
    lower_prefix: &str,
    replace_from: usize,
    cursor: usize,
    scope: &StatementScope,
    catalog: Option<&CompletionCatalog>,
    explicit: bool,
) -> Option<CompletionResult> {
    let mut prior_items: Vec<(u8, u8, CompletionItem)> = Vec::new();
    let mut seen_clauses = HashSet::new();

    if let Some(catalog) = catalog {
        let existing: Vec<&TableBinding> = visible_bindings(&scope.bindings, scope.cursor_depth)
            .into_iter()
            .filter(|b| b.token_from < replace_from)
            .collect();

        if !existing.is_empty() {
            let already_joined_names: HashSet<String> = existing
                .iter()
                .map(|b| b.table.to_ascii_lowercase())
                .collect();

            for tbl in &catalog.tables {
                if tbl.kind == "key" {
                    continue;
                }
                let is_default = catalog
                    .default_schemas
                    .iter()
                    .any(|s| s.eq_ignore_ascii_case(&tbl.schema));
                let table_match = match_rank(&tbl.name, lower_prefix).or_else(|| {
                    (!is_default)
                        .then(|| match_rank(&format!("{}.{}", tbl.schema, tbl.name), lower_prefix))
                        .flatten()
                });
                let Some(rank) = table_match else {
                    continue;
                };
                let table_expr = if is_default {
                    format_identifier(engine, &tbl.name)
                } else {
                    format!(
                        "{}.{}",
                        format_identifier(engine, &tbl.schema),
                        format_identifier(engine, &tbl.name)
                    )
                };
                let table_qual = format_identifier(engine, &tbl.name);
                let already_joined = already_joined_names.contains(&tbl.name.to_ascii_lowercase());

                for binding in &existing {
                    let Some(other_tbl) =
                        find_catalog_table(catalog, binding.schema.as_deref(), &binding.table)
                    else {
                        continue;
                    };
                    // Skip trivial self-join suggestions unless user explicitly typed the table's prefix.
                    if already_joined
                        && tbl.schema.eq_ignore_ascii_case(&other_tbl.schema)
                        && tbl.name.eq_ignore_ascii_case(&other_tbl.name)
                    {
                        continue;
                    }
                    let other_qual = format_identifier(
                        engine,
                        binding.alias.as_deref().unwrap_or(&binding.table),
                    );
                    let conditions = collect_join_conditions_for_pair(
                        engine,
                        catalog,
                        tbl,
                        &table_qual,
                        other_tbl,
                        &other_qual,
                    );
                    for cond in conditions {
                        let clause = format!("{table_expr} ON {}", cond.clause);
                        if seen_clauses.insert(clause.to_ascii_lowercase()) {
                            let detail = if cond.tier == 0 {
                                format!("fk · {}", other_tbl.name)
                            } else {
                                format!("join · {}", other_tbl.name)
                            };
                            // Rank: unjoined FK (0) < unjoined inferred (1..2) < already-joined FK (3) < already-joined inferred (4..5)
                            let group = if already_joined {
                                3 + cond.tier
                            } else {
                                cond.tier
                            };
                            prior_items.push((
                                group,
                                rank,
                                CompletionItem {
                                    label: clause.clone(),
                                    insert_text: clause,
                                    kind: if tbl.kind == "view" {
                                        CompletionKind::View
                                    } else {
                                        CompletionKind::Table
                                    },
                                    detail,
                                },
                            ));
                        }
                    }
                }
            }
        }
    }

    complete_table_list(
        engine,
        prefix,
        lower_prefix,
        replace_from,
        cursor,
        scope,
        catalog,
        explicit,
        prior_items,
    )
}

#[allow(clippy::too_many_arguments)]
fn complete_join_on(
    engine: DatabaseEngine,
    on_from: usize,
    prefix: &str,
    lower_prefix: &str,
    replace_from: usize,
    cursor: usize,
    scope: &StatementScope,
    catalog: Option<&CompletionCatalog>,
    explicit: bool,
) -> Option<CompletionResult> {
    let mut scored: Vec<(u8, u8, usize, CompletionItem)> = Vec::new();
    let mut seen = HashSet::new();

    if let Some(catalog) = catalog {
        let prior: Vec<&TableBinding> = visible_bindings(&scope.bindings, scope.cursor_depth)
            .into_iter()
            .filter(|b| b.token_from < on_from)
            .collect();
        // The newly joined table is the one with the largest `token_from` before `ON`.
        if let Some(joined) = prior.iter().max_by_key(|b| b.token_from).copied()
            && let Some(joined_tbl) =
                find_catalog_table(catalog, joined.schema.as_deref(), &joined.table)
        {
            let joined_qual =
                format_identifier(engine, joined.alias.as_deref().unwrap_or(&joined.table));
            for (o_idx, &other) in prior.iter().enumerate() {
                if other.token_from == joined.token_from {
                    continue;
                }
                let Some(other_tbl) =
                    find_catalog_table(catalog, other.schema.as_deref(), &other.table)
                else {
                    continue;
                };
                let other_qual =
                    format_identifier(engine, other.alias.as_deref().unwrap_or(&other.table));
                let conditions = collect_join_conditions_for_pair(
                    engine,
                    catalog,
                    joined_tbl,
                    &joined_qual,
                    other_tbl,
                    &other_qual,
                );
                for cond in conditions {
                    if let Some(rank) = match_rank(&cond.clause, lower_prefix)
                        && seen.insert(cond.clause.to_ascii_lowercase())
                    {
                        scored.push((
                            cond.tier,
                            rank,
                            o_idx,
                            CompletionItem {
                                label: cond.clause.clone(),
                                insert_text: cond.clause,
                                kind: CompletionKind::Column,
                                detail: if cond.tier == 0 {
                                    "fk".into()
                                } else {
                                    "join".into()
                                },
                            },
                        ));
                    }
                }
            }
        }
    }

    // If the user started typing (or pressed Ctrl+Space), also include normal scoped aliases & columns.
    if explicit || prefix.len() >= 2 {
        let visible = visible_bindings(&scope.bindings, scope.cursor_depth);
        let multi = visible.len() > 1;
        for (b_idx, binding) in visible.iter().enumerate() {
            let display = binding.alias.as_deref().unwrap_or(&binding.table);
            if let Some(rank) = match_rank(display, lower_prefix)
                && seen.insert(format!("alias:{}", display.to_ascii_lowercase()))
            {
                scored.push((
                    4,
                    rank,
                    b_idx,
                    CompletionItem {
                        label: display.to_owned(),
                        insert_text: format_identifier(engine, display),
                        kind: CompletionKind::Alias,
                        detail: if binding.alias.is_some() {
                            binding.table.clone()
                        } else {
                            "table".into()
                        },
                    },
                ));
            }
        }
        for binding in &visible {
            let owner = binding.alias.as_deref().unwrap_or(&binding.table);
            let cols = resolve_binding_columns(binding, &scope.ctes, catalog);
            for (c_idx, col) in cols.iter().enumerate() {
                if let Some(rank) = match_rank(&col.name, lower_prefix)
                    && seen.insert(format!(
                        "col:{}:{}",
                        owner.to_ascii_lowercase(),
                        col.name.to_ascii_lowercase()
                    ))
                {
                    scored.push((
                        5,
                        rank,
                        c_idx,
                        CompletionItem {
                            label: col.name.clone(),
                            insert_text: format_identifier(engine, &col.name),
                            kind: CompletionKind::Column,
                            detail: format_column_detail(&col.data_type, multi.then_some(owner)),
                        },
                    ));
                }
            }
        }
    }

    scored.sort_by(|a, b| {
        a.1.cmp(&b.1)
            .then_with(|| a.0.cmp(&b.0))
            .then_with(|| a.2.cmp(&b.2))
    });
    let items: Vec<CompletionItem> = scored
        .into_iter()
        .take(MAX_GENERAL_ITEMS)
        .map(|(_, _, _, item)| item)
        .collect();
    if !explicit && !prefix.is_empty() && is_exact_single_match(&items, prefix) {
        return None;
    }
    (!items.is_empty()).then_some(CompletionResult {
        replace_from,
        replace_to: cursor,
        items,
    })
}

#[allow(clippy::too_many_arguments)]
fn complete_table_list(
    engine: DatabaseEngine,
    prefix: &str,
    lower_prefix: &str,
    replace_from: usize,
    cursor: usize,
    scope: &StatementScope,
    catalog: Option<&CompletionCatalog>,
    explicit: bool,
    mut items: Vec<(u8, u8, CompletionItem)>,
) -> Option<CompletionResult> {
    let mut seen: HashSet<String> = items
        .iter()
        .map(|(_, _, item)| item.label.to_ascii_lowercase())
        .collect();
    // Base group offset after any FK/inferred join suggestions (groups 0..=5).
    const CTE_GROUP: u8 = 6;
    const DEFAULT_TABLE_GROUP: u8 = 7;
    const OTHER_TABLE_GROUP: u8 = 8;
    const SCHEMA_GROUP: u8 = 9;
    const KEYWORD_GROUP: u8 = 10;

    // 1. CTEs
    for cte in &scope.ctes {
        if let Some(rank) = match_rank(&cte.name, lower_prefix)
            && seen.insert(cte.name.to_ascii_lowercase())
        {
            items.push((
                CTE_GROUP,
                rank,
                CompletionItem {
                    label: cte.name.clone(),
                    insert_text: format_identifier(engine, &cte.name),
                    kind: CompletionKind::Table,
                    detail: "cte".into(),
                },
            ));
        }
    }
    // 2. Tables and views from catalog (default schemas first).
    if let Some(catalog) = catalog {
        for tbl in &catalog.tables {
            if tbl.kind == "key" {
                continue;
            }
            let is_default = catalog
                .default_schemas
                .iter()
                .any(|s| s.eq_ignore_ascii_case(&tbl.schema));
            let rank = match_rank(&tbl.name, lower_prefix).or_else(|| {
                (!is_default)
                    .then(|| match_rank(&format!("{}.{}", tbl.schema, tbl.name), lower_prefix))
                    .flatten()
            });
            if let Some(rank) = rank {
                let (label, insert_text, group) = if is_default {
                    (
                        tbl.name.clone(),
                        format_identifier(engine, &tbl.name),
                        DEFAULT_TABLE_GROUP,
                    )
                } else {
                    (
                        format!("{}.{}", tbl.schema, tbl.name),
                        format!(
                            "{}.{}",
                            format_identifier(engine, &tbl.schema),
                            format_identifier(engine, &tbl.name)
                        ),
                        OTHER_TABLE_GROUP,
                    )
                };
                if seen.insert(label.to_ascii_lowercase()) {
                    items.push((
                        group,
                        rank,
                        CompletionItem {
                            label,
                            insert_text,
                            kind: if tbl.kind == "view" {
                                CompletionKind::View
                            } else {
                                CompletionKind::Table
                            },
                            detail: tbl.kind.clone(),
                        },
                    ));
                }
            }
        }
        // 3. Schemas
        for schema in &catalog.schemas {
            if let Some(rank) = match_rank(schema, lower_prefix)
                && seen.insert(format!("schema:{}", schema.to_ascii_lowercase()))
            {
                items.push((
                    SCHEMA_GROUP,
                    rank,
                    CompletionItem {
                        label: schema.clone(),
                        insert_text: format_identifier(engine, schema),
                        kind: CompletionKind::Schema,
                        detail: "schema".into(),
                    },
                ));
            }
        }
    }
    // 4. Keywords if prefix >= 2 or explicit
    if explicit || prefix.len() >= 2 {
        for kw_item in matching_keywords(prefix, lower_prefix, SQL_KEYWORDS, explicit) {
            if seen.insert(format!("kw:{}", kw_item.label.to_ascii_lowercase())) {
                items.push((KEYWORD_GROUP, 0, kw_item));
            }
        }
    }
    items.sort_by(|a, b| {
        a.1.cmp(&b.1)
            .then_with(|| a.0.cmp(&b.0))
            .then_with(|| a.2.label.len().cmp(&b.2.label.len()))
            .then_with(|| a.2.label.cmp(&b.2.label))
    });
    let result: Vec<CompletionItem> = items
        .into_iter()
        .take(MAX_GENERAL_ITEMS)
        .map(|(_, _, item)| item)
        .collect();
    if !explicit && !prefix.is_empty() && is_exact_single_match(&result, prefix) {
        return None;
    }
    (!result.is_empty()).then_some(CompletionResult {
        replace_from,
        replace_to: cursor,
        items: result,
    })
}

/// Finds join conditions linking `left_tbl` (qualified as `left_qual`) to
/// `right_tbl` (qualified as `right_qual`): declared FKs first, then inferred
/// `<stem>_id = id` matches when no FK covers that pair.
fn collect_join_conditions_for_pair(
    engine: DatabaseEngine,
    catalog: &CompletionCatalog,
    left_tbl: &CompletionTable,
    left_qual: &str,
    right_tbl: &CompletionTable,
    right_qual: &str,
) -> Vec<JoinCondition> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();

    // 1. Declared foreign keys in either direction.
    for fk in &catalog.foreign_keys {
        if fk.from_columns.is_empty() || fk.from_columns.len() != fk.to_columns.len() {
            continue;
        }
        let pairs: Option<Vec<(&str, &str)>> =
            if fk.from_schema.eq_ignore_ascii_case(&left_tbl.schema)
                && fk.from_table.eq_ignore_ascii_case(&left_tbl.name)
                && fk.to_schema.eq_ignore_ascii_case(&right_tbl.schema)
                && fk.to_table.eq_ignore_ascii_case(&right_tbl.name)
            {
                Some(
                    fk.from_columns
                        .iter()
                        .zip(&fk.to_columns)
                        .map(|(a, b)| (a.as_str(), b.as_str()))
                        .collect(),
                )
            } else if fk.from_schema.eq_ignore_ascii_case(&right_tbl.schema)
                && fk.from_table.eq_ignore_ascii_case(&right_tbl.name)
                && fk.to_schema.eq_ignore_ascii_case(&left_tbl.schema)
                && fk.to_table.eq_ignore_ascii_case(&left_tbl.name)
            {
                Some(
                    fk.to_columns
                        .iter()
                        .zip(&fk.from_columns)
                        .map(|(a, b)| (a.as_str(), b.as_str()))
                        .collect(),
                )
            } else {
                None
            };

        if let Some(pairs) = pairs {
            let clause = pairs
                .into_iter()
                .map(|(lc, rc)| {
                    format!(
                        "{left_qual}.{} = {right_qual}.{}",
                        format_identifier(engine, lc),
                        format_identifier(engine, rc)
                    )
                })
                .collect::<Vec<_>>()
                .join(" AND ");
            if seen.insert(clause.to_ascii_lowercase()) {
                out.push(JoinCondition { clause, tier: 0 });
            }
        }
    }

    // 2. Fallback heuristic for schemas without explicit FK constraints:
    // match `<stem>_id` on one table to `id` on the other.
    if out.is_empty() {
        let right_id = right_tbl
            .columns
            .iter()
            .find(|c| c.name.eq_ignore_ascii_case("id"))
            .map(|c| c.name.as_str());
        if let Some(right_id) = right_id {
            for col in &left_tbl.columns {
                if let Some(stem) = strip_id_suffix(&col.name)
                    && let Some(match_tier) = table_matches_stem(&right_tbl.name, stem)
                {
                    let clause = format!(
                        "{left_qual}.{} = {right_qual}.{}",
                        format_identifier(engine, &col.name),
                        format_identifier(engine, right_id)
                    );
                    if seen.insert(clause.to_ascii_lowercase()) {
                        out.push(JoinCondition {
                            clause,
                            tier: 1 + match_tier,
                        });
                    }
                }
            }
        }
        let left_id = left_tbl
            .columns
            .iter()
            .find(|c| c.name.eq_ignore_ascii_case("id"))
            .map(|c| c.name.as_str());
        if let Some(left_id) = left_id {
            for col in &right_tbl.columns {
                if let Some(stem) = strip_id_suffix(&col.name)
                    && let Some(match_tier) = table_matches_stem(&left_tbl.name, stem)
                {
                    let clause = format!(
                        "{left_qual}.{} = {right_qual}.{}",
                        format_identifier(engine, left_id),
                        format_identifier(engine, &col.name)
                    );
                    if seen.insert(clause.to_ascii_lowercase()) {
                        out.push(JoinCondition {
                            clause,
                            tier: 1 + match_tier,
                        });
                    }
                }
            }
        }
    }

    out
}

fn strip_id_suffix(col: &str) -> Option<&str> {
    let lower_end = col.len().checked_sub(3)?;
    col.get(lower_end..)
        .is_some_and(|s| s.eq_ignore_ascii_case("_id"))
        .then(|| &col[..lower_end])
        .filter(|stem| stem.len() >= 2)
}

/// Returns `Some(0)` for an exact/plural match on the full table name,
/// `Some(1)` for an underscore-separated suffix match (`chat_sessions` for
/// `session`), or `None` if it does not match.
fn table_matches_stem(table_name: &str, stem: &str) -> Option<u8> {
    if stem.len() < 2 {
        return None;
    }
    let table = table_name.to_ascii_lowercase();
    let stem = stem.to_ascii_lowercase();
    if singular_matches_word(&table, &stem) {
        return Some(0);
    }
    if let Some((_, tail)) = table.rsplit_once('_')
        && singular_matches_word(tail, &stem)
    {
        return Some(1);
    }
    None
}

fn singular_matches_word(word: &str, stem: &str) -> bool {
    if word == stem {
        return true;
    }
    if word.len() == stem.len() + 1 && word.starts_with(stem) && word.ends_with('s') {
        return true;
    }
    if word.len() == stem.len() + 2 && word.starts_with(stem) && word.ends_with("es") {
        return true;
    }
    if let Some(base) = stem.strip_suffix('y')
        && word.len() == base.len() + 3
        && word.starts_with(base)
        && word.ends_with("ies")
    {
        return true;
    }
    false
}

// ---- Lookup & formatting helpers -------------------------------------------

fn find_binding<'a>(bindings: &'a [TableBinding], name: &str) -> Option<&'a TableBinding> {
    bindings
        .iter()
        .find(|b| {
            b.alias
                .as_deref()
                .is_some_and(|a| a.eq_ignore_ascii_case(name))
        })
        .or_else(|| bindings.iter().find(|b| b.table.eq_ignore_ascii_case(name)))
}

fn find_binding_for_depth<'a>(
    bindings: &'a [TableBinding],
    name: &str,
    cursor_depth: usize,
) -> Option<&'a TableBinding> {
    // Prefer exact alias match at cursor_depth, then enclosing depths, then table name.
    for depth in (0..=cursor_depth).rev() {
        if let Some(b) = bindings.iter().find(|b| {
            b.depth == depth
                && b.alias
                    .as_deref()
                    .is_some_and(|a| a.eq_ignore_ascii_case(name))
        }) {
            return Some(b);
        }
        if let Some(b) = bindings
            .iter()
            .find(|b| b.depth == depth && b.table.eq_ignore_ascii_case(name))
        {
            return Some(b);
        }
    }
    find_binding(bindings, name)
}

fn visible_bindings(bindings: &[TableBinding], cursor_depth: usize) -> Vec<&TableBinding> {
    let mut out = Vec::new();
    for depth in (0..=cursor_depth).rev() {
        for b in bindings {
            if b.depth == depth {
                out.push(b);
            }
        }
    }
    out
}

fn resolve_binding_columns(
    binding: &TableBinding,
    ctes: &[CteDef],
    catalog: Option<&CompletionCatalog>,
) -> Vec<CompletionColumn> {
    if let Some(cols) = &binding.inline_columns {
        return cols.clone();
    }
    if binding.schema.is_none()
        && let Some(cte) = ctes
            .iter()
            .find(|c| c.name.eq_ignore_ascii_case(&binding.table))
    {
        return cte.columns.clone();
    }
    if let Some(catalog) = catalog
        && let Some(tbl) = find_catalog_table(catalog, binding.schema.as_deref(), &binding.table)
    {
        return tbl.columns.clone();
    }
    Vec::new()
}

fn find_catalog_table<'a>(
    catalog: &'a CompletionCatalog,
    schema: Option<&str>,
    table: &str,
) -> Option<&'a CompletionTable> {
    if let Some(schema) = schema {
        return catalog
            .tables
            .iter()
            .find(|t| t.schema == schema && t.name == table)
            .or_else(|| {
                catalog.tables.iter().find(|t| {
                    t.schema.eq_ignore_ascii_case(schema) && t.name.eq_ignore_ascii_case(table)
                })
            });
    }
    // Check default_schemas in search_path order first.
    for default_schema in &catalog.default_schemas {
        if let Some(found) = catalog.tables.iter().find(|t| {
            t.schema.eq_ignore_ascii_case(default_schema) && t.name.eq_ignore_ascii_case(table)
        }) {
            return Some(found);
        }
    }
    // Fall back to any matching table in the catalog.
    catalog.tables.iter().find(|t| t.name == table).or_else(|| {
        catalog
            .tables
            .iter()
            .find(|t| t.name.eq_ignore_ascii_case(table))
    })
}

/// Returns `Some(0)` for prefix match, `Some(1)` for substring match, `None` otherwise.
fn match_rank(candidate: &str, lower_prefix: &str) -> Option<u8> {
    if lower_prefix.is_empty() {
        return Some(0);
    }
    let lower_cand = candidate.to_ascii_lowercase();
    if lower_cand.starts_with(lower_prefix) {
        Some(0)
    } else if lower_cand.contains(lower_prefix) {
        Some(1)
    } else {
        None
    }
}

fn rank_columns(
    engine: DatabaseEngine,
    columns: &[CompletionColumn],
    lower_prefix: &str,
    owner: Option<&str>,
) -> Vec<CompletionItem> {
    let mut scored: Vec<(u8, usize, CompletionItem)> = columns
        .iter()
        .enumerate()
        .filter_map(|(idx, col)| {
            let rank = match_rank(&col.name, lower_prefix)?;
            Some((
                rank,
                idx,
                CompletionItem {
                    label: col.name.clone(),
                    insert_text: format_identifier(engine, &col.name),
                    kind: CompletionKind::Column,
                    detail: format_column_detail(&col.data_type, owner),
                },
            ))
        })
        .collect();
    // Preserve table definition order within the same match tier!
    scored.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    scored
        .into_iter()
        .take(MAX_DOT_ITEMS)
        .map(|(_, _, item)| item)
        .collect()
}

fn format_column_detail(data_type: &str, owner: Option<&str>) -> String {
    let short = short_type(data_type);
    match (owner, short.is_empty()) {
        (Some(owner), false) => format!("{owner} · {short}"),
        (Some(owner), true) => owner.to_owned(),
        (None, false) => short.to_owned(),
        (None, true) => "column".into(),
    }
}

fn short_type(data_type: &str) -> &str {
    match data_type {
        "timestamp with time zone" => "timestamptz",
        "timestamp without time zone" => "timestamp",
        "time with time zone" => "timetz",
        "time without time zone" => "time",
        "character varying" => "varchar",
        "double precision" => "float8",
        other => other,
    }
}

/// Quotes an identifier only when the database requires it (uppercase in
/// PostgreSQL, whitespace/punctuation, leading digit, or reserved SQL keyword).
fn format_identifier(engine: DatabaseEngine, name: &str) -> String {
    let mysql = engine == DatabaseEngine::Mysql;
    let simple = !name.is_empty()
        && name.bytes().enumerate().all(|(idx, b)| {
            if idx == 0 {
                if mysql {
                    b.is_ascii_alphabetic() || b == b'_'
                } else {
                    b.is_ascii_lowercase() || b == b'_'
                }
            } else if mysql {
                b.is_ascii_alphanumeric() || b == b'_' || b == b'$'
            } else {
                b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'$'
            }
        });
    if simple && !is_reserved_identifier(name) {
        name.to_owned()
    } else if mysql {
        format!("`{}`", name.replace('`', "``"))
    } else {
        format!("\"{}\"", name.replace('"', "\"\""))
    }
}

fn is_reserved_identifier(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "all"
            | "and"
            | "as"
            | "asc"
            | "case"
            | "check"
            | "constraint"
            | "create"
            | "default"
            | "delete"
            | "desc"
            | "distinct"
            | "do"
            | "drop"
            | "else"
            | "end"
            | "false"
            | "for"
            | "foreign"
            | "from"
            | "full"
            | "grant"
            | "group"
            | "having"
            | "in"
            | "inner"
            | "insert"
            | "into"
            | "is"
            | "join"
            | "left"
            | "limit"
            | "not"
            | "null"
            | "offset"
            | "on"
            | "or"
            | "order"
            | "outer"
            | "primary"
            | "references"
            | "returning"
            | "right"
            | "select"
            | "table"
            | "then"
            | "to"
            | "true"
            | "union"
            | "unique"
            | "update"
            | "user"
            | "using"
            | "values"
            | "when"
            | "where"
            | "window"
            | "with"
    )
}

const CLAUSE_KEYWORDS_AFTER_TABLE: &[&str] = &[
    "cross",
    "full",
    "group",
    "having",
    "inner",
    "join",
    "left",
    "limit",
    "offset",
    "on",
    "order",
    "outer",
    "returning",
    "right",
    "set",
    "union",
    "using",
    "where",
    "window",
];

const SQL_FUNCTIONS: &[&str] = &[
    "array_agg",
    "avg",
    "coalesce",
    "concat",
    "count",
    "current_date",
    "current_timestamp",
    "date_trunc",
    "dense_rank",
    "extract",
    "greatest",
    "jsonb_agg",
    "jsonb_build_object",
    "lag",
    "lead",
    "least",
    "length",
    "lower",
    "max",
    "min",
    "now",
    "nullif",
    "rank",
    "replace",
    "round",
    "row_number",
    "string_agg",
    "substring",
    "sum",
    "to_char",
    "trim",
    "upper",
];

fn matching_keywords(
    prefix: &str,
    lower_prefix: &str,
    words: &[&str],
    explicit: bool,
) -> Vec<CompletionItem> {
    let start = words.partition_point(|&word| word < lower_prefix);
    if !explicit && words.get(start) == Some(&lower_prefix) {
        return Vec::new();
    }
    let keep_lower = !prefix.is_empty() && prefix.bytes().all(|b| !b.is_ascii_uppercase());
    words[start..]
        .iter()
        .take_while(|word| word.starts_with(lower_prefix))
        .map(|word| {
            let text = if keep_lower {
                (*word).to_owned()
            } else {
                word.to_ascii_uppercase()
            };
            CompletionItem {
                label: text.clone(),
                insert_text: text,
                kind: CompletionKind::Keyword,
                detail: "keyword".into(),
            }
        })
        .collect()
}

fn matching_functions(prefix: &str, lower_prefix: &str, explicit: bool) -> Vec<CompletionItem> {
    let start = SQL_FUNCTIONS.partition_point(|&word| word < lower_prefix);
    if !explicit && SQL_FUNCTIONS.get(start) == Some(&lower_prefix) {
        return Vec::new();
    }
    let keep_lower = !prefix.is_empty() && prefix.bytes().all(|b| !b.is_ascii_uppercase());
    SQL_FUNCTIONS[start..]
        .iter()
        .take_while(|word| word.starts_with(lower_prefix))
        .map(|word| {
            let text = if keep_lower {
                (*word).to_owned()
            } else {
                word.to_ascii_uppercase()
            };
            CompletionItem {
                label: text.clone(),
                insert_text: text,
                kind: CompletionKind::Function,
                detail: "function".into(),
            }
        })
        .collect()
}

fn is_exact_single_match(items: &[CompletionItem], prefix: &str) -> bool {
    items.len() == 1
        && (items[0].label.eq_ignore_ascii_case(prefix)
            || items[0].insert_text.eq_ignore_ascii_case(prefix))
}

fn is_exact_unqualified_dismissal(items: &[CompletionItem], prefix: &str) -> bool {
    if prefix.is_empty() {
        return false;
    }
    // Dismiss if the top item is an exact match for a keyword or the sole match.
    if is_exact_single_match(items, prefix) {
        return true;
    }
    let lower = prefix.to_ascii_lowercase();
    SQL_KEYWORDS.binary_search(&lower.as_str()).is_ok()
        && items
            .first()
            .is_some_and(|item| item.kind == CompletionKind::Keyword)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PG: DatabaseEngine = DatabaseEngine::Postgres;
    const MY: DatabaseEngine = DatabaseEngine::Mysql;
    const RD: DatabaseEngine = DatabaseEngine::Redis;

    fn sample_catalog() -> CompletionCatalog {
        let col = |name: &str, data_type: &str| CompletionColumn {
            name: name.into(),
            data_type: data_type.into(),
        };
        CompletionCatalog {
            schemas: vec!["public".into(), "billing".into()],
            default_schemas: vec!["public".into()],
            tables: vec![
                CompletionTable {
                    schema: "public".into(),
                    name: "users".into(),
                    kind: "table".into(),
                    columns: vec![
                        col("id", "bigint"),
                        col("email", "text"),
                        col("full_name", "text"),
                        col("created_at", "timestamp with time zone"),
                        col("deleted_at", "timestamp with time zone"),
                    ],
                },
                CompletionTable {
                    schema: "public".into(),
                    name: "chat_sessions".into(),
                    kind: "table".into(),
                    columns: vec![
                        col("id", "bigint"),
                        col("user_id", "bigint"),
                        col("started_at", "timestamp with time zone"),
                    ],
                },
                CompletionTable {
                    schema: "public".into(),
                    name: "messages".into(),
                    kind: "table".into(),
                    columns: vec![
                        col("id", "bigint"),
                        col("session_id", "bigint"),
                        col("external_id", "text"),
                        col("channel_id", "text"),
                        col("payload", "jsonb"),
                        col("created_at", "timestamp with time zone"),
                        col("deleted_at", "timestamp with time zone"),
                    ],
                },
                CompletionTable {
                    schema: "public".into(),
                    name: "channels".into(),
                    kind: "table".into(),
                    columns: vec![col("id", "text"), col("name", "text")],
                },
                CompletionTable {
                    schema: "public".into(),
                    name: "active_users".into(),
                    kind: "view".into(),
                    columns: vec![col("id", "bigint"), col("email", "text")],
                },
                CompletionTable {
                    schema: "billing".into(),
                    name: "invoices".into(),
                    kind: "table".into(),
                    columns: vec![
                        col("invoice_id", "uuid"),
                        col("user_id", "bigint"),
                        col("amount", "numeric"),
                    ],
                },
                CompletionTable {
                    schema: "public".into(),
                    name: "MixedTable".into(),
                    kind: "table".into(),
                    columns: vec![col("UserId", "bigint"), col("user", "text")],
                },
            ],
            foreign_keys: vec![crate::models::CompletionForeignKey {
                from_schema: "billing".into(),
                from_table: "invoices".into(),
                from_columns: vec!["user_id".into()],
                to_schema: "public".into(),
                to_table: "users".into(),
                to_columns: vec!["id".into()],
            }],
        }
    }

    fn labels(result: Option<CompletionResult>) -> Vec<String> {
        result
            .map(|r| r.items.into_iter().map(|i| i.label).collect())
            .unwrap_or_default()
    }

    #[test]
    fn screenshot_query_completes_alias_columns_after_dot() {
        let catalog = sample_catalog();
        let sql = "SELECT m.external_id, m.channel_id, m.payload->>'text' AS text, m.created_at\n\
                   FROM users u\n\
                   JOIN chat_sessions s ON s.user_id = u.id\n\
                   JOIN messages m ON m.session_id = s.id\n\
                   WHERE u.id = 117 and u.\n\
                   \n\
                     AND m.deleted_at IS NULL\n\
                   ORDER BY m.created_at DESC;";
        let cursor = sql.find("and u.").unwrap() + "and u.".len();
        let res = complete(PG, sql, cursor, Some(&catalog), false).expect("completions");
        assert_eq!(res.replace_from, cursor);
        assert_eq!(res.replace_to, cursor);
        assert_eq!(
            res.items
                .iter()
                .map(|i| i.label.as_str())
                .collect::<Vec<_>>(),
            vec!["id", "email", "full_name", "created_at", "deleted_at"]
        );
        assert_eq!(res.items[0].detail, "bigint");
        assert_eq!(res.items[3].detail, "timestamptz");
    }

    #[test]
    fn forward_alias_resolution_in_select_list() {
        let catalog = sample_catalog();
        let sql = "SELECT u.em FROM users u";
        let cursor = "SELECT u.em".len();
        let res = complete(PG, sql, cursor, Some(&catalog), false).unwrap();
        assert_eq!(res.replace_from, "SELECT u.".len());
        assert_eq!(labels(Some(res)), vec!["email"]);
    }

    #[test]
    fn schema_dot_and_schema_table_dot_completion() {
        let catalog = sample_catalog();
        let sql = "SELECT * FROM billing.";
        let res = complete(PG, sql, sql.len(), Some(&catalog), false).unwrap();
        assert_eq!(labels(Some(res)), vec!["invoices"]);

        let sql2 = "SELECT billing.invoices. FROM billing.invoices";
        let cursor = "SELECT billing.invoices.".len();
        let res2 = complete(PG, sql2, cursor, Some(&catalog), false).unwrap();
        assert_eq!(labels(Some(res2)), vec!["invoice_id", "user_id", "amount"]);
    }

    #[test]
    fn unaliased_table_dot_works_before_from_clause() {
        let catalog = sample_catalog();
        let sql = "SELECT users.";
        let res = complete(PG, sql, sql.len(), Some(&catalog), false).unwrap();
        assert_eq!(
            labels(Some(res)),
            vec!["id", "email", "full_name", "created_at", "deleted_at"]
        );
    }

    #[test]
    fn from_and_join_suggest_tables_without_hijacking_aliases() {
        let catalog = sample_catalog();
        let sql = "SELECT * FROM u";
        let res = complete(PG, sql, sql.len(), Some(&catalog), false).unwrap();
        assert_eq!(res.items[0].label, "users");
        assert_eq!(res.items[0].kind, CompletionKind::Table);

        // Typing a 1-letter alias after a table name must NOT pop up completions.
        let alias_sql = "SELECT * FROM users u";
        assert!(complete(PG, alias_sql, alias_sql.len(), Some(&catalog), false).is_none());

        // Typing `AS text` must NOT pop up completions.
        let as_sql = "SELECT m.id AS x FROM messages m";
        let cursor = "SELECT m.id AS x".len();
        assert!(complete(PG, as_sql, cursor, Some(&catalog), false).is_none());

        // Typing `WHERE` after `FROM users ` completes the clause keyword.
        let where_sql = "SELECT * FROM users wh";
        let res = complete(PG, where_sql, where_sql.len(), Some(&catalog), false).unwrap();
        assert_eq!(labels(Some(res)), vec!["where"]);
    }

    #[test]
    fn unqualified_columns_in_scope_appear_in_where_and_select() {
        let catalog = sample_catalog();
        let sql = "SELECT * FROM users WHERE em";
        let res = complete(PG, sql, sql.len(), Some(&catalog), false).unwrap();
        assert_eq!(res.items[0].label, "email");
        assert_eq!(res.items[0].detail, "text");
    }

    #[test]
    fn cte_and_subquery_columns_complete_after_dot() {
        let catalog = sample_catalog();
        let cte_sql =
            "WITH recent AS (SELECT u.id, u.email AS addr FROM users u) SELECT r. FROM recent r";
        let cursor = cte_sql.find("SELECT r.").unwrap() + "SELECT r.".len();
        let res = complete(PG, cte_sql, cursor, Some(&catalog), false).unwrap();
        assert_eq!(labels(Some(res.clone())), vec!["id", "addr"]);
        assert_eq!(res.items[0].detail, "bigint");
        assert_eq!(res.items[1].detail, "text");

        let sub_sql = "SELECT sub. FROM (SELECT id, payload FROM messages) sub";
        let cursor = "SELECT sub.".len();
        let res = complete(PG, sub_sql, cursor, Some(&catalog), false).unwrap();
        assert_eq!(labels(Some(res)), vec!["id", "payload"]);
    }

    #[test]
    fn insert_column_list_suggests_table_columns() {
        let catalog = sample_catalog();
        let sql = "INSERT INTO users (e";
        let res = complete(PG, sql, sql.len(), Some(&catalog), false).unwrap();
        assert_eq!(res.items[0].label, "email");
    }

    #[test]
    fn quotes_mixed_case_and_reserved_identifiers() {
        let catalog = sample_catalog();
        let sql = "SELECT mt. FROM \"MixedTable\" mt";
        let cursor = "SELECT mt.".len();
        let res = complete(PG, sql, cursor, Some(&catalog), false).unwrap();
        assert_eq!(res.items[0].label, "UserId");
        assert_eq!(res.items[0].insert_text, "\"UserId\"");
        assert_eq!(res.items[1].label, "user");
        assert_eq!(res.items[1].insert_text, "\"user\"");

        let my_res = complete(
            MY,
            "SELECT mt. FROM `MixedTable` mt",
            cursor,
            Some(&catalog),
            false,
        )
        .unwrap();
        assert_eq!(my_res.items[0].insert_text, "UserId");
        assert_eq!(my_res.items[1].insert_text, "`user`");
    }

    #[test]
    fn suppresses_inside_comments_strings_and_numbers() {
        let catalog = sample_catalog();
        assert!(complete(PG, "SELECT 'u.' FROM users u", 10, Some(&catalog), false).is_none());
        assert!(complete(PG, "SELECT 1 -- u.", 14, Some(&catalog), false).is_none());
        assert!(
            complete(
                PG,
                "SELECT /* u. */ 1 FROM users u",
                12,
                Some(&catalog),
                false
            )
            .is_none()
        );
        assert!(complete(PG, "SELECT 3.", 9, Some(&catalog), false).is_none());
    }

    #[test]
    fn multi_statement_scopes_are_isolated() {
        let catalog = sample_catalog();
        let sql = "SELECT * FROM users u;\nSELECT u. FROM messages m";
        let cursor = sql.find("SELECT u.").unwrap() + "SELECT u.".len();
        // `u` is not bound in statement 2, so it shouldn't leak from statement 1.
        assert!(complete(PG, sql, cursor, Some(&catalog), false).is_none());
    }

    #[test]
    fn exact_match_dismisses_auto_but_explicit_still_works() {
        let catalog = sample_catalog();
        assert!(complete(PG, "SELECT", 6, Some(&catalog), false).is_none());
        assert!(complete(PG, "SELECT u.email FROM users u", 14, Some(&catalog), false).is_none());
        let explicit =
            complete(PG, "SELECT u.email FROM users u", 14, Some(&catalog), true).unwrap();
        assert_eq!(labels(Some(explicit)), vec!["email"]);
    }

    #[test]
    fn redis_completes_commands_and_keys() {
        let catalog = CompletionCatalog {
            schemas: vec!["string".into(), "hash".into()],
            default_schemas: vec![],
            tables: vec![
                CompletionTable {
                    schema: "string".into(),
                    name: "greeting".into(),
                    kind: "key".into(),
                    columns: vec![],
                },
                CompletionTable {
                    schema: "hash".into(),
                    name: "user:1".into(),
                    kind: "key".into(),
                    columns: vec![],
                },
            ],
            foreign_keys: vec![],
        };
        let cmd = complete(RD, "hge", 3, Some(&catalog), false).unwrap();
        assert!(cmd.items.iter().any(|i| i.label == "hget"));

        let key = complete(RD, "GET gr", 6, Some(&catalog), false).unwrap();
        assert_eq!(key.items[0].label, "greeting");
        assert_eq!(key.items[0].detail, "string");
    }

    #[test]
    fn join_space_suggests_fk_and_inferred_tables_with_on_clauses() {
        let catalog = sample_catalog();
        let sql = "SELECT m.external_id\n\
                   FROM users u\n\
                   JOIN chat_sessions s ON s.user_id = u.id\n\
                   JOIN messages m ON m.session_id = s.id\n\
                   join \n\
                   WHERE u.id = 117";
        let cursor = sql.find("join ").unwrap() + "join ".len();
        let res = complete(PG, sql, cursor, Some(&catalog), false).expect("join suggestions");
        let items = labels(Some(res.clone()));
        // Declared FK (`billing.invoices` -> `users`) ranks first.
        assert_eq!(items[0], "billing.invoices ON invoices.user_id = u.id");
        assert_eq!(res.items[0].detail, "fk · users");
        // Inferred `_id` join (`channels.id = m.channel_id`) also appears!
        assert!(
            items.contains(&"channels ON channels.id = m.channel_id".to_owned()),
            "items={items:?}"
        );
        // Plain table names still appear for custom joins.
        assert!(items.contains(&"channels".to_owned()));
    }

    #[test]
    fn join_on_space_suggests_fk_and_inferred_conditions_using_aliases() {
        let catalog = sample_catalog();
        // Declared FK with user-chosen alias `inv`.
        let sql1 = "SELECT * FROM users u JOIN billing.invoices inv ON ";
        let res1 = complete(PG, sql1, sql1.len(), Some(&catalog), false).unwrap();
        assert_eq!(res1.items[0].label, "inv.user_id = u.id");
        assert_eq!(res1.items[0].detail, "fk");

        // Inferred suffix `_id` match (`messages.session_id` -> `chat_sessions.id`).
        let sql2 = "SELECT * FROM chat_sessions s JOIN messages m ON ";
        let res2 = complete(PG, sql2, sql2.len(), Some(&catalog), false).unwrap();
        assert_eq!(res2.items[0].label, "m.session_id = s.id");
        assert_eq!(res2.items[0].detail, "join");
    }

    #[test]
    fn from_space_auto_opens_tables_but_bare_newline_does_not() {
        let catalog = sample_catalog();
        let with_space = "SELECT * FROM ";
        let res = complete(PG, with_space, with_space.len(), Some(&catalog), false).unwrap();
        assert!(labels(Some(res)).contains(&"users".to_owned()));

        let bare_newline = "SELECT * FROM\n";
        assert!(complete(PG, bare_newline, bare_newline.len(), Some(&catalog), false).is_none());
    }
}
