use anyhow::Result;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json;
use sqlx::{Connection, FromRow, SqlitePool};
use std::collections::HashMap;

use opencode_types::{
    MessagePart, MessageRole, MessageUsage, Session, SessionMessage, SessionShare, SessionStatus,
    SessionSummary, SessionTask, SessionTime, SessionUsage, TaskReviewStatus, TaskStage,
    TaskVerificationStatus,
};

use crate::database::{
    is_retryable_busy_error, DatabaseError, WRITE_RETRY_ATTEMPTS, WRITE_RETRY_BASE_DELAY,
};

#[derive(Debug, FromRow)]
struct SessionRow {
    id: String,
    project_id: String,
    parent_id: Option<String>,
    slug: String,
    directory: String,
    workspace_identity: Option<String>,
    title: String,
    version: String,
    share_url: Option<String>,
    summary_additions: Option<i64>,
    summary_deletions: Option<i64>,
    summary_files: Option<i64>,
    summary_diffs: Option<String>,
    permission: Option<String>,
    usage_input_tokens: Option<i64>,
    usage_output_tokens: Option<i64>,
    usage_reasoning_tokens: Option<i64>,
    usage_cache_write_tokens: Option<i64>,
    usage_cache_read_tokens: Option<i64>,
    usage_total_cost: Option<f64>,
    status: String,
    title_auto: Option<i64>,
    created_at: i64,
    updated_at: i64,
    time_compacting: Option<i64>,
    time_archived: Option<i64>,
}

impl SessionRow {
    fn into_session(self) -> Session {
        let summary = if self.summary_additions.is_some()
            || self.summary_deletions.is_some()
            || self.summary_files.is_some()
        {
            Some(SessionSummary {
                additions: self.summary_additions.unwrap_or(0) as u64,
                deletions: self.summary_deletions.unwrap_or(0) as u64,
                files: self.summary_files.unwrap_or(0) as u64,
                diffs: self
                    .summary_diffs
                    .and_then(|d| serde_json::from_str(&d).ok()),
            })
        } else {
            None
        };

        let created_dt = DateTime::from_timestamp_millis(self.created_at).unwrap_or_else(Utc::now);
        let updated_dt = DateTime::from_timestamp_millis(self.updated_at).unwrap_or_else(Utc::now);

        let mut metadata = HashMap::new();
        if self.title_auto.unwrap_or(0) != 0 {
            // FEAT-107: keep the "still upgradeable" marker across restarts.
            metadata.insert("title_auto".to_string(), serde_json::json!(true));
        }

        Session {
            id: self.id,
            slug: self.slug,
            project_id: self.project_id,
            directory: self.directory,
            workspace_identity: self.workspace_identity,
            parent_id: self.parent_id,
            title: self.title,
            version: self.version,
            time: SessionTime {
                created: self.created_at,
                updated: self.updated_at,
                compacting: self.time_compacting,
                archived: self.time_archived,
            },
            messages: vec![],
            summary,
            share: self.share_url.map(|url| SessionShare { url }),
            permission: self.permission.and_then(|p| serde_json::from_str(&p).ok()),
            usage: if self.usage_input_tokens.is_some() {
                Some(SessionUsage {
                    input_tokens: self.usage_input_tokens.unwrap_or(0) as u64,
                    output_tokens: self.usage_output_tokens.unwrap_or(0) as u64,
                    reasoning_tokens: self.usage_reasoning_tokens.unwrap_or(0) as u64,
                    cache_write_tokens: self.usage_cache_write_tokens.unwrap_or(0) as u64,
                    cache_read_tokens: self.usage_cache_read_tokens.unwrap_or(0) as u64,
                    total_cost: self.usage_total_cost.unwrap_or(0.0),
                })
            } else {
                None
            },
            status: string_to_status(&self.status),
            task: None,
            metadata,
            created_at: created_dt,
            updated_at: updated_dt,
        }
    }
}

#[derive(Debug, FromRow)]
struct SessionTaskRow {
    session_id: String,
    task_id: String,
    objective: String,
    completion_criteria: String,
    workspace_target: String,
    stage: String,
    verification_plan: String,
    verification_status: String,
    verification_notes: Option<String>,
    review_status: String,
    review_notes: Option<String>,
    reopen_reason: Option<String>,
    artifacts: String,
    created_at: i64,
    updated_at: i64,
}

impl SessionTaskRow {
    fn into_task(self) -> SessionTask {
        let _ = &self.session_id;
        SessionTask {
            task_id: self.task_id,
            objective: self.objective,
            completion_criteria: deserialize_string_list(self.completion_criteria),
            workspace_target: self.workspace_target,
            stage: string_to_task_stage(&self.stage),
            verification_plan: deserialize_string_list(self.verification_plan),
            verification_status: string_to_verification_status(&self.verification_status),
            verification_notes: self.verification_notes,
            review_status: string_to_review_status(&self.review_status),
            review_notes: self.review_notes,
            reopen_reason: self.reopen_reason,
            artifacts: deserialize_string_list(self.artifacts),
            created_at: self.created_at,
            updated_at: self.updated_at,
        }
    }
}

pub struct SessionRepository {
    pool: SqlitePool,
}

impl SessionRepository {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub fn pool(&self) -> SqlitePool {
        self.pool.clone()
    }

    pub async fn create(&self, session: &Session) -> Result<(), DatabaseError> {
        let summary_diffs = session
            .summary
            .as_ref()
            .and_then(|s| serde_json::to_string(&s.diffs).ok());

        let permission_json = session
            .permission
            .as_ref()
            .and_then(|p| serde_json::to_string(p).ok());

        let share_url = session.share.as_ref().map(|s| s.url.as_str());

        let usage = session.usage.as_ref();

        sqlx::query(
            r#"
            INSERT INTO sessions (
                id, project_id, parent_id, slug, directory, workspace_identity, title, version, share_url,
                summary_additions, summary_deletions, summary_files, summary_diffs,
                permission,
                usage_input_tokens, usage_output_tokens, usage_reasoning_tokens,
                usage_cache_write_tokens, usage_cache_read_tokens, usage_total_cost,
                status, title_auto, created_at, updated_at, time_compacting, time_archived
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
            "#,
        )
        .bind(&session.id)
        .bind(&session.project_id)
        .bind(&session.parent_id)
        .bind(&session.slug)
        .bind(&session.directory)
        .bind(&session.workspace_identity)
        .bind(&session.title)
        .bind(&session.version)
        .bind(share_url)
        .bind(
            session
                .summary
                .as_ref()
                .map(|s| s.additions as i64)
                .unwrap_or(0),
        )
        .bind(
            session
                .summary
                .as_ref()
                .map(|s| s.deletions as i64)
                .unwrap_or(0),
        )
        .bind(
            session
                .summary
                .as_ref()
                .map(|s| s.files as i64)
                .unwrap_or(0),
        )
        .bind(summary_diffs)
        .bind(permission_json)
        .bind(usage.map(|u| u.input_tokens as i64).unwrap_or(0))
        .bind(usage.map(|u| u.output_tokens as i64).unwrap_or(0))
        .bind(usage.map(|u| u.reasoning_tokens as i64).unwrap_or(0))
        .bind(usage.map(|u| u.cache_write_tokens as i64).unwrap_or(0))
        .bind(usage.map(|u| u.cache_read_tokens as i64).unwrap_or(0))
        .bind(usage.map(|u| u.total_cost).unwrap_or(0.0))
        .bind(status_to_string(&session.status))
        .bind(title_auto_from_metadata(session))
        .bind(session.time.created)
        .bind(session.time.updated)
        .bind(session.time.compacting)
        .bind(session.time.archived)
        .execute(&self.pool)
        .await
        .map_err(|e| DatabaseError::QueryError(e.to_string()))?;

        self.save_task(&session.id, session.task.as_ref()).await?;

        Ok(())
    }

    pub async fn get(&self, id: &str) -> Result<Option<Session>, DatabaseError> {
        let row = sqlx::query_as::<_, SessionRow>(
            r#"SELECT 
                id, project_id, parent_id, slug, directory, workspace_identity, title, version, share_url,
                summary_additions, summary_deletions, summary_files, summary_diffs,
                permission,
                usage_input_tokens, usage_output_tokens, usage_reasoning_tokens,
                usage_cache_write_tokens, usage_cache_read_tokens, usage_total_cost,
                status, title_auto, created_at, updated_at, time_compacting, time_archived
            FROM sessions WHERE id = ?"#,
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| DatabaseError::QueryError(e.to_string()))?;

        let Some(row) = row else {
            return Ok(None);
        };

        let mut session = row.into_session();
        session.task = self.load_task(&session.id).await?;
        Ok(Some(session))
    }

    pub async fn list(
        &self,
        project_id: Option<&str>,
        limit: i64,
    ) -> Result<Vec<Session>, DatabaseError> {
        let rows = match project_id {
            Some(pid) => sqlx::query_as::<_, SessionRow>(
                r#"SELECT 
                        id, project_id, parent_id, slug, directory, workspace_identity, title, version, share_url,
                        summary_additions, summary_deletions, summary_files, summary_diffs,
                        permission,
                        usage_input_tokens, usage_output_tokens, usage_reasoning_tokens,
                        usage_cache_write_tokens, usage_cache_read_tokens, usage_total_cost,
                        status, title_auto, created_at, updated_at, time_compacting, time_archived
                    FROM sessions WHERE project_id = ? 
                    ORDER BY updated_at DESC LIMIT ?"#,
            )
            .bind(pid)
            .bind(limit)
            .fetch_all(&self.pool)
            .await
            .map_err(|e| DatabaseError::QueryError(e.to_string()))?,
            None => sqlx::query_as::<_, SessionRow>(
                r#"SELECT 
                        id, project_id, parent_id, slug, directory, workspace_identity, title, version, share_url,
                        summary_additions, summary_deletions, summary_files, summary_diffs,
                        permission,
                        usage_input_tokens, usage_output_tokens, usage_reasoning_tokens,
                        usage_cache_write_tokens, usage_cache_read_tokens, usage_total_cost,
                        status, title_auto, created_at, updated_at, time_compacting, time_archived
                    FROM sessions 
                    ORDER BY updated_at DESC LIMIT ?"#,
            )
            .bind(limit)
            .fetch_all(&self.pool)
            .await
            .map_err(|e| DatabaseError::QueryError(e.to_string()))?,
        };

        let mut sessions = Vec::with_capacity(rows.len());
        for row in rows {
            let mut session = row.into_session();
            session.task = self.load_task(&session.id).await?;
            sessions.push(session);
        }

        Ok(sessions)
    }

    pub async fn update(&self, session: &Session) -> Result<(), DatabaseError> {
        let summary_diffs = session
            .summary
            .as_ref()
            .and_then(|s| serde_json::to_string(&s.diffs).ok());

        let permission_json = session
            .permission
            .as_ref()
            .and_then(|p| serde_json::to_string(p).ok());

        let share_url = session.share.as_ref().map(|s| s.url.as_str());

        let usage = session.usage.as_ref();

        sqlx::query(
            r#"
            UPDATE sessions SET
                workspace_identity = ?, title = ?, version = ?, share_url = ?,
                summary_additions = ?, summary_deletions = ?, summary_files = ?, summary_diffs = ?,
                permission = ?,
                usage_input_tokens = ?, usage_output_tokens = ?, usage_reasoning_tokens = ?,
                usage_cache_write_tokens = ?, usage_cache_read_tokens = ?, usage_total_cost = ?,
                status = ?, title_auto = ?, updated_at = ?, time_compacting = ?, time_archived = ?
            WHERE id = ?
            "#,
        )
        .bind(&session.workspace_identity)
        .bind(&session.title)
        .bind(&session.version)
        .bind(share_url)
        .bind(
            session
                .summary
                .as_ref()
                .map(|s| s.additions as i64)
                .unwrap_or(0),
        )
        .bind(
            session
                .summary
                .as_ref()
                .map(|s| s.deletions as i64)
                .unwrap_or(0),
        )
        .bind(
            session
                .summary
                .as_ref()
                .map(|s| s.files as i64)
                .unwrap_or(0),
        )
        .bind(summary_diffs)
        .bind(permission_json)
        .bind(usage.map(|u| u.input_tokens as i64).unwrap_or(0))
        .bind(usage.map(|u| u.output_tokens as i64).unwrap_or(0))
        .bind(usage.map(|u| u.reasoning_tokens as i64).unwrap_or(0))
        .bind(usage.map(|u| u.cache_write_tokens as i64).unwrap_or(0))
        .bind(usage.map(|u| u.cache_read_tokens as i64).unwrap_or(0))
        .bind(usage.map(|u| u.total_cost).unwrap_or(0.0))
        .bind(status_to_string(&session.status))
        .bind(title_auto_from_metadata(session))
        .bind(session.time.updated)
        .bind(session.time.compacting)
        .bind(session.time.archived)
        .bind(&session.id)
        .execute(&self.pool)
        .await
        .map_err(|e| DatabaseError::QueryError(e.to_string()))?;

        self.save_task(&session.id, session.task.as_ref()).await?;

        Ok(())
    }

    pub async fn delete(&self, id: &str) -> Result<(), DatabaseError> {
        sqlx::query("DELETE FROM session_runs WHERE session_id = ?")
            .bind(id)
            .execute(&self.pool)
            .await
            .map_err(|e| DatabaseError::QueryError(e.to_string()))?;

        sqlx::query("DELETE FROM sessions WHERE id = ?")
            .bind(id)
            .execute(&self.pool)
            .await
            .map_err(|e| DatabaseError::QueryError(e.to_string()))?;

        Ok(())
    }

    pub async fn list_children(&self, parent_id: &str) -> Result<Vec<Session>, DatabaseError> {
        let rows = sqlx::query_as::<_, SessionRow>(
            r#"SELECT 
                id, project_id, parent_id, slug, directory, workspace_identity, title, version, share_url,
                summary_additions, summary_deletions, summary_files, summary_diffs,
                permission,
                usage_input_tokens, usage_output_tokens, usage_reasoning_tokens,
                usage_cache_write_tokens, usage_cache_read_tokens, usage_total_cost,
                status, title_auto, created_at, updated_at, time_compacting, time_archived
            FROM sessions WHERE parent_id = ? 
            ORDER BY created_at DESC"#,
        )
        .bind(parent_id)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| DatabaseError::QueryError(e.to_string()))?;

        let mut sessions = Vec::with_capacity(rows.len());
        for row in rows {
            let mut session = row.into_session();
            session.task = self.load_task(&session.id).await?;
            sessions.push(session);
        }

        Ok(sessions)
    }

    async fn load_task(&self, session_id: &str) -> Result<Option<SessionTask>, DatabaseError> {
        let row = sqlx::query_as::<_, SessionTaskRow>(
            r#"SELECT
                session_id, task_id, objective, completion_criteria, workspace_target,
                stage, verification_plan, verification_status, verification_notes,
                review_status, review_notes, reopen_reason, artifacts,
                created_at, updated_at
            FROM session_tasks WHERE session_id = ?"#,
        )
        .bind(session_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| DatabaseError::QueryError(e.to_string()))?;

        Ok(row.map(SessionTaskRow::into_task))
    }

    async fn save_task(
        &self,
        session_id: &str,
        task: Option<&SessionTask>,
    ) -> Result<(), DatabaseError> {
        sqlx::query("DELETE FROM session_tasks WHERE session_id = ?")
            .bind(session_id)
            .execute(&self.pool)
            .await
            .map_err(|e| DatabaseError::QueryError(e.to_string()))?;

        let Some(task) = task else {
            return Ok(());
        };

        sqlx::query(
            r#"
            INSERT INTO session_tasks (
                session_id, task_id, objective, completion_criteria, workspace_target,
                stage, verification_plan, verification_status, verification_notes,
                review_status, review_notes, reopen_reason, artifacts,
                created_at, updated_at
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
            "#,
        )
        .bind(session_id)
        .bind(&task.task_id)
        .bind(&task.objective)
        .bind(serialize_string_list(&task.completion_criteria))
        .bind(&task.workspace_target)
        .bind(task_stage_to_string(&task.stage))
        .bind(serialize_string_list(&task.verification_plan))
        .bind(verification_status_to_string(&task.verification_status))
        .bind(&task.verification_notes)
        .bind(review_status_to_string(&task.review_status))
        .bind(&task.review_notes)
        .bind(&task.reopen_reason)
        .bind(serialize_string_list(&task.artifacts))
        .bind(task.created_at)
        .bind(task.updated_at)
        .execute(&self.pool)
        .await
        .map_err(|e| DatabaseError::QueryError(e.to_string()))?;

        Ok(())
    }
}

fn title_auto_from_metadata(session: &Session) -> i64 {
    // FEAT-107: persist the auto-title "still upgradeable" marker so a
    // generated fallback survives a restart without becoming a frozen title.
    session
        .metadata
        .get("title_auto")
        .and_then(|value| value.as_bool())
        .unwrap_or(false) as i64
}

fn status_to_string(status: &SessionStatus) -> &'static str {
    match status {
        SessionStatus::Active => "active",
        SessionStatus::Completed => "completed",
        SessionStatus::Archived => "archived",
        SessionStatus::Compacting => "compacting",
    }
}

fn string_to_status(s: &str) -> SessionStatus {
    match s {
        "completed" => SessionStatus::Completed,
        "archived" => SessionStatus::Archived,
        "compacting" => SessionStatus::Compacting,
        _ => SessionStatus::Active,
    }
}

fn task_stage_to_string(stage: &TaskStage) -> &'static str {
    match stage {
        TaskStage::Selected => "selected",
        TaskStage::ContextPrepared => "context_prepared",
        TaskStage::Implementing => "implementing",
        TaskStage::Verifying => "verifying",
        TaskStage::Reviewing => "reviewing",
        TaskStage::Repairing => "repairing",
        TaskStage::Completed => "completed",
    }
}

fn string_to_task_stage(s: &str) -> TaskStage {
    match s {
        "context_prepared" => TaskStage::ContextPrepared,
        "implementing" => TaskStage::Implementing,
        "verifying" => TaskStage::Verifying,
        "reviewing" => TaskStage::Reviewing,
        "repairing" => TaskStage::Repairing,
        "completed" => TaskStage::Completed,
        _ => TaskStage::Selected,
    }
}

fn verification_status_to_string(status: &TaskVerificationStatus) -> &'static str {
    match status {
        TaskVerificationStatus::NotRun => "not_run",
        TaskVerificationStatus::Passed => "passed",
        TaskVerificationStatus::Failed => "failed",
        TaskVerificationStatus::Incomplete => "incomplete",
    }
}

fn string_to_verification_status(s: &str) -> TaskVerificationStatus {
    match s {
        "passed" => TaskVerificationStatus::Passed,
        "failed" => TaskVerificationStatus::Failed,
        "incomplete" => TaskVerificationStatus::Incomplete,
        _ => TaskVerificationStatus::NotRun,
    }
}

fn review_status_to_string(status: &TaskReviewStatus) -> &'static str {
    match status {
        TaskReviewStatus::NotReviewed => "not_reviewed",
        TaskReviewStatus::Approved => "approved",
        TaskReviewStatus::ChangesRequested => "changes_requested",
    }
}

fn string_to_review_status(s: &str) -> TaskReviewStatus {
    match s {
        "approved" => TaskReviewStatus::Approved,
        "changes_requested" => TaskReviewStatus::ChangesRequested,
        _ => TaskReviewStatus::NotReviewed,
    }
}

fn serialize_string_list(items: &[String]) -> String {
    serde_json::to_string(items).unwrap_or_else(|_| "[]".to_string())
}

fn deserialize_string_list(value: String) -> Vec<String> {
    serde_json::from_str(&value).unwrap_or_default()
}

/// Serialize a message's durable payload (parts, metadata, usage) for the
/// `messages.data` column.
///
/// The payload is stored as a JSON object
/// `{ "parts": [...], "metadata": {...}, "usage": {...} }`.
/// Persisting `metadata` is what makes terminal state (`error`, `finish_reason`,
/// `completed_at`) survive a reload/restart (BUG-043, BUG-047), and persisting
/// `usage` keeps token/cost counters and the TUI tok/s readout intact across
/// paged transcript reloads.
fn serialize_message_data(message: &SessionMessage) -> Result<String, DatabaseError> {
    serde_json::to_string(&serde_json::json!({
        "parts": message.parts,
        "metadata": message.metadata,
        "usage": message.usage,
    }))
    .map_err(|e| DatabaseError::QueryError(e.to_string()))
}

/// A message serialized once so a write transaction can be retried without
/// re-serializing (BUG-110).
struct PreparedMessage {
    id: String,
    role: &'static str,
    created_at: i64,
    data: String,
}

fn prepare_messages(messages: &[SessionMessage]) -> Result<Vec<PreparedMessage>, DatabaseError> {
    messages
        .iter()
        .map(|message| {
            Ok(PreparedMessage {
                id: message.id.clone(),
                role: match message.role {
                    MessageRole::User => "user",
                    MessageRole::Assistant => "assistant",
                    MessageRole::System => "system",
                    MessageRole::Tool => "tool",
                },
                created_at: message.created_at.timestamp_millis(),
                data: serialize_message_data(message)?,
            })
        })
        .collect()
}

/// Read a message's durable payload, accepting both the current object form and
/// the legacy bare-array form (parts only, no metadata). Missing metadata and
/// usage load as empty/`None` rather than an error. Rows written before usage
/// was persisted still carry the provider's `metadata.usage` block, so fall
/// back to that when the explicit field is absent.
fn deserialize_message_data(
    data: Option<String>,
) -> (
    Vec<MessagePart>,
    HashMap<String, serde_json::Value>,
    Option<MessageUsage>,
) {
    let Some(raw) = data else {
        return (Vec::new(), HashMap::new(), None);
    };

    let Ok(value) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return (Vec::new(), HashMap::new(), None);
    };

    match value {
        serde_json::Value::Array(_) => (
            serde_json::from_value(value).unwrap_or_default(),
            HashMap::new(),
            None,
        ),
        serde_json::Value::Object(ref object) => {
            let parts = object
                .get("parts")
                .and_then(|parts| serde_json::from_value(parts.clone()).ok())
                .unwrap_or_default();
            let metadata = object
                .get("metadata")
                .and_then(|metadata| serde_json::from_value(metadata.clone()).ok())
                .unwrap_or_default();
            let usage = object
                .get("usage")
                .and_then(|usage| serde_json::from_value(usage.clone()).ok())
                .or_else(|| usage_from_metadata(&metadata));
            (parts, metadata, usage)
        }
        _ => (Vec::new(), HashMap::new(), None),
    }
}

fn usage_from_metadata(metadata: &HashMap<String, serde_json::Value>) -> Option<MessageUsage> {
    let usage = metadata.get("usage")?;
    let read = |key: &str| usage.get(key).and_then(|value| value.as_u64()).unwrap_or(0);
    Some(MessageUsage {
        input_tokens: read("prompt_tokens"),
        output_tokens: read("completion_tokens"),
        cache_read_tokens: read("cache_read_tokens"),
        ..Default::default()
    })
}

/// Stable keyset cursor for a paged transcript read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageCursor {
    pub created_at: i64,
    pub id: String,
}

impl MessageCursor {
    pub fn encode(&self) -> String {
        format!("{}:{}", self.created_at, self.id)
    }

    pub fn decode(raw: &str) -> Option<Self> {
        let (created_at, id) = raw.trim().split_once(':')?;
        if id.is_empty() {
            return None;
        }
        Some(Self {
            created_at: created_at.parse().ok()?,
            id: id.to_string(),
        })
    }
}

/// One bounded transcript page plus cursors for the adjacent pages.
#[derive(Debug, Clone)]
pub struct MessagePage {
    pub messages: Vec<SessionMessage>,
    pub before: Option<String>,
    pub after: Option<String>,
    pub has_older: bool,
    pub has_newer: bool,
    pub total_count: u64,
}

/// Lightweight user-prompt timeline row (no full message/response body).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PromptIndexEntry {
    pub id: String,
    pub created_at: i64,
    pub preview: String,
}

pub struct MessageRepository {
    pool: SqlitePool,
}

#[derive(FromRow)]
struct StoredMessageRow {
    id: String,
    session_id: String,
    role: String,
    created_at: i64,
    data: Option<String>,
}

fn stored_row_to_message(row: StoredMessageRow) -> Option<SessionMessage> {
    let role = match row.role.as_str() {
        "user" => MessageRole::User,
        "assistant" => MessageRole::Assistant,
        "system" => MessageRole::System,
        "tool" => MessageRole::Tool,
        _ => return None,
    };
    let (parts, metadata, usage) = deserialize_message_data(row.data);
    let created_at = DateTime::from_timestamp_millis(row.created_at).unwrap_or_else(Utc::now);
    Some(SessionMessage {
        id: row.id,
        session_id: row.session_id,
        role,
        parts,
        created_at,
        metadata,
        usage,
    })
}

fn cursor_for(message: &SessionMessage) -> String {
    MessageCursor {
        created_at: message.created_at.timestamp_millis(),
        id: message.id.clone(),
    }
    .encode()
}

fn prompt_preview(raw: Option<String>) -> String {
    let (parts, _, _) = deserialize_message_data(raw);
    let text = parts
        .iter()
        .filter_map(|part| match &part.part_type {
            opencode_types::PartType::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("");
    let count = text.chars().count();
    let mut preview: String = text.chars().take(160).collect();
    if count > 160 {
        preview.push('…');
    }
    preview.replace('\n', " ")
}

impl MessageRepository {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub async fn create(&self, message: &SessionMessage) -> Result<(), DatabaseError> {
        let data_json = serialize_message_data(message)?;

        let role_str = match message.role {
            MessageRole::User => "user",
            MessageRole::Assistant => "assistant",
            MessageRole::System => "system",
            MessageRole::Tool => "tool",
        };

        sqlx::query(
            r#"
            INSERT INTO messages (id, session_id, role, created_at, data)
            VALUES (?, ?, ?, ?, ?)
            "#,
        )
        .bind(&message.id)
        .bind(&message.session_id)
        .bind(role_str)
        .bind(message.created_at.timestamp_millis())
        .bind(&data_json)
        .execute(&self.pool)
        .await
        .map_err(|e| DatabaseError::QueryError(e.to_string()))?;

        Ok(())
    }

    pub async fn upsert(&self, message: &SessionMessage) -> Result<(), DatabaseError> {
        let data_json = serialize_message_data(message)?;

        let role_str = match message.role {
            MessageRole::User => "user",
            MessageRole::Assistant => "assistant",
            MessageRole::System => "system",
            MessageRole::Tool => "tool",
        };

        sqlx::query(
            r#"
            INSERT INTO messages (id, session_id, role, created_at, data)
            VALUES (?, ?, ?, ?, ?)
            ON CONFLICT(id) DO UPDATE SET
                session_id = excluded.session_id,
                role = excluded.role,
                created_at = excluded.created_at,
                data = excluded.data
            "#,
        )
        .bind(&message.id)
        .bind(&message.session_id)
        .bind(role_str)
        .bind(message.created_at.timestamp_millis())
        .bind(&data_json)
        .execute(&self.pool)
        .await
        .map_err(|e| DatabaseError::QueryError(e.to_string()))?;

        Ok(())
    }

    pub async fn list_for_session(
        &self,
        session_id: &str,
    ) -> Result<Vec<SessionMessage>, DatabaseError> {
        let rows = sqlx::query_as::<_, StoredMessageRow>(
            r#"SELECT id, session_id, role, created_at, data
               FROM messages WHERE session_id = ? ORDER BY created_at ASC, id ASC"#,
        )
        .bind(session_id)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| DatabaseError::QueryError(e.to_string()))?;
        Ok(rows.into_iter().filter_map(stored_row_to_message).collect())
    }

    async fn session_message_count(&self, session_id: &str) -> Result<u64, DatabaseError> {
        let total: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM messages WHERE session_id = ?")
            .bind(session_id)
            .fetch_one(&self.pool)
            .await
            .map_err(|e| DatabaseError::QueryError(e.to_string()))?;
        Ok(total.0.max(0) as u64)
    }

    /// Read one bounded page of a session's transcript.
    ///
    /// Cursor semantics:
    /// * no cursor: newest `limit` messages (oldest→newest within the page);
    /// * `before`: messages immediately older than the cursor;
    /// * `after`: messages immediately newer than the cursor.
    ///
    /// Ordering is stable `(created_at, id)`. The page returns only the requested
    /// rows plus cursors/counts; it never loads the rest of the transcript.
    pub async fn list_page_for_session(
        &self,
        session_id: &str,
        limit: usize,
        before: Option<&str>,
        after: Option<&str>,
    ) -> Result<MessagePage, DatabaseError> {
        let limit = limit.clamp(1, 500);
        let total_count = self.session_message_count(session_id).await?;

        let (messages, has_older, has_newer) = if let Some(raw) = before {
            let cursor = MessageCursor::decode(raw).ok_or_else(|| {
                DatabaseError::QueryError(format!("invalid message cursor: {raw}"))
            })?;
            let rows = sqlx::query_as::<_, StoredMessageRow>(
                r#"SELECT id, session_id, role, created_at, data
                   FROM messages
                   WHERE session_id = ?
                     AND (created_at < ? OR (created_at = ? AND id < ?))
                   ORDER BY created_at DESC, id DESC
                   LIMIT ?"#,
            )
            .bind(session_id)
            .bind(cursor.created_at)
            .bind(cursor.created_at)
            .bind(&cursor.id)
            .bind((limit + 1) as i64)
            .fetch_all(&self.pool)
            .await
            .map_err(|e| DatabaseError::QueryError(e.to_string()))?;
            let mut parsed: Vec<SessionMessage> =
                rows.into_iter().filter_map(stored_row_to_message).collect();
            let has_older = parsed.len() > limit;
            parsed.truncate(limit);
            parsed.reverse();
            let has_newer = !parsed.is_empty();
            (parsed, has_older, has_newer)
        } else if let Some(raw) = after {
            let cursor = MessageCursor::decode(raw).ok_or_else(|| {
                DatabaseError::QueryError(format!("invalid message cursor: {raw}"))
            })?;
            let rows = sqlx::query_as::<_, StoredMessageRow>(
                r#"SELECT id, session_id, role, created_at, data
                   FROM messages
                   WHERE session_id = ?
                     AND (created_at > ? OR (created_at = ? AND id > ?))
                   ORDER BY created_at ASC, id ASC
                   LIMIT ?"#,
            )
            .bind(session_id)
            .bind(cursor.created_at)
            .bind(cursor.created_at)
            .bind(&cursor.id)
            .bind((limit + 1) as i64)
            .fetch_all(&self.pool)
            .await
            .map_err(|e| DatabaseError::QueryError(e.to_string()))?;
            let mut parsed: Vec<SessionMessage> =
                rows.into_iter().filter_map(stored_row_to_message).collect();
            let has_newer = parsed.len() > limit;
            parsed.truncate(limit);
            let has_older = !parsed.is_empty();
            (parsed, has_older, has_newer)
        } else {
            let rows = sqlx::query_as::<_, StoredMessageRow>(
                r#"SELECT id, session_id, role, created_at, data
                   FROM messages
                   WHERE session_id = ?
                   ORDER BY created_at DESC, id DESC
                   LIMIT ?"#,
            )
            .bind(session_id)
            .bind((limit + 1) as i64)
            .fetch_all(&self.pool)
            .await
            .map_err(|e| DatabaseError::QueryError(e.to_string()))?;
            let mut parsed: Vec<SessionMessage> =
                rows.into_iter().filter_map(stored_row_to_message).collect();
            let has_older = parsed.len() > limit;
            parsed.truncate(limit);
            parsed.reverse();
            (parsed, has_older, false)
        };

        if messages.is_empty() {
            return Ok(MessagePage {
                messages,
                before: None,
                after: None,
                has_older: false,
                has_newer: false,
                total_count,
            });
        }
        let before_cursor = messages.first().map(cursor_for);
        let after_cursor = messages.last().map(cursor_for);
        Ok(MessagePage {
            messages,
            before: before_cursor,
            after: after_cursor,
            has_older,
            has_newer,
            total_count,
        })
    }

    /// Read a bounded page containing `message_id` (used by timeline jumps).
    pub async fn list_page_around_message(
        &self,
        session_id: &str,
        message_id: &str,
        limit: usize,
    ) -> Result<Option<MessagePage>, DatabaseError> {
        let limit = limit.clamp(1, 500);
        let anchor = sqlx::query_as::<_, StoredMessageRow>(
            r#"SELECT id, session_id, role, created_at, data
               FROM messages WHERE session_id = ? AND id = ?"#,
        )
        .bind(session_id)
        .bind(message_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| DatabaseError::QueryError(e.to_string()))?
        .and_then(stored_row_to_message);
        let Some(anchor) = anchor else {
            return Ok(None);
        };
        let anchor_id = anchor.id.clone();
        let anchor_created = anchor.created_at.timestamp_millis();

        let target_before = limit / 2;
        let older_rows = sqlx::query_as::<_, StoredMessageRow>(
            r#"SELECT id, session_id, role, created_at, data
               FROM messages
               WHERE session_id = ?
                 AND (created_at < ? OR (created_at = ? AND id < ?))
               ORDER BY created_at DESC, id DESC
               LIMIT ?"#,
        )
        .bind(session_id)
        .bind(anchor_created)
        .bind(anchor_created)
        .bind(&anchor_id)
        .bind((target_before + 1) as i64)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| DatabaseError::QueryError(e.to_string()))?;
        let has_older = older_rows.len() > target_before;
        let mut messages: Vec<SessionMessage> = older_rows
            .into_iter()
            .take(target_before)
            .filter_map(stored_row_to_message)
            .collect();
        messages.reverse();
        messages.push(anchor);

        let remaining = limit.saturating_sub(messages.len());
        let newer_rows = if remaining > 0 {
            sqlx::query_as::<_, StoredMessageRow>(
                r#"SELECT id, session_id, role, created_at, data
                   FROM messages
                   WHERE session_id = ?
                     AND (created_at > ? OR (created_at = ? AND id > ?))
                   ORDER BY created_at ASC, id ASC
                   LIMIT ?"#,
            )
            .bind(session_id)
            .bind(anchor_created)
            .bind(anchor_created)
            .bind(&anchor_id)
            .bind((remaining + 1) as i64)
            .fetch_all(&self.pool)
            .await
            .map_err(|e| DatabaseError::QueryError(e.to_string()))?
        } else {
            Vec::new()
        };
        let has_newer = newer_rows.len() > remaining;
        messages.extend(
            newer_rows
                .into_iter()
                .take(remaining)
                .filter_map(stored_row_to_message),
        );

        let total_count = self.session_message_count(session_id).await?;
        Ok(Some(MessagePage {
            before: messages.first().map(cursor_for),
            after: messages.last().map(cursor_for),
            messages,
            has_older,
            has_newer,
            total_count,
        }))
    }

    /// Lightweight index of every user prompt in a session, for timeline jumps.
    pub async fn list_user_prompt_index(
        &self,
        session_id: &str,
    ) -> Result<Vec<PromptIndexEntry>, DatabaseError> {
        let rows: Vec<(String, i64, Option<String>)> = sqlx::query_as(
            r#"SELECT id, created_at, data
               FROM messages
               WHERE session_id = ? AND role = 'user'
               ORDER BY created_at ASC, id ASC"#,
        )
        .bind(session_id)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| DatabaseError::QueryError(e.to_string()))?;
        Ok(rows
            .into_iter()
            .map(|(id, created_at, data)| PromptIndexEntry {
                id,
                created_at,
                preview: prompt_preview(data),
            })
            .collect())
    }

    pub async fn get(&self, id: &str) -> Result<Option<SessionMessage>, DatabaseError> {
        #[derive(FromRow)]
        struct MessageRow {
            id: String,
            session_id: String,
            role: String,
            created_at: i64,
            data: Option<String>,
        }

        let row = sqlx::query_as::<_, MessageRow>(
            r#"SELECT id, session_id, role, created_at, data 
               FROM messages WHERE id = ?"#,
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| DatabaseError::QueryError(e.to_string()))?;

        match row {
            Some(row) => {
                let msg_role = match row.role.as_str() {
                    "user" => MessageRole::User,
                    "assistant" => MessageRole::Assistant,
                    "system" => MessageRole::System,
                    "tool" => MessageRole::Tool,
                    _ => return Ok(None),
                };

                let (parts, metadata, usage) = deserialize_message_data(row.data);

                let created =
                    DateTime::from_timestamp_millis(row.created_at).unwrap_or_else(Utc::now);

                Ok(Some(SessionMessage {
                    id: row.id,
                    session_id: row.session_id,
                    role: msg_role,
                    parts,
                    created_at: created,
                    metadata,
                    usage,
                }))
            }
            None => Ok(None),
        }
    }

    pub async fn delete(&self, id: &str) -> Result<(), DatabaseError> {
        sqlx::query("DELETE FROM messages WHERE id = ?")
            .bind(id)
            .execute(&self.pool)
            .await
            .map_err(|e| DatabaseError::QueryError(e.to_string()))?;

        Ok(())
    }

    pub async fn delete_for_session(&self, session_id: &str) -> Result<(), DatabaseError> {
        sqlx::query("DELETE FROM messages WHERE session_id = ?")
            .bind(session_id)
            .execute(&self.pool)
            .await
            .map_err(|e| DatabaseError::QueryError(e.to_string()))?;

        Ok(())
    }

    /// Atomically replace a session's stored message history with `messages`.
    ///
    /// The delete and the re-insert run in one `BEGIN IMMEDIATE` transaction so
    /// an interrupted save can never leave a session with partially deleted
    /// messages, and a concurrent writer cannot invalidate the transaction's
    /// read snapshot (BUG-110).
    pub async fn replace_for_session(
        &self,
        session_id: &str,
        messages: &[SessionMessage],
    ) -> Result<(), DatabaseError> {
        let prepared = prepare_messages(messages)?;
        self.run_write_retry(|| self.replace_for_session_attempt(session_id, &prepared))
            .await
    }

    async fn replace_for_session_attempt(
        &self,
        session_id: &str,
        prepared: &[PreparedMessage],
    ) -> Result<(), sqlx::Error> {
        let mut conn = self.pool.acquire().await?;
        let mut tx = conn.begin_with("BEGIN IMMEDIATE").await?;

        sqlx::query("DELETE FROM messages WHERE session_id = ?")
            .bind(session_id)
            .execute(&mut *tx)
            .await?;

        for message in prepared {
            sqlx::query(
                r#"
                INSERT INTO messages (id, session_id, role, created_at, data)
                VALUES (?, ?, ?, ?, ?)
                "#,
            )
            .bind(&message.id)
            .bind(session_id)
            .bind(message.role)
            .bind(message.created_at)
            .bind(&message.data)
            .execute(&mut *tx)
            .await?;
        }

        tx.commit().await?;
        Ok(())
    }

    /// Persist a session's message history with a minimal diff (BUG-093).
    ///
    /// `replace_for_session` deletes and re-inserts every message, turning every
    /// persistence point into O(session history) of WAL writes. This variant
    /// keeps rows for unchanged messages, upserts changed/new ones, and deletes
    /// ids that are no longer present. The read and write run in one
    /// `BEGIN IMMEDIATE` transaction so a concurrent server cannot invalidate
    /// the diff's read snapshot (BUG-110).
    pub async fn sync_for_session(
        &self,
        session_id: &str,
        messages: &[SessionMessage],
    ) -> Result<(), DatabaseError> {
        let prepared = prepare_messages(messages)?;
        self.run_write_retry(|| self.sync_for_session_attempt(session_id, &prepared))
            .await
    }

    async fn sync_for_session_attempt(
        &self,
        session_id: &str,
        prepared: &[PreparedMessage],
    ) -> Result<(), sqlx::Error> {
        #[derive(FromRow)]
        struct ExistingRow {
            id: String,
            role: String,
            created_at: i64,
            data: Option<String>,
        }

        let mut conn = self.pool.acquire().await?;
        let mut tx = conn.begin_with("BEGIN IMMEDIATE").await?;

        let rows = sqlx::query_as::<_, ExistingRow>(
            r#"SELECT id, role, created_at, data
               FROM messages WHERE session_id = ?"#,
        )
        .bind(session_id)
        .fetch_all(&mut *tx)
        .await?;
        let mut existing: HashMap<String, ExistingRow> =
            rows.into_iter().map(|row| (row.id.clone(), row)).collect();

        for message in prepared {
            if let Some(old) = existing.remove(&message.id) {
                if old.role.as_str() == message.role
                    && old.created_at == message.created_at
                    && old.data.as_deref() == Some(message.data.as_str())
                {
                    continue;
                }
            }

            sqlx::query(
                r#"
                INSERT INTO messages (id, session_id, role, created_at, data)
                VALUES (?, ?, ?, ?, ?)
                ON CONFLICT(id) DO UPDATE SET
                    session_id = excluded.session_id,
                    role = excluded.role,
                    created_at = excluded.created_at,
                    data = excluded.data
                "#,
            )
            .bind(&message.id)
            .bind(session_id)
            .bind(message.role)
            .bind(message.created_at)
            .bind(&message.data)
            .execute(&mut *tx)
            .await?;
        }

        for id in existing.keys() {
            sqlx::query("DELETE FROM messages WHERE id = ?")
                .bind(id)
                .execute(&mut *tx)
                .await?;
        }

        tx.commit().await?;
        Ok(())
    }

    /// Run a write operation, retrying transient SQLite lock/snapshot conflicts.
    async fn run_write_retry<T, F, Fut>(&self, mut op: F) -> Result<T, DatabaseError>
    where
        F: FnMut() -> Fut,
        Fut: std::future::Future<Output = Result<T, sqlx::Error>>,
    {
        let mut attempt = 0;
        loop {
            match op().await {
                Ok(value) => return Ok(value),
                Err(err) if is_retryable_busy_error(&err) && attempt + 1 < WRITE_RETRY_ATTEMPTS => {
                    attempt += 1;
                    tokio::time::sleep(WRITE_RETRY_BASE_DELAY * attempt as u32).await;
                }
                Err(err) => return Err(DatabaseError::QueryError(err.to_string())),
            }
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SessionRun {
    pub session_id: String,
    pub owner_pid: u32,
    pub status: String,
    pub updated_at: i64,
}

#[derive(Debug, FromRow)]
struct SessionRunRow {
    session_id: String,
    owner_pid: i64,
    status: String,
    updated_at: i64,
}

impl SessionRunRow {
    fn into_run(self) -> SessionRun {
        SessionRun {
            session_id: self.session_id,
            owner_pid: self.owner_pid.max(0) as u32,
            status: self.status,
            updated_at: self.updated_at,
        }
    }
}

/// Durable active-run markers shared by every local server process.
pub struct SessionRunRepository {
    pool: SqlitePool,
}

impl SessionRunRepository {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub async fn mark_running(
        &self,
        session_id: &str,
        owner_pid: u32,
        status: &str,
    ) -> Result<(), DatabaseError> {
        let now = Utc::now().timestamp_millis();
        self.run_write_retry(|| {
            let session_id = session_id.to_string();
            let status = status.to_string();
            async move {
                sqlx::query(
                    r#"
                    INSERT INTO session_runs (session_id, owner_pid, status, updated_at)
                    VALUES (?, ?, ?, ?)
                    ON CONFLICT(session_id, owner_pid) DO UPDATE SET
                        status = excluded.status,
                        updated_at = excluded.updated_at
                    "#,
                )
                .bind(&session_id)
                .bind(owner_pid as i64)
                .bind(&status)
                .bind(now)
                .execute(&self.pool)
                .await
                .map(|_| ())
            }
        })
        .await
    }

    pub async fn mark_idle(&self, session_id: &str, owner_pid: u32) -> Result<(), DatabaseError> {
        self.run_write_retry(|| {
            let session_id = session_id.to_string();
            async move {
                sqlx::query("DELETE FROM session_runs WHERE session_id = ? AND owner_pid = ?")
                    .bind(&session_id)
                    .bind(owner_pid as i64)
                    .execute(&self.pool)
                    .await
                    .map(|_| ())
            }
        })
        .await
    }

    /// All run markers, including ones whose owning process is gone.
    pub async fn list_all(&self) -> Result<Vec<SessionRun>, DatabaseError> {
        let rows = sqlx::query_as::<_, SessionRunRow>(
            "SELECT session_id, owner_pid, status, updated_at FROM session_runs",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(|e| DatabaseError::QueryError(e.to_string()))?;
        Ok(rows.into_iter().map(SessionRunRow::into_run).collect())
    }

    /// Run markers whose owning process is still alive.
    pub async fn list_live_runs(&self) -> Result<Vec<SessionRun>, DatabaseError> {
        Ok(self
            .list_all()
            .await?
            .into_iter()
            .filter(|run| crate::process_exists(run.owner_pid))
            .collect())
    }

    /// Remove markers left by processes that have since exited.
    pub async fn clear_dead(&self) -> Result<(), DatabaseError> {
        for run in self.list_all().await? {
            if !crate::process_exists(run.owner_pid) {
                self.mark_idle(&run.session_id, run.owner_pid).await?;
            }
        }
        Ok(())
    }

    async fn run_write_retry<T, F, Fut>(&self, mut op: F) -> Result<T, DatabaseError>
    where
        F: FnMut() -> Fut,
        Fut: std::future::Future<Output = Result<T, sqlx::Error>>,
    {
        let mut attempt = 0;
        loop {
            match op().await {
                Ok(value) => return Ok(value),
                Err(err) if is_retryable_busy_error(&err) && attempt + 1 < WRITE_RETRY_ATTEMPTS => {
                    attempt += 1;
                    tokio::time::sleep(WRITE_RETRY_BASE_DELAY * attempt as u32).await;
                }
                Err(err) => return Err(DatabaseError::QueryError(err.to_string())),
            }
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TodoItem {
    pub id: String,
    pub content: String,
    pub status: String,
    pub priority: String,
    pub position: i64,
}

pub struct TodoRepository {
    pool: SqlitePool,
}

impl TodoRepository {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub async fn list_for_session(&self, session_id: &str) -> Result<Vec<TodoItem>, DatabaseError> {
        #[derive(FromRow)]
        struct TodoRow {
            todo_id: String,
            content: String,
            status: String,
            priority: String,
            position: i64,
        }

        let rows = sqlx::query_as::<_, TodoRow>(
            r#"SELECT todo_id, content, status, priority, position 
               FROM todos WHERE session_id = ? ORDER BY position ASC"#,
        )
        .bind(session_id)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| DatabaseError::QueryError(e.to_string()))?;

        let todos: Vec<TodoItem> = rows
            .into_iter()
            .map(|row| TodoItem {
                id: row.todo_id,
                content: row.content,
                status: row.status,
                priority: row.priority,
                position: row.position,
            })
            .collect();

        Ok(todos)
    }

    pub async fn upsert(&self, session_id: &str, todo: &TodoItem) -> Result<(), DatabaseError> {
        let now = Utc::now().timestamp_millis();

        sqlx::query(
            r#"
            INSERT INTO todos (session_id, todo_id, content, status, priority, position, created_at, updated_at)
            VALUES (?, ?, ?, ?, ?, ?, ?, ?)
            ON CONFLICT(session_id, todo_id) DO UPDATE SET
                content = excluded.content,
                status = excluded.status,
                priority = excluded.priority,
                position = excluded.position,
                updated_at = excluded.updated_at
            "#
        )
        .bind(session_id)
        .bind(&todo.id)
        .bind(&todo.content)
        .bind(&todo.status)
        .bind(&todo.priority)
        .bind(todo.position)
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(|e| DatabaseError::QueryError(e.to_string()))?;

        Ok(())
    }

    pub async fn delete(&self, session_id: &str, todo_id: &str) -> Result<(), DatabaseError> {
        sqlx::query("DELETE FROM todos WHERE session_id = ? AND todo_id = ?")
            .bind(session_id)
            .bind(todo_id)
            .execute(&self.pool)
            .await
            .map_err(|e| DatabaseError::QueryError(e.to_string()))?;

        Ok(())
    }

    pub async fn delete_for_session(&self, session_id: &str) -> Result<(), DatabaseError> {
        sqlx::query("DELETE FROM todos WHERE session_id = ?")
            .bind(session_id)
            .execute(&self.pool)
            .await
            .map_err(|e| DatabaseError::QueryError(e.to_string()))?;

        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionShareRow {
    pub session_id: String,
    pub id: String,
    pub secret: String,
    pub url: String,
}

pub struct ShareRepository {
    pool: SqlitePool,
}

impl ShareRepository {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub async fn get(&self, session_id: &str) -> Result<Option<SessionShareRow>, DatabaseError> {
        #[derive(FromRow)]
        struct ShareRow {
            session_id: String,
            id: String,
            secret: String,
            url: String,
        }

        let row = sqlx::query_as::<_, ShareRow>(
            r#"SELECT session_id, id, secret, url FROM session_shares WHERE session_id = ?"#,
        )
        .bind(session_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| DatabaseError::QueryError(e.to_string()))?;

        Ok(row.map(|r| SessionShareRow {
            session_id: r.session_id,
            id: r.id,
            secret: r.secret,
            url: r.url,
        }))
    }

    pub async fn upsert(&self, share: &SessionShareRow) -> Result<(), DatabaseError> {
        let now = Utc::now().timestamp_millis();

        sqlx::query(
            r#"
            INSERT INTO session_shares (session_id, id, secret, url, created_at)
            VALUES (?, ?, ?, ?, ?)
            ON CONFLICT(session_id) DO UPDATE SET
                id = excluded.id,
                secret = excluded.secret,
                url = excluded.url
            "#,
        )
        .bind(&share.session_id)
        .bind(&share.id)
        .bind(&share.secret)
        .bind(&share.url)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(|e| DatabaseError::QueryError(e.to_string()))?;

        Ok(())
    }

    pub async fn delete(&self, session_id: &str) -> Result<(), DatabaseError> {
        sqlx::query("DELETE FROM session_shares WHERE session_id = ?")
            .bind(session_id)
            .execute(&self.pool)
            .await
            .map_err(|e| DatabaseError::QueryError(e.to_string()))?;

        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PartRow {
    pub id: String,
    pub message_id: String,
    pub session_id: String,
    pub part_type: String,
    pub text: Option<String>,
    pub tool_name: Option<String>,
    pub tool_call_id: Option<String>,
    pub tool_arguments: Option<String>,
    pub tool_result: Option<String>,
    pub tool_error: Option<String>,
    pub tool_status: Option<String>,
    pub sort_order: i64,
}

pub struct PartRepository {
    pool: SqlitePool,
}

impl PartRepository {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub async fn list_for_message(&self, message_id: &str) -> Result<Vec<PartRow>, DatabaseError> {
        #[derive(FromRow)]
        struct Row {
            id: String,
            message_id: String,
            session_id: String,
            part_type: String,
            text: Option<String>,
            tool_name: Option<String>,
            tool_call_id: Option<String>,
            tool_arguments: Option<String>,
            tool_result: Option<String>,
            tool_error: Option<String>,
            tool_status: Option<String>,
            sort_order: i64,
        }

        let rows = sqlx::query_as::<_, Row>(
            r#"SELECT id, message_id, session_id, part_type, text, 
                      tool_name, tool_call_id, tool_arguments, tool_result, 
                      tool_error, tool_status, sort_order
               FROM parts WHERE message_id = ? ORDER BY sort_order ASC"#,
        )
        .bind(message_id)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| DatabaseError::QueryError(e.to_string()))?;

        Ok(rows
            .into_iter()
            .map(|r| PartRow {
                id: r.id,
                message_id: r.message_id,
                session_id: r.session_id,
                part_type: r.part_type,
                text: r.text,
                tool_name: r.tool_name,
                tool_call_id: r.tool_call_id,
                tool_arguments: r.tool_arguments,
                tool_result: r.tool_result,
                tool_error: r.tool_error,
                tool_status: r.tool_status,
                sort_order: r.sort_order,
            })
            .collect())
    }

    pub async fn list_for_session(&self, session_id: &str) -> Result<Vec<PartRow>, DatabaseError> {
        #[derive(FromRow)]
        struct Row {
            id: String,
            message_id: String,
            session_id: String,
            part_type: String,
            text: Option<String>,
            tool_name: Option<String>,
            tool_call_id: Option<String>,
            tool_arguments: Option<String>,
            tool_result: Option<String>,
            tool_error: Option<String>,
            tool_status: Option<String>,
            sort_order: i64,
        }

        let rows = sqlx::query_as::<_, Row>(
            r#"SELECT id, message_id, session_id, part_type, text, 
                      tool_name, tool_call_id, tool_arguments, tool_result, 
                      tool_error, tool_status, sort_order
               FROM parts WHERE session_id = ? ORDER BY sort_order ASC"#,
        )
        .bind(session_id)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| DatabaseError::QueryError(e.to_string()))?;

        Ok(rows
            .into_iter()
            .map(|r| PartRow {
                id: r.id,
                message_id: r.message_id,
                session_id: r.session_id,
                part_type: r.part_type,
                text: r.text,
                tool_name: r.tool_name,
                tool_call_id: r.tool_call_id,
                tool_arguments: r.tool_arguments,
                tool_result: r.tool_result,
                tool_error: r.tool_error,
                tool_status: r.tool_status,
                sort_order: r.sort_order,
            })
            .collect())
    }

    pub async fn upsert(&self, part: &PartRow) -> Result<(), DatabaseError> {
        let now = Utc::now().timestamp_millis();

        sqlx::query(
            r#"
            INSERT INTO parts (id, message_id, session_id, part_type, text, 
                              tool_name, tool_call_id, tool_arguments, tool_result, 
                              tool_error, tool_status, sort_order, created_at)
            VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
            ON CONFLICT(id) DO UPDATE SET
                text = excluded.text,
                tool_name = excluded.tool_name,
                tool_call_id = excluded.tool_call_id,
                tool_arguments = excluded.tool_arguments,
                tool_result = excluded.tool_result,
                tool_error = excluded.tool_error,
                tool_status = excluded.tool_status,
                sort_order = excluded.sort_order
            "#,
        )
        .bind(&part.id)
        .bind(&part.message_id)
        .bind(&part.session_id)
        .bind(&part.part_type)
        .bind(&part.text)
        .bind(&part.tool_name)
        .bind(&part.tool_call_id)
        .bind(&part.tool_arguments)
        .bind(&part.tool_result)
        .bind(&part.tool_error)
        .bind(&part.tool_status)
        .bind(part.sort_order)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(|e| DatabaseError::QueryError(e.to_string()))?;

        Ok(())
    }

    pub async fn delete(&self, id: &str) -> Result<(), DatabaseError> {
        sqlx::query("DELETE FROM parts WHERE id = ?")
            .bind(id)
            .execute(&self.pool)
            .await
            .map_err(|e| DatabaseError::QueryError(e.to_string()))?;

        Ok(())
    }

    pub async fn delete_for_message(&self, message_id: &str) -> Result<(), DatabaseError> {
        sqlx::query("DELETE FROM parts WHERE message_id = ?")
            .bind(message_id)
            .execute(&self.pool)
            .await
            .map_err(|e| DatabaseError::QueryError(e.to_string()))?;

        Ok(())
    }

    pub async fn delete_for_session(&self, session_id: &str) -> Result<(), DatabaseError> {
        sqlx::query("DELETE FROM parts WHERE session_id = ?")
            .bind(session_id)
            .execute(&self.pool)
            .await
            .map_err(|e| DatabaseError::QueryError(e.to_string()))?;

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database::Database;
    use std::path::{Path, PathBuf};

    fn temp_db_path(label: &str) -> PathBuf {
        let mut path = std::env::temp_dir();
        path.push(format!(
            "opencode-bug110-{}-{}-{:?}.db",
            label,
            std::process::id(),
            std::thread::current().id()
        ));
        remove_db_files(&path);
        std::fs::File::create(&path).expect("create empty db file");
        path
    }

    #[tokio::test]
    async fn session_run_markers_track_only_live_processes() {
        let db = Database::in_memory().await.expect("in-memory db");
        let repo = SessionRunRepository::new(db.pool().clone());
        let live_pid = std::process::id();

        repo.mark_running("ses_live", live_pid, "busy")
            .await
            .expect("mark running");
        repo.mark_running("ses_dead", 0, "busy")
            .await
            .expect("mark dead");
        repo.mark_running("ses_live", live_pid, "queued")
            .await
            .expect("update status");

        let live = repo.list_live_runs().await.expect("list live");
        assert_eq!(
            live,
            vec![SessionRun {
                session_id: "ses_live".to_string(),
                owner_pid: live_pid,
                status: "queued".to_string(),
                updated_at: live[0].updated_at,
            }]
        );

        repo.clear_dead().await.expect("clear dead");
        let all = repo.list_all().await.expect("list all");
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].session_id, "ses_live");

        repo.mark_idle("ses_live", live_pid)
            .await
            .expect("mark idle");
        assert!(repo.list_all().await.expect("list empty").is_empty());
    }

    fn remove_db_files(path: &Path) {
        for suffix in ["", "-wal", "-shm"] {
            let candidate = PathBuf::from(format!("{}{}", path.display(), suffix));
            let _ = std::fs::remove_file(candidate);
        }
    }

    fn message(session_id: &str, id: &str, text: &str) -> SessionMessage {
        let mut message = SessionMessage::user(session_id, text);
        message.id = id.to_string();
        message
    }

    fn session(id: &str) -> Session {
        let now = Utc::now();
        Session {
            id: id.to_string(),
            slug: id.to_string(),
            project_id: "default".to_string(),
            directory: ".".to_string(),
            workspace_identity: None,
            parent_id: None,
            title: "test".to_string(),
            version: "1".to_string(),
            time: SessionTime {
                created: now.timestamp_millis(),
                updated: now.timestamp_millis(),
                compacting: None,
                archived: None,
            },
            messages: vec![],
            summary: None,
            share: None,
            permission: None,
            usage: None,
            status: SessionStatus::Active,
            task: None,
            metadata: HashMap::new(),
            created_at: now,
            updated_at: now,
        }
    }

    #[tokio::test]
    async fn session_title_auto_marker_round_trips() {
        let db = Database::in_memory().await.expect("in-memory db");
        let repo = SessionRepository::new(db.pool().clone());

        let mut pending = session("ses_title_auto");
        pending
            .metadata
            .insert("title_auto".to_string(), serde_json::json!(true));
        repo.create(&pending).await.expect("create");

        let loaded = repo
            .get("ses_title_auto")
            .await
            .expect("get")
            .expect("session exists");
        assert_eq!(
            loaded.metadata.get("title_auto"),
            Some(&serde_json::json!(true)),
            "an upgradeable auto title must survive persistence"
        );

        let mut finalized = loaded;
        finalized.metadata.remove("title_auto");
        repo.update(&finalized).await.expect("update");

        let loaded = repo
            .get("ses_title_auto")
            .await
            .expect("get")
            .expect("session exists");
        assert!(
            !loaded.metadata.contains_key("title_auto"),
            "finalizing/renaming must clear the durable pending marker"
        );
    }

    #[tokio::test]
    async fn replace_for_session_replaces_only_target_session() {
        let db = Database::in_memory()
            .await
            .expect("in-memory db should initialize");
        let pool = db.pool().clone();
        let session_repo = SessionRepository::new(pool.clone());
        session_repo
            .create(&session("ses_1"))
            .await
            .expect("create ses_1");
        session_repo
            .create(&session("ses_2"))
            .await
            .expect("create ses_2");
        let repo = MessageRepository::new(pool);

        repo.create(&message("ses_1", "msg_1", "one"))
            .await
            .expect("create one");
        repo.create(&message("ses_1", "msg_2", "two"))
            .await
            .expect("create two");
        repo.create(&message("ses_2", "msg_other", "other"))
            .await
            .expect("create other");

        repo.replace_for_session("ses_1", &[message("ses_1", "msg_new", "replaced")])
            .await
            .expect("replace should succeed");

        let ses_1 = repo
            .list_for_session("ses_1")
            .await
            .expect("list ses_1 should succeed");
        assert_eq!(ses_1.len(), 1);
        assert_eq!(ses_1[0].id, "msg_new");

        let ses_2 = repo
            .list_for_session("ses_2")
            .await
            .expect("list ses_2 should succeed");
        assert_eq!(ses_2.len(), 1);
        assert_eq!(ses_2[0].id, "msg_other");
    }

    #[tokio::test]
    async fn sync_for_session_updates_only_changed_messages() {
        let db = Database::in_memory()
            .await
            .expect("in-memory db should initialize");
        let pool = db.pool().clone();
        let session_repo = SessionRepository::new(pool.clone());
        session_repo
            .create(&session("ses_sync"))
            .await
            .expect("create session");
        session_repo
            .create(&session("ses_other"))
            .await
            .expect("create other session");
        let repo = MessageRepository::new(pool);

        repo.create(&message("ses_sync", "msg_1", "one"))
            .await
            .expect("create one");
        repo.create(&message("ses_sync", "msg_2", "two"))
            .await
            .expect("create two");
        repo.create(&message("ses_other", "msg_other", "other"))
            .await
            .expect("create other");

        // Keep msg_2 unchanged, update msg_1, add msg_3, and drop nothing yet.
        repo.sync_for_session(
            "ses_sync",
            &[
                message("ses_sync", "msg_1", "one updated"),
                message("ses_sync", "msg_2", "two"),
                message("ses_sync", "msg_3", "three"),
            ],
        )
        .await
        .expect("sync should succeed");

        let mut listed = repo
            .list_for_session("ses_sync")
            .await
            .expect("list sync session");
        listed.sort_by(|a, b| a.id.cmp(&b.id));
        let ids: Vec<&str> = listed.iter().map(|message| message.id.as_str()).collect();
        assert_eq!(ids, vec!["msg_1", "msg_2", "msg_3"]);
        assert_eq!(listed[0].get_text(), "one updated");
        assert_eq!(listed[1].get_text(), "two");

        // Dropping msg_3 removes it without touching the other session.
        repo.sync_for_session(
            "ses_sync",
            &[
                message("ses_sync", "msg_1", "one updated"),
                message("ses_sync", "msg_2", "two"),
            ],
        )
        .await
        .expect("second sync should succeed");

        let listed = repo
            .list_for_session("ses_sync")
            .await
            .expect("list sync session again");
        assert_eq!(listed.len(), 2);
        assert!(listed.iter().all(|message| message.id != "msg_3"));

        let other = repo
            .list_for_session("ses_other")
            .await
            .expect("list other session");
        assert_eq!(other.len(), 1);
        assert_eq!(other[0].id, "msg_other");
    }

    /// Multiple servers writing one shared DB must not fail a sync pass when a
    /// competing writer commits between the sync's read and write. `BEGIN
    /// IMMEDIATE` waits for the writer and reads a fresh snapshot (BUG-110).
    #[tokio::test]
    async fn sync_for_session_waits_for_a_concurrent_writer_instead_of_failing() {
        let path = temp_db_path("sync-immediate");
        let db_a = Database::open(&path).await.expect("open first database");
        let db_b = Database::open(&path).await.expect("open second database");

        sqlx::query("CREATE TABLE IF NOT EXISTS contention_probe (id INTEGER PRIMARY KEY)")
            .execute(db_a.pool())
            .await
            .expect("create probe table");

        let pool_a = db_a.pool().clone();
        let session_repo = SessionRepository::new(pool_a.clone());
        session_repo
            .create(&session("ses_sync"))
            .await
            .expect("create session");
        let seed_repo = MessageRepository::new(pool_a.clone());
        seed_repo
            .create(&message("ses_sync", "msg_1", "one"))
            .await
            .expect("seed message");

        let mut tx_b = db_b.begin().await.expect("begin competing transaction");
        sqlx::query("INSERT INTO contention_probe (id) VALUES (1)")
            .execute(&mut *tx_b)
            .await
            .expect("hold write lock");

        let sync_repo = MessageRepository::new(pool_a);
        let sync = tokio::spawn(async move {
            sync_repo
                .sync_for_session(
                    "ses_sync",
                    &[
                        message("ses_sync", "msg_1", "one"),
                        message("ses_sync", "msg_2", "two"),
                    ],
                )
                .await
        });

        // A deferred read-then-write transaction would read now, then fail with
        // SQLITE_BUSY_SNAPSHOT (517) when this commit lands.
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        tx_b.commit().await.expect("release write lock");

        let result = sync.await.expect("join sync task");
        assert!(
            result.is_ok(),
            "sync should wait for the writer and succeed, got {result:?}"
        );

        let listed = seed_repo
            .list_for_session("ses_sync")
            .await
            .expect("list messages");
        assert_eq!(listed.len(), 2);

        drop(db_a);
        drop(db_b);
        remove_db_files(&path);
    }

    /// A deferred read-then-write transaction fails with `SQLITE_BUSY_SNAPSHOT`
    /// when another connection commits between its read and its write. This is
    /// the BUG-110 failure mode; `is_retryable_busy_error` must recognize it,
    /// and `BEGIN IMMEDIATE` must avoid it.
    #[tokio::test]
    async fn busy_snapshot_after_concurrent_commit_is_retryable() {
        use sqlx::Connection;

        let path = temp_db_path("busy-snapshot");
        let db_a = Database::open(&path).await.expect("open first database");
        let db_b = Database::open(&path).await.expect("open second database");

        sqlx::query("CREATE TABLE IF NOT EXISTS snapshot_probe (id INTEGER PRIMARY KEY)")
            .execute(db_a.pool())
            .await
            .expect("create probe table");

        let mut tx = db_a.begin().await.expect("begin deferred transaction");
        let _: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM snapshot_probe")
            .fetch_one(&mut *tx)
            .await
            .expect("establish read snapshot");

        sqlx::query("INSERT INTO snapshot_probe (id) VALUES (1)")
            .execute(db_b.pool())
            .await
            .expect("commit a competing write");

        let err = sqlx::query("INSERT INTO snapshot_probe (id) VALUES (2)")
            .execute(&mut *tx)
            .await
            .expect_err("stale snapshot write should fail");
        assert!(
            is_retryable_busy_error(&err),
            "expected a retryable busy error, got {err}"
        );
        let _ = tx.rollback().await;

        // BEGIN IMMEDIATE takes the write lock before reading, so the same
        // transaction succeeds instead of hitting a stale snapshot.
        let mut conn = db_a.pool().acquire().await.expect("acquire connection");
        let mut immediate = conn
            .begin_with("BEGIN IMMEDIATE")
            .await
            .expect("begin immediate transaction");
        sqlx::query("INSERT INTO snapshot_probe (id) VALUES (2)")
            .execute(&mut *immediate)
            .await
            .expect("immediate write should succeed");
        immediate
            .commit()
            .await
            .expect("commit immediate transaction");

        drop(db_a);
        drop(db_b);
        remove_db_files(&path);
    }

    #[tokio::test]
    async fn message_metadata_round_trips() {
        let db = Database::in_memory()
            .await
            .expect("in-memory db should initialize");
        let pool = db.pool().clone();
        let session_repo = SessionRepository::new(pool.clone());
        session_repo
            .create(&session("ses_md"))
            .await
            .expect("create ses_md");
        let repo = MessageRepository::new(pool);

        let mut message = SessionMessage::assistant("ses_md");
        message.id = "msg_md".to_string();
        message
            .metadata
            .insert("error".to_string(), serde_json::json!("aborted"));
        message
            .metadata
            .insert("finish_reason".to_string(), serde_json::json!("aborted"));
        message
            .metadata
            .insert("completed_at".to_string(), serde_json::json!(123));
        repo.upsert(&message).await.expect("upsert message");

        let loaded = repo
            .get("msg_md")
            .await
            .expect("get message")
            .expect("message exists");
        assert_eq!(
            loaded
                .metadata
                .get("error")
                .and_then(|value| value.as_str()),
            Some("aborted")
        );
        assert_eq!(
            loaded
                .metadata
                .get("finish_reason")
                .and_then(|value| value.as_str()),
            Some("aborted")
        );
        assert_eq!(
            loaded
                .metadata
                .get("completed_at")
                .and_then(|value| value.as_i64()),
            Some(123)
        );

        let listed = repo.list_for_session("ses_md").await.expect("list ses_md");
        assert_eq!(listed.len(), 1);
        assert_eq!(
            listed[0]
                .metadata
                .get("finish_reason")
                .and_then(|value| value.as_str()),
            Some("aborted")
        );
    }

    #[tokio::test]
    async fn legacy_parts_only_data_loads_with_empty_metadata() {
        let db = Database::in_memory()
            .await
            .expect("in-memory db should initialize");
        let pool = db.pool().clone();
        let session_repo = SessionRepository::new(pool.clone());
        session_repo
            .create(&session("ses_legacy"))
            .await
            .expect("create ses_legacy");

        let legacy_parts = serde_json::json!([{
            "id": "prt_1",
            "part_type": { "type": "text", "text": "legacy" },
            "created_at": Utc::now().to_rfc3339(),
        }]);
        sqlx::query(
            "INSERT INTO messages (id, session_id, role, created_at, data) VALUES (?, ?, ?, ?, ?)",
        )
        .bind("msg_legacy")
        .bind("ses_legacy")
        .bind("assistant")
        .bind(Utc::now().timestamp_millis())
        .bind(legacy_parts.to_string())
        .execute(&pool)
        .await
        .expect("insert legacy row");

        let repo = MessageRepository::new(pool);
        let loaded = repo
            .get("msg_legacy")
            .await
            .expect("get legacy message")
            .expect("legacy message exists");
        assert!(loaded.metadata.is_empty());
        assert_eq!(loaded.parts.len(), 1);
        assert_eq!(loaded.get_text(), "legacy");
    }

    #[tokio::test]
    async fn message_pages_cursor_through_history_and_around_anchor() {
        let db = Database::in_memory()
            .await
            .expect("in-memory db should initialize");
        let pool = db.pool().clone();
        let session_repo = SessionRepository::new(pool.clone());
        session_repo
            .create(&session("ses_page"))
            .await
            .expect("create session");
        let repo = MessageRepository::new(pool);
        let mut created = Vec::new();
        for index in 0..25 {
            let mut msg = message(
                "ses_page",
                &format!("msg_{index:02}"),
                &format!("text {index}"),
            );
            msg.created_at =
                DateTime::from_timestamp_millis(1_700_000_000_000 + index).expect("timestamp");
            repo.create(&msg).await.expect("create message");
            created.push(msg);
        }

        let latest = repo
            .list_page_for_session("ses_page", 10, None, None)
            .await
            .expect("latest page");
        assert_eq!(latest.total_count, 25);
        assert_eq!(latest.messages.len(), 10);
        assert_eq!(
            latest.messages.first().map(|m| m.id.as_str()),
            Some("msg_15")
        );
        assert_eq!(
            latest.messages.last().map(|m| m.id.as_str()),
            Some("msg_24")
        );
        assert!(latest.has_older);
        assert!(!latest.has_newer);

        let older = repo
            .list_page_for_session("ses_page", 10, latest.before.as_deref(), None)
            .await
            .expect("older page");
        assert_eq!(older.messages.len(), 10);
        assert_eq!(
            older.messages.first().map(|m| m.id.as_str()),
            Some("msg_05")
        );
        assert_eq!(older.messages.last().map(|m| m.id.as_str()), Some("msg_14"));
        assert!(older.has_older);
        assert!(older.has_newer);

        let older_tail = repo
            .list_page_for_session("ses_page", 10, older.before.as_deref(), None)
            .await
            .expect("oldest page");
        assert_eq!(older_tail.messages.len(), 5);
        assert_eq!(
            older_tail.messages.first().map(|m| m.id.as_str()),
            Some("msg_00")
        );
        assert!(!older_tail.has_older);
        assert!(older_tail.has_newer);

        let newer = repo
            .list_page_for_session("ses_page", 4, None, older_tail.after.as_deref())
            .await
            .expect("newer page");
        assert_eq!(
            newer.messages.first().map(|m| m.id.as_str()),
            Some("msg_05")
        );
        assert_eq!(newer.messages.last().map(|m| m.id.as_str()), Some("msg_08"));
        assert!(newer.has_older);
        assert!(newer.has_newer);

        let around = repo
            .list_page_around_message("ses_page", "msg_12", 6)
            .await
            .expect("around query")
            .expect("anchor exists");
        assert!(around.messages.iter().any(|m| m.id == "msg_12"));
        assert!(around.messages.len() <= 6);
        assert!(around.has_older);
        assert!(around.has_newer);

        let timeline = repo
            .list_user_prompt_index("ses_page")
            .await
            .expect("timeline");
        assert_eq!(timeline.len(), 25);
        assert!(timeline[0].preview.starts_with("text 0"));
    }

    #[tokio::test]
    async fn message_pages_preserve_usage_across_storage_roundtrip() {
        let db = Database::in_memory()
            .await
            .expect("in-memory db should initialize");
        let pool = db.pool().clone();
        SessionRepository::new(pool.clone())
            .create(&session("ses_usage"))
            .await
            .expect("create session");
        let repo = MessageRepository::new(pool);
        let mut msg = message("ses_usage", "msg_usage", "reply");
        msg.usage = Some(MessageUsage {
            input_tokens: 900,
            output_tokens: 300,
            reasoning_tokens: 10,
            cache_write_tokens: 20,
            cache_read_tokens: 30,
            total_cost: 0.5,
        });
        repo.create(&msg).await.expect("create message");

        let page = repo
            .list_page_for_session("ses_usage", 10, None, None)
            .await
            .expect("page");
        let usage = page.messages[0]
            .usage
            .clone()
            .expect("usage must survive storage roundtrip");
        assert_eq!(usage.input_tokens, 900);
        assert_eq!(usage.output_tokens, 300);
        assert_eq!(usage.reasoning_tokens, 10);
        assert_eq!(usage.cache_write_tokens, 20);
        assert_eq!(usage.cache_read_tokens, 30);
        assert_eq!(usage.total_cost, 0.5);
    }

    #[tokio::test]
    async fn legacy_message_metadata_usage_survives_page_load() {
        let db = Database::in_memory()
            .await
            .expect("in-memory db should initialize");
        let pool = db.pool().clone();
        SessionRepository::new(pool.clone())
            .create(&session("ses_legacy_usage"))
            .await
            .expect("create session");
        let data = serde_json::json!({
            "parts": [],
            "metadata": {
                "usage": {
                    "prompt_tokens": 5333,
                    "completion_tokens": 650,
                    "cache_read_tokens": 100
                }
            }
        })
        .to_string();
        sqlx::query(
            "INSERT INTO messages (id, session_id, role, created_at, data) VALUES (?, ?, 'assistant', ?, ?)",
        )
        .bind("msg_legacy_usage")
        .bind("ses_legacy_usage")
        .bind(1_700_000_000_000i64)
        .bind(data)
        .execute(&pool)
        .await
        .expect("insert legacy message");

        let repo = MessageRepository::new(pool);
        let page = repo
            .list_page_for_session("ses_legacy_usage", 10, None, None)
            .await
            .expect("page");
        let usage = page.messages[0]
            .usage
            .clone()
            .expect("legacy metadata usage must be reconstructed");
        assert_eq!(usage.input_tokens, 5333);
        assert_eq!(usage.output_tokens, 650);
        assert_eq!(usage.cache_read_tokens, 100);
    }
}
