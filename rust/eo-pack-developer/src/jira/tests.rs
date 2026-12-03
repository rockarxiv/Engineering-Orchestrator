//! The Jira sender's and client's pure parts, held to what the TypeScript does
//! (`client.test.ts`, `sender.test.ts`) and to what Node's `fetch` sent for it (the requests
//! `jira-outbox-drain` and `jira-outbox-retry` recorded).

use serde_json::json;

use super::client::{self, Body, Connection, Flavour, Request};
use super::{connection, credentials, sender};

fn cloud() -> Connection {
    Connection {
        base_url: " https://example.atlassian.net// ".into(),
        flavour: Flavour::Cloud,
        email: Some("dev@example.com".into()),
        token: "scenario-jira-token".into(),
    }
}

fn data_center() -> Connection {
    Connection {
        base_url: "https://jira.example.com".into(),
        flavour: Flavour::DataCenter,
        email: None,
        token: "pat".into(),
    }
}

fn headers(parts: &client::Parts) -> Vec<(&str, &str)> {
    parts
        .headers
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .collect()
}

#[test]
fn a_json_request_carries_what_fetch_sent_for_the_typescript() {
    let parts = client::request_parts(
        &cloud(),
        &Request::post(
            "/rest/api/3/issue/KAN-1/transitions".into(),
            &json!({ "transition": { "id": "21" } }),
        ),
    );
    assert_eq!(parts.method, "POST");
    assert_eq!(
        parts.url,
        "https://example.atlassian.net/rest/api/3/issue/KAN-1/transitions"
    );
    assert_eq!(
        headers(&parts),
        [
            (
                "Authorization",
                "Basic ZGV2QGV4YW1wbGUuY29tOnNjZW5hcmlvLWppcmEtdG9rZW4="
            ),
            ("Accept", "application/json"),
            ("Content-Type", "application/json"),
            ("accept-language", "*"),
            ("sec-fetch-mode", "cors"),
            ("user-agent", "node"),
        ]
    );
    assert_eq!(parts.body, br#"{"transition":{"id":"21"}}"#);
}

#[test]
fn a_read_has_no_content_type_and_data_center_sends_a_bearer() {
    let parts = client::request_parts(
        &data_center(),
        &Request::get("/rest/api/2/issue/KAN-1/transitions?expand=transitions.fields".into()),
    );
    assert_eq!(
        headers(&parts),
        [
            ("Authorization", "Bearer pat"),
            ("Accept", "application/json"),
            ("accept-language", "*"),
            ("sec-fetch-mode", "cors"),
            ("user-agent", "node"),
        ]
    );
    assert!(parts.body.is_empty());
}

#[test]
fn a_whole_url_is_used_as_it_is_and_a_header_of_its_own_replaces_the_default() {
    let mut request = Request::get("HTTPS://files.example.com/content/1".into());
    request
        .headers
        .push(("Accept", "application/octet-stream".into()));
    let parts = client::request_parts(&cloud(), &request);
    assert_eq!(parts.url, "HTTPS://files.example.com/content/1");
    assert_eq!(headers(&parts)[1], ("Accept", "application/octet-stream"));
}

#[test]
fn an_upload_is_one_form_part_as_undici_writes_it() {
    let boundary = "----formdata-undici-066547755321".to_owned();
    let body = client::form_body(&boundary, "a \"b\".txt", "Text/Plain", b"hi");
    assert_eq!(
        String::from_utf8(body.clone()).expect("ok"),
        "------formdata-undici-066547755321\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a %22b%22.txt\"\r\nContent-Type: text/plain\r\n\r\nhi\r\n------formdata-undici-066547755321--\r\n"
    );
    // 177 bytes, as Node's `content-length` said of the same form.
    assert_eq!(body.len(), 177);
    let unnamed = client::form_body(&boundary, "", "image/\u{e9}", b"");
    assert!(
        String::from_utf8(unnamed)
            .expect("ok")
            .contains("name=\"file\"\r\nContent-Type: application/octet-stream\r\n")
    );
    let request = Request {
        method: reqwest::Method::POST,
        path: "/rest/api/3/issue/KAN-1/attachments".into(),
        body: Body::Form {
            bytes: body,
            boundary: boundary.clone(),
        },
        headers: vec![("X-Atlassian-Token", "no-check".into())],
    };
    let parts = client::request_parts(&cloud(), &request);
    assert_eq!(
        headers(&parts)[2..4],
        [
            ("X-Atlassian-Token", "no-check"),
            (
                "content-type",
                "multipart/form-data; boundary=----formdata-undici-066547755321"
            ),
        ]
    );
    let made = client::form_boundary();
    assert!(made.starts_with("----formdata-undici-0") && made.len() == 32);
}

#[test]
fn a_failure_reads_as_describe_failure_words_it() {
    let url = "https://x/rest";
    let failure = |status, text: &str| client::describe_failure(status, text, url).message;
    assert_eq!(
        failure(
            500,
            r#"{"errorMessages":["Jira is down"],"errors":{"body":"@user is not allowed"}}"#
        ),
        "Jira returned 500: Jira is down; body: @user is not allowed"
    );
    assert_eq!(failure(401, ""), "Jira rejected the credentials");
    assert_eq!(
        failure(403, "nope"),
        "Jira accepted the credentials but refused the request: nope"
    );
    assert_eq!(
        failure(404, r#"{"errorMessages":[]}"#),
        r#"Jira has no such thing: {"errorMessages":[]}"#
    );
    // `null.errorMessages` throws, and the raw text stands.
    assert_eq!(failure(502, "null"), "Jira returned 502: null");
    assert_eq!(
        failure(400, r#"{"errorMessages":"ab"}"#),
        "Jira returned 400: a; b"
    );
    let long = "x".repeat(500);
    assert_eq!(
        failure(503, &long),
        format!("Jira returned 503: {}", "x".repeat(400))
    );
    assert_eq!(client::describe_failure(418, "", url).status, 418);
}

#[test]
fn an_answer_that_is_not_json_names_what_is_in_front_of_jira() {
    assert_eq!(client::parse_answer(204, "{}", "u"), Ok(None));
    assert_eq!(client::parse_answer(200, "", "u"), Ok(None));
    assert_eq!(
        client::parse_answer(201, r#"{"id":"10101"}"#, "u"),
        Ok(Some(json!({ "id": "10101" })))
    );
    let error =
        client::parse_answer(200, "<html>login</html>", "https://x/y").expect_err("an error");
    assert_eq!(
        error.message,
        "Jira returned a 200 that was not JSON. The address may point at something in front of Jira, such as a login page or a proxy: <html>login</html>"
    );
    assert_eq!((error.status, error.url.as_str()), (200, "https://x/y"));
}

#[test]
fn transitions_issues_and_attachments_read_as_the_clients_read_them() {
    let read = client::read_transitions(Some(&json!({
        "transitions": [
            { "id": "11", "name": "Start", "to": { "name": "In Progress" } },
            { "id": "21", "name": "Done" },
            { "id": "31", "name": "Resolve", "to": { "name": "Resolved" }, "fields": {
                "resolution": { "required": true, "name": "Resolution", "schema": { "type": "resolution" }, "allowedValues": [{ "id": "1", "name": "Fixed" }] }
            } }
        ]
    })));
    assert_eq!(read.len(), 3);
    assert_eq!(read[0].to_status, "In Progress");
    assert_eq!(read[1].to_status, "Done");
    assert_eq!(
        read[2].fields,
        [
            json!({ "id": "resolution", "name": "Resolution", "required": true, "schemaType": "resolution", "allowedValues": [{ "id": "1", "value": "Fixed" }] })
        ]
    );
    assert!(client::read_transitions(None).is_empty());

    let cloud = client::to_issue(
        Flavour::Cloud,
        Some(
            &json!({ "id": "1", "key": "KAN-1", "fields": { "summary": "S", "status": { "name": "To Do" },
            "description": { "type": "doc", "content": [{ "type": "paragraph", "content": [{ "type": "text", "text": "Body" }] }] } } }),
        ),
    );
    assert_eq!(
        (
            cloud.summary.as_str(),
            cloud.status.as_str(),
            cloud.description.as_str()
        ),
        ("S", "To Do", "Body")
    );
    let dc = client::to_issue(
        Flavour::DataCenter,
        Some(&json!({ "fields": { "description": "  wiki  " } })),
    );
    assert_eq!((dc.description.as_str(), dc.status.as_str()), ("wiki", ""));

    let attachment = client::to_attachment(&json!({ "id": 7, "size": 3 }));
    assert_eq!(
        (
            attachment.id.as_str(),
            attachment.filename.as_str(),
            attachment.mime_type.as_str()
        ),
        ("7", "attachment", "application/octet-stream")
    );
}

#[test]
fn text_is_cut_and_counted_as_javascript_counts_it() {
    assert_eq!(
        client::encode_component("KAN-1 a/b?é"),
        "KAN-1%20a%2Fb%3F%C3%A9"
    );
    assert_eq!(client::encode_component("!~*'()._-"), "!~*'()._-");
    assert_eq!(client::js_length("a😀"), 3);
    assert_eq!(client::js_slice("a😀b", 2), "a\u{fffd}");
    assert_eq!(client::js_string(&json!(10)), "10");
    assert_eq!(client::js_string(&json!(1.5)), "1.5");
    assert_eq!(client::js_string(&json!([1, null, "x"])), "1,,x");
    assert_eq!(client::js_string(&json!({})), "[object Object]");

    let short = "a".repeat(30_000);
    assert_eq!(sender::within_jira_limit(&short), short);
    let long = "a".repeat(30_005);
    assert_eq!(
        sender::within_jira_limit(&long),
        format!(
            "{short}\n\n[5 more characters. Jira will not take a comment this long — the whole of it is on this ticket in EO.]"
        )
    );
}

#[test]
fn a_give_up_says_what_was_not_sent() {
    assert_eq!(sender::describe("status"), "a status change to Jira");
    assert_eq!(sender::describe("comment"), "a comment to Jira");
    assert_eq!(
        sender::describe("attachment_upload"),
        "an attachment to Jira"
    );
    assert_eq!(
        sender::describe("attachment_delete"),
        "an attachment deletion to Jira"
    );
    assert_eq!(sender::describe("branch"), "a branch name to Jira");
}

#[test]
fn an_items_jira_state_reads_as_read_jira_state_reads_it() {
    assert_eq!(sender::read_jira_state(None), (None, true));
    assert_eq!(
        sender::read_jira_state(Some(r#"{"key":"KAN-1","sync":false}"#)),
        (Some("KAN-1".into()), false)
    );
    // A row the schema refuses is no state at all.
    assert_eq!(
        sender::read_jira_state(Some(r#"{"key":1,"sync":false}"#)),
        (None, true)
    );
    assert_eq!(sender::read_jira_state(Some("not json")), (None, true));
}

#[test]
fn a_binding_is_bound_when_it_names_a_site_and_a_project() {
    let parse = |text: &str| connection::parse_binding(&rusqlite::types::Value::Text(text.into()));
    let bound = parse(r#"{"connectionId":"c","projectKey":"KAN","extra":1}"#).expect("ok");
    assert!(connection::is_bound(&bound));
    // zod's order and defaults, and nothing it does not know.
    assert_eq!(
        serde_json::Value::Object(bound).to_string(),
        r#"{"connectionId":"c","projectKey":"KAN","featureIssueType":null,"storyIssueType":null,"fields":null,"statusMap":null,"transitionFields":null,"createByDefault":true}"#
    );
    assert!(!connection::is_bound(
        &parse(r#"{"connectionId":"c","projectKey":""}"#).expect("ok")
    ));
    assert!(parse(r#"{"statusMap":{"a":1}}"#).is_err());
}

#[test]
fn a_token_is_read_from_its_file_and_a_path_that_is_not_an_id_is_refused() {
    let directory = std::env::temp_dir().join(format!("eo-outbound-tokens-{}", std::process::id()));
    std::fs::create_dir_all(&directory).expect("ok");
    let keychain = eo_core::link::Keychain {
        scheme: "linux",
        v10: None,
        v11: Some("AAECAwQFBgcICQoLDA0ODw==".into()),
        backend: "gnome_libsecret".into(),
        available: true,
    };
    let crypt = eo_core::ported::secrets::OsCrypt::from_keychain(&keychain);
    std::fs::write(
        directory.join("jira-site-1.bin"),
        crypt.encrypt_string("secret").expect("ok"),
    )
    .expect("ok");
    let credentials = credentials::Credentials {
        directory: directory.clone(),
        crypt,
    };
    assert_eq!(credentials.read("site-1"), Ok(Some("secret".into())));
    assert_eq!(credentials.read("site-2"), Ok(None));
    assert_eq!(
        credentials.read("../x"),
        Err(r#"Error: refusing to build a credential path from "../x""#.into())
    );
    std::fs::remove_dir_all(&directory).expect("ok");
}

#[test]
fn a_pull_reads_state_keys_and_results_as_the_typescript_does() {
    use super::pull::{self, JiraState, Pulled};
    assert_eq!(pull::jira_project_of("KAN-10"), "KAN");
    assert_eq!(pull::jira_project_of("KAN"), "KA");
    assert_eq!(
        JiraState::read(Some(
            r#"{"key":"KAN-1","id":"7","sync":true,"pullPending":true}"#
        )),
        JiraState {
            key: Some("KAN-1".into()),
            id: Some("7".into()),
            sync: true,
            pull_pending: true
        }
    );
    assert_eq!(
        JiraState::read(Some(r#"{"pullPending":"yes"}"#)),
        JiraState::read(None)
    );
    let problem = |text: &str| Pulled {
        problem: Some(text.into()),
        ..Pulled::default()
    };
    let combined = pull::combine(vec![
        Pulled {
            comments: 2,
            edits: 1,
            attachments: 1,
            skipped: 1,
            problem: None,
        },
        problem("a"),
        problem("b"),
        problem("a"),
    ]);
    assert_eq!(
        (
            combined.comments,
            combined.edits,
            combined.attachments,
            combined.skipped
        ),
        (2, 1, 1, 1)
    );
    assert_eq!(combined.problem.as_deref(), Some("a\nb"));
    assert_eq!(pull::combine(vec![Pulled::default()]).problem, None);
    assert_eq!(
        client::form_encode(r#"project = "KAN" AND x"#),
        "project+%3D+%22KAN%22+AND+x"
    );
    assert_eq!(client::form_encode("a,b*-._~"), "a%2Cb*-._%7E");
}

#[test]
fn a_token_is_stored_cleared_and_moved_onto_its_connection_as_credentials_ts_does() {
    let directory = std::env::temp_dir().join(format!("eo-jira-rekey-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&directory);
    let keychain = |available: bool| eo_core::link::Keychain {
        scheme: "linux",
        v10: None,
        v11: Some("AAECAwQFBgcICQoLDA0ODw==".into()),
        backend: "gnome_libsecret".into(),
        available,
    };
    let credentials = credentials::Credentials {
        directory: directory.clone(),
        crypt: eo_core::ported::secrets::OsCrypt::from_keychain(&keychain(true)),
    };
    assert_eq!(credentials.store("repo-1", "one"), Ok(Ok(())));
    assert_eq!(credentials.store("repo-2", "two"), Ok(Ok(())));
    assert_eq!(credentials.store("site-2", "kept"), Ok(Ok(())));
    assert_eq!(credentials.has("repo-1"), Ok(true));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(directory.join("jira-repo-1.bin"))
            .expect("ok")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    // One moved; one whose connection already has a token keeps that token, and both repository
    // files go; one with no file is skipped.
    let pairs = [
        ("repo-1".to_owned(), "site-1".to_owned()),
        ("repo-2".to_owned(), "site-2".to_owned()),
        ("repo-3".to_owned(), "site-3".to_owned()),
    ];
    assert_eq!(credentials.rekey(&pairs), Ok(1));
    assert_eq!(credentials.read("site-1"), Ok(Some("one".into())));
    assert_eq!(credentials.read("site-2"), Ok(Some("kept".into())));
    assert_eq!(credentials.has("repo-1"), Ok(false));
    assert_eq!(credentials.has("repo-2"), Ok(false));
    assert_eq!(credentials.clear("site-1"), Ok(()));
    assert_eq!(credentials.clear("site-1"), Ok(()));
    assert_eq!(credentials.has("site-1"), Ok(false));
    // No keychain: nothing is stored, and saying so is the answer rather than a throw.
    let locked = credentials::Credentials {
        directory: directory.clone(),
        crypt: eo_core::ported::secrets::OsCrypt::from_keychain(&keychain(false)),
    };
    assert_eq!(
        locked.store("site-4", "x"),
        Ok(Err(credentials::NO_KEYCHAIN.to_owned()))
    );
    std::fs::remove_dir_all(&directory).expect("ok");
}

#[test]
fn only_whole_pairs_are_read_from_the_legacy_owners_setting() {
    assert_eq!(super::legacy_token_owners(None), Vec::new());
    assert_eq!(super::legacy_token_owners(Some(&json!({}))), Vec::new());
    assert_eq!(
        super::legacy_token_owners(Some(&json!([
            { "repositoryId": "r1", "connectionId": "c1" },
            { "repositoryId": "", "connectionId": "c2" },
            { "repositoryId": "r3" },
            null,
            { "repositoryId": 4, "connectionId": "c4" },
        ]))),
        vec![("r1".to_owned(), "c1".to_owned())]
    );
}
