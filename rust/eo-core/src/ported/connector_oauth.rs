//! `runConnectorOAuth` (`apps/desktop/src/main/connectors/oauth.ts`), ported for
//! `connectors:connectOAuth` (rust/W8.md LE-1): the provider's authorize URL opened in the
//! person's browser, its redirect received on a loopback listener started for the purpose (RFC
//! 8252), and the code exchanged for an access token. A public client: PKCE (S256) on every flow,
//! no client secret.
//!
//! Refuses, never fails: every way this ends without a token is a sentence for beside the Connect
//! button, the TypeScript's own. One deadline covers the whole flow, the token exchange included,
//! and the listener is closed on every path.

use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

use base64::Engine as _;
use reqwest::Url;
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::Instant;

/// Five minutes: the TypeScript's `DEFAULT_TIMEOUT_MS`.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(5 * 60);

const TOKEN_ENDPOINT_TIMEOUT: &str =
    "The provider took the sign-in and then did not answer, so EO stopped waiting for the token.";
const NOT_THE_JSON_EO_ASKED_FOR: &str =
    "The provider's answer was not the JSON EO asked for, so there was no token to store.";
const NOT_COMPLETED: &str =
    "The sign-in was not completed in five minutes, so EO stopped waiting for it.";

/// How the authorize URL reaches the person's browser: `platform.openExternal`.
pub type Open =
    Box<dyn FnOnce(String) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send>> + Send>;

/// What `runConnectorOAuth` needs: the connector's `oauth` (`authorizeUrl`, `tokenUrl`,
/// `clientId`, `scopes`), the browser, and the deadline.
pub struct Flow {
    pub oauth: Value,
    pub open: Open,
    pub timeout: Duration,
}

/// A code verifier or a state: base64url without padding of fresh random bytes (RFC 7636 §4.1);
/// `None` on a platform this has no random source for.
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
pub fn random_url_safe(bytes: usize) -> Option<String> {
    let drawn: Vec<u8> = (0..bytes).map(|_| rand::random::<u8>()).collect();
    Some(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(drawn))
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
pub fn random_url_safe(_bytes: usize) -> Option<String> {
    None
}

/// `codeChallengeFor`: S256.
pub fn code_challenge_for(verifier: &str) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

/// `closingPage`.
fn closing_page(heading: &str, detail: &str) -> String {
    format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>{heading}</title></head><body style=\"font-family: system-ui, sans-serif; padding: 3rem; max-width: 34rem;\"><h1 style=\"font-size: 1.25rem;\">{heading}</h1><p>{detail}</p></body></html>"
    )
}

fn text<'a>(oauth: &'a Value, key: &str) -> &'a str {
    oauth.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// `searchParams.set(name, value)`: the first pair of that name replaced and the rest dropped, or
/// the pair appended.
fn set_param(pairs: &mut Vec<(String, String)>, name: &str, value: &str) {
    match pairs.iter().position(|(key, _)| key == name) {
        Some(at) => {
            pairs[at].1 = value.to_owned();
            let mut index = 0;
            pairs.retain(|(key, _)| {
                index += 1;
                index - 1 == at || key != name
            });
        }
        None => pairs.push((name.to_owned(), value.to_owned())),
    }
}

/// The authorize URL the browser is sent to, or the refusal for one that is not a URL.
pub fn authorize_url(
    oauth: &Value,
    redirect_uri: &str,
    state: &str,
    challenge: &str,
) -> Result<Url, String> {
    let authorize_url = text(oauth, "authorizeUrl");
    let mut url = Url::parse(authorize_url).map_err(|_| {
        format!("\"{authorize_url}\" is not a URL EO can open, so the sign-in was not started.")
    })?;
    let mut pairs: Vec<(String, String)> = url.query_pairs().into_owned().collect();
    set_param(&mut pairs, "response_type", "code");
    set_param(&mut pairs, "client_id", text(oauth, "clientId"));
    set_param(&mut pairs, "redirect_uri", redirect_uri);
    set_param(&mut pairs, "state", state);
    set_param(&mut pairs, "code_challenge", challenge);
    set_param(&mut pairs, "code_challenge_method", "S256");
    let scopes: Vec<&str> = oauth
        .get("scopes")
        .and_then(Value::as_array)
        .map(|scopes| scopes.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    if !scopes.is_empty() {
        set_param(&mut pairs, "scope", &scopes.join(" "));
    }
    url.query_pairs_mut().clear().extend_pairs(pairs);
    Ok(url)
}

/// `runConnectorOAuth(flow)`: the access token, or why there is none.
pub async fn run(flow: Flow) -> Result<String, String> {
    let deadline = Instant::now() + flow.timeout;
    let (Some(state), Some(verifier)) = (random_url_safe(24), random_url_safe(32)) else {
        return Err(
            "EO could not open a local port to receive the sign-in, so the flow was not started."
                .into(),
        );
    };
    // Loopback by address: the redirect names the socket bound.
    let Ok(listener) = TcpListener::bind(("127.0.0.1", 0)).await else {
        return Err(
            "EO could not open a local port to receive the sign-in, so the flow was not started."
                .into(),
        );
    };
    let Ok(port) = listener.local_addr().map(|address| address.port()) else {
        return Err(
            "EO could not open a local port to receive the sign-in, so the flow was not started."
                .into(),
        );
    };
    let redirect_uri = format!("http://127.0.0.1:{port}/callback");
    let authorize = authorize_url(
        &flow.oauth,
        &redirect_uri,
        &state,
        &code_challenge_for(&verifier),
    )?;
    if (flow.open)(authorize.as_str().to_owned()).await.is_err() {
        return Err("EO could not open your browser, so the sign-in was not started.".into());
    }
    let code = match tokio::time::timeout_at(deadline, callback(&listener, port, &state)).await {
        Ok(answer) => answer?,
        Err(_) => return Err(NOT_COMPLETED.into()),
    };
    // The listener is wanted for one request: closed before the exchange.
    drop(listener);
    exchange(&flow.oauth, &code, &verifier, &redirect_uri, deadline).await
}

/// The listener's requests until one is the callback: the code, or the refusal it carried.
async fn callback(listener: &TcpListener, port: u16, state: &str) -> Result<String, String> {
    loop {
        let Ok((mut stream, _)) = listener.accept().await else {
            continue;
        };
        let Some(target) = request_target(&mut stream).await else {
            continue;
        };
        let Ok(url) =
            Url::parse(&format!("http://127.0.0.1:{port}")).and_then(|base| base.join(&target))
        else {
            respond(&mut stream, 404, "text/plain; charset=utf-8", "Not found").await;
            continue;
        };
        if url.path() != "/callback" {
            respond(&mut stream, 404, "text/plain; charset=utf-8", "Not found").await;
            continue;
        }
        let param = |name: &str| {
            url.query_pairs()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.into_owned())
        };
        let refusal = if let Some(error) = param("error") {
            Some(format!("The provider refused the sign-in: {error}."))
        } else if param("state").as_deref() != Some(state) {
            Some("That sign-in did not belong to the request EO made, so it was ignored.".into())
        } else if param("code").is_none() {
            Some("The provider came back without an authorization code.".into())
        } else {
            None
        };
        if let Some(reason) = refusal {
            let page = closing_page("Sign-in did not finish", &reason);
            respond(&mut stream, 400, "text/html; charset=utf-8", &page).await;
            return Err(reason);
        }
        let page = closing_page(
            "You are signed in",
            "EO has what it needs. You can close this tab and go back to the app.",
        );
        respond(&mut stream, 200, "text/html; charset=utf-8", &page).await;
        return Ok(param("code").unwrap_or_default());
    }
}

/// The request line's target, read off a request's head; `None` for one that is not HTTP or
/// stalls.
async fn request_target(stream: &mut TcpStream) -> Option<String> {
    let mut head = Vec::new();
    let mut chunk = [0_u8; 4096];
    while !head.windows(4).any(|window| window == b"\r\n\r\n") {
        let read = tokio::time::timeout(Duration::from_secs(10), stream.read(&mut chunk))
            .await
            .ok()?
            .ok()?;
        if read == 0 || head.len() > 64 * 1024 {
            return None;
        }
        head.extend_from_slice(&chunk[..read]);
    }
    let line = String::from_utf8_lossy(&head).lines().next()?.to_owned();
    let mut parts = line.split(' ');
    let (_method, target) = (parts.next()?, parts.next()?);
    Some(target.to_owned())
}

async fn respond(stream: &mut TcpStream, status: u16, content_type: &str, body: &str) {
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        _ => "Not Found",
    };
    let response = format!(
        "HTTP/1.1 {status} {reason}\r\ncontent-type: {content_type}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(response.as_bytes()).await;
    let _ = stream.shutdown().await;
}

/// `exchange`: the code for a token, form-encoded and asking for JSON, inside what is left of the
/// deadline, the body included.
async fn exchange(
    oauth: &Value,
    code: &str,
    verifier: &str,
    redirect_uri: &str,
    deadline: Instant,
) -> Result<String, String> {
    if Instant::now() >= deadline {
        return Err(TOKEN_ENDPOINT_TIMEOUT.into());
    }
    let _ = rustls::crypto::ring::default_provider().install_default();
    let Ok(client) = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::limited(20))
        .build()
    else {
        return Err("EO could not reach the provider to finish the sign-in.".into());
    };
    let form = [
        ("grant_type", "authorization_code"),
        ("code", code),
        ("redirect_uri", redirect_uri),
        ("client_id", text(oauth, "clientId")),
        ("code_verifier", verifier),
    ];
    // `new URLSearchParams(form).toString()`: the WHATWG form encoding a URL's query is written
    // in.
    let mut encoded = Url::parse("http://form.invalid/").expect("a constant URL");
    encoded.query_pairs_mut().extend_pairs(form);
    let body = encoded.query().unwrap_or_default().to_owned();
    let request = client
        .post(text(oauth, "tokenUrl"))
        .header("content-type", "application/x-www-form-urlencoded")
        .header("accept", "application/json")
        .body(body);
    let response = match tokio::time::timeout_at(deadline, request.send()).await {
        Err(_) => return Err(TOKEN_ENDPOINT_TIMEOUT.into()),
        // Never the error's own words: the request carries the authorization code.
        Ok(Err(_)) => return Err("EO could not reach the provider to finish the sign-in.".into()),
        Ok(Ok(response)) => response,
    };
    if !response.status().is_success() {
        return Err(format!(
            "The provider refused to issue a token (HTTP {}).",
            response.status().as_u16()
        ));
    }
    let body = match tokio::time::timeout_at(deadline, response.bytes()).await {
        Err(_) => return Err(TOKEN_ENDPOINT_TIMEOUT.into()),
        Ok(Err(_)) => return Err(NOT_THE_JSON_EO_ASKED_FOR.into()),
        Ok(Ok(body)) => body,
    };
    token_of(body.as_ref())
}

/// What the token endpoint's JSON answered: its `access_token`, or the refusal.
fn token_of(body: &[u8]) -> Result<String, String> {
    let Ok(payload) = serde_json::from_slice::<Value>(body) else {
        return Err(NOT_THE_JSON_EO_ASKED_FOR.into());
    };
    if !(payload.is_object() || payload.is_array()) {
        return Err(NOT_THE_JSON_EO_ASKED_FOR.into());
    }
    if let Some(Value::String(error)) = payload.get("error") {
        return Err(format!("The provider refused to issue a token: {error}."));
    }
    match payload.get("access_token") {
        Some(Value::String(token)) if !token.is_empty() => Ok(token.clone()),
        _ => Err("The provider's answer carried no access token.".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::{Arc, Mutex};

    /// A fake provider's token endpoint on loopback: answers each POST with `status` and `body`,
    /// and keeps the form it was sent.
    async fn token_endpoint(status: u16, body: &'static str) -> (String, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.expect("a port");
        let address = format!(
            "http://127.0.0.1:{}/token",
            listener.local_addr().expect("an address").port()
        );
        let forms = Arc::new(Mutex::new(Vec::new()));
        let kept = Arc::clone(&forms);
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let mut seen = Vec::new();
                let mut chunk = [0_u8; 4096];
                loop {
                    let read = stream.read(&mut chunk).await.unwrap_or(0);
                    if read == 0 {
                        break;
                    }
                    seen.extend_from_slice(&chunk[..read]);
                    let text = String::from_utf8_lossy(&seen).to_string();
                    if let Some((head, rest)) = text.split_once("\r\n\r\n") {
                        let length = head
                            .lines()
                            .find_map(|line| {
                                line.to_ascii_lowercase()
                                    .strip_prefix("content-length:")
                                    .map(|n| n.trim().parse::<usize>().unwrap_or(0))
                            })
                            .unwrap_or(0);
                        if rest.len() >= length {
                            kept.lock().expect("forms").push(rest.to_owned());
                            break;
                        }
                    }
                }
                let response = format!(
                    "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(response.as_bytes()).await;
                let _ = stream.shutdown().await;
            }
        });
        (address, forms)
    }

    fn oauth(token_url: &str) -> Value {
        json!({
            "authorizeUrl": "https://provider.example/authorize?prompt=consent&client_id=old",
            "tokenUrl": token_url,
            "clientId": "eo-desktop",
            "scopes": ["read", "write"],
            "tokenSecretName": "TOKEN",
        })
    }

    /// A browser that follows the provider's redirect back with `query`, built from the
    /// authorize URL it was opened on; it keeps that URL.
    fn browser(
        query: impl Fn(&Url) -> String + Send + 'static,
        opened: Arc<Mutex<Option<Url>>>,
    ) -> Open {
        Box::new(move |url: String| {
            Box::pin(async move {
                let url = Url::parse(&url).expect("a URL");
                *opened.lock().expect("opened") = Some(url.clone());
                let redirect = url
                    .query_pairs()
                    .find(|(key, _)| key == "redirect_uri")
                    .map(|(_, value)| value.into_owned())
                    .expect("a redirect");
                let target = format!("{redirect}?{}", query(&url));
                tokio::spawn(async move {
                    let _ = rustls::crypto::ring::default_provider().install_default();
                    let client = reqwest::Client::builder()
                        .no_proxy()
                        .build()
                        .expect("client");
                    let _ = client
                        .get(format!(
                            "{}/elsewhere",
                            redirect.trim_end_matches("/callback")
                        ))
                        .send()
                        .await;
                    let _ = client.get(target).send().await;
                });
                Ok(())
            })
        })
    }

    fn param(url: &Url, name: &str) -> String {
        url.query_pairs()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.into_owned())
            .unwrap_or_default()
    }

    #[tokio::test]
    async fn a_sign_in_ends_with_the_token_the_provider_issued_for_the_verifier() {
        let (token_url, forms) =
            token_endpoint(200, r#"{"access_token":"tok-1","token_type":"bearer"}"#).await;
        let opened = Arc::new(Mutex::new(None));
        let flow = Flow {
            oauth: oauth(&token_url),
            open: browser(
                |url| format!("code=c%2B1&state={}", param(url, "state")),
                Arc::clone(&opened),
            ),
            timeout: Duration::from_secs(20),
        };
        assert_eq!(run(flow).await, Ok("tok-1".to_owned()));
        let opened = opened
            .lock()
            .expect("opened")
            .clone()
            .expect("the browser opened");
        assert_eq!(opened.host_str(), Some("provider.example"));
        assert_eq!(param(&opened, "prompt"), "consent");
        assert_eq!(param(&opened, "client_id"), "eo-desktop");
        assert_eq!(param(&opened, "response_type"), "code");
        assert_eq!(param(&opened, "scope"), "read write");
        assert_eq!(param(&opened, "code_challenge_method"), "S256");
        assert_eq!(
            opened
                .query_pairs()
                .filter(|(key, _)| key == "client_id")
                .count(),
            1
        );
        let form = forms.lock().expect("forms")[0].clone();
        let sent: Vec<(String, String)> = url::form_urlencoded_pairs(&form);
        let field = |name: &str| {
            sent.iter()
                .find(|(key, _)| key == name)
                .map(|(_, v)| v.clone())
                .unwrap_or_default()
        };
        assert_eq!(field("grant_type"), "authorization_code");
        assert_eq!(field("code"), "c+1");
        assert_eq!(field("client_id"), "eo-desktop");
        assert_eq!(field("redirect_uri"), param(&opened, "redirect_uri"));
        // PKCE: the verifier the exchange sent is the one the challenge was made from.
        assert_eq!(
            code_challenge_for(&field("code_verifier")),
            param(&opened, "code_challenge")
        );
    }

    #[tokio::test]
    async fn a_sign_in_that_does_not_finish_is_refused_in_the_typescripts_words() {
        let (token_url, _) = token_endpoint(200, r#"{"access_token":"tok"}"#).await;
        let refused = |query: fn(&Url) -> String| {
            let token_url = token_url.clone();
            async move {
                run(Flow {
                    oauth: oauth(&token_url),
                    open: browser(query, Arc::new(Mutex::new(None))),
                    timeout: Duration::from_secs(20),
                })
                .await
            }
        };
        assert_eq!(
            refused(|_| "error=access_denied".into()).await,
            Err("The provider refused the sign-in: access_denied.".into())
        );
        assert_eq!(
            refused(|_| "code=c&state=forged".into()).await,
            Err("That sign-in did not belong to the request EO made, so it was ignored.".into())
        );
        assert_eq!(
            refused(|url| format!("state={}", param(url, "state"))).await,
            Err("The provider came back without an authorization code.".into())
        );
        // A browser that would not open, and one that never comes back.
        let closed: Open = Box::new(|_| Box::pin(async { Err("no browser".into()) }));
        assert_eq!(
            run(Flow {
                oauth: oauth(&token_url),
                open: closed,
                timeout: Duration::from_secs(20)
            })
            .await,
            Err("EO could not open your browser, so the sign-in was not started.".into())
        );
        let silent: Open = Box::new(|_| Box::pin(async { Ok(()) }));
        assert_eq!(
            run(Flow {
                oauth: oauth(&token_url),
                open: silent,
                timeout: Duration::from_millis(300)
            })
            .await,
            Err(NOT_COMPLETED.into())
        );
        // An authorize URL that is not one.
        let mut bad = oauth(&token_url);
        bad["authorizeUrl"] = json!("not a url");
        let unused: Open = Box::new(|_| Box::pin(async { Ok(()) }));
        assert_eq!(
            run(Flow {
                oauth: bad,
                open: unused,
                timeout: Duration::from_secs(5)
            })
            .await,
            Err("\"not a url\" is not a URL EO can open, so the sign-in was not started.".into())
        );
    }

    #[tokio::test]
    async fn a_token_endpoint_that_refuses_is_said_as_it_refused() {
        for (status, body, said) in [
            (
                400,
                r#"{"error":"invalid_grant"}"#,
                "The provider refused to issue a token (HTTP 400).",
            ),
            (
                200,
                r#"{"error":"invalid_grant"}"#,
                "The provider refused to issue a token: invalid_grant.",
            ),
            (
                200,
                r#"{"access_token":""}"#,
                "The provider's answer carried no access token.",
            ),
            (200, "access_token=x", NOT_THE_JSON_EO_ASKED_FOR),
            (200, "7", NOT_THE_JSON_EO_ASKED_FOR),
        ] {
            let (token_url, _) = token_endpoint(status, body).await;
            let flow = Flow {
                oauth: oauth(&token_url),
                open: browser(
                    |url| format!("code=c&state={}", param(url, "state")),
                    Arc::new(Mutex::new(None)),
                ),
                timeout: Duration::from_secs(20),
            };
            assert_eq!(run(flow).await, Err(said.to_owned()), "{body}");
        }
        assert_eq!(
            exchange(
                &oauth("http://127.0.0.1:9/token"),
                "c",
                "v",
                "r",
                Instant::now() + Duration::from_secs(5)
            )
            .await,
            Err("EO could not reach the provider to finish the sign-in.".into())
        );
    }

    #[test]
    fn set_replaces_the_first_of_a_name_and_drops_the_rest() {
        let mut pairs = vec![
            ("a".to_owned(), "1".to_owned()),
            ("b".to_owned(), "2".to_owned()),
            ("a".to_owned(), "3".to_owned()),
        ];
        set_param(&mut pairs, "a", "x");
        set_param(&mut pairs, "c", "y");
        assert_eq!(
            pairs,
            vec![
                ("a".to_owned(), "x".to_owned()),
                ("b".to_owned(), "2".to_owned()),
                ("c".to_owned(), "y".to_owned()),
            ]
        );
    }

    mod url {
        /// A form body read back into its pairs.
        pub fn form_urlencoded_pairs(body: &str) -> Vec<(String, String)> {
            reqwest::Url::parse(&format!("http://x/?{body}"))
                .expect("a body")
                .query_pairs()
                .into_owned()
                .collect()
        }
    }
}
