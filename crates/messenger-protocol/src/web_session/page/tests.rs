//! Synthetic pages shaped like the bootloader data described in the parent
//! module. Every ID, token and payload here is invented.

use serde_json::{Value, json};

use super::*;

const ACCOUNT: &str = "100000000000001";
const OTHER_ACCOUNT: &str = "100000000000002";
const PRELOADER: &str = "adp_LSPlatformGraphQLLightspeedRequestQueryRelayPreloader_synthetic1";
const LS_PAYLOAD: &str = r#"{"name":null,"step":[1,[5,"executeFirstBlockForSyncTransaction"]]}"#;

fn cookies() -> WebSessionCookies {
    WebSessionCookies::from_cookie_header(&format!(
        "c_user={ACCOUNT}; xs=synthetic-xs; datr=synthetic-datr"
    ))
    .unwrap()
}

fn define(name: &str, config: Value) -> Value {
    json!([name, [], config, 1])
}

struct Fixture {
    defines: Vec<Value>,
    requires: Vec<Value>,
    eqmc: Option<String>,
    extra: String,
}

impl Fixture {
    fn new() -> Self {
        Self {
            defines: vec![
                define("DTSGInitialData", json!({"token": "synthetic-dtsg"})),
                define(
                    "DTSGInitData",
                    json!({"token": "synthetic-dtsg", "async_get_token": "synthetic-async"}),
                ),
                define("LSD", json!({"token": "synthetic-lsd"})),
                define(
                    "CurrentUserInitialData",
                    json!({
                        "USER_ID": ACCOUNT,
                        "ACCOUNT_ID": ACCOUNT,
                        "APP_ID": "1000000000000099",
                        "NAME": "Synthetic Person",
                        "SHORT_NAME": "Synthetic",
                    }),
                ),
                define(
                    "DGWWebConfig",
                    json!({
                        "appId": "1000000000000098",
                        "appVersion": "0",
                        "dgwVersion": "2",
                        "endpoint": "",
                        "fbId": "0",
                        "authType": "",
                    }),
                ),
                define(
                    "MqttWebDeviceID",
                    json!({"clientID": "00000000-0000-4000-8000-00000000c1d0"}),
                ),
                define(
                    "LSPlatformMessengerSyncParams",
                    json!({
                        "mailbox": r#"{"locale":"en_US","synthetic":"mailbox"}"#,
                        "contact": r#"{"locale":"en_US","synthetic":"contact"}"#,
                        "e2ee": r#"{"locale":"en_US","synthetic":"e2ee"}"#,
                    }),
                ),
                define(
                    "SprinkleConfig",
                    json!({"param_name": "jazoest", "should_randomize": false, "version": 2}),
                ),
            ],
            requires: vec![
                prefetched(PRELOADER, json!(LS_PAYLOAD)),
                comet_init(7000000000000001),
            ],
            eqmc: Some(format!(
                "/ajax/qm/?__a=1&__user={ACCOUNT}&__comet_req=15&jazoest=25123"
            )),
            extra: String::new(),
        }
    }

    fn without(mut self, name: &str) -> Self {
        self.defines.retain(|entry| entry[0] != name);
        self
    }

    fn replace(self, name: &str, config: Value) -> Self {
        let mut fixture = self.without(name);
        fixture.defines.push(define(name, config));
        fixture
    }

    fn render(&self) -> String {
        // Half the definitions travel as a plain list item, half inside a
        // `__bbox`, so both item shapes are exercised.
        let (plain, boxed) = self.defines.split_at(self.defines.len() / 2);
        let first = json!({"require": [["ScheduledServerJSWithCSS", "handle", null, [plain]]]});
        let second = json!({"require": [
            ["ServerJSUnrelated", "handle", null, [{"__bbox": {"define": [define("LSD", json!({"token": "ignored"}))]}}]],
            ["ScheduledServerJS", "handle", null, [
                {"__bbox": {"require": self.requires, "define": boxed}},
            ]],
        ]});
        let mut html = String::from(
            "<!DOCTYPE html><html><head><title>Messenger</title>\
             <script nonce=\"n\">requireLazy([\"Bootloader\"],function(){});</script>\n",
        );
        html += &format!(
            "<script type=\"application/json\" data-content-len=\"1\" data-sjs>{first}</script>\n"
        );
        if let Some(url) = &self.eqmc {
            let eqmc = json!({"u": url, "e": "synthetic-e", "s": "0:0", "w": 0, "f": "synthetic-dtsg", "l": null});
            html += &format!("<script type=\"application/json\" id=\"__eqmc\">{eqmc}</script>\n");
        }
        html += &format!("<SCRIPT TYPE='application/json' data-sjs>{second}</SCRIPT>\n");
        html += &self.extra;
        html += "</head><body></body></html>";
        html
    }

    fn parse(&self) -> Result<BootstrapPage, BootstrapError> {
        parse_bootstrap_page(self.render().as_bytes(), &cookies())
    }
}

fn prefetched(preloader_id: &str, payload: Value) -> Value {
    json!(["RelayPrefetchedStreamCache", "next", [], [preloader_id, {"__bbox": {
        "complete": true,
        "result": {
            "data": {"viewer": {"lightspeed_web_request": {
                "payload": payload,
                "dependencies": [{
                    "name": "executeFirstBlockForSyncTransaction",
                    "value": {"__dr": "LSExecuteFirstBlockForSyncTransactionStoredProcedure"},
                }],
                "experiments": null,
                "target": "synthetic-target",
            }}},
            "extensions": {"is_final": true},
        },
    }}]])
}

fn preloader_list(version: i64) -> Value {
    let request =
        json!({"database": 1, "epoch_id": 0, "last_applied_cursor": null, "version": version});
    json!([
        {"preloaderID": "adp_SomethingElseRelayPreloader_x", "variables": {}},
        {
            "actorID": ACCOUNT,
            "preloaderID": PRELOADER,
            "queryID": "1",
            "variables": {
                "deviceId": "synthetic-device",
                "requestId": 0,
                "requestPayload": request.to_string(),
                "requestType": 1,
            },
        },
    ])
}

fn comet_init(version: i64) -> Value {
    json!([
        "CometPlatformRootClient@synthetic",
        "init",
        [],
        [null, null, null, null, preloader_list(version)]
    ])
}

fn comet_initialize(version: i64) -> Value {
    json!(["CometPlatformRootClient", "initialize", [], [{"expectedPreloaders": preloader_list(version)}]])
}

fn error_of(fixture: &Fixture) -> BootstrapError {
    fixture.parse().unwrap_err()
}

#[test]
fn full_page_yields_every_field() {
    let page = Fixture::new().parse().unwrap();
    assert_eq!(page.fb_dtsg(), "synthetic-dtsg");
    assert_eq!(page.lsd(), "synthetic-lsd");
    let user = page.current_user();
    assert_eq!(user.user_id(), 100000000000001);
    assert_eq!(user.account_id(), 100000000000001);
    assert_eq!(user.app_id(), "1000000000000099");
    assert_eq!(user.name(), Some("Synthetic Person"));
    let gateway = page.gateway();
    assert_eq!(gateway.app_id(), "1000000000000098");
    assert_eq!(gateway.endpoint(), None);
    assert_eq!(gateway.dgw_version(), Some("2"));
    assert_eq!(gateway.app_version(), Some("0"));
    assert_eq!(gateway.auth_type(), None);
    assert_eq!(
        page.mqtt_client_id(),
        "00000000-0000-4000-8000-00000000c1d0"
    );
    assert_eq!(
        page.sync_params().mailbox(),
        r#"{"locale":"en_US","synthetic":"mailbox"}"#
    );
    assert_eq!(
        page.sync_params().contact(),
        r#"{"locale":"en_US","synthetic":"contact"}"#
    );
    assert_eq!(
        page.sync_params().e2ee(),
        r#"{"locale":"en_US","synthetic":"e2ee"}"#
    );
    let sprinkle = page.sprinkle().unwrap();
    assert_eq!(sprinkle.param_name(), "jazoest");
    assert_eq!(sprinkle.should_randomize(), Some(false));
    assert_eq!(sprinkle.version(), Some(2));
    assert_eq!(page.jazoest(), Some("25123"));
    assert_eq!(page.comet_req(), Some("15"));
    assert_eq!(page.lightspeed_version(), Some(7000000000000001));
    assert_eq!(page.skipped_scripts(), 0);
    let [initial] = page.initial_lightspeed() else {
        panic!("expected one LightSpeed payload");
    };
    assert_eq!(initial.preloader_id(), PRELOADER);
    assert_eq!(initial.complete(), Some(true));
    assert_eq!(initial.payload_json(), LS_PAYLOAD);
    assert_eq!(
        initial.dependencies()[0]["value"]["__dr"],
        "LSExecuteFirstBlockForSyncTransactionStoredProcedure"
    );
}

#[test]
fn optional_sections_may_be_absent() {
    let mut fixture = Fixture::new().without("SprinkleConfig");
    fixture.eqmc = None;
    fixture.requires.clear();
    let fixture = fixture.replace(
        "CurrentUserInitialData",
        json!({"USER_ID": ACCOUNT, "ACCOUNT_ID": ACCOUNT, "APP_ID": "1000000000000099"}),
    );
    let page = fixture.parse().unwrap();
    assert!(page.sprinkle().is_none());
    assert_eq!(page.jazoest(), None);
    assert_eq!(page.comet_req(), None);
    assert_eq!(page.lightspeed_version(), None);
    assert!(page.initial_lightspeed().is_empty());
    assert_eq!(page.current_user().name(), None);
}

#[test]
fn lightspeed_version_is_read_from_initialize_shape_too() {
    let mut fixture = Fixture::new();
    fixture.requires = vec![comet_initialize(7000000000000002)];
    assert_eq!(
        fixture.parse().unwrap().lightspeed_version(),
        Some(7000000000000002)
    );
    fixture.requires.push(comet_init(7000000000000003));
    assert_eq!(
        error_of(&fixture),
        BootstrapError::ConflictingField(BootstrapField::LightspeedVersion)
    );
    fixture.requires = vec![
        json!(["CometPlatformRootClient", "init", [], [null, null, null, null, [
            {"preloaderID": PRELOADER, "variables": {"requestPayload": "{not json"}},
        ]]]),
    ];
    assert_eq!(
        error_of(&fixture),
        BootstrapError::MalformedField(BootstrapField::LightspeedVersion)
    );
}

#[test]
fn dtsg_token_may_come_from_either_module_but_must_agree() {
    let page = Fixture::new().without("DTSGInitialData").parse().unwrap();
    assert_eq!(page.fb_dtsg(), "synthetic-dtsg");
    let page = Fixture::new().without("DTSGInitData").parse().unwrap();
    assert_eq!(page.fb_dtsg(), "synthetic-dtsg");
    let fixture = Fixture::new().replace("DTSGInitData", json!({"token": "synthetic-other"}));
    assert_eq!(
        error_of(&fixture),
        BootstrapError::ConflictingField(BootstrapField::DtsgToken)
    );
}

#[test]
fn missing_required_fields_are_named() {
    use BootstrapField as F;
    let cases = [
        (
            Fixture::new()
                .without("DTSGInitialData")
                .without("DTSGInitData"),
            F::DtsgToken,
        ),
        (Fixture::new().without("LSD"), F::LsdToken),
        (
            Fixture::new().replace("LSD", json!({"token": ""})),
            F::LsdToken,
        ),
        (Fixture::new().without("CurrentUserInitialData"), F::UserId),
        (
            Fixture::new().replace(
                "CurrentUserInitialData",
                json!({"USER_ID": ACCOUNT, "APP_ID": "1"}),
            ),
            F::AccountId,
        ),
        (
            Fixture::new().replace(
                "CurrentUserInitialData",
                json!({"USER_ID": ACCOUNT, "ACCOUNT_ID": ACCOUNT}),
            ),
            F::AppId,
        ),
        (Fixture::new().without("DGWWebConfig"), F::GatewayAppId),
        (Fixture::new().without("MqttWebDeviceID"), F::MqttClientId),
        (
            Fixture::new().without("LSPlatformMessengerSyncParams"),
            F::SyncMailbox,
        ),
        (
            Fixture::new().replace(
                "LSPlatformMessengerSyncParams",
                json!({"mailbox": "{}", "contact": "{}"}),
            ),
            F::SyncE2ee,
        ),
        (
            Fixture::new().replace("SprinkleConfig", json!({"version": 2})),
            F::SprinkleParamName,
        ),
    ];
    for (fixture, field) in cases {
        let error = error_of(&fixture);
        assert_eq!(error, BootstrapError::MissingField(field));
        assert!(error.to_string().contains(field.path()));
    }
}

#[test]
fn malformed_fields_are_named() {
    use BootstrapField as F;
    let user = |user_id: Value| json!({"USER_ID": user_id, "ACCOUNT_ID": ACCOUNT, "APP_ID": "1000000000000099"});
    let cases = [
        (
            Fixture::new().replace("CurrentUserInitialData", user(json!(100000000000001u64))),
            F::UserId,
        ),
        (
            Fixture::new().replace("CurrentUserInitialData", user(json!("0100000000000001"))),
            F::UserId,
        ),
        (
            Fixture::new().replace("LSD", json!({"token": "has space"})),
            F::LsdToken,
        ),
        (
            Fixture::new()
                .without("DTSGInitData")
                .replace("DTSGInitialData", json!({"token": "x".repeat(2000)})),
            F::DtsgToken,
        ),
        (
            Fixture::new().replace("DGWWebConfig", json!({"appId": "not-numeric"})),
            F::GatewayAppId,
        ),
        (
            Fixture::new().replace("DGWWebConfig", json!({"appId": 1000000000000098u64})),
            F::GatewayAppId,
        ),
        (
            Fixture::new().replace("MqttWebDeviceID", json!({"clientID": ["array"]})),
            F::MqttClientId,
        ),
        (
            Fixture::new().replace("MqttWebDeviceID", json!("not an object")),
            F::MqttClientId,
        ),
        (
            Fixture::new().replace(
                "SprinkleConfig",
                json!({"param_name": "jazoest", "version": "two"}),
            ),
            F::SprinkleVersion,
        ),
    ];
    for (fixture, field) in cases {
        assert_eq!(
            error_of(&fixture),
            BootstrapError::MalformedField(field),
            "{field:?}"
        );
    }
}

#[test]
fn repeated_definitions_must_agree() {
    let mut fixture = Fixture::new();
    fixture
        .defines
        .push(define("LSD", json!({"token": "synthetic-lsd"})));
    assert_eq!(fixture.parse().unwrap().lsd(), "synthetic-lsd");
    fixture
        .defines
        .push(define("LSD", json!({"token": "synthetic-lsd-2"})));
    assert_eq!(
        error_of(&fixture),
        BootstrapError::ConflictingField(BootstrapField::LsdToken)
    );
}

#[test]
fn definitions_without_a_positive_config_id_are_ignored() {
    let mut fixture = Fixture::new().without("LSD");
    fixture
        .defines
        .push(json!(["LSD", [], {"token": "synthetic-lsd"}, 0]));
    fixture
        .defines
        .push(json!(["LSD", [], {"token": "synthetic-lsd"}]));
    assert_eq!(
        error_of(&fixture),
        BootstrapError::MissingField(BootstrapField::LsdToken)
    );
}

#[test]
fn page_for_another_account_is_rejected() {
    let other_user = Fixture::new().replace(
        "CurrentUserInitialData",
        json!({"USER_ID": OTHER_ACCOUNT, "ACCOUNT_ID": ACCOUNT, "APP_ID": "1"}),
    );
    let other_account = Fixture::new().replace(
        "CurrentUserInitialData",
        json!({"USER_ID": ACCOUNT, "ACCOUNT_ID": OTHER_ACCOUNT, "APP_ID": "1"}),
    );
    let mut other_ajax_user = Fixture::new();
    other_ajax_user.eqmc = Some(format!("/ajax/qm/?__user={OTHER_ACCOUNT}&jazoest=1"));
    for fixture in [other_user, other_account, other_ajax_user] {
        assert_eq!(error_of(&fixture), BootstrapError::AccountMismatch);
    }
}

#[test]
fn signed_out_pages_are_reported_as_logged_out() {
    let marker = Fixture::new().replace(
        "CurrentUserInitialData",
        json!({"USER_ID": "0", "ACCOUNT_ID": "0", "APP_ID": "1"}),
    );
    assert_eq!(error_of(&marker), BootstrapError::LoggedOut);
    let account_zero = Fixture::new().replace(
        "CurrentUserInitialData",
        json!({"USER_ID": ACCOUNT, "ACCOUNT_ID": "0", "APP_ID": "1"}),
    );
    assert_eq!(error_of(&account_zero), BootstrapError::LoggedOut);
}

#[test]
fn ajax_url_values_are_validated() {
    let mut fixture = Fixture::new();
    fixture.eqmc = Some("/ajax/qm/?jazoest=12a".into());
    assert_eq!(
        error_of(&fixture),
        BootstrapError::MalformedField(BootstrapField::Jazoest)
    );
    fixture.eqmc = Some("/ajax/qm/?jazoest=1&jazoest=1".into());
    assert_eq!(
        error_of(&fixture),
        BootstrapError::MalformedField(BootstrapField::Jazoest)
    );
    fixture.eqmc = Some(String::new());
    assert_eq!(
        error_of(&fixture),
        BootstrapError::MalformedField(BootstrapField::AjaxUrl)
    );
    fixture.eqmc = None;
    fixture.extra = r#"<script type="application/json" id="__eqmc">{"u":</script>"#.into();
    assert_eq!(
        error_of(&fixture),
        BootstrapError::MalformedField(BootstrapField::AjaxUrl)
    );
    fixture.extra = format!(
        r#"<script id="__eqmc">{{"u":"/a/?jazoest=1"}}</script><script id="__eqmc">{{"u":"/a/?jazoest=2&__user={ACCOUNT}"}}</script>"#
    );
    assert_eq!(
        error_of(&fixture),
        BootstrapError::ConflictingField(BootstrapField::AjaxUrl)
    );
}

#[test]
fn lightspeed_payload_rules() {
    let mut fixture = Fixture::new();
    fixture.requires = vec![prefetched(PRELOADER, json!(""))];
    assert!(fixture.parse().unwrap().initial_lightspeed().is_empty());
    fixture.requires = vec![prefetched(
        "adp_OtherQueryRelayPreloader_x",
        json!(LS_PAYLOAD),
    )];
    assert!(fixture.parse().unwrap().initial_lightspeed().is_empty());
    fixture.requires = vec![prefetched(PRELOADER, json!(42))];
    assert_eq!(
        error_of(&fixture),
        BootstrapError::MalformedField(BootstrapField::LightspeedPayload)
    );
    let mut without_dependencies = prefetched(PRELOADER, json!(LS_PAYLOAD));
    without_dependencies[3][1]["__bbox"]["result"]["data"]["viewer"]["lightspeed_web_request"]
        .as_object_mut()
        .unwrap()
        .remove("dependencies");
    fixture.requires = vec![without_dependencies];
    assert_eq!(
        error_of(&fixture),
        BootstrapError::MissingField(BootstrapField::LightspeedDependencies)
    );
    fixture.requires = (0..=MAX_LIGHTSPEED_PAYLOADS)
        .map(|_| prefetched(PRELOADER, json!(LS_PAYLOAD)))
        .collect();
    assert_eq!(
        error_of(&fixture),
        BootstrapError::TooManyLightspeedPayloads
    );
}

#[test]
fn oversized_page_is_rejected_before_scanning() {
    let html = vec![b' '; MAX_BOOTSTRAP_PAGE_BYTES + 1];
    assert_eq!(
        parse_bootstrap_page(&html, &cookies()).unwrap_err(),
        BootstrapError::InputTooLarge
    );
}

#[test]
fn json_depth_and_repeated_keys_fail_closed() {
    let mut deep = Fixture::new();
    deep.extra = format!(
        "<script type=\"application/json\">{}{}</script>",
        "[".repeat(MAX_JSON_DEPTH + 2),
        "]".repeat(MAX_JSON_DEPTH + 2)
    );
    assert_eq!(error_of(&deep), BootstrapError::NestingTooDeep);
    let mut repeated = Fixture::new();
    repeated.extra =
        r#"<script type="application/json">{"require":[],"require":[]}</script>"#.into();
    assert_eq!(error_of(&repeated), BootstrapError::RepeatedJsonKey);
}

#[test]
fn html_structure_is_scanned_conservatively() {
    let mut fixture = Fixture::new();
    fixture.extra = "<script type=\"application/json\">{\"require\":[]}".into();
    assert_eq!(error_of(&fixture), BootstrapError::MalformedHtml);

    // Data outside JSON-typed scripts, or inside comments, is not read.
    let lsd = json!({"require": [["ScheduledServerJS", "handle", null, [[define("LSD", json!({"token": "from-elsewhere"}))]]]]});
    let mut fixture = Fixture::new().without("LSD");
    fixture.extra = format!(
        "<script>{lsd}</script><!-- <script type=\"application/json\">{lsd}</script> -->\
         <script type=\"text/javascript\">{lsd}</script>"
    );
    assert_eq!(
        error_of(&fixture),
        BootstrapError::MissingField(BootstrapField::LsdToken)
    );

    // Quoting styles, `>` inside a quoted value and odd spacing still parse.
    let mut fixture = Fixture::new().without("LSD");
    fixture.extra = format!(
        "<script data-x='a>b' type = application/json nonce=\"z\">{lsd}</script>\
         <script type=\"application/json\">not json at all</script>"
    );
    let page = fixture.parse().unwrap();
    assert_eq!(page.lsd(), "from-elsewhere");
    assert_eq!(page.skipped_scripts(), 1);
}

#[test]
fn script_count_is_bounded() {
    let mut fixture = Fixture::new();
    fixture.extra = "<script type=\"application/json\"></script>".repeat(MAX_JSON_SCRIPTS);
    assert_eq!(error_of(&fixture), BootstrapError::TooManyScripts);
}

#[test]
fn debug_output_redacts_tokens_and_identity() {
    let page = Fixture::new().parse().unwrap();
    let debug = format!("{page:?}");
    for secret in [
        "synthetic-dtsg",
        "synthetic-lsd",
        ACCOUNT,
        "Synthetic Person",
        "00000000-0000-4000-8000-00000000c1d0",
        "executeFirstBlockForSyncTransaction",
        "mailbox",
        "25123",
    ] {
        assert!(!debug.contains(secret), "{secret} leaked into {debug}");
    }
    for error in [
        BootstrapError::MissingField(BootstrapField::DtsgToken),
        BootstrapError::AccountMismatch,
    ] {
        assert!(!format!("{error:?} {error}").contains("synthetic"));
    }
}
