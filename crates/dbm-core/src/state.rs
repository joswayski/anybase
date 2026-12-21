use std::collections::HashMap;
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::Mutex;
use uuid::Uuid;

use crate::error::{AppError, AppResult};
use crate::keyring_store::CredentialStore;
use crate::models::{
    ConnectionProfile, MutationBatch, MutationResult, ProfileSummary, QueryHistoryEntry,
    QueryRequest, QueryResponse, SaveProfileInput,
};
use crate::session::DbSession;
use crate::sql_text::history_text;
use crate::storage::LocalStore;

/// How long the connection check before a query may take. After sleep, a
/// dropped VPN, or a NAT timeout a socket can stay half-open: the check is
/// sent and never answered, and the OS only gives up after minutes. Past this
/// limit the connection counts as lost and is reopened.
const PREFLIGHT_TIMEOUT: Duration = Duration::from_secs(10);

struct ProfileLifecycle {
    lock: Arc<Mutex<()>>,
    generation: u64,
}

impl Default for ProfileLifecycle {
    fn default() -> Self {
        Self {
            lock: Arc::new(Mutex::new(())),
            generation: 0,
        }
    }
}

pub struct AppState {
    pub store: LocalStore,
    pub credentials: CredentialStore,
    pub sessions: Mutex<HashMap<Uuid, Arc<DbSession>>>,
    lifecycle: std::sync::Mutex<HashMap<Uuid, ProfileLifecycle>>,
}

impl AppState {
    pub fn new() -> AppResult<Self> {
        Ok(Self {
            store: LocalStore::new()?,
            credentials: CredentialStore::default(),
            sessions: Mutex::new(HashMap::new()),
            lifecycle: std::sync::Mutex::new(HashMap::new()),
        })
    }

    pub fn mobile(path: &std::path::Path) -> AppResult<Self> {
        Ok(Self {
            store: LocalStore::from_path(path)?,
            credentials: CredentialStore::in_memory(),
            sessions: Mutex::new(HashMap::new()),
            lifecycle: std::sync::Mutex::new(HashMap::new()),
        })
    }

    #[cfg(test)]
    pub(crate) fn from_store(store: LocalStore) -> Self {
        Self {
            store,
            credentials: CredentialStore::default(),
            sessions: Mutex::new(HashMap::new()),
            lifecycle: std::sync::Mutex::new(HashMap::new()),
        }
    }

    fn profile_lock(&self, profile_id: Uuid) -> Arc<Mutex<()>> {
        let mut map = self
            .lifecycle
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        map.entry(profile_id).or_default().lock.clone()
    }

    fn generation(&self, profile_id: Uuid) -> u64 {
        let map = self
            .lifecycle
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        map.get(&profile_id).map_or(0, |entry| entry.generation)
    }

    fn bump_generation(&self, profile_id: Uuid) -> u64 {
        let mut map = self
            .lifecycle
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let entry = map.entry(profile_id).or_default();
        entry.generation = entry.generation.wrapping_add(1);
        entry.generation
    }

    pub async fn session(&self, profile_id: Uuid) -> AppResult<Arc<DbSession>> {
        self.sessions
            .lock()
            .await
            .get(&profile_id)
            .cloned()
            .ok_or(AppError::NotConnected)
    }

    pub fn profile(&self, profile_id: Uuid) -> AppResult<ConnectionProfile> {
        self.store
            .get_profile(profile_id)?
            .ok_or(AppError::ProfileNotFound)
    }

    pub fn connection_url(
        &self,
        input: &SaveProfileInput,
        include_password: bool,
    ) -> AppResult<String> {
        let password = if include_password {
            match &input.password {
                Some(password) => Some(password.clone()),
                None => input
                    .id
                    .map(|id| self.credentials.get_password(id))
                    .transpose()?
                    .flatten(),
            }
        } else {
            None
        };
        crate::connection_url::format_connection_url(input, password.as_deref())
            .map_err(AppError::InvalidInput)
    }

    pub fn profile_summaries(&self) -> AppResult<Vec<ProfileSummary>> {
        Ok(self
            .store
            .list_profiles()?
            .into_iter()
            .map(|profile| ProfileSummary { profile })
            .collect())
    }

    async fn get_password_async(&self, profile_id: Uuid) -> AppResult<Option<String>> {
        let credentials = self.credentials.clone();
        tokio::task::spawn_blocking(move || credentials.get_password(profile_id))
            .await
            .map_err(|error| AppError::Credential(error.to_string()))?
    }

    async fn connect_locked(
        &self,
        profile: ConnectionProfile,
        generation: u64,
    ) -> AppResult<Arc<DbSession>> {
        let profile_id = profile.id;
        let password = self.get_password_async(profile_id).await?;
        let session = Arc::new(DbSession::connect(profile, password).await?);
        if self.generation(profile_id) != generation {
            session.close().await;
            return Err(AppError::NotConnected);
        }
        let previous = {
            let mut sessions = self.sessions.lock().await;
            if self.generation(profile_id) != generation {
                drop(sessions);
                session.close().await;
                return Err(AppError::NotConnected);
            }
            sessions.insert(profile_id, session.clone())
        };
        if let Some(previous) = previous {
            previous.close().await;
        }
        Ok(session)
    }

    pub async fn connect(&self, profile: ConnectionProfile) -> AppResult<Arc<DbSession>> {
        let lock = self.profile_lock(profile.id);
        let _guard = lock.lock().await;
        let generation = self.generation(profile.id);
        self.connect_locked(profile, generation).await
    }

    async fn reconnect_if_same(
        &self,
        profile_id: Uuid,
        failed: &Arc<DbSession>,
    ) -> AppResult<Arc<DbSession>> {
        let lock = self.profile_lock(profile_id);
        let _guard = lock.lock().await;
        let current = self.sessions.lock().await.get(&profile_id).cloned();
        match current {
            None => Err(AppError::NotConnected),
            Some(existing) if !Arc::ptr_eq(&existing, failed) => Ok(existing),
            Some(_) => {
                let generation = self.generation(profile_id);
                self.connect_locked(failed.profile().clone(), generation)
                    .await
            }
        }
    }

    pub async fn connect_database(
        &self,
        profile_id: Uuid,
        database: &str,
    ) -> AppResult<Arc<DbSession>> {
        let store = self.store.clone();
        let mut profile = tokio::task::spawn_blocking(move || {
            store
                .get_profile(profile_id)?
                .ok_or(AppError::ProfileNotFound)
        })
        .await
        .map_err(|error| AppError::Storage(error.to_string()))??;
        profile.default_database = database.trim().to_owned();
        profile.validate()?;
        let session = self.connect(profile).await?;
        // Only a successful switch replaces the saved connection target.
        let store = self.store.clone();
        let remembered = session.profile().default_database.clone();
        tokio::task::spawn_blocking(move || store.remember_database(profile_id, &remembered))
            .await
            .map_err(|error| AppError::Storage(error.to_string()))??;
        Ok(session)
    }

    pub async fn with_session_retry<T, F, Fut>(
        &self,
        profile_id: Uuid,
        operation: F,
    ) -> AppResult<T>
    where
        F: Fn(Arc<DbSession>) -> Fut,
        Fut: Future<Output = AppResult<T>>,
    {
        let session = self.session(profile_id).await?;
        match operation(session.clone()).await {
            Err(error) if error.is_connection_lost() => {
                tracing::info!(%profile_id, "database connection lost; reconnecting");
                // Reconnect with the session's own profile so a database the user
                // switched to stays selected instead of reverting to the saved default.
                let session = self.reconnect_if_same(profile_id, &session).await?;
                operation(session).await
            }
            result => result,
        }
    }

    pub async fn disconnect(&self, profile_id: Uuid) {
        self.bump_generation(profile_id);
        let previous = self.sessions.lock().await.remove(&profile_id);
        if let Some(previous) = previous {
            previous.close().await;
        }
    }

    /// Removes lifecycle tracking for a profile after it has been disconnected
    /// and deleted from storage so the map does not grow unboundedly.
    pub fn prune_lifecycle(&self, profile_id: Uuid) {
        self.lifecycle
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&profile_id);
    }

    pub async fn close_all(&self) {
        let sessions: Vec<Arc<DbSession>> = {
            let mut map = self.sessions.lock().await;
            let mut lifecycle = self
                .lifecycle
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            for (&profile_id, entry) in lifecycle.iter_mut() {
                let _ = profile_id;
                entry.generation = entry.generation.wrapping_add(1);
            }
            map.drain().map(|(_, session)| session).collect()
        };
        for session in sessions {
            session.close().await;
        }
    }

    /// Saves a profile and, when the editor supplied one, its password. The
    /// password is stored first, so a credential-store failure saves nothing:
    /// a half-saved profile would stay hidden until the next launch, and each
    /// retry would add the same connection again.
    pub fn save_profile(&self, mut input: SaveProfileInput) -> AppResult<ConnectionProfile> {
        let existing = input.id.is_some();
        let id = *input.id.get_or_insert_with(Uuid::new_v4);
        crate::demo::profile_from_input(&input)?;
        match input.password.as_deref() {
            None => {}
            // A new profile has no stored password to clear.
            Some("") if !existing => {}
            Some("") => self.credentials.delete_password(id)?,
            Some(password) => self.credentials.save_password(id, password)?,
        }
        self.store.save_profile(&input)
    }

    pub async fn run_query(&self, request: QueryRequest) -> AppResult<QueryResponse> {
        // History follows the active database, not the saved default.
        let session = self.session(request.profile_id).await?;
        let database = session.profile().default_database.clone();
        let response = self
            .run_once(request.profile_id, false, |session| {
                let (sql, max_rows) = (&request.sql, request.max_rows);
                async move { session.run_query(sql, max_rows).await }
            })
            .await;
        // Passwords never reach the SQLite file: credential statements are
        // saved with their literals redacted, or not at all.
        if let Some(sql) = history_text(session.profile().engine, &request.sql) {
            // The statement already ran: failing to record it must not hide
            // its result, or the user would run it again.
            let store = self.store.clone();
            let entry = QueryHistoryEntry {
                id: Uuid::new_v4(),
                profile_id: request.profile_id,
                database,
                sql,
                executed_at: chrono::Utc::now(),
                duration_ms: response.as_ref().map_or(0, |result| result.duration_ms),
                success: response.is_ok(),
            };
            let recorded = tokio::task::spawn_blocking(move || store.add_history(&entry)).await;
            match recorded {
                Ok(Ok(())) => {}
                Ok(Err(error)) => tracing::warn!(%error, "could not save query history"),
                Err(error) => tracing::warn!(%error, "could not save query history"),
            }
        }
        response
    }

    /// Saves staged grid edits on a live connection, like `run_query`: a
    /// connection that dropped while the table sat open, such as during a
    /// server restart or failover, is reopened before the edits are sent.
    pub async fn apply_mutations(&self, batch: &MutationBatch) -> AppResult<MutationResult> {
        self.run_once(batch.profile_id, true, |session| async move {
            session.apply_mutations(batch).await
        })
        .await
    }

    /// Runs a user command that may write. Only the harmless preflight is
    /// retried: once SQL or a Redis command is submitted, a lost response
    /// cannot prove it did not execute, so the command never runs twice.
    async fn run_once<T, F, Fut>(
        &self,
        profile_id: Uuid,
        for_mutations: bool,
        operation: F,
    ) -> AppResult<T>
    where
        F: FnOnce(Arc<DbSession>) -> Fut,
        Fut: Future<Output = AppResult<T>>,
    {
        let session = self
            .with_session_retry(profile_id, |session| async move {
                let check = async {
                    if for_mutations {
                        session.check_mutation_connection().await
                    } else {
                        session.check_connection().await
                    }
                };
                tokio::time::timeout(PREFLIGHT_TIMEOUT, check)
                    .await
                    .map_err(|_| {
                        AppError::connection_lost(
                            "the server did not answer a connection check in time",
                        )
                    })??;
                Ok(session)
            })
            .await?;
        let result = operation(session.clone()).await;
        if result.as_ref().is_err_and(AppError::is_connection_lost) {
            // Prepare for the next explicit run, never replay the command
            // or hide its original error if reconnecting also fails.
            let _ = self.reconnect_if_same(profile_id, &session).await;
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{DatabaseEngine, TlsMode};
    use serde_json::json;

    #[test]
    fn a_profile_is_not_saved_when_its_password_cannot_be_stored() {
        use crate::keyring_store::CredentialStore;
        use crate::models::SaveProfileInput;

        let directory = tempfile::tempdir().unwrap();
        let state = AppState::mobile(&directory.path().join("state.sqlite3")).unwrap();
        let input = |password: &str| SaveProfileInput {
            id: None,
            name: "Local".into(),
            color: None,
            engine: DatabaseEngine::Postgres,
            host: "127.0.0.1".into(),
            port: 5432,
            username: "postgres".into(),
            default_database: "postgres".into(),
            tls_mode: TlsMode::Disabled,
            ca_cert_path: None,
            ssh: None,
            read_only: false,
            open_on_startup: false,
            password: Some(password.into()),
        };
        // Poison the session store so that every credential call fails.
        let CredentialStore::Memory(passwords) = &state.credentials else {
            panic!("expected the in-memory store")
        };
        let passwords = passwords.clone();
        std::thread::spawn(move || {
            let _guard = passwords.lock().unwrap();
            panic!("poison the credential store");
        })
        .join()
        .unwrap_err();

        assert!(state.save_profile(input("secret")).is_err());
        assert!(state.profile_summaries().unwrap().is_empty());
        // A connection without a password never touches the store.
        let saved = state.save_profile(input("")).unwrap();
        assert_eq!(state.profile(saved.id).unwrap().name, "Local");
    }

    #[tokio::test]
    async fn user_queries_recover_idle_connections_without_replaying_submitted_sql() {
        let Ok(port) = std::env::var("DBM_TEST_POSTGRES_PORT") else {
            return;
        };
        let directory = tempfile::tempdir().unwrap();
        let state = AppState::mobile(&directory.path().join("state.sqlite3")).unwrap();
        let id = Uuid::new_v4();
        let profile = ConnectionProfile {
            id,
            name: "test-query-replay".into(),
            color: None,
            engine: DatabaseEngine::Postgres,
            host: "127.0.0.1".into(),
            port: port.parse().unwrap(),
            username: "postgres".into(),
            default_database: "postgres".into(),
            tls_mode: TlsMode::Disabled,
            ca_cert_path: None,
            ssh: None,
            read_only: false,
            open_on_startup: false,
            created_at: chrono::Utc::now(),
            updated_at: chrono::Utc::now(),
        };
        let observer = DbSession::connect(profile.clone(), None).await.unwrap();
        state.connect(profile).await.unwrap();
        let sequence = format!("dbm_replay_{}", id.simple());
        observer
            .run_query(
                &format!(
                    "CREATE SEQUENCE {sequence};
             CREATE FUNCTION {sequence}_bump() RETURNS bigint LANGUAGE plpgsql AS $$
             BEGIN
                 PERFORM nextval('{sequence}');
                 PERFORM pg_terminate_backend(pg_backend_pid());
                 RETURN 0;
             END $$"
                ),
                None,
            )
            .await
            .unwrap();
        let mut counts = Vec::new();
        for prefix in ["SELECT", "EXPLAIN ANALYZE SELECT"] {
            observer
                .run_query(&format!("ALTER SEQUENCE {sequence} RESTART WITH 1"), None)
                .await
                .unwrap();
            let error = state
                .run_query(QueryRequest {
                    profile_id: id,
                    sql: format!("{prefix} {sequence}_bump()"),
                    max_rows: Some(10),
                })
                .await
                .unwrap_err();
            assert!(error.is_connection_lost(), "exercise the reconnect path");
            // Sequence increments survive failed transactions, revealing each
            // execution even though the query never returned a successful result.
            counts.push(
                observer
                    .run_query(&format!("SELECT last_value::int FROM {sequence}"), None)
                    .await
                    .unwrap()
                    .rows,
            );
        }
        observer
            .run_query(
                &format!("DROP FUNCTION {sequence}_bump(); DROP SEQUENCE {sequence}"),
                None,
            )
            .await
            .unwrap();
        assert_eq!(counts, vec![vec![vec![json!(1)]], vec![vec![json!(1)]]]);
        let history = state.store.list_history(id, "postgres", 10).unwrap();
        assert_eq!(history.len(), 2);
        assert!(history.iter().all(|entry| !entry.success));

        // Checking a healthy connection must preserve an open transaction,
        // and must still allow ROLLBACK after a statement aborts it.
        let run = |sql: &str| {
            state.run_query(QueryRequest {
                profile_id: id,
                sql: sql.into(),
                max_rows: Some(10),
            })
        };
        run("BEGIN; SET LOCAL application_name = 'health-check-test'")
            .await
            .unwrap();
        assert_eq!(
            run("SELECT current_setting('application_name')")
                .await
                .unwrap()
                .rows,
            vec![vec![json!("health-check-test")]]
        );
        assert!(run("SELECT 1 / 0").await.is_err());
        run("ROLLBACK").await.unwrap();
        assert_eq!(
            run("SELECT current_setting('application_name')")
                .await
                .unwrap()
                .rows,
            vec![vec![json!("Anybase")]]
        );

        // Use a different active database so recovery cannot silently revert
        // to the original connection target. The recovered INSERT runs once.
        let database = format!("dbm_idle_{}", id.simple());
        observer
            .run_query(&format!("CREATE DATABASE {database}"), None)
            .await
            .unwrap();
        let mut profile = state.session(id).await.unwrap().profile().clone();
        profile.default_database = database.clone();
        state.connect(profile).await.unwrap();
        run("CREATE TABLE idle_writes (n INT)").await.unwrap();
        let pid = state
            .session(id)
            .await
            .unwrap()
            .run_query("SELECT pg_backend_pid()", None)
            .await
            .unwrap()
            .rows[0][0]
            .as_i64()
            .unwrap();
        observer
            .run_query(&format!("SELECT pg_terminate_backend({pid})"), None)
            .await
            .unwrap();
        let recovered = run("INSERT INTO idle_writes VALUES (41)").await.unwrap();
        assert_eq!(recovered.affected_rows, Some(1));
        assert_eq!(
            run("SELECT n, current_database() FROM idle_writes")
                .await
                .unwrap()
                .rows,
            vec![vec![json!(41), json!(database)]]
        );
        let history = state.store.list_history(id, &database, 10).unwrap();
        assert_eq!(history.len(), 3);
        assert!(history.iter().all(|entry| entry.success));

        // Saving grid edits also recovers a connection that dropped while the
        // table sat open, as on a server restart or failover.
        run("CREATE TABLE grid_edits (id INT PRIMARY KEY, label TEXT); INSERT INTO grid_edits VALUES (1, 'before')")
            .await
            .unwrap();
        let pid = run("SELECT pg_backend_pid()").await.unwrap().rows[0][0]
            .as_i64()
            .unwrap();
        observer
            .run_query(&format!("SELECT pg_terminate_backend({pid})"), None)
            .await
            .unwrap();
        let saved = state
            .apply_mutations(&crate::models::MutationBatch {
                profile_id: id,
                database: database.clone(),
                schema: "public".into(),
                table: "grid_edits".into(),
                mutations: vec![crate::models::RowMutation {
                    original: vec![json!(1), json!("before")],
                    changes: vec![json!(1), json!("after")],
                    primary_key: vec![json!(1)],
                    xmin: None,
                    deleted: false,
                    inserted: false,
                }],
            })
            .await
            .unwrap();
        assert_eq!(saved.applied, 1);
        assert_eq!(
            run("SELECT label FROM grid_edits").await.unwrap().rows,
            vec![vec![json!("after")]]
        );

        // If the reconnect is rejected, surface the error without executing
        // the pending write. The same profile works once the database is back.
        let pid = run("SELECT pg_backend_pid()").await.unwrap().rows[0][0]
            .as_i64()
            .unwrap();
        observer
            .run_query(
                &format!("ALTER DATABASE {database} ALLOW_CONNECTIONS false"),
                None,
            )
            .await
            .unwrap();
        observer
            .run_query(&format!("SELECT pg_terminate_backend({pid})"), None)
            .await
            .unwrap();
        let error = run("INSERT INTO idle_writes VALUES (73)")
            .await
            .unwrap_err();
        assert!(error.to_string().contains("could not connect"), "{error}");
        observer
            .run_query(
                &format!("ALTER DATABASE {database} ALLOW_CONNECTIONS true"),
                None,
            )
            .await
            .unwrap();
        assert_eq!(
            run("SELECT n FROM idle_writes").await.unwrap().rows,
            vec![vec![json!(41)]]
        );
        state.disconnect(id).await;
        observer
            .run_query(&format!("DROP DATABASE {database}"), None)
            .await
            .unwrap();
        observer.close().await;
    }
}
