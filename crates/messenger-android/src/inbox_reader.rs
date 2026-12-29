//! Read-only JNI bridge for the account-scoped local inbox.
//!
//! This API is separate from the numeric sample-chat database and opens only
//! existing inbox files. Callers receive bounded pages; cursor values are opaque.

#[cfg(any(target_os = "android", feature = "host-jni"))]
mod android {
    use crate::inbox_jni::{INVALID_REQUEST, READER, identifier, read_path, read_text};
    use jni::{
        JNIEnv,
        objects::{JClass, JObject, JString, JValue},
        sys::{jint, jlong, jobject},
    };
    use messenger_core::sqlite::inbox::{
        ComposePreview, InboxMessage, InboxStore, LocalActivity, MAX_USERNAME_BYTES, MessageDetail, PageRequest, Poll,
        ThreadList, ThreadSummary,
    };
    use std::{
        collections::HashMap,
        panic::{AssertUnwindSafe, catch_unwind},
        path::Path,
        ptr,
    };

    const PAGE_LIMIT_MAX: i32 = 100;
    const QUERY_BYTES_MAX: usize = 512;
    const CURSOR_BYTES_MAX: usize = 4_096;
    const READ_FAILED: jint = 2;

    fn read_cursor(env: &mut JNIEnv<'_>, value: &JString<'_>) -> Result<Option<String>, jint> {
        if value.is_null() {
            return Ok(None);
        }
        let token = read_text(env, value, CURSOR_BYTES_MAX as i32)?;
        if token.len() > CURSOR_BYTES_MAX {
            return Err(INVALID_REQUEST);
        }
        Ok(Some(token))
    }

    enum Read<'local> {
        Threads {
            cursor: JString<'local>,
        },
        History {
            thread_id: JString<'local>,
            cursor: JString<'local>,
        },
        NewerHistory {
            thread_id: JString<'local>,
            cursor: JString<'local>,
        },
        Search {
            thread_id: Option<JString<'local>>,
            query: JString<'local>,
            cursor: JString<'local>,
        },
        FromMessage {
            thread_id: JString<'local>,
            message_id: JString<'local>,
        },
    }

    fn error_page(env: &mut JNIEnv<'_>, error: jint) -> jobject {
        build_page(env, &[], &HashMap::new(), &HashMap::new(), &HashMap::new(), None, None, None, None, error)
            .unwrap_or(ptr::null_mut())
    }

    fn build_page(
        env: &mut JNIEnv<'_>,
        messages: &[InboxMessage],
        sender_names: &HashMap<String, String>,
        details: &HashMap<String, MessageDetail>,
        polls: &HashMap<String, Poll>,
        previews: Option<&[ComposePreview]>,
        choices: Option<&[LocalActivity]>,
        next_cursor: Option<&str>,
        newer_cursor: Option<&str>,
        error: jint,
    ) -> jni::errors::Result<jobject> {
        let message_class = env.find_class("org/messengpui/nativeapp/NativeInbox$Message")?;
        let message_array =
            env.new_object_array(messages.len() as i32, &message_class, JObject::null())?;
        for (index, message) in messages.iter().enumerate() {
            let id: JObject = env.new_string(&message.id)?.into();
            let thread_id: JObject = env.new_string(&message.thread_id)?.into();
            let sender_id: JObject = env.new_string(&message.sender_id)?.into();
            let body: JObject = env.new_string(&message.body)?.into();
            let sender_name: JObject = match sender_names.get(&message.id) {
                Some(name) => env.new_string(name)?.into(),
                None => JObject::null(),
            };
            // An untouched text message has no detail: plain text, nothing to add.
            let detail = details.get(&message.id);
            let reactions: JObject = match detail.map(MessageDetail::reaction_summary) {
                Some(summary) if !summary.is_empty() => env.new_string(summary)?.into(),
                _ => JObject::null(),
            };
            let mine: JObject = match detail.and_then(|d|d.my_reaction.as_ref()) {
                Some(emoji) => env.new_string(emoji)?.into(),
                None => JObject::null(),
            };
            let mine = env.auto_local(mine);
            let preview = match previews.and_then(|all| all.get(index)) {
                Some(local) if local.revision > 0 => {
                    let excerpt = env.auto_local(env.new_string(&local.excerpt)?);
                    env.new_object(
                        "org/messengpui/nativeapp/NativeInbox$Preview",
                        "(JZILjava/lang/String;)V",
                        &[
                            JValue::Long(local.revision as jlong),
                            JValue::Bool(local.is_draft.into()),
                            JValue::Int(local.pending_count as jint),
                            JValue::Object(&excerpt),
                        ],
                    )?
                }
                _ => JObject::null(),
            };
            let preview = env.auto_local(preview);
            // No per-row Java allocation for an untouched message. An unavailable
            // companion leaves the received page usable and a write still rechecks it.
            let state = match choices.and_then(|all| all.get(index)) {
                Some(value) if *value != LocalActivity::default() => {
                    crate::inbox_activity::activity(env, *value)?
                }
                _ => JObject::null(),
            };
            let state = env.auto_local(state);
            let seen_by: JObject = match detail.and_then(|d| d.seen_by.as_deref()) {
                Some(line) => env.new_string(line)?.into(),
                None => JObject::null(),
            };
            let seen_by = env.auto_local(seen_by);
            let quote = crate::inbox_compose::reply(env, detail.and_then(|d| d.reply.as_ref()))?;
            let quote = env.auto_local(quote);
            let item = env.new_object(
                &message_class,
                "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;JLorg/messengpui/nativeapp/NativeInbox$Preview;Lorg/messengpui/nativeapp/NativeInbox$Activity;Ljava/lang/String;ZILjava/lang/String;ZIZZLjava/lang/String;Lorg/messengpui/nativeapp/NativeInboxCompose$Reply;ZLjava/lang/String;Ljava/lang/String;)V",
                &[
                    JValue::Object(&id),
                    JValue::Object(&thread_id),
                    JValue::Object(&sender_id),
                    JValue::Object(&body),
                    JValue::Long(message.timestamp_ms as jlong),
                    JValue::Object(&preview),
                    JValue::Object(&state),
                    JValue::Object(&JObject::null()),
                    JValue::Bool(false.into()),
                    JValue::Int(-1),
                    JValue::Object(&sender_name),
                    JValue::Bool(false.into()),
                    // Matches `NativeInbox.KIND_EVENT`, which no stored message has.
                    JValue::Int(detail.map_or(0, |d| if d.event { 8 } else { d.kind.code() as jint })),
                    JValue::Bool(detail.is_some_and(|d| d.edited).into()),
                    JValue::Bool(detail.is_some_and(|d| d.unsent).into()),
                    JValue::Object(&reactions),
                    JValue::Object(&quote),
                    JValue::Bool(detail.is_some_and(|d| d.seen).into()),
                    JValue::Object(&mine),
                    JValue::Object(&seen_by),
                ],
            )?;
            // Only a message with mentions gets the extra fields: offset and length pairs, and whom each names.
            if let Some(mentions) = detail.map(|d| &d.mentions).filter(|mentions| !mentions.is_empty()) {
                let pairs: Vec<jint> = mentions.iter().flat_map(|&(offset, length)| [offset as jint, length as jint]).collect();
                let array = env.auto_local(env.new_int_array(pairs.len() as i32)?);
                env.set_int_array_region(&array, 0, &pairs)?;
                env.set_field(&item, "mentions", "[I", JValue::Object(&array))?;
                let people = detail.map(|d| d.mentioned.as_slice()).unwrap_or_default();
                set_strings(env, &item, "mentioned", people.iter().map(String::as_str))?;
            }
            if let Some(poll) = polls.get(&message.id) {
                attach_poll(env, &item, poll)?;
            }
            // A shared place: latitude and longitude in ten-millionths, name, address, live.
            if let Some(place) = detail.and_then(|d| d.place.as_ref()) {
                let values = [place.latitude_e7.to_string(), place.longitude_e7.to_string(), place.name.clone(),
                    place.address.clone(), if place.live { "1" } else { "0" }.to_owned()];
                set_strings(env, &item, "place", values.iter().map(String::as_str))?;
            }
            // A contact card: the name, then "p" (number) or "e" (mail address) and the value, in turn.
            if let Some(contact) = detail.and_then(|d| d.contact.as_ref()) {
                let values = std::iter::once(contact.name.as_str()).chain(contact.details.iter()
                    .flat_map(|(email, value)| [if *email { "e" } else { "p" }, value.as_str()]));
                set_strings(env, &item, "contact", values)?;
            }
            // Its counted votes, in the form of a plain chat's poll.
            if let Some(votes) = detail.and_then(|d| d.poll_votes.as_ref()) {
                attach_poll(env, &item, votes)?;
            }
            // A received poll's words: the question, then each option.
            if let Some(poll) = detail.and_then(|d| d.poll_text.as_ref()) {
                let values = std::iter::once(&poll.question).chain(&poll.options);
                set_strings(env, &item, "pollText", values.map(String::as_str))?;
            }
            if let Some(detail) = detail.filter(|d| d.earlier > 0) {
                env.set_field(&item, "earlier", "I", JValue::Int(detail.earlier as jint))?;
            }
            if detail.is_some_and(|d| d.forwarded) {
                env.set_field(&item, "forwarded", "Z", JValue::Bool(true.into()))?;
            }
            if let Some((id, index)) = detail.and_then(|d| d.set.as_ref()) {
                let id = env.auto_local(env.new_string(id)?);
                env.set_field(&item, "set", "Ljava/lang/String;", JValue::Object(&id))?;
                env.set_field(&item, "setIndex", "I", JValue::Int(*index as jint))?;
            }
            if let Some(line) = detail.and_then(|d| d.reply_line.as_deref()) {
                let line = env.auto_local(env.new_string(line)?);
                env.set_field(&item, "replyLine", "Ljava/lang/String;", JValue::Object(&line))?;
            }
            if detail.is_some_and(|d| d.pinned) {
                env.set_field(&item, "pinned", "Z", JValue::Bool(true.into()))?;
            }
            // A quick reaction its sender held to send larger: 1 to 3.
            if let Some(size) = detail.and_then(|d| d.hot_emoji_size) {
                env.set_field(&item, "hotEmoji", "I", JValue::Int(jint::from(size)))?;
            }
            if let Some(detail) = detail {
                set_reached(env, &item, detail)?;
            }
            // Likewise only a message with a card. The picture's address stays in native code.
            if let Some(card) = detail.and_then(|d| d.card.as_ref()) {
                let title = env.auto_local(env.new_string(&card.title)?);
                let subtitle = env.auto_local(env.new_string(&card.subtitle)?);
                let url = env.auto_local(env.new_string(&card.url)?);
                let host = env.auto_local(env.new_string(&card.host)?);
                let value = env.new_object(
                    "org/messengpui/nativeapp/LinkCard",
                    "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;ZIZ)V",
                    &[
                        JValue::Object(&title),
                        JValue::Object(&subtitle),
                        JValue::Object(&url),
                        JValue::Object(&host),
                        JValue::Bool(card.shared.into()),
                        JValue::Int(card.count as jint),
                        JValue::Bool((card.sealed || !card.picture.is_empty()).into()),
                    ],
                )?;
                let value = env.auto_local(value);
                env.set_field(&item, "card", "Lorg/messengpui/nativeapp/LinkCard;", JValue::Object(&value))?;
            }
            env.set_object_array_element(&message_array, index as i32, &item)?;
            env.delete_local_ref(item)?;
            env.delete_local_ref(id)?;
            env.delete_local_ref(thread_id)?;
            env.delete_local_ref(sender_id)?;
            env.delete_local_ref(sender_name)?;
            env.delete_local_ref(reactions)?;
            env.delete_local_ref(body)?;
        }

        let array_object: JObject = message_array.into();
        let cursor_object = match next_cursor {
            Some(cursor) => env.new_string(cursor)?.into(),
            None => JObject::null(),
        };
        let newer_object = match newer_cursor {
            Some(cursor) => env.new_string(cursor)?.into(),
            None => JObject::null(),
        };
        let page_class = env.find_class("org/messengpui/nativeapp/NativeInbox$Page")?;
        let page = env.new_object(
            page_class,
            "([Lorg/messengpui/nativeapp/NativeInbox$Message;Ljava/lang/String;Ljava/lang/String;I)V",
            &[
                JValue::Object(&array_object),
                JValue::Object(&cursor_object),
                JValue::Object(&newer_object),
                JValue::Int(error),
            ],
        )?;
        Ok(page.into_raw())
    }

    /// Whether our message was delivered, and the pictures of those who read up to it: ID and name pairs.
    fn set_reached(env: &mut JNIEnv<'_>, item: &JObject<'_>, detail: &MessageDetail) -> jni::errors::Result<()> {
        if detail.delivered {
            env.set_field(item, "delivered", "Z", JValue::Bool(true.into()))?;
        }
        if !detail.readers.is_empty() {
            let values = detail.readers.iter()
                .flat_map(|reader| [reader.contact_id.as_str(), reader.name.as_deref().unwrap_or("")]);
            set_strings(env, item, "readers", values)?;
            env.set_field(item, "moreReaders", "I", JValue::Int(detail.more_readers as jint))?;
        }
        Ok(())
    }

    /// Set a `String[]` field of the row.
    fn set_strings<'a>(env: &mut JNIEnv<'_>, item: &JObject<'_>, field: &str,
        values: impl Iterator<Item = &'a str>) -> jni::errors::Result<()> {
        let values: Vec<&str> = values.collect();
        let array = env.new_object_array(values.len() as i32, "java/lang/String", JObject::null())?;
        let array = env.auto_local(array);
        for (at, value) in values.iter().enumerate() {
            let text = env.new_string(value)?;
            let text = env.auto_local(text);
            env.set_object_array_element(&array, at as i32, &text)?;
        }
        env.set_field(item, field, "[Ljava/lang/String;", JValue::Object(&array))
    }

    /// Set the row's `poll`: poll ID, question, then for each option its ID, text, whether the
    /// account chose it, its vote count, how many names follow, the names and as many IDs. Matches
    /// `Polls.parse`.
    fn attach_poll(env: &mut JNIEnv<'_>, item: &JObject<'_>, poll: &Poll) -> jni::errors::Result<()> {
        let mut values = vec![poll.id.to_string(), poll.question.clone()];
        for option in &poll.options {
            values.extend([
                option.id.to_string(),
                option.text.clone(),
                if option.mine { "1" } else { "0" }.to_owned(),
                option.votes.to_string(),
                option.voters.len().to_string(),
            ]);
            values.extend(option.voters.iter().chain(&option.voter_ids).cloned());
        }
        let array = env.new_object_array(values.len() as i32, "java/lang/String", JObject::null())?;
        for (index, value) in values.iter().enumerate() {
            let text = env.auto_local(env.new_string(value)?);
            env.set_object_array_element(&array, index as i32, &text)?;
        }
        let array = env.auto_local(array);
        env.set_field(item, "poll", "[Ljava/lang/String;", JValue::Object(&array))?;
        Ok(())
    }

    /// Keep the thread ID as row identity across edits and new messages. The body
    /// carries only a bounded excerpt from the same account's local inbox.
    fn build_thread_page(
        env: &mut JNIEnv<'_>,
        threads: &[ThreadSummary],
        next_cursor: Option<&str>,
        error: jint,
    ) -> jni::errors::Result<jobject> {
        let message_class = env.find_class("org/messengpui/nativeapp/NativeInbox$Message")?;
        let array = env.new_object_array(threads.len() as i32, &message_class, JObject::null())?;
        for (index, summary) in threads.iter().enumerate() {
            let thread = &summary.thread;
            let latest = summary.latest.as_ref();
            let id: JObject = env.new_string(&thread.thread_id)?.into();
            let body: JObject = env.new_string(latest.map_or("", |p| p.excerpt.as_str()))?.into();
            let sender: JObject = env.new_string(latest.map_or("", |p| p.sender_id.as_str()))?.into();
            let sender_name: JObject = match latest.and_then(|p| p.sender_name.as_deref()) {
                Some(name) => env.new_string(name)?.into(),
                None => JObject::null(),
            };
            let name: JObject = match &thread.name {
                Some(name) => env.new_string(name)?.into(),
                None => JObject::null(),
            };
            let unread = thread.unread_count.map_or(-1, |n| n.min(i32::MAX as u32) as jint);
            let item = env.new_object(
                &message_class,
                "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;JLorg/messengpui/nativeapp/NativeInbox$Preview;Lorg/messengpui/nativeapp/NativeInbox$Activity;Ljava/lang/String;ZILjava/lang/String;ZIZZLjava/lang/String;)V",
                &[
                    JValue::Object(&id),
                    JValue::Object(&id),
                    JValue::Object(&sender),
                    JValue::Object(&body),
                    JValue::Long(thread.last_activity_ms as jlong),
                    JValue::Object(&JObject::null()),
                    JValue::Object(&JObject::null()),
                    JValue::Object(&name),
                    JValue::Bool(thread.encrypted.into()),
                    JValue::Int(unread),
                    JValue::Object(&sender_name),
                    JValue::Bool(thread.has_messages.into()),
                    JValue::Int(latest.map_or(0, |p| p.kind.code() as jint)),
                    JValue::Bool(latest.is_some_and(|p| p.edited).into()),
                    JValue::Bool(latest.is_some_and(|p| p.unsent).into()),
                    JValue::Object(&JObject::null()),
                ],
            )?;
            if summary.marked {
                env.set_field(&item, "marked", "Z", JValue::Bool(true.into()))?;
            }
            if let Some(first) = &summary.first_unread {
                let first = env.auto_local(env.new_string(first)?);
                env.set_field(&item, "firstUnread", "Ljava/lang/String;", JValue::Object(&first))?;
            }
            if summary.pinned {
                env.set_field(&item, "chatPinned", "Z", JValue::Bool(true.into()))?;
            }
            if summary.muted {
                env.set_field(&item, "chatMuted", "Z", JValue::Bool(true.into()))?;
            }
            if latest.is_some_and(|p| p.card) {
                env.set_field(&item, "cardOnly", "Z", JValue::Bool(true.into()))?;
            }
            // The emoji, who chose it, and the kind of the message.
            if let Some(reaction) = latest.and_then(|p| p.reaction.as_ref()) {
                let kind = reaction.kind.code().to_string();
                let values = [reaction.emoji.as_str(), reaction.sender_name.as_deref().unwrap_or(""), kind.as_str()];
                set_strings(env, &item, "reacted", values.into_iter())?;
            }
            if let Some(reached) = latest.and_then(|p| p.reached.as_deref()) {
                set_reached(env, &item, reached)?;
            }
            if latest.is_some_and(|p| p.shown) {
                env.set_field(&item, "shownHere", "Z", JValue::Bool(true.into()))?;
            }
            env.set_object_array_element(&array, index as i32, &item)?;
            env.delete_local_ref(item)?;
            env.delete_local_ref(id)?;
            env.delete_local_ref(body)?;
            env.delete_local_ref(sender)?;
            env.delete_local_ref(sender_name)?;
            env.delete_local_ref(name)?;
        }
        let array_object: JObject = array.into();
        let cursor_object = match next_cursor {
            Some(cursor) => env.new_string(cursor)?.into(),
            None => JObject::null(),
        };
        let page_class = env.find_class("org/messengpui/nativeapp/NativeInbox$Page")?;
        let page = env.new_object(
            page_class,
            "([Lorg/messengpui/nativeapp/NativeInbox$Message;Ljava/lang/String;I)V",
            &[
                JValue::Object(&array_object),
                JValue::Object(&cursor_object),
                JValue::Int(error),
            ],
        )?;
        Ok(page.into_raw())
    }

    enum Chats<'local> {
        All,
        Search(JString<'local>),
        /// A folder list by the code `NativeInboxController.ThreadList` sends.
        Folder(jint),
    }

    fn folder_list(code: jint) -> Option<ThreadList> {
        match code {
            1 => Some(ThreadList::Requests),
            2 => Some(ThreadList::Spam),
            3 => Some(ThreadList::Archived),
            4 => Some(ThreadList::Unread),
            _ => None,
        }
    }

    fn read_thread_metas(
        mut env: JNIEnv<'_>,
        path: JString<'_>,
        account: JString<'_>,
        chats: Chats<'_>,
        cursor: JString<'_>,
        limit: jint,
    ) -> jobject {
        let result = catch_unwind(AssertUnwindSafe(|| {
            if !(1..=PAGE_LIMIT_MAX).contains(&limit) {
                return Err(INVALID_REQUEST);
            }
            let path = read_path(&mut env, &path)?;
            let account = identifier(&mut env, &account)?;
            let (list, filter) = match chats {
                Chats::All => (ThreadList::Chats, None),
                Chats::Search(query) => {
                    let value = read_text(&mut env, &query, QUERY_BYTES_MAX as i32)?;
                    if value.len() > QUERY_BYTES_MAX || value.trim().is_empty() {
                        return Err(INVALID_REQUEST);
                    }
                    (ThreadList::Chats, Some(value))
                }
                Chats::Folder(code) => (folder_list(code).ok_or(INVALID_REQUEST)?, None),
            };
            let cursor = read_cursor(&mut env, &cursor)?;
            READER
                .with_borrow_mut(|reader| match filter.as_deref() {
                    None => reader.thread_summaries_in_list(Path::new(&path), &account, list, cursor.as_deref(), limit as usize),
                    Some(query) => reader.search_chats(Path::new(&path), &account, query, cursor.as_deref(), limit as usize),
                })
                .map_err(|_| READ_FAILED)
        }));
        let built = match result {
            Ok(Ok(page)) => {
                build_thread_page(&mut env, &page.rows, page.next_cursor.as_deref(), 0)
            }
            Ok(Err(error)) => build_thread_page(&mut env, &[], None, error),
            Err(_) => build_thread_page(&mut env, &[], None, READ_FAILED),
        };
        built.unwrap_or(ptr::null_mut())
    }

    fn read_page(
        mut env: JNIEnv<'_>,
        path: JString<'_>,
        account: JString<'_>,
        read: Read<'_>,
        limit: jint,
    ) -> jobject {
        let result = catch_unwind(AssertUnwindSafe(|| {
            if !(1..=PAGE_LIMIT_MAX).contains(&limit) {
                return Err(INVALID_REQUEST);
            }
            let limit = limit as usize;
            let path = read_path(&mut env, &path)?;
            let account = identifier(&mut env, &account)?;
            // Validate each request before opening the read-only connection. Keep
            // detailed SQLite errors, paths and private identifiers out of the UI.
            let path = Path::new(&path);
            let fetch = |request: PageRequest<'_>, cursor: Option<&str>| {
                READER
                    .with_borrow_mut(|reader| {
                        reader.conversation_page(path, &account, request, cursor, limit)
                    })
                    .map_err(|_| READ_FAILED)
            };
            let page = match read {
                Read::Threads { cursor } => fetch(
                    PageRequest::Threads,
                    read_cursor(&mut env, &cursor)?.as_deref(),
                ),
                Read::History { thread_id, cursor } => {
                    let thread = identifier(&mut env, &thread_id)?;
                    let cursor = read_cursor(&mut env, &cursor)?;
                    fetch(PageRequest::History(&thread), cursor.as_deref())
                }
                Read::NewerHistory { thread_id, cursor } => {
                    let thread = identifier(&mut env, &thread_id)?;
                    let cursor = read_cursor(&mut env, &cursor)?
                        .filter(|s| !s.is_empty())
                        .ok_or(INVALID_REQUEST)?;
                    fetch(PageRequest::Newer(&thread), Some(&cursor))
                }
                Read::Search {
                    thread_id,
                    query,
                    cursor,
                } => {
                    let query = read_text(&mut env, &query, QUERY_BYTES_MAX as i32)?;
                    if query.len() > QUERY_BYTES_MAX || query.trim().is_empty() {
                        return Err(INVALID_REQUEST);
                    }
                    let cursor = read_cursor(&mut env, &cursor)?;
                    match thread_id {
                        Some(id) => {
                            let thread = identifier(&mut env, &id)?;
                            fetch(
                                PageRequest::ThreadSearch {
                                    thread: &thread,
                                    query: &query,
                                },
                                cursor.as_deref(),
                            )
                        }
                        None => fetch(PageRequest::Search(&query), cursor.as_deref()),
                    }
                }
                Read::FromMessage {
                    thread_id,
                    message_id,
                } => {
                    let thread = identifier(&mut env, &thread_id)?;
                    let id = identifier(&mut env, &message_id)?;
                    fetch(
                        PageRequest::FromMessage {
                            thread: &thread,
                            id: &id,
                        },
                        None,
                    )
                }
            }?;
            Ok((page.page, page.names, page.details, page.polls))
        }));

        match result {
            Ok(Ok((page, sender_names, details, polls))) => build_page(
                &mut env,
                &page.received.messages,
                &sender_names,
                &details,
                &polls,
                page.previews
                    .as_ref()
                    .and_then(|r| r.as_ref().ok())
                    .map(Vec::as_slice),
                page.activity.as_deref().ok(),
                page.received.next_cursor.as_deref(),
                page.received.newer_cursor.as_deref(),
                0,
            )
            .unwrap_or(ptr::null_mut()),
            Ok(Err(error)) => error_page(&mut env, error),
            Err(_) => error_page(&mut env, READ_FAILED),
        }
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeInbox_stickerRefsNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, path: JString<'_>, account: JString<'_>,
        catalog_only: jni::sys::jboolean, favorites:jni::objects::JObjectArray<'_>,
    ) -> jni::sys::jobjectArray {
        catch_unwind(AssertUnwindSafe(|| {
            let path = read_path(&mut env, &path).ok()?;
            let account = identifier(&mut env, &account).ok()?;
            if favorites.is_null() {return None;}
            let size=env.get_array_length(&favorites).ok()?;
            if size>48 || size%2!=0 {return None;}
            let mut saved=Vec::new();
            for i in (0..size).step_by(2) {
                let mut item=|i| {
                    let value=JString::from(env.get_object_array_element(&favorites,i).ok()?);
                    let key=identifier(&mut env,&value).ok()?;
                    env.delete_local_ref(value).ok()?;
                    Some(key)
                };
                saved.push((item(i)?,item(i+1)?));
            }
            let rows = READER.with_borrow_mut(|reader| {
                reader.sticker_refs(Path::new(&path), &account, catalog_only!=0,&saved)
            }).ok()?;
            let class=env.find_class("org/messengpui/nativeapp/StickerRecents$Entry").ok()?;
            let result=env.new_object_array(rows.len() as i32,&class,JObject::null()).ok()?;
            for (i,row) in rows.iter().enumerate(){
                let thread=env.auto_local(env.new_string(&row.thread).ok()?);
                let id=env.auto_local(env.new_string(&row.id).ok()?);
                let item=env.new_object(&class,"(Ljava/lang/String;Ljava/lang/String;JZ)V",
                    &[JValue::Object(&thread),JValue::Object(&id),JValue::Long(row.time as i64),JValue::Bool(row.encrypted.into())]).ok()?;
                env.set_object_array_element(&result,i as i32,&item).ok()?;
                env.delete_local_ref(item).ok()?;
            }
            Some(result.into_raw())
        })).ok().flatten().unwrap_or(ptr::null_mut())
    }

    /// Three strings for each person: ID, name and one-to-one chat (empty when only known from a
    /// group). Null when the inbox cannot be read. Reads only what is saved on this device.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativePeople_suggestedNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, path: JString<'_>, account: JString<'_>,
        group_members: jni::sys::jboolean, limit: jint,
    ) -> jni::sys::jobjectArray {
        catch_unwind(AssertUnwindSafe(|| {
            let path = read_path(&mut env, &path).ok()?;
            let account = identifier(&mut env, &account).ok()?;
            let people = READER.with_borrow_mut(|reader| {
                reader.suggested_people(Path::new(&path), &account, group_members != 0, usize::try_from(limit).ok()?).ok()
            })?;
            let array = env.new_object_array(people.len() as i32 * 3, "java/lang/String", JObject::null()).ok()?;
            for (row, person) in people.iter().enumerate() {
                let chat = person.thread.as_deref().unwrap_or("");
                for (part, value) in [person.user_id.as_str(), person.name.as_str(), chat]
                    .into_iter()
                    .enumerate()
                {
                    let text = env.auto_local(env.new_string(value).ok()?);
                    env.set_object_array_element(&array, (row * 3 + part) as i32, &text).ok()?;
                }
            }
            Some(array.into_raw())
        })).ok().flatten().unwrap_or(ptr::null_mut())
    }

    /// One person as saved here: name, "1" when blocked, then the ID and title of each shared group.
    /// Null when the inbox cannot be read. Reads only what is saved on this device.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativePeople_personNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, path: JString<'_>, account: JString<'_>, id: JString<'_>,
    ) -> jni::sys::jobjectArray {
        catch_unwind(AssertUnwindSafe(|| {
            let path = read_path(&mut env, &path).ok()?;
            let account = identifier(&mut env, &account).ok()?;
            let id = identifier(&mut env, &id).ok()?;
            let person = READER.with_borrow_mut(|reader| reader.person(Path::new(&path), &account, &id).ok())?;
            let values: Vec<&str> = [person.name.as_str(), if person.blocked { "1" } else { "0" }].into_iter()
                .chain(person.groups.iter().flat_map(|(thread, title)| [thread.as_str(), title.as_str()]))
                .collect();
            let array = env.new_object_array(values.len() as i32, "java/lang/String", JObject::null()).ok()?;
            for (at, value) in values.into_iter().enumerate() {
                let text = env.auto_local(env.new_string(value).ok()?);
                env.set_object_array_element(&array, at as i32, &text).ok()?;
            }
            Some(array.into_raw())
        })).ok().flatten().unwrap_or(ptr::null_mut())
    }

    /// The account holder's own saved name, or null. Reads only what is saved on this device.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativePeople_ownNameNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, path: JString<'_>, account: JString<'_>,
    ) -> jni::sys::jstring {
        catch_unwind(AssertUnwindSafe(|| {
            let path = read_path(&mut env, &path).ok()?;
            let account = identifier(&mut env, &account).ok()?;
            let name = READER.with_borrow_mut(|reader| {
                reader.account_name(Path::new(&path), &account).ok()
            })??;
            Some(env.new_string(name).ok()?.into_raw())
        })).ok().flatten().unwrap_or(ptr::null_mut())
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeInbox_chatHeadingNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, path: JString<'_>, account: JString<'_>, thread: JString<'_>,
    ) -> jni::sys::jstring {
        catch_unwind(AssertUnwindSafe(|| {
            let path = read_path(&mut env, &path).ok()?;
            let account = identifier(&mut env, &account).ok()?;
            let thread = identifier(&mut env, &thread).ok()?;
            let title = READER.with_borrow_mut(|reader| {
                reader.chat_heading(Path::new(&path), &account, &thread)
            }).ok()?.unwrap_or(thread);
            Some(env.new_string(title).ok()?.into_raw())
        })).ok().flatten().unwrap_or(ptr::null_mut())
    }

    /// The chat that the messages of one opened before it had a row are in now, or null.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeInbox_chatHomeNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, path: JString<'_>, account: JString<'_>, thread: JString<'_>,
    ) -> jni::sys::jstring {
        catch_unwind(AssertUnwindSafe(|| {
            let path = read_path(&mut env, &path).ok()?;
            let account = identifier(&mut env, &account).ok()?;
            let thread = identifier(&mut env, &thread).ok()?;
            let home = READER.with_borrow_mut(|reader| reader.chat_home(Path::new(&path), &account, &thread)).ok()??;
            Some(env.new_string(home).ok()?.into_raw())
        })).ok().flatten().unwrap_or(ptr::null_mut())
    }

    /// The chat's pinned messages, latest pinned first. A pin whose message is not saved here has
    /// no sender. Null when the inbox cannot be read. Reads only what is saved on this device.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeInbox_pinsNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, path: JString<'_>, account: JString<'_>, thread: JString<'_>,
    ) -> jni::sys::jobjectArray {
        catch_unwind(AssertUnwindSafe(|| {
            let path = read_path(&mut env, &path).ok()?;
            let account = identifier(&mut env, &account).ok()?;
            let thread = identifier(&mut env, &thread).ok()?;
            let pins = READER.with_borrow_mut(|reader| {
                reader.pins(Path::new(&path), &account, &thread)
            }).ok()?;
            let class = env.find_class("org/messengpui/nativeapp/NativeInbox$Message").ok()?;
            let result = env.new_object_array(pins.len() as i32, &class, JObject::null()).ok()?;
            let chat = env.auto_local(env.new_string(&thread).ok()?);
            for (i, pin) in pins.iter().enumerate() {
                let message = pin.message.as_ref();
                let id = env.auto_local(env.new_string(&pin.message_id).ok()?);
                let sender = env.auto_local(env.new_string(message.map_or("", |m| m.sender_id.as_str())).ok()?);
                let body = env.auto_local(env.new_string(message.map_or("", |m| m.body.as_str())).ok()?);
                let name: JObject = match message.and_then(|m| m.sender_name.as_deref()) {
                    Some(text) => env.new_string(text).ok()?.into(),
                    None => JObject::null(),
                };
                let name = env.auto_local(name);
                let item = env.new_object(&class,
                    "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;JLorg/messengpui/nativeapp/NativeInbox$Preview;Lorg/messengpui/nativeapp/NativeInbox$Activity;Ljava/lang/String;ZILjava/lang/String;ZIZZLjava/lang/String;)V",
                    &[
                        JValue::Object(&id), JValue::Object(&chat), JValue::Object(&sender), JValue::Object(&body),
                        JValue::Long(message.map_or(0, |m| m.timestamp_ms) as jlong),
                        JValue::Object(&JObject::null()), JValue::Object(&JObject::null()),
                        JValue::Object(&JObject::null()), JValue::Bool(false.into()), JValue::Int(-1),
                        JValue::Object(&name), JValue::Bool(true.into()),
                        JValue::Int(message.map_or(0, |m| m.kind.code() as jint)),
                        JValue::Bool(false.into()), JValue::Bool(false.into()),
                        JValue::Object(&JObject::null()),
                    ]).ok()?;
                env.set_object_array_element(&result, i as i32, &item).ok()?;
                env.delete_local_ref(item).ok()?;
            }
            Some(result.into_raw())
        })).ok().flatten().unwrap_or(ptr::null_mut())
    }

    /// The number of people who reacted, then each emoji and its count, most chosen first. Null when
    /// the inbox cannot be read.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeInbox_reactionCountsNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, path: JString<'_>, account: JString<'_>,
        thread: JString<'_>, id: JString<'_>,
    ) -> jni::sys::jobjectArray {
        catch_unwind(AssertUnwindSafe(|| {
            let path = read_path(&mut env, &path).ok()?;
            let account = identifier(&mut env, &account).ok()?;
            let thread = identifier(&mut env, &thread).ok()?;
            let id = identifier(&mut env, &id).ok()?;
            let counts = READER.with_borrow_mut(|reader| {
                reader.reaction_counts(Path::new(&path), &account, &thread, &id)
            }).ok()?;
            let values: Vec<String> = std::iter::once(counts.total.to_string())
                .chain(counts.emoji.into_iter().flat_map(|(emoji, n)| [emoji, n.to_string()]))
                .collect();
            let result = env.new_object_array(values.len() as i32, "java/lang/String", JObject::null()).ok()?;
            for (i, value) in values.iter().enumerate() {
                let text = env.auto_local(env.new_string(value).ok()?);
                env.set_object_array_element(&result, i as i32, &text).ok()?;
            }
            Some(result.into_raw())
        })).ok().flatten().unwrap_or(ptr::null_mut())
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeInbox_reactionPeopleNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, path: JString<'_>, account: JString<'_>,
        thread: JString<'_>, id: JString<'_>, after: JString<'_>, emoji: JString<'_>,
    ) -> jni::sys::jobjectArray {
        catch_unwind(AssertUnwindSafe(|| {
            let path = read_path(&mut env, &path).ok()?;
            let account = identifier(&mut env, &account).ok()?;
            let thread = identifier(&mut env, &thread).ok()?;
            let id = identifier(&mut env, &id).ok()?;
            let after = if after.is_null() { None } else { Some(identifier(&mut env, &after).ok()?) };
            let emoji = if emoji.is_null() { None } else { Some(read_text(&mut env, &emoji, 64).ok()?) };
            let people = READER.with_borrow_mut(|reader| {
                reader.reaction_people(Path::new(&path), &account, &thread, &id, after.as_deref(), emoji.as_deref())
            }).ok()?;
            let class = env.find_class("org/messengpui/nativeapp/NativeInbox$Reaction").ok()?;
            let result = env.new_object_array(people.len() as i32, &class, JObject::null()).ok()?;
            for (i, person) in people.iter().enumerate() {
                let sender = env.auto_local(env.new_string(&person.id).ok()?);
                let name: JObject = match &person.name {
                    Some(text) => env.new_string(text).ok()?.into(),
                    None => JObject::null(),
                };
                let name = env.auto_local(name);
                let emoji = env.auto_local(env.new_string(&person.emoji).ok()?);
                let item = env.new_object(&class,"(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)V",
                    &[JValue::Object(&sender), JValue::Object(&name), JValue::Object(&emoji)]).ok()?;
                env.set_object_array_element(&result, i as i32, &item).ok()?;
                env.delete_local_ref(item).ok()?;
            }
            Some(result.into_raw())
        })).ok().flatten().unwrap_or(ptr::null_mut())
    }

    /// The texts a message had before its edits, oldest first: each the time of the edit that
    /// replaced it (0 when unknown), then the text. Null when the inbox cannot be read.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeInbox_earlierTextsNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, path: JString<'_>, account: JString<'_>,
        thread: JString<'_>, id: JString<'_>,
    ) -> jni::sys::jobjectArray {
        catch_unwind(AssertUnwindSafe(|| {
            let path = read_path(&mut env, &path).ok()?;
            let account = identifier(&mut env, &account).ok()?;
            let thread = identifier(&mut env, &thread).ok()?;
            let id = identifier(&mut env, &id).ok()?;
            let texts = READER.with_borrow_mut(|reader| {
                reader.earlier_texts(Path::new(&path), &account, &thread, &id)
            }).ok()?;
            let result = env.new_object_array(texts.len() as i32 * 2, "java/lang/String", JObject::null()).ok()?;
            for (i, earlier) in texts.iter().enumerate() {
                for (offset, value) in [earlier.replaced_ms.to_string(), earlier.body.clone()].iter().enumerate() {
                    let text = env.auto_local(env.new_string(value).ok()?);
                    env.set_object_array_element(&result, (i * 2 + offset) as i32, &text).ok()?;
                }
            }
            Some(result.into_raw())
        })).ok().flatten().unwrap_or(ptr::null_mut())
    }

    /// Drops every earlier text, for logging out. False when that could not be done. Call only for an
    /// inbox that exists, off the main thread.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeInbox_forgetEarlierNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, path: JString<'_>, account: JString<'_>,
    ) -> jni::sys::jboolean {
        catch_unwind(AssertUnwindSafe(|| {
            let path = read_path(&mut env, &path).ok()?;
            let account = identifier(&mut env, &account).ok()?;
            let _writer = crate::web_connector::inbox_write_lock();
            InboxStore::open(Path::new(&path), &account).ok()?.forget_earlier(&account).ok()
        })).ok().flatten().is_some().into()
    }

    /// The saved chat with the one contact who has this username. Null when none or more than one
    /// has it, there is no chat, or the inbox cannot be read.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeInbox_usernameChatNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, path: JString<'_>, account: JString<'_>, username: JString<'_>,
    ) -> jni::sys::jstring {
        catch_unwind(AssertUnwindSafe(|| {
            let path = read_path(&mut env, &path).ok()?;
            let account = identifier(&mut env, &account).ok()?;
            let username = read_text(&mut env, &username, MAX_USERNAME_BYTES as i32).ok()?;
            let thread = READER.with_borrow_mut(|reader| {
                reader.chat_for_username(Path::new(&path), &account, &username)
            }).ok()??;
            Some(env.new_string(thread).ok()?.into_raw())
        })).ok().flatten().unwrap_or(ptr::null_mut())
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeInbox_readThreadsNative(
        env: JNIEnv<'_>,
        _class: JClass<'_>,
        path: JString<'_>,
        account: JString<'_>,
        cursor: JString<'_>,
        limit: jint,
    ) -> jobject {
        read_page(env, path, account, Read::Threads { cursor }, limit)
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeInbox_readThreadMetasNative(
        env: JNIEnv<'_>,
        _class: JClass<'_>,
        path: JString<'_>,
        account: JString<'_>,
        cursor: JString<'_>,
        limit: jint,
    ) -> jobject {
        read_thread_metas(env, path, account, Chats::All, cursor, limit)
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeInbox_readThreadListNative(
        env: JNIEnv<'_>,
        _class: JClass<'_>,
        path: JString<'_>,
        account: JString<'_>,
        list: jint,
        cursor: JString<'_>,
        limit: jint,
    ) -> jobject {
        read_thread_metas(env, path, account, Chats::Folder(list), cursor, limit)
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeInbox_searchChatsNative(
        env: JNIEnv<'_>,
        _class: JClass<'_>,
        path: JString<'_>,
        account: JString<'_>,
        query: JString<'_>,
        cursor: JString<'_>,
        limit: jint,
    ) -> jobject {
        read_thread_metas(env, path, account, Chats::Search(query), cursor, limit)
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeInbox_readHistoryNative(
        env: JNIEnv<'_>,
        _class: JClass<'_>,
        path: JString<'_>,
        account: JString<'_>,
        thread_id: JString<'_>,
        cursor: JString<'_>,
        limit: jint,
    ) -> jobject {
        read_page(
            env,
            path,
            account,
            Read::History { thread_id, cursor },
            limit,
        )
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeInbox_searchMessagesNative(
        env: JNIEnv<'_>,
        _class: JClass<'_>,
        path: JString<'_>,
        account: JString<'_>,
        query: JString<'_>,
        cursor: JString<'_>,
        limit: jint,
    ) -> jobject {
        read_page(
            env,
            path,
            account,
            Read::Search {
                thread_id: None,
                query,
                cursor,
            },
            limit,
        )
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeInbox_searchThreadNative(
        env: JNIEnv<'_>,
        _class: JClass<'_>,
        path: JString<'_>,
        account: JString<'_>,
        thread_id: JString<'_>,
        query: JString<'_>,
        cursor: JString<'_>,
        limit: jint,
    ) -> jobject {
        read_page(
            env,
            path,
            account,
            Read::Search {
                thread_id: Some(thread_id),
                query,
                cursor,
            },
            limit,
        )
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeInbox_readFromMessageNative(
        env: JNIEnv<'_>,
        _class: JClass<'_>,
        path: JString<'_>,
        account: JString<'_>,
        thread_id: JString<'_>,
        message_id: JString<'_>,
        limit: jint,
    ) -> jobject {
        read_page(
            env,
            path,
            account,
            Read::FromMessage {
                thread_id,
                message_id,
            },
            limit,
        )
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeInbox_readNewerHistoryNative(
        env: JNIEnv<'_>,
        _class: JClass<'_>,
        path: JString<'_>,
        account: JString<'_>,
        thread_id: JString<'_>,
        cursor: JString<'_>,
        limit: jint,
    ) -> jobject {
        read_page(
            env,
            path,
            account,
            Read::NewerHistory { thread_id, cursor },
            limit,
        )
    }

    #[cfg(test)]
    mod tests {
        use super::{ThreadList, folder_list};

        #[test]
        fn only_the_four_list_codes_name_a_list() {
            assert_eq!(folder_list(1), Some(ThreadList::Requests));
            assert_eq!(folder_list(2), Some(ThreadList::Spam));
            assert_eq!(folder_list(3), Some(ThreadList::Archived));
            assert_eq!(folder_list(4), Some(ThreadList::Unread));
            for code in [i32::MIN, -1, 0, 5, i32::MAX] {
                assert_eq!(folder_list(code), None, "{code}");
            }
        }
    }
}
