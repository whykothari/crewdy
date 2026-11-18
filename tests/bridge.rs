//! Runs the real bridge over HTTP against mock bots.

use axum::http::HeaderMap;
use axum::{Router, extract::State, routing::post};
use base64::Engine;
use base64::prelude::{BASE64_STANDARD, BASE64_URL_SAFE_NO_PAD as URL_SAFE};
use crewdy::Result;
use crewdy::bridge::{
    DOT, DOT_HOST, GROK, GROK_HOST, Hub, Intro, Reply, Routine, new_bot_id, open_tunnel,
    picture_type, serve,
};
use hmac::{Hmac, KeyInit, Mac};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::net::TcpListener;
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const VERIFIER: &str = "a-long-enough-verifier-for-the-pkce-check-1234";
const REDIRECT: &str = "http://client.test/callback";
const KEY: [u8; 32] = [7; 32];

type Calls = Arc<Mutex<Vec<(HeaderMap, Value)>>>;

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .max_redirects(0)
        .http_status_as_error(false)
        .build()
        .new_agent()
}

fn start_with_intros(routine: Routine) -> (Arc<Hub>, String, Receiver<Reply>, Receiver<Intro>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let (sender, replies) = channel();
    let (introduce, intros) = channel();
    let hub = Arc::new(Hub::new(base.clone(), sender, introduce, routine));
    let served = hub.clone();
    std::thread::spawn(move || serve(listener, served, None));
    (hub, base, replies, intros)
}

fn start(routine: Routine) -> (Arc<Hub>, String, Receiver<Reply>) {
    let (hub, base, replies, _) = start_with_intros(routine);
    (hub, base, replies)
}

fn no_routine() -> Routine {
    Box::new(|_| None)
}

/// A bot's callback. It checks each signature and answers verification challenges.
fn mock_bot(answer_challenge: bool) -> (String, Calls) {
    async fn receive(
        State((calls, answer)): State<(Calls, bool)>,
        headers: HeaderMap,
        body: String,
    ) -> String {
        let signed = format!(
            "{}.{}.{body}",
            headers["webhook-id"].to_str().unwrap(),
            headers["webhook-timestamp"].to_str().unwrap()
        );
        let mut mac = Hmac::<Sha256>::new_from_slice(&KEY).unwrap();
        mac.update(signed.as_bytes());
        let expected = format!("v1,{}", BASE64_STANDARD.encode(mac.finalize().into_bytes()));
        assert_eq!(headers["webhook-signature"].to_str().unwrap(), expected);
        let value: Value = serde_json::from_str(&body).unwrap();
        calls.lock().unwrap().push((headers, value.clone()));
        if answer {
            json!({ "challenge": value["challenge"] }).to_string()
        } else {
            json!({ "challenge": "wrong" }).to_string()
        }
    }
    mock_server(
        Router::new().route("/hook", post(receive)),
        answer_challenge,
    )
}

fn mock_routine() -> (String, Calls) {
    async fn receive(
        State((calls, _)): State<(Calls, bool)>,
        headers: HeaderMap,
        body: String,
    ) -> &'static str {
        let value = serde_json::from_str(&body).unwrap();
        calls.lock().unwrap().push((headers, value));
        "started"
    }
    mock_server(Router::new().route("/hook", post(receive)), true)
}

fn mock_server(router: Router<(Calls, bool)>, flag: bool) -> (String, Calls) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let url = format!("http://{}/hook", listener.local_addr().unwrap());
    let calls = Calls::default();
    let app = router.with_state((calls.clone(), flag));
    std::thread::spawn(move || {
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let listener = tokio::net::TcpListener::from_std(listener).unwrap();
                axum::serve(listener, app).await.unwrap();
            });
    });
    (url, calls)
}

fn pairing_code(prompt: &str) -> String {
    let after = prompt.split("pairing code ").nth(1).unwrap();
    after.split_whitespace().next().unwrap().to_string()
}

fn json_of(mut response: ureq::http::Response<ureq::Body>) -> Value {
    response.body_mut().read_json().unwrap()
}

fn authorize_url(base: &str, client: &str) -> String {
    let challenge = URL_SAFE.encode(Sha256::digest(VERIFIER));
    format!(
        "{base}/authorize?response_type=code&client_id={client}&redirect_uri={REDIRECT}\
         &code_challenge={challenge}&code_challenge_method=S256&state=s%201&resource={base}/mcp"
    )
}

fn register(base: &str) -> String {
    let body = json!({ "redirect_uris": [REDIRECT] }).to_string();
    let response = agent()
        .post(format!("{base}/register"))
        .header("Content-Type", "application/json")
        .send(body)
        .unwrap();
    assert_eq!(response.status(), 201);
    json_of(response)["client_id"].as_str().unwrap().to_string()
}

fn approve(base: &str, client: &str, code: &str) -> ureq::http::Response<ureq::Body> {
    agent()
        .post(authorize_url(base, client))
        .send_form([("pairing", code)])
        .unwrap()
}

fn auth_code(response: &ureq::http::Response<ureq::Body>, base: &str) -> String {
    assert_eq!(response.status(), 303);
    let target = response.headers()["location"].to_str().unwrap();
    assert!(target.starts_with(REDIRECT));
    assert!(target.contains("state=s%201"));
    assert!(target.contains(&format!(
        "iss={}",
        base.replace(':', "%3A").replace('/', "%2F")
    )));
    let query = target.split("code=").nth(1).unwrap();
    query.split('&').next().unwrap().to_string()
}

fn redeem(
    base: &str,
    client: &str,
    code: &str,
    verifier: &str,
) -> ureq::http::Response<ureq::Body> {
    agent()
        .post(format!("{base}/token"))
        .send_form([
            ("grant_type", "authorization_code"),
            ("code", code),
            ("code_verifier", verifier),
            ("redirect_uri", REDIRECT),
            ("client_id", client),
            ("resource", &format!("{base}/mcp")),
        ])
        .unwrap()
}

fn connect(hub: &Hub, base: &str, bot: &str) -> String {
    let client = register(base);
    let page = agent().get(authorize_url(base, &client)).call().unwrap();
    assert_eq!(page.status(), 200);
    let host = if bot == GROK { GROK_HOST } else { DOT_HOST };
    let approved = approve(base, &client, &pairing_code(&hub.pair(bot, host)));
    let code = auth_code(&approved, base);
    json_of(redeem(base, &client, &code, VERIFIER))["access_token"]
        .as_str()
        .unwrap()
        .to_string()
}

fn rpc(base: &str, token: &str, method: &str, params: Value) -> Value {
    let body = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
    json_of(
        agent()
            .post(format!("{base}/mcp"))
            .header("Authorization", format!("Bearer {token}"))
            .header("Content-Type", "application/json")
            .send(body.to_string())
            .unwrap(),
    )
}

fn tool(base: &str, token: &str, name: &str, arguments: Value) -> Value {
    let params = json!({ "name": name, "arguments": arguments });
    rpc(base, token, "tools/call", params)["result"].clone()
}

fn subscribe(base: &str, token: &str, url: &str) -> Value {
    let secret = format!("whsec_{}", BASE64_STANDARD.encode(KEY));
    let delivery = json!({ "mode": "webhook", "url": url, "secret": secret });
    let params = json!({ "name": "crewdy.prompt_available", "arguments": {}, "delivery": delivery, "cursor": null });
    rpc(base, token, "events/subscribe", params)
}

fn answer_the_prompt(base: &str, token: &str, replies: &Receiver<Reply>, bot: &str) {
    let next = tool(base, token, "crewdy_next_prompt", json!({}));
    assert_eq!(next["isError"], false);
    assert_eq!(next["structuredContent"]["prompt"], "Check the launch list");
    let id = next["structuredContent"]["id"].clone();
    let sent = tool(
        base,
        token,
        "crewdy_reply",
        json!({ "id": id, "text": "It is done", "choices": ["Ship it", " ", "Wait  a\nday"] }),
    );
    assert_eq!(sent["isError"], false);
    let reply = replies.recv_timeout(Duration::from_secs(2)).unwrap();
    assert_eq!(
        (reply.bot.as_str(), reply.text.as_str()),
        (bot, "It is done")
    );
    assert_eq!(reply.choices, ["Ship it", "Wait a day"]);
    let again = tool(base, token, "crewdy_next_prompt", json!({}));
    assert_eq!(again["structuredContent"]["id"], Value::Null);
}

#[test]
fn dot_wakes_by_signed_event_and_replies() {
    let (hub, base, replies) = start(no_routine());
    let token = connect(&hub, &base, DOT);
    let discovered = rpc(&base, &token, "server/discover", json!({}));
    assert_eq!(discovered["result"]["resultType"], "complete");
    assert!(discovered["result"]["capabilities"]["events"].is_object());
    let events = rpc(&base, &token, "events/list", json!({}));
    assert_eq!(events["result"]["events"][0]["delivery"][0], "webhook");
    let (url, calls) = mock_bot(true);
    let subscribed = subscribe(&base, &token, &url);
    let id = subscribed["result"]["id"].as_str().unwrap().to_string();
    assert!(
        subscribed["result"]["refreshBefore"]
            .as_str()
            .unwrap()
            .ends_with('Z')
    );
    assert_eq!(subscribe(&base, &token, &url)["result"]["id"], id.as_str());

    hub.ask(DOT, "Check the launch list").unwrap();

    let calls = calls.lock().unwrap();
    let (headers, event) = calls.last().unwrap();
    assert_eq!(calls[0].1["type"], "verification");
    assert_eq!(event["name"], "crewdy.prompt_available");
    assert_eq!(headers["webhook-id"], event["eventId"].as_str().unwrap());
    assert_eq!(headers["x-mcp-subscription-id"], id.as_str());
    drop(calls);
    answer_the_prompt(&base, &token, &replies, DOT);
}

#[test]
fn grok_bot_wakes_by_routine_webhook_and_replies() {
    let (url, calls) = mock_routine();
    let (hub, base, replies) = start(Box::new(move |bot| {
        (bot == GROK).then(|| (url.clone(), "routine-key".to_string()))
    }));
    let token = connect(&hub, &base, GROK);

    hub.ask(GROK, "Check the launch list").unwrap();

    let calls = calls.lock().unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].0["authorization"], "Bearer routine-key");
    assert!(calls[0].1["id"].is_string());
    drop(calls);
    answer_the_prompt(&base, &token, &replies, GROK);
}

#[test]
fn a_bot_sees_and_answers_only_its_own_prompts() {
    let (url, _) = mock_bot(true);
    let (hub, base, replies) = start(no_routine());
    let (dot, grok) = (connect(&hub, &base, DOT), connect(&hub, &base, GROK));
    subscribe(&base, &dot, &url);
    hub.ask(DOT, "Private to Dot").unwrap();
    let dot_view = tool(&base, &dot, "crewdy_next_prompt", json!({}));
    let id = dot_view["structuredContent"]["id"].clone();
    assert!(id.is_string());
    let grok_view = tool(&base, &grok, "crewdy_next_prompt", json!({}));
    assert_eq!(grok_view["structuredContent"]["id"], Value::Null);
    let stolen = tool(
        &base,
        &grok,
        "crewdy_reply",
        json!({ "id": id, "text": "Not mine" }),
    );
    assert_eq!(stolen["isError"], true);
    assert!(replies.try_recv().is_err());
}

#[test]
fn the_tunnel_port_does_not_serve_the_setup_page() {
    let (_hub, base, _replies) = start(no_routine());
    assert_eq!(
        agent().get(format!("{base}/")).call().unwrap().status(),
        404
    );
}

#[test]
fn connection_status_follows_sign_in_and_subscription() {
    let (hub, base, _replies) = start(no_routine());
    assert_eq!(hub.connection(DOT), (false, false));
    let token = connect(&hub, &base, DOT);
    assert_eq!(hub.connection(DOT), (true, false));
    let (url, _) = mock_bot(true);
    subscribe(&base, &token, &url);
    assert_eq!(hub.connection(DOT), (true, true));
    assert_eq!(hub.connection(GROK), (false, false));
}

#[test]
fn a_prompt_for_an_unconnected_bot_fails() -> Result<()> {
    let (hub, _, _replies) = start(no_routine());
    let error = hub.ask(DOT, "Hello").err().ok_or("expected an error")?;
    assert_eq!(error.to_string(), "NOVA is not connected");
    Ok(())
}

#[test]
fn a_connector_probe_with_no_token_gets_the_sign_in_challenge() {
    let (_hub, base, _replies) = start(no_routine());
    let get = agent().get(format!("{base}/mcp")).call().unwrap();
    let empty_post = agent().post(format!("{base}/mcp")).send("").unwrap();
    for response in [get, empty_post] {
        assert_eq!(response.status(), 401);
        assert!(
            response.headers()["www-authenticate"]
                .to_str()
                .unwrap()
                .contains("resource_metadata=")
        );
    }
}

#[test]
fn register_accepts_app_and_loopback_callbacks_but_not_scripts() {
    let (_hub, base, _replies) = start(no_routine());
    let status = |uri: &str| {
        agent()
            .post(format!("{base}/register"))
            .header("Content-Type", "application/json")
            .send(json!({ "redirect_uris": [uri] }).to_string())
            .unwrap()
            .status()
    };
    for good in [
        "cursor://anysphere.cursor-mcp/oauth/callback",
        "http://localhost:3118/callback",
        "http://127.0.0.1:8080/cb",
        "https://grok.com/oauth/callback",
    ] {
        assert_eq!(status(good), 201, "{good}");
    }
    for bad in ["javascript://x", "file:///etc/passwd", "no-scheme"] {
        assert_eq!(status(bad), 400, "{bad}");
    }
}

#[test]
fn a_client_from_before_a_restart_can_still_sign_in() {
    let (_old, old_base, _replies) = start(no_routine());
    let callback = "cursor://anysphere.cursor-mcp/oauth/callback";
    let response = agent()
        .post(format!("{old_base}/register"))
        .header("Content-Type", "application/json")
        .send(json!({ "redirect_uris": [callback] }).to_string())
        .unwrap();
    let client: Value = serde_json::from_reader(response.into_body().into_reader()).unwrap();
    let client_id = client["client_id"].as_str().unwrap();
    let (_new, base, _replies) = start(no_routine());
    let page = |redirect: &str| {
        agent()
            .get(format!("{base}/authorize"))
            .query("client_id", client_id)
            .query("redirect_uri", redirect)
            .query("code_challenge", "abc")
            .query("code_challenge_method", "S256")
            .call()
            .unwrap()
            .status()
    };
    assert_eq!(page(callback), 200);
    assert_eq!(page("https://other.test/callback"), 400);
}

#[test]
fn the_request_log_shows_each_request_with_no_secrets() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let log = std::env::temp_dir().join(format!("crewdy-log-test-{}", std::process::id()));
    let _ = std::fs::remove_file(&log);
    let (sender, _replies) = channel();
    let (introduce, _intros) = channel();
    let hub = Arc::new(Hub::new(base.clone(), sender, introduce, no_routine()));
    let path = log.clone();
    std::thread::spawn(move || serve(listener, hub, Some(path)));
    agent()
        .get(format!("{base}/authorize?code_challenge=secret"))
        .header("User-Agent", "Cursor/1.0.0")
        .call()
        .unwrap();
    let text = std::fs::read_to_string(&log).unwrap();
    assert!(text.contains("GET /authorize "), "{text}");
    assert!(text.contains("Cursor/1.0.0"), "{text}");
    assert!(!text.contains("secret"), "{text}");
    std::fs::remove_file(&log).unwrap();
}

#[test]
fn sign_in_refuses_bad_tokens_codes_and_verifiers() {
    let (hub, base, _replies) = start(no_routine());
    let response = agent()
        .post(format!("{base}/mcp"))
        .header("Content-Type", "application/json")
        .send(r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#)
        .unwrap();
    assert_eq!(response.status(), 401);
    let challenge = response.headers()["www-authenticate"].to_str().unwrap();
    let metadata_url = challenge.split('"').nth(1).unwrap();
    let metadata = json_of(agent().get(metadata_url).call().unwrap());
    assert_eq!(metadata["resource"], format!("{base}/mcp"));
    let issuer = metadata["authorization_servers"][0].as_str().unwrap();
    let server = json_of(
        agent()
            .get(format!("{issuer}/.well-known/oauth-authorization-server"))
            .call()
            .unwrap(),
    );
    assert_eq!(server["issuer"], issuer);
    assert_eq!(server["code_challenge_methods_supported"][0], "S256");

    let client = register(&base);
    assert_eq!(approve(&base, &client, "wrong-code").status(), 403);
    let code = pairing_code(&hub.pair(DOT, DOT_HOST));
    let approved = approve(&base, &client, &code);
    assert_eq!(approve(&base, &client, &code).status(), 403);
    let auth = auth_code(&approved, &base);
    assert_eq!(
        redeem(&base, &client, &auth, "wrong-verifier").status(),
        400
    );
    assert_eq!(redeem(&base, &client, &auth, VERIFIER).status(), 400);
    let unknown = agent()
        .get(authorize_url(&base, "unknown-client"))
        .call()
        .unwrap();
    assert_eq!(unknown.status(), 400);
}

#[test]
fn refresh_rotates_and_the_old_token_stops_working() {
    let (hub, base, _replies) = start(no_routine());
    let client = register(&base);
    let approved = approve(&base, &client, &pairing_code(&hub.pair(DOT, DOT_HOST)));
    let tokens = json_of(redeem(
        &base,
        &client,
        &auth_code(&approved, &base),
        VERIFIER,
    ));
    let refresh = tokens["refresh_token"].as_str().unwrap();
    let send = || {
        agent()
            .post(format!("{base}/token"))
            .send_form([("grant_type", "refresh_token"), ("refresh_token", refresh)])
            .unwrap()
            .status()
    };
    assert_eq!(send(), 200);
    assert_eq!(send(), 400);
}

#[test]
fn a_callback_that_fails_the_challenge_is_refused() {
    let (hub, base, _replies) = start(no_routine());
    let token = connect(&hub, &base, DOT);
    let (url, _) = mock_bot(false);
    let answer = subscribe(&base, &token, &url);
    assert_eq!(answer["error"]["code"], -32015);
    assert_eq!(answer["error"]["data"]["reason"], "challenge_failed");
    assert!(hub.ask(DOT, "Hello").is_err());
}

#[test]
#[ignore = "opens a real public tunnel"]
fn a_real_tunnel_reaches_the_bridge() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (mut tunnel, address) = open_tunnel(port).unwrap();
    let (sender, _replies) = channel();
    let (introduce, _intros) = channel();
    let hub = Arc::new(Hub::new(address.clone(), sender, introduce, no_routine()));
    std::thread::spawn(move || serve(listener, hub, None));
    let url = format!("{address}/.well-known/oauth-protected-resource/mcp");
    // A lookup before Cloudflare publishes the name is cached as a failure.
    std::thread::sleep(Duration::from_secs(15));
    let mut last = 0;
    for _ in 0..30 {
        if let Ok(response) = agent().get(&url).call() {
            last = response.status().as_u16();
            if last == 200 {
                let metadata = json_of(response);
                assert_eq!(metadata["resource"], format!("{address}/mcp"));
                break;
            }
        }
        std::thread::sleep(Duration::from_secs(2));
    }
    let _ = tunnel.kill();
    assert_eq!(last, 200);
}

#[test]
fn a_new_bot_signs_in_and_introduces_itself() {
    let (hub, base, _replies, intros) = start_with_intros(no_routine());
    let bot = new_bot_id();
    assert!(bot.starts_with("BOT") && bot.chars().all(|c| c.is_ascii_alphanumeric()));
    assert!(hub.pair(&bot, DOT_HOST).contains("crewdy_introduce"));
    let token = connect(&hub, &base, &bot);
    let sent = tool(
        &base,
        &token,
        "crewdy_introduce",
        json!({ "name": "  Miss\tNova ", "picture_url": "https://example.com/nova.png" }),
    );
    assert_eq!(sent["isError"], false);
    let intro = intros.recv_timeout(Duration::from_secs(2)).unwrap();
    assert_eq!(
        (
            intro.bot.as_str(),
            intro.name.as_str(),
            intro.picture.as_deref()
        ),
        (
            bot.as_str(),
            "Miss Nova",
            Some("https://example.com/nova.png")
        )
    );
    for bad in [
        json!({ "name": "" }),
        json!({ "name": "Nova", "picture_url": "http://example.com/nova.png" }),
    ] {
        assert_eq!(
            tool(&base, &token, "crewdy_introduce", bad)["isError"],
            true
        );
    }
    assert!(intros.try_recv().is_err());
}

#[test]
fn bots_on_one_sign_in_each_get_their_own_prompts() {
    let (url, _) = mock_routine();
    let routine: Routine = Box::new(move |_| Some((url.clone(), "key".into())));
    let (hub, base, replies, intros) = start_with_intros(routine);
    let (first, second) = (new_bot_id(), new_bot_id());
    let token = connect(&hub, &base, &first);
    let code = pairing_code(&hub.pair(&second, GROK_HOST));
    let introduce = |arguments: Value| tool(&base, &token, "crewdy_introduce", arguments);
    let joined = introduce(json!({ "name": "Domino", "pairing_code": code, "bot": second }));
    assert_eq!(joined["structuredContent"]["bot"], second.as_str());
    assert_eq!(
        intros.recv_timeout(Duration::from_secs(2)).unwrap().bot,
        second
    );
    assert_eq!(
        introduce(json!({ "name": "Again", "pairing_code": code }))["isError"],
        true
    );

    let next = |bot: Option<&str>| {
        let arguments = bot.map_or(json!({}), |bot| json!({ "bot": bot }));
        tool(&base, &token, "crewdy_next_prompt", arguments)
    };
    assert_eq!(next(None)["isError"], true);
    hub.ask(&second, "For the second bot").unwrap();
    assert_eq!(next(Some(&first))["structuredContent"]["id"], Value::Null);
    let open = next(Some(&second));
    assert_eq!(open["structuredContent"]["prompt"], "For the second bot");
    let id = open["structuredContent"]["id"].clone();
    tool(
        &base,
        &token,
        "crewdy_reply",
        json!({ "id": id, "text": "Done" }),
    );
    assert_eq!(
        replies.recv_timeout(Duration::from_secs(2)).unwrap().bot,
        second
    );

    let other = connect(&hub, &base, DOT);
    let foreign = tool(
        &base,
        &other,
        "crewdy_next_prompt",
        json!({ "bot": second }),
    );
    assert_eq!(foreign["isError"], true);
    assert!(hub.connection(&second).0);
}

#[test]
fn one_setup_prompt_adds_many_new_bots() {
    let (hub, base, _replies, intros) = start_with_intros(no_routine());
    let prompt = hub.invite(GROK_HOST);
    assert!(prompt.contains("YOUR_BOT_ID") && !prompt.contains("BOT0"));
    let code = pairing_code(&prompt);
    let sign_in = || {
        let client = register(&base);
        let approved = approve(&base, &client, &code);
        let auth = auth_code(&approved, &base);
        json_of(redeem(&base, &client, &auth, VERIFIER))["access_token"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let token = sign_in();
    let introduce = |token: &str, arguments: Value| {
        tool(&base, token, "crewdy_introduce", arguments)["structuredContent"]["bot"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let first = introduce(&token, json!({ "name": "Rex", "pairing_code": code }));
    let second = introduce(&token, json!({ "name": "Max", "pairing_code": code }));
    assert_ne!(first, second);
    let again = introduce(
        &token,
        json!({ "name": "Rex", "pairing_code": code, "bot": first }),
    );
    assert_eq!(again, first);
    let other_account = introduce(&sign_in(), json!({ "name": "Ace", "pairing_code": code }));
    assert!(![&first, &second].contains(&&other_account));
    let received: Vec<Intro> = intros.try_iter().collect();
    assert_eq!(received.len(), 4);
    assert!(
        received
            .iter()
            .all(|intro| intro.host.as_deref() == Some(GROK_HOST))
    );
}

#[test]
fn a_restart_keeps_sign_ins_and_subscriptions() {
    let store = std::env::temp_dir().join(format!("crewdy-store-test-{}.json", std::process::id()));
    let _ = std::fs::remove_file(&store);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let base = format!("http://127.0.0.1:{port}");
    let (sender, _replies) = channel();
    let (introduce, _intros) = channel();
    let hub =
        Arc::new(Hub::new(base.clone(), sender, introduce, no_routine()).keep_in(store.clone()));
    let served = hub.clone();
    std::thread::spawn(move || serve(listener, served, None));
    let token = connect(&hub, &base, DOT);
    let (url, calls) = mock_bot(true);
    subscribe(&base, &token, &url);
    let text = std::fs::read_to_string(&store).unwrap();
    assert!(
        !text.contains(&token),
        "the file must hold token hashes only"
    );
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(
        std::fs::metadata(&store).unwrap().permissions().mode() & 0o777,
        0o600
    );

    // The second hub stands for Crewdy after a restart, on the same fixed address.
    let (sender, replies) = channel();
    let (introduce, _intros) = channel();
    let restarted = Hub::new(base.clone(), sender, introduce, no_routine()).keep_in(store.clone());
    assert_eq!(restarted.connection(DOT), (true, true));
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let new_base = format!("http://{}", listener.local_addr().unwrap());
    let restarted = Arc::new(restarted);
    let served = restarted.clone();
    std::thread::spawn(move || serve(listener, served, None));
    restarted.ask(DOT, "Check the launch list").unwrap();
    assert!(!calls.lock().unwrap().is_empty());
    answer_the_prompt(&new_base, &token, &replies, DOT);

    let moved = Hub::new(
        "https://other.example".into(),
        channel().0,
        channel().0,
        no_routine(),
    )
    .keep_in(store.clone());
    assert_eq!(moved.connection(DOT), (false, false));
    std::fs::remove_file(&store).unwrap();
}

#[test]
fn a_sync_reply_is_not_spoken() {
    let (url, _) = mock_bot(true);
    let (hub, base, replies) = start(no_routine());
    let token = connect(&hub, &base, DOT);
    subscribe(&base, &token, &url);
    hub.sync(DOT).unwrap();
    let next = tool(&base, &token, "crewdy_next_prompt", json!({}));
    assert!(
        next["structuredContent"]["prompt"]
            .as_str()
            .unwrap()
            .contains("crewdy_introduce")
    );
    let id = next["structuredContent"]["id"].clone();
    let sent = tool(
        &base,
        &token,
        "crewdy_reply",
        json!({ "id": id, "text": "done" }),
    );
    assert_eq!(sent["isError"], false);
    assert!(replies.recv_timeout(Duration::from_millis(300)).is_err());
}

#[test]
fn only_known_image_types_count_as_pictures() {
    assert_eq!(picture_type(b"\x89PNG\r\n\x1a\nrest"), Some("image/png"));
    assert_eq!(picture_type(&[0xFF, 0xD8, 0xFF, 0xE0]), Some("image/jpeg"));
    assert_eq!(picture_type(b"RIFF\0\0\0\0WEBPVP8 "), Some("image/webp"));
    assert_eq!(picture_type(b"<svg onload=alert(1)>"), None);
}
