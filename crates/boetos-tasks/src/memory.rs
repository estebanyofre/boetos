use std::{collections::HashMap, sync::Mutex};

use async_trait::async_trait;

use crate::{
    ActivityEvent, ActivityReader, ActivitySnapshot, Attempt, AttemptMetadata, CatalogItem,
    CatalogRepository, Conversation, ConversationDeletion, ConversationRepository, DeleteTasks,
    EventType, Feedback, FeedbackRepository, Message, MessageRole, ModelOption, NewFeedback,
    Preferences, PreferencesPatch, PreferencesRepository, Profile, ProfileRepository, Registration,
    RepositoryError, SCHEMA_VERSION, StartTaskInput, StartedTask, TASK_HISTORY_PAGE_SIZE, Task,
    TaskHistoryCursor, TaskRepository, Transition,
    catalog::CatalogStore,
    conversation::validate_title,
    domain::utc_now,
    profiles::{ProfileStore, ensure_assignable_profile},
    repository::{RetryBasis, fingerprint, retry_matches, storage, validate_request},
};

#[derive(Default)]
pub struct MemoryRepository {
    data: Mutex<Data>,
}

#[derive(Default)]
struct Data {
    tasks: HashMap<String, Record>,
    events: Vec<ActivityEvent>,
    cursor: i64,
    conversations: Vec<Conversation>,
    messages: HashMap<String, Vec<Message>>,
    /// task id -> conversation id
    links: HashMap<String, String>,
    feedback: Vec<Feedback>,
    preferences: Preferences,
    profiles: ProfileStore,
    catalog: CatalogStore,
}

struct Record {
    request_id: String,
    fingerprint: String,
    retry_key: Option<String>,
    task: Task,
}

impl Data {
    fn commit(&mut self, mut event: ActivityEvent) -> ActivityEvent {
        self.cursor += 1;
        event.seq = self.cursor;
        self.events.push(event.clone());
        event
    }

    fn require_conversation(&self, id: &str) -> Result<(), RepositoryError> {
        if self.conversations.iter().any(|c| c.id == id) {
            Ok(())
        } else {
            Err(RepositoryError::NotFound)
        }
    }

    fn has_active(&self) -> bool {
        self.tasks.values().any(|record| {
            record
                .task
                .attempts
                .last()
                .is_some_and(|attempt| !attempt.state.is_terminal())
        })
    }
}

fn find_attempt<'a>(
    data: &'a mut Data,
    attempt_id: &str,
) -> Result<(&'a String, &'a mut Attempt), RepositoryError> {
    data.tasks
        .iter_mut()
        .find_map(|(task_id, record)| {
            record
                .task
                .attempts
                .iter_mut()
                .find(|attempt| attempt.id == attempt_id)
                .map(|attempt| (task_id, attempt))
        })
        .ok_or(RepositoryError::NotFound)
}

#[async_trait]
impl TaskRepository for MemoryRepository {
    async fn purge_history_before(
        &self,
        cutoff: &str,
        limit: u32,
    ) -> Result<Vec<ActivityEvent>, RepositoryError> {
        let mut data = self.data.lock().map_err(storage)?;
        let mut events = Vec::new();
        for task_id in data.purgable(cutoff).into_iter().take(limit as usize) {
            events.push(data.remove_task(&task_id)?);
        }
        Ok(events)
    }

    async fn register(
        &self,
        request_id: &str,
        input: &StartTaskInput,
    ) -> Result<Registration, RepositoryError> {
        validate_request(request_id, input)?;
        let fingerprint = fingerprint(input)?;
        let mut data = self.data.lock().map_err(storage)?;
        if let Some(existing) = data
            .tasks
            .values()
            .find(|item| item.request_id == request_id)
        {
            if existing.fingerprint != fingerprint {
                return Err(RepositoryError::RequestConflict);
            }
            return Ok(Registration {
                ids: StartedTask {
                    task_id: existing.task.id.clone(),
                    attempt_id: existing.task.attempts[0].id.clone(),
                },
                event: None,
            });
        }
        if data.has_active() {
            return Err(RepositoryError::Busy);
        }
        let attempt = Attempt::queued(1);
        let task_id = uuid::Uuid::new_v4().to_string();
        let event = ActivityEvent::new(&task_id, &attempt, EventType::StateChanged);
        let ids = StartedTask {
            task_id: task_id.clone(),
            attempt_id: attempt.id.clone(),
        };
        data.tasks.insert(
            task_id.clone(),
            Record {
                request_id: request_id.into(),
                fingerprint,
                retry_key: input.retry_key.clone(),
                task: Task {
                    id: task_id,
                    objective: input.objective.clone(),
                    created_at: utc_now(),
                    attempts: vec![attempt],
                },
            },
        );
        Ok(Registration {
            ids,
            event: Some(data.commit(event)),
        })
    }

    async fn retry(
        &self,
        task_id: &str,
        input: &StartTaskInput,
    ) -> Result<Registration, RepositoryError> {
        let fingerprint = fingerprint(input)?;
        let mut data = self.data.lock().map_err(storage)?;
        let record = data.tasks.get(task_id).ok_or(RepositoryError::NotFound)?;
        let basis = RetryBasis {
            fingerprint: &record.fingerprint,
            objective: &record.task.objective,
            retry_key: record.retry_key.as_deref(),
        };
        if !retry_matches(&basis, input, &fingerprint) {
            return Err(RepositoryError::RetryInputMismatch);
        }
        if data.has_active() {
            return Err(RepositoryError::Busy);
        }
        let record = data
            .tasks
            .get_mut(task_id)
            .ok_or(RepositoryError::NotFound)?;
        let number = record
            .task
            .attempts
            .last()
            .ok_or(RepositoryError::NotFound)?
            .number;
        let attempt = Attempt::queued(
            number
                .checked_add(1)
                .ok_or_else(|| storage("too many attempts"))?,
        );
        let event = ActivityEvent::new(task_id, &attempt, EventType::StateChanged);
        let ids = StartedTask {
            task_id: task_id.into(),
            attempt_id: attempt.id.clone(),
        };
        record.task.attempts.push(attempt);
        Ok(Registration {
            ids,
            event: Some(data.commit(event)),
        })
    }

    async fn transition(
        &self,
        attempt_id: &str,
        change: Transition,
    ) -> Result<Option<ActivityEvent>, RepositoryError> {
        self.transition_with_metadata(attempt_id, change, &AttemptMetadata::default())
            .await
    }

    async fn record_metadata(
        &self,
        attempt_id: &str,
        metadata: &AttemptMetadata,
    ) -> Result<(), RepositoryError> {
        let mut data = self.data.lock().map_err(storage)?;
        let (_, attempt) = find_attempt(&mut data, attempt_id)?;
        if !attempt.state.is_terminal() {
            attempt.metadata.merge(&metadata.sanitized());
        }
        Ok(())
    }

    async fn transition_with_metadata(
        &self,
        attempt_id: &str,
        change: Transition,
        metadata: &AttemptMetadata,
    ) -> Result<Option<ActivityEvent>, RepositoryError> {
        let mut data = self.data.lock().map_err(storage)?;
        let (task_id, attempt) = find_attempt(&mut data, attempt_id)?;
        let event = attempt.apply(change).map(|kind| {
            attempt.metadata.merge(&metadata.sanitized());
            ActivityEvent::new(task_id, attempt, kind)
        });
        Ok(event.map(|event| data.commit(event)))
    }

    async fn recover(&self) -> Result<Vec<ActivityEvent>, RepositoryError> {
        let mut data = self.data.lock().map_err(storage)?;
        let pending: Vec<_> = data
            .tasks
            .iter_mut()
            .filter_map(|(task_id, record)| {
                let attempt = record.task.attempts.last_mut()?;
                let kind = attempt.apply(Transition::Interrupt)?;
                Some(ActivityEvent::new(task_id, attempt, kind))
            })
            .collect();
        Ok(pending
            .into_iter()
            .map(|event| data.commit(event))
            .collect())
    }

    async fn delete_task(&self, task_id: &str) -> Result<ActivityEvent, RepositoryError> {
        let mut data = self.data.lock().map_err(storage)?;
        data.check_deletable(task_id)?;
        data.remove_task(task_id)
    }
}

impl Data {
    /// Whether the task belongs to a pinned conversation.
    fn is_pinned(&self, task_id: &str) -> bool {
        self.links.get(task_id).is_some_and(|linked| {
            self.conversations
                .iter()
                .any(|c| c.pinned && c.id == *linked)
        })
    }

    /// Terminal tasks whose last attempt ended before `cutoff`, oldest first.
    fn purgable(&self, cutoff: &str) -> Vec<String> {
        let mut ids: Vec<(String, String)> = self
            .tasks
            .iter()
            .filter(|(task_id, record)| {
                !self.is_pinned(task_id)
                    && record.task.attempts.last().is_some_and(|attempt| {
                        attempt.state.is_terminal()
                            && attempt
                                .ended_at
                                .as_deref()
                                .is_some_and(|ended| ended < cutoff)
                    })
            })
            .map(|(task_id, record)| (task_id.clone(), record.task.created_at.clone()))
            .collect();
        ids.sort();
        ids.into_iter().map(|(task_id, _)| task_id).collect()
    }

    fn check_deletable(&self, task_id: &str) -> Result<(), RepositoryError> {
        let record = self.tasks.get(task_id).ok_or(RepositoryError::NotFound)?;
        let attempt = record
            .task
            .attempts
            .last()
            .ok_or(RepositoryError::NotFound)?;
        if attempt.state.is_terminal() {
            Ok(())
        } else {
            Err(RepositoryError::Busy)
        }
    }

    /// Removes a task that passed `check_deletable` and returns its tombstone.
    fn remove_task(&mut self, task_id: &str) -> Result<ActivityEvent, RepositoryError> {
        let record = self
            .tasks
            .remove(task_id)
            .ok_or(RepositoryError::NotFound)?;
        let attempt = record
            .task
            .attempts
            .last()
            .ok_or(RepositoryError::NotFound)?;
        let mut event = ActivityEvent::new(task_id, attempt, EventType::TaskDeleted);
        self.events.retain(|event| event.task_id != task_id);
        self.links.remove(task_id);
        self.feedback.retain(|feedback| feedback.task_id != task_id);
        self.cursor += 1;
        event.seq = self.cursor;
        Ok(event)
    }
}

#[async_trait]
impl PreferencesRepository for MemoryRepository {
    async fn load(&self) -> Result<Preferences, RepositoryError> {
        Ok(self.data.lock().map_err(storage)?.preferences.clone())
    }

    async fn update(&self, patch: &PreferencesPatch) -> Result<Preferences, RepositoryError> {
        patch.validate()?;
        let mut data = self.data.lock().map_err(storage)?;
        data.preferences.apply(patch);
        Ok(data.preferences.clone())
    }
}

#[async_trait]
impl ProfileRepository for MemoryRepository {
    async fn list_profiles(&self, now: u64) -> Result<Vec<Profile>, RepositoryError> {
        let mut data = self.data.lock().map_err(storage)?;
        let Data {
            profiles, catalog, ..
        } = &mut *data;
        for id in profiles.expired_ids(now) {
            catalog.clear_profile(id);
        }
        Ok(profiles.list(now).to_vec())
    }

    async fn add_profile(
        &self,
        profile: &Profile,
        catalog: &[ModelOption],
        now: u64,
    ) -> Result<(), RepositoryError> {
        let mut data = self.data.lock().map_err(storage)?;
        data.profiles.add(profile.clone(), catalog, now)?;
        data.catalog.clear_profile(&profile.id);
        Ok(())
    }

    async fn update_profile(
        &self,
        id: &str,
        replacement: &Profile,
        catalog: &[ModelOption],
        now: u64,
    ) -> Result<(), RepositoryError> {
        let mut data = self.data.lock().map_err(storage)?;
        data.profiles
            .update(id, replacement.clone(), catalog, now)
            .map_err(RepositoryError::from)
    }

    async fn remove_profile(&self, id: &str) -> Result<(), RepositoryError> {
        let mut data = self.data.lock().map_err(storage)?;
        data.profiles.remove(id)?;
        data.catalog.clear_profile(id);
        Ok(())
    }

    async fn select_profile(
        &self,
        id: &str,
        catalog: &[ModelOption],
        now: u64,
    ) -> Result<Profile, RepositoryError> {
        let mut data = self.data.lock().map_err(storage)?;
        data.profiles
            .select(id, catalog, now)
            .map_err(RepositoryError::from)
    }
}

#[async_trait]
impl CatalogRepository for MemoryRepository {
    async fn register_item(&self, item: &CatalogItem) -> Result<(), RepositoryError> {
        let mut data = self.data.lock().map_err(storage)?;
        data.catalog
            .register(item.clone())
            .map_err(RepositoryError::from)
    }

    async fn catalog_items(&self) -> Result<Vec<CatalogItem>, RepositoryError> {
        let data = self.data.lock().map_err(storage)?;
        let mut items = data.catalog.items().to_vec();
        items.sort_unstable_by(|a, b| a.id.cmp(&b.id));
        Ok(items)
    }

    async fn assign_item(
        &self,
        profile_id: &str,
        item_id: &str,
        now: u64,
    ) -> Result<(), RepositoryError> {
        let mut data = self.data.lock().map_err(storage)?;
        // Existencia y vigencia del titular en la misma exclusión que la
        // asignación: nada fantasma ni vencido consigue un permiso.
        ensure_assignable_profile(data.profiles.stored(profile_id), profile_id, now)?;
        data.catalog
            .assign(profile_id, item_id)
            .map_err(RepositoryError::from)
    }

    async fn revoke_item(&self, profile_id: &str, item_id: &str) -> Result<bool, RepositoryError> {
        let mut data = self.data.lock().map_err(storage)?;
        Ok(data.catalog.revoke(profile_id, item_id))
    }

    async fn revoke_item_everywhere(&self, item_id: &str) -> Result<usize, RepositoryError> {
        let mut data = self.data.lock().map_err(storage)?;
        Ok(data.catalog.revoke_everywhere(item_id))
    }

    async fn is_item_allowed(
        &self,
        profile_id: &str,
        item_id: &str,
        now: u64,
    ) -> Result<bool, RepositoryError> {
        let data = self.data.lock().map_err(storage)?;
        ensure_assignable_profile(data.profiles.stored(profile_id), profile_id, now)?;
        Ok(data.catalog.is_allowed(profile_id, item_id))
    }

    async fn effective_items(
        &self,
        profile_id: &str,
        now: u64,
    ) -> Result<Vec<CatalogItem>, RepositoryError> {
        let data = self.data.lock().map_err(storage)?;
        ensure_assignable_profile(data.profiles.stored(profile_id), profile_id, now)?;
        let mut items = data
            .catalog
            .effective_items(profile_id)
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();
        items.sort_unstable_by(|a, b| a.id.cmp(&b.id));
        Ok(items)
    }
}

#[async_trait]
impl ConversationRepository for MemoryRepository {
    async fn create_conversation(&self, title: &str) -> Result<Conversation, RepositoryError> {
        let conversation = Conversation {
            id: uuid::Uuid::new_v4().to_string(),
            title: validate_title(title)?,
            created_at: utc_now(),
            pinned: false,
            approval: crate::ApprovalLevel::default(),
            project_id: None,
        };
        let mut data = self.data.lock().map_err(storage)?;
        data.conversations.push(conversation.clone());
        Ok(conversation)
    }

    async fn list_conversations(&self) -> Result<Vec<Conversation>, RepositoryError> {
        let data = self.data.lock().map_err(storage)?;
        let mut all: Vec<Conversation> = data.conversations.iter().rev().cloned().collect();
        all.sort_by_key(|c| !c.pinned); // estable: fijadas primero, el resto sigue de nuevas a viejas
        Ok(all)
    }

    /// Valida el título y cambia solo ese campo; devuelve el chat o `NotFound`.
    async fn rename_conversation(
        &self,
        conversation_id: &str,
        title: &str,
    ) -> Result<Conversation, RepositoryError> {
        let title = validate_title(title)?;
        let mut data = self.data.lock().map_err(storage)?;
        let found = data
            .conversations
            .iter_mut()
            .find(|c| c.id == conversation_id)
            .ok_or(RepositoryError::NotFound)?;
        found.title = title;
        Ok(found.clone())
    }

    async fn set_conversation_pinned(
        &self,
        conversation_id: &str,
        pinned: bool,
    ) -> Result<Conversation, RepositoryError> {
        let mut data = self.data.lock().map_err(storage)?;
        let found = data
            .conversations
            .iter_mut()
            .find(|c| c.id == conversation_id)
            .ok_or(RepositoryError::NotFound)?;
        found.pinned = pinned;
        Ok(found.clone())
    }

    async fn set_conversation_approval(
        &self,
        conversation_id: &str,
        level: crate::ApprovalLevel,
    ) -> Result<Conversation, RepositoryError> {
        let mut data = self.data.lock().map_err(storage)?;
        let found = data
            .conversations
            .iter_mut()
            .find(|c| c.id == conversation_id)
            .ok_or(RepositoryError::NotFound)?;
        found.approval = level;
        Ok(found.clone())
    }

    async fn set_conversation_project(
        &self,
        conversation_id: &str,
        project_id: Option<String>,
    ) -> Result<Conversation, RepositoryError> {
        let mut data = self.data.lock().map_err(storage)?;
        let found = data
            .conversations
            .iter_mut()
            .find(|c| c.id == conversation_id)
            .ok_or(RepositoryError::NotFound)?;
        found.project_id = project_id;
        Ok(found.clone())
    }

    async fn messages(&self, conversation_id: &str) -> Result<Vec<Message>, RepositoryError> {
        let data = self.data.lock().map_err(storage)?;
        data.require_conversation(conversation_id)?;
        Ok(data
            .messages
            .get(conversation_id)
            .cloned()
            .unwrap_or_default())
    }

    async fn recent_messages(
        &self,
        conversation_id: &str,
        limit: usize,
    ) -> Result<Vec<Message>, RepositoryError> {
        let data = self.data.lock().map_err(storage)?;
        data.require_conversation(conversation_id)?;
        let messages = data
            .messages
            .get(conversation_id)
            .map_or(&[][..], Vec::as_slice);
        Ok(messages[messages.len().saturating_sub(limit)..].to_vec())
    }

    async fn append_message(
        &self,
        conversation_id: &str,
        role: MessageRole,
        content: &str,
    ) -> Result<Message, RepositoryError> {
        let mut data = self.data.lock().map_err(storage)?;
        data.require_conversation(conversation_id)?;
        let messages = data.messages.entry(conversation_id.into()).or_default();
        let ordinal =
            u32::try_from(messages.len() + 1).map_err(|_| storage("too many messages"))?;
        let message = Message {
            id: uuid::Uuid::new_v4().to_string(),
            conversation_id: conversation_id.into(),
            ordinal,
            role,
            content: content.into(),
            created_at: Some(utc_now()),
            status: crate::MessageStatus::Complete,
            reply_to: None,
            error_code: None,
        };
        messages.push(message.clone());
        Ok(message)
    }

    async fn attach_task(
        &self,
        conversation_id: &str,
        task_id: &str,
    ) -> Result<(), RepositoryError> {
        let mut data = self.data.lock().map_err(storage)?;
        data.require_conversation(conversation_id)?;
        if !data.tasks.contains_key(task_id) {
            return Err(RepositoryError::NotFound);
        }
        data.links.insert(task_id.into(), conversation_id.into());
        Ok(())
    }

    async fn conversation_task_ids(
        &self,
        conversation_id: &str,
    ) -> Result<Vec<String>, RepositoryError> {
        let data = self.data.lock().map_err(storage)?;
        data.require_conversation(conversation_id)?;
        let mut tasks: Vec<_> = data
            .links
            .iter()
            .filter(|(_, linked)| linked.as_str() == conversation_id)
            .filter_map(|(task_id, _)| data.tasks.get(task_id))
            .map(|record| (record.task.created_at.clone(), record.task.id.clone()))
            .collect();
        tasks.sort();
        Ok(tasks.into_iter().map(|(_, id)| id).collect())
    }

    async fn delete_conversation(
        &self,
        conversation_id: &str,
        tasks: DeleteTasks,
    ) -> Result<ConversationDeletion, RepositoryError> {
        let mut data = self.data.lock().map_err(storage)?;
        data.require_conversation(conversation_id)?;
        let linked: Vec<String> = data
            .links
            .iter()
            .filter(|(_, linked)| linked.as_str() == conversation_id)
            .map(|(task_id, _)| task_id.clone())
            .collect();
        if tasks == DeleteTasks::Include {
            for task_id in &linked {
                data.check_deletable(task_id)?;
            }
        }
        let mut tasks_removed = Vec::new();
        if tasks == DeleteTasks::Include {
            for task_id in &linked {
                tasks_removed.push(data.remove_task(task_id)?);
            }
        } else {
            for task_id in &linked {
                data.links.remove(task_id);
            }
        }
        data.conversations.retain(|c| c.id != conversation_id);
        let messages_removed = data
            .messages
            .remove(conversation_id)
            .map_or(0, |messages| messages.len());
        Ok(ConversationDeletion {
            messages_removed: u32::try_from(messages_removed).unwrap_or(u32::MAX),
            tasks_removed,
        })
    }
}

#[async_trait]
impl FeedbackRepository for MemoryRepository {
    async fn save_feedback(&self, feedback: &NewFeedback) -> Result<Feedback, RepositoryError> {
        let reason = feedback.clean_reason()?;
        let mut data = self.data.lock().map_err(storage)?;
        let record = data
            .tasks
            .get(&feedback.task_id)
            .ok_or(RepositoryError::NotFound)?;
        if !record
            .task
            .attempts
            .iter()
            .any(|attempt| attempt.id == feedback.attempt_id)
        {
            return Err(RepositoryError::NotFound);
        }
        let now = utc_now();
        let stored = match data
            .feedback
            .iter_mut()
            .find(|stored| stored.attempt_id == feedback.attempt_id)
        {
            Some(stored) => {
                stored.rating = feedback.rating;
                stored.reason.clone_from(&reason);
                stored.updated_at.clone_from(&now);
                stored.clone()
            }
            None => {
                let stored = Feedback {
                    id: uuid::Uuid::new_v4().to_string(),
                    task_id: feedback.task_id.clone(),
                    attempt_id: feedback.attempt_id.clone(),
                    rating: feedback.rating,
                    reason,
                    created_at: now.clone(),
                    updated_at: now,
                };
                data.feedback.push(stored.clone());
                stored
            }
        };
        Ok(stored)
    }

    async fn feedback_for_attempt(
        &self,
        attempt_id: &str,
    ) -> Result<Option<Feedback>, RepositoryError> {
        let data = self.data.lock().map_err(storage)?;
        Ok(data
            .feedback
            .iter()
            .find(|feedback| feedback.attempt_id == attempt_id)
            .cloned())
    }

    async fn feedback_for_task(&self, task_id: &str) -> Result<Vec<Feedback>, RepositoryError> {
        let data = self.data.lock().map_err(storage)?;
        let mut ratings: Vec<Feedback> = data
            .feedback
            .iter()
            .filter(|feedback| feedback.task_id == task_id)
            .cloned()
            .collect();
        ratings.sort_unstable_by(|a, b| (&a.created_at, &a.id).cmp(&(&b.created_at, &b.id)));
        Ok(ratings)
    }
}

#[async_trait]
impl ActivityReader for MemoryRepository {
    async fn get_task(&self, task_id: &str) -> Result<Option<Task>, RepositoryError> {
        let data = self.data.lock().map_err(storage)?;
        Ok(data.tasks.get(task_id).map(|record| record.task.clone()))
    }

    async fn snapshot(&self) -> Result<ActivitySnapshot, RepositoryError> {
        self.activity_page(None)
    }

    async fn task_history_before(
        &self,
        before: TaskHistoryCursor,
    ) -> Result<ActivitySnapshot, RepositoryError> {
        self.activity_page(Some(before))
    }
}

impl MemoryRepository {
    /// Projects one page using the same order, boundary and event cursor as SQLite.
    fn activity_page(
        &self,
        before: Option<TaskHistoryCursor>,
    ) -> Result<ActivitySnapshot, RepositoryError> {
        let data = self.data.lock().map_err(storage)?;
        let mut tasks: Vec<_> = data
            .tasks
            .values()
            .map(|record| &record.task)
            .filter(|task| {
                before.as_ref().is_none_or(|bound| {
                    (&task.created_at, &task.id) < (&bound.created_at, &bound.id)
                })
            })
            .collect();
        tasks.sort_unstable_by(|a, b| (&b.created_at, &b.id).cmp(&(&a.created_at, &a.id)));
        let (recent, older) = tasks.split_at(tasks.len().min(TASK_HISTORY_PAGE_SIZE));
        let history_before = (!older.is_empty())
            .then(|| TaskHistoryCursor::from(recent[TASK_HISTORY_PAGE_SIZE - 1]));
        let mut visible: Vec<_> = recent.to_vec();
        if before.is_none() {
            visible.extend(older.iter().copied().filter(|task| {
                task.attempts
                    .last()
                    .is_some_and(|attempt| !attempt.state.is_terminal())
            }));
        }
        Ok(ActivitySnapshot {
            schema_version: SCHEMA_VERSION,
            cursor: data.cursor,
            tasks: visible.into_iter().cloned().collect(),
            history_before,
        })
    }
}
