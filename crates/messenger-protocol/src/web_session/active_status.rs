//! The account's own Active Status on Messenger: two reads and one change.
//!
//! **Unverified on a signed-in device.** Document IDs, names, variables and
//! answer paths are those of the web client's own bundles, and the two reads
//! answered over this app's GraphQL route. The server rotates document IDs.
//! This module builds the requests and reads the answers; it sends nothing.
//!
//! On Messenger the web client reads `chat_visibility_on_messenger` and falls
//! back to `chat_visibility`. An answer that does not have the expected shape
//! reads as nothing, so that a caller keeps what it already knew.

use serde_json::{Value, json};

use super::catalog::{Query, data};

/// The visibility read (`useFBChatVisibility_PresenceStatusChatVisibilityQuery`).
pub const VISIBILITY_DOC_ID: &str = "29103741732595267";
/// The presence settings page read (`MWInboxSettingsPresenceMainPushPageQuery`),
/// which also names the account's online policy.
pub const SETTINGS_DOC_ID: &str = "26468865619408173";
/// The change (`UpdatePresenceSettingsMutation`).
pub const UPDATE_DOC_ID: &str = "9444355898946246";
/// Longest online policy kept. Its value set is not known; it is sent back as read.
const MAX_POLICY_BYTES: usize = 32;

pub fn visibility() -> Query {
    Query::new(
        VISIBILITY_DOC_ID,
        "useFBChatVisibility_PresenceStatusChatVisibilityQuery",
        json!({}),
    )
}

pub fn settings() -> Query {
    Query::new(
        SETTINGS_DOC_ID,
        "MWInboxSettingsPresenceMainPushPageQuery",
        json!({}),
    )
}

/// The change, as the web client sends it. Turning off needs nothing else. Turning
/// on sends the account's current online policy back, so it needs one that
/// could have come from an answer: `None` for a policy that could not.
///
/// `apart` says that the account has a status of its own on Messenger. Only then is the platform
/// named: the server refuses the whole change otherwise.
pub fn update(account: &str, on: bool, policy: Option<&str>, apart: bool) -> Option<Query> {
    let mut input = if on {
        json!({
            "online_policy": policy.filter(|policy| policy_fits(policy))?,
            "web_allowlist": null,
            "web_blocklist": null,
            "web_visibility": true,
        })
    } else {
        json!({
            "online_policy": "ALLOWLIST",
            "web_allowlist": [],
            "web_visibility": false,
        })
    };
    // The web client's own layer adds these two to every change.
    input["actor_id"] = account.into();
    input["client_mutation_id"] = "1".into();
    if apart {
        input["platform"] = "MESSENGER".into();
    }
    Some(Query::new(
        UPDATE_DOC_ID,
        "UpdatePresenceSettingsMutation",
        json!({"input": input}),
    ))
}

/// A policy such as `ALLOWLIST`: capital letters and underscores, bounded.
pub fn policy_fits(policy: &str) -> bool {
    !policy.is_empty()
        && policy.len() <= MAX_POLICY_BYTES
        && policy
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte == b'_')
}

/// What the presence settings page said.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PresenceSettings {
    /// Whether the account shows as active on Messenger, when the answer said.
    pub visible: Option<bool>,
    /// The account's online policy, when the answer named a usable one.
    pub policy: Option<String>,
    /// Whether the account has a status on Messenger apart from the one on Facebook.
    pub apart: bool,
}

/// The web's rule: Messenger's own field, else the general one.
fn visible(viewer: &Value) -> Option<bool> {
    viewer
        .get("chat_visibility_on_messenger")
        .and_then(Value::as_bool)
        .or_else(|| viewer.get("chat_visibility").and_then(Value::as_bool))
}

/// Whether the account shows as active on Messenger, from the visibility read.
pub fn parse_visibility(body: &[u8]) -> Option<bool> {
    visible(data(body)?.0.get("viewer")?)
}

/// The presence settings page: the visibility and the policy, each when the
/// answer had it. `None` when it had neither.
pub fn parse_settings(body: &[u8]) -> Option<PresenceSettings> {
    let data = data(body)?;
    let viewer = data.0.get("viewer")?;
    let found = PresenceSettings {
        visible: visible(viewer),
        policy: viewer
            .get("chat_online_policy")
            .and_then(Value::as_str)
            .filter(|policy| policy_fits(policy))
            .map(str::to_owned),
        apart: viewer.get("chat_visibility_on_messenger").is_some_and(Value::is_boolean),
    };
    (found.visible.is_some() || found.policy.is_some()).then_some(found)
}

/// What the change answered: the visibility it left. `None` for an error, or
/// an answer without one.
pub fn parse_update(body: &[u8]) -> Option<bool> {
    visible(
        data(body)?
            .0
            .get("update_presence_settings")?
            .get("viewer")?,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(data: Value) -> Vec<u8> {
        format!("for (;;);{}", json!({"data": data, "extensions": {}})).into_bytes()
    }

    fn variables(query: &Query) -> Value {
        serde_json::from_str(&query.variables).unwrap()
    }

    #[test]
    fn the_reads_name_the_web_clients_documents_and_ask_for_nothing_more() {
        let read = visibility();
        assert_eq!(read.doc_id, "29103741732595267");
        assert_eq!(
            read.friendly_name,
            "useFBChatVisibility_PresenceStatusChatVisibilityQuery"
        );
        assert_eq!(variables(&read), json!({}));
        let page = settings();
        assert_eq!(page.doc_id, "26468865619408173");
        assert_eq!(
            page.friendly_name,
            "MWInboxSettingsPresenceMainPushPageQuery"
        );
        assert_eq!(variables(&page), json!({}));
    }

    #[test]
    fn turning_off_sends_what_the_web_client_sends() {
        let off = update("7", false, None, true).unwrap();
        assert_eq!(off.doc_id, "9444355898946246");
        assert_eq!(off.friendly_name, "UpdatePresenceSettingsMutation");
        assert_eq!(
            variables(&off),
            json!({"input": {"online_policy": "ALLOWLIST", "web_allowlist": [],
                "web_visibility": false, "platform": "MESSENGER",
                "actor_id": "7", "client_mutation_id": "1"}})
        );
        let shared = update("7", false, None, false).unwrap();
        assert!(variables(&shared)["input"].get("platform").is_none(), "one status for both apps");
        // Whatever policy was read, off does not send it.
        assert_eq!(
            variables(&update("7", false, Some("BLOCKLIST"), true).unwrap()),
            variables(&off)
        );
    }

    #[test]
    fn turning_on_sends_the_current_policy_back() {
        let on = update("7", true, Some("BLOCKLIST"), true).unwrap();
        assert_eq!(
            variables(&on),
            json!({"input": {"online_policy": "BLOCKLIST", "web_allowlist": null,
                "web_blocklist": null, "web_visibility": true, "platform": "MESSENGER",
                "actor_id": "7", "client_mutation_id": "1"}})
        );
        // Null members are sent as null, not left out.
        assert!(on.variables.contains("\"web_allowlist\":null"));
        assert!(on.variables.contains("\"web_blocklist\":null"));
    }

    #[test]
    fn turning_on_needs_a_policy_that_could_have_come_from_an_answer() {
        assert!(update("7", true, None, true).is_none());
        for refused in [
            "",
            "allowlist",
            "ALLOW LIST",
            "ALLOW\"LIST",
            "A1",
            &"A".repeat(33),
        ] {
            assert!(update("7", true, Some(refused), true).is_none(), "{refused:?}");
            assert!(!policy_fits(refused), "{refused:?}");
        }
        assert!(policy_fits("ALLOWLIST") && policy_fits("SOME_OTHER_POLICY"));
    }

    #[test]
    fn messengers_own_visibility_wins_over_the_general_one() {
        let both = |general: bool, facebook: bool, messenger: bool| {
            answer(json!({"viewer": {"chat_visibility": general,
                "chat_visibility_on_facebook": facebook,
                "chat_visibility_on_messenger": messenger}}))
        };
        assert_eq!(parse_visibility(&both(true, true, false)), Some(false));
        assert_eq!(parse_visibility(&both(false, false, true)), Some(true));
        // Facebook's own is never taken for Messenger's.
        let facebook_only = answer(json!({"viewer": {"chat_visibility_on_facebook": true}}));
        assert_eq!(parse_visibility(&facebook_only), None);
    }

    #[test]
    fn the_general_visibility_stands_in_when_messengers_is_missing_or_not_a_boolean() {
        let general = answer(json!({"viewer": {"chat_visibility": true}}));
        assert_eq!(parse_visibility(&general), Some(true));
        for odd in [json!(null), json!("true"), json!(1)] {
            let body = answer(json!({"viewer": {"chat_visibility": false,
                "chat_visibility_on_messenger": odd}}));
            assert_eq!(parse_visibility(&body), Some(false));
        }
    }

    #[test]
    fn an_answer_of_another_shape_reads_as_nothing() {
        for body in [
            answer(json!({})),
            answer(json!({"viewer": {}})),
            answer(json!({"viewer": null})),
            answer(json!({"viewer": []})),
            answer(json!({"viewer": {"chat_visibility": "yes"}})),
            answer(json!({"other": {"chat_visibility": true}})),
            b"for (;;);{}".to_vec(),
            b"not json".to_vec(),
            Vec::new(),
        ] {
            assert_eq!(parse_visibility(&body), None);
            assert_eq!(parse_settings(&body), None);
            assert_eq!(parse_update(&body), None);
        }
    }

    #[test]
    fn an_errors_answer_reads_as_nothing() {
        let errors =
            json!({"errors": [{"message": "secret words", "code": 1675030}], "data": null});
        let body = errors.to_string().into_bytes();
        assert_eq!(parse_visibility(&body), None);
        assert_eq!(parse_settings(&body), None);
        assert_eq!(parse_update(&body), None);
        // An answer that has errors beside data without the change's result.
        let partial =
            json!({"errors": [{"message": "x"}], "data": {"update_presence_settings": null}});
        assert_eq!(parse_update(partial.to_string().as_bytes()), None);
    }

    #[test]
    fn the_settings_page_gives_the_policy_and_the_visibility() {
        let full = answer(json!({"viewer": {"chat_online_policy": "BLOCKLIST",
            "chat_visibility_on_messenger": false, "chat_visibility": true,
            "chat_allowlist": [{"id": "1"}], "chat_blocklist": []}}));
        assert_eq!(
            parse_settings(&full),
            Some(PresenceSettings {
                visible: Some(false),
                policy: Some("BLOCKLIST".into()),
                apart: true,
            })
        );
        let policy_only = answer(json!({"viewer": {"chat_online_policy": "ALLOWLIST"}}));
        assert_eq!(
            parse_settings(&policy_only),
            Some(PresenceSettings {
                visible: None,
                policy: Some("ALLOWLIST".into()),
                apart: false,
            })
        );
        let visible_only = answer(json!({"viewer": {"chat_visibility": true}}));
        assert_eq!(
            parse_settings(&visible_only),
            Some(PresenceSettings {
                visible: Some(true),
                policy: None,
                apart: false,
            })
        );
    }

    #[test]
    fn a_policy_that_is_not_plain_is_not_kept() {
        for odd in [
            json!("a\nb"),
            json!("lower"),
            json!(7),
            json!(null),
            json!("X".repeat(40)),
        ] {
            let body =
                answer(json!({"viewer": {"chat_online_policy": odd, "chat_visibility": true}}));
            assert_eq!(parse_settings(&body).unwrap().policy, None);
        }
        let only_odd = answer(json!({"viewer": {"chat_online_policy": "nope"}}));
        assert_eq!(parse_settings(&only_odd), None);
    }

    #[test]
    fn the_changes_answer_gives_the_visibility_it_left() {
        let left = |visible: bool| {
            answer(json!({"update_presence_settings": {"viewer": {"chat_visibility": visible}}}))
        };
        assert_eq!(parse_update(&left(false)), Some(false));
        assert_eq!(parse_update(&left(true)), Some(true));
        let no_viewer = answer(json!({"update_presence_settings": {}}));
        assert_eq!(parse_update(&no_viewer), None);
        let no_field = answer(json!({"update_presence_settings": {"viewer": {"id": "1"}}}));
        assert_eq!(parse_update(&no_field), None);
        // A read's answer is not a change's.
        let read = answer(json!({"viewer": {"chat_visibility": true}}));
        assert_eq!(parse_update(&read), None);
    }

    #[test]
    fn a_streamed_answer_is_read_from_its_first_line() {
        let body = format!(
            "{}\n{}",
            json!({"data": {"viewer": {"chat_visibility_on_messenger": true}}}),
            json!({"label": "later", "data": {}})
        );
        assert_eq!(parse_visibility(body.as_bytes()), Some(true));
    }
}
