//! The sign-in to an app on the web, as the MCP specification says: OAuth 2.1 with PKCE. The person signs in on the
//! app's own page in their browser, and the app sends them back to a page on this computer with a code.

use crate::fetch::Address;
use crate::hash::sha256;
use crate::state::now;
use crate::web::{self, Request, Response, query};
use crate::{Result, new_token};
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

const SECONDS: u64 = 30;
/// The person has this long to sign in.
const WAIT: u64 = 10 * 60;
/// A token that ends sooner than this gets a new one first.
const SOON: u64 = 60;

/// What lets Crewdy use an app, and get a new token when the old one ends.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tokens {
    pub access: String,
    refresh: Option<String>,
    /// 0 when the app does not say.
    ends: u64,
    token_url: String,
    client: String,
    client_secret: Option<String>,
    resource: String,
}

impl Tokens {
    pub fn ends_soon(&self) -> bool {
        self.ends != 0 && self.ends < now() + SOON
    }
}

/// A sign-in that waits for the person.
#[derive(Debug)]
pub struct Pending {
    pub app: String,
    /// The page where the person signs in.
    pub url: String,
    pub state: String,
    verifier: String,
    redirect: String,
    issuer: String,
    needs_issuer: bool,
    started: u64,
    /// The app runs on this computer, so its sign-in can too.
    local: bool,
    tokens: Tokens,
}

impl Pending {
    /// True for the answer to this sign-in.
    pub fn is_for(&self, state: &str) -> bool {
        self.state == state && self.is_open()
    }

    pub fn is_open(&self) -> bool {
        now() < self.started + WAIT
    }

    #[cfg(test)]
    pub fn for_test(app: &str, state: &str) -> Self {
        let text = String::new;
        Self {
            app: app.into(), url: text(), state: state.into(), verifier: text(), redirect: text(), issuer: text(),
            needs_issuer: false, started: now(), local: false, tokens: Tokens::default(),
        }
    }
}

/// One value of a `WWW-Authenticate` header, such as `scope` in `Bearer scope="a b", error=x`.
fn header_value(header: &str, name: &str) -> Option<String> {
    let at = header.match_indices(name).map(|(at, _)| at).find(|at| {
        let starts = header[..*at].chars().next_back().is_none_or(|before| " ,".contains(before));
        starts && header[at + name.len()..].starts_with('=')
    })?;
    let rest = &header[at + name.len() + 1..];
    let value = rest.strip_prefix('"').map_or_else(|| rest.split([',', ' ']).next(), |rest| rest.split('"').next())?;
    (!value.is_empty()).then(|| value.into())
}

/// Reads or posts at an address that a server gave. So the address must be on the web, unless the app is on this computer.
fn talk(url: &str, body: Option<(&str, String)>, local: bool) -> Result<Response> {
    let kind = body.as_ref().map(|(kind, _)| ("Content-Type".to_string(), (*kind).to_string()));
    let headers = kind.into_iter().chain([("Accept".into(), "application/json".into())]).collect();
    let request = Request { url, headers, body: body.map(|(_, body)| body), seconds: SECONDS, public: !local, stop: None };
    web::send(&request, &mut |_| false)
}

fn read(url: &str, local: bool) -> Option<Value> {
    let response = talk(url, None, local).ok().filter(|response| response.status == 200)?;
    serde_json::from_str(&response.body).ok().filter(Value::is_object)
}

fn text(value: &Value, name: &str) -> String {
    value[name].as_str().unwrap_or_default().into()
}

/// The path of an address, or nothing for the top page.
fn path(address: &Address) -> &str {
    address.path.split('?').next().unwrap_or_default().trim_end_matches('/')
}

/// The sign-in server of an app: its address, the ID of the app there, and the scopes that the app wants.
fn find_issuer(app: &Address, header: &str, local: bool) -> Result<(String, String, Vec<String>)> {
    let place = |path: &str| format!("{}/.well-known/oauth-protected-resource{path}", app.origin());
    let mut places: Vec<String> = header_value(header, "resource_metadata").into_iter().collect();
    places.extend([place(path(app)), place("")]);
    let Some(about) = places.iter().find_map(|url| read(url, local)) else {
        // An older app is its own sign-in server.
        return Ok((app.origin(), format!("{}{}", app.origin(), path(app)), Vec::new()));
    };
    let resource = text(&about, "resource");
    let known = Address::parse(&resource).is_ok_and(|named| named.origin() == app.origin() && path(app).starts_with(path(&named)));
    if !known {
        return Err("The app gave the sign-in page of another app".into());
    }
    let issuer = about["authorization_servers"][0].as_str().ok_or("The app names no sign-in server")?.to_string();
    let scopes = about["scopes_supported"].as_array().into_iter().flatten().filter_map(|scope| Some(scope.as_str()?.into())).collect();
    Ok((issuer, resource, scopes))
}

/// What a sign-in server says about itself.
fn about_issuer(issuer: &str, local: bool) -> Result<Value> {
    let address = web::check(issuer)?;
    let (origin, path) = (address.origin(), path(&address));
    let about = [
        format!("{origin}/.well-known/oauth-authorization-server{path}"),
        format!("{origin}/.well-known/openid-configuration{path}"),
        format!("{origin}{path}/.well-known/openid-configuration"),
    ];
    let about = about.iter().find_map(|url| read(url, local)).ok_or("Crewdy found no sign-in page for this app")?;
    if text(&about, "issuer").trim_end_matches('/') != issuer.trim_end_matches('/') {
        return Err("The sign-in server of this app has the name of another one".into());
    }
    if !about["code_challenge_methods_supported"].as_array().is_some_and(|all| all.iter().any(|one| one == "S256")) {
        return Err("The sign-in of this app is not safe enough, because it has no PKCE".into());
    }
    Ok(about)
}

/// The browser opens this page, so an app on the web must not send the person to a page in their own network.
fn check_page(page: &str, local: bool) -> Result<()> {
    let address = web::check(page)?;
    if local { Ok(()) } else { address.server().map(drop) }
}

/// Prepares a sign-in to the app at `url`. `header` is its `WWW-Authenticate` header, and `redirect` is the page on this
/// computer where the person comes back.
pub fn start(app: &str, url: &str, header: &str, scopes: &[String], redirect: &str) -> Result<Pending> {
    let place = web::check(url)?;
    let local = place.is_local();
    let (issuer, resource, offered) = find_issuer(&place, header, local)?;
    let about = about_issuer(&issuer, local)?;
    let register = about["registration_endpoint"].as_str().ok_or("This app does not let Crewdy sign in by itself. Type an access token of the app here.")?;
    let wanted = json!({
        "client_name": "Crewdy",
        "redirect_uris": [redirect],
        "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"],
        "token_endpoint_auth_method": "none",
    });
    let response = talk(register, Some(("application/json", wanted.to_string())), local)?;
    let client: Value = serde_json::from_str(&response.body).unwrap_or_default();
    let id = client["client_id"].as_str().ok_or_else(|| format!("The app did not accept Crewdy (error {})", response.status))?;
    let scope = header_value(header, "scope").unwrap_or_else(|| if scopes.is_empty() { offered.join(" ") } else { scopes.join(" ") });
    let (state, verifier) = (new_token()?, new_token()?);
    let challenge = base64::prelude::BASE64_URL_SAFE_NO_PAD.encode(sha256(verifier.as_bytes()));
    let mut fields = vec![
        ("response_type", "code"),
        ("client_id", id),
        ("redirect_uri", redirect),
        ("code_challenge", &challenge),
        ("code_challenge_method", "S256"),
        ("state", &state),
        ("resource", &resource),
    ];
    if !scope.is_empty() {
        fields.push(("scope", &scope));
    }
    let page = text(&about, "authorization_endpoint");
    check_page(&page, local)?;
    let join = if page.contains('?') { '&' } else { '?' };
    Ok(Pending {
        app: app.into(),
        url: format!("{page}{join}{}", query(&fields)),
        verifier,
        redirect: redirect.into(),
        issuer: text(&about, "issuer"),
        needs_issuer: about["authorization_response_iss_parameter_supported"] == true,
        started: now(),
        local,
        tokens: Tokens {
            token_url: text(&about, "token_endpoint"),
            client: id.into(),
            client_secret: client["client_secret"].as_str().map(Into::into),
            resource,
            ..Tokens::default()
        },
        state,
    })
}

/// Asks the sign-in server for tokens.
fn ask(mut tokens: Tokens, fields: &[(&str, &str)], local: bool) -> Result<Tokens> {
    let secret = tokens.client_secret.clone();
    let mut form = fields.to_vec();
    form.extend([("client_id", tokens.client.as_str()), ("resource", &tokens.resource)]);
    form.extend(secret.as_deref().map(|secret| ("client_secret", secret)));
    let response = talk(&tokens.token_url, Some(("application/x-www-form-urlencoded", query(&form))), local)?;
    let answer: Value = serde_json::from_str(&response.body).unwrap_or_default();
    let Some(access) = answer["access_token"].as_str().filter(|_| response.status == 200) else {
        let why = answer["error_description"].as_str().or(answer["error"].as_str()).unwrap_or("no reason");
        return Err(format!("The app refused the sign-in: {why}").into());
    };
    tokens.access = access.into();
    tokens.ends = answer["expires_in"].as_u64().map_or(0, |seconds| now() + seconds);
    if let Some(refresh) = answer["refresh_token"].as_str() {
        tokens.refresh = Some(refresh.into());
    }
    Ok(tokens)
}

/// Ends a sign-in with the names and values that the app sent back.
pub fn finish(pending: Pending, answer: &[(String, String)]) -> Result<Tokens> {
    let value = |name: &str| answer.iter().find(|(known, _)| known == name).map(|(_, value)| value.as_str());
    if let Some(error) = value("error") {
        let why = value("error_description").unwrap_or(error);
        return Err(format!("The app did not sign you in: {why}").into());
    }
    // An answer from another server could take the code for itself.
    if value("iss").map_or(pending.needs_issuer, |issuer| issuer != pending.issuer) {
        return Err("The answer came from another sign-in server".into());
    }
    let code = value("code").ok_or("The app sent no code")?;
    let fields = [
        ("grant_type", "authorization_code"),
        ("code", code),
        ("redirect_uri", &pending.redirect),
        ("code_verifier", &pending.verifier),
    ];
    ask(pending.tokens, &fields, pending.local)
}

/// New tokens in place of old ones, or none when the person must sign in again.
pub fn refresh(tokens: &Tokens, local: bool) -> Option<Tokens> {
    let old = tokens.refresh.clone()?;
    ask(tokens.clone(), &[("grant_type", "refresh_token"), ("refresh_token", &old)], local).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::web::tests::{answer, serve_on};

    #[test]
    fn a_header_gives_its_values() {
        let header = r#"Bearer error="invalid_token", resource_metadata="https://a.example/x", scope="read write",realm=z"#;
        assert_eq!(header_value(header, "resource_metadata").unwrap(), "https://a.example/x");
        assert_eq!(header_value(header, "scope").unwrap(), "read write");
        assert_eq!(header_value(header, "realm").unwrap(), "z");
        assert_eq!(header_value(header, "metadata"), None);
        assert_eq!(header_value("", "scope"), None);
    }

    fn pages(origin: &str, resource: &str, issuer: &str, more: &Value) -> [String; 3] {
        let json = "Content-Type: application/json\r\n";
        let mut about = json!({
            "issuer": issuer,
            "authorization_endpoint": format!("{origin}/authorize"),
            "token_endpoint": format!("{origin}/token"),
            "registration_endpoint": format!("{origin}/register"),
            "code_challenge_methods_supported": ["S256"],
        });
        about.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        [
            answer("200 OK", json, &json!({"resource": resource, "authorization_servers": [origin]}).to_string()),
            answer("200 OK", json, &about.to_string()),
            answer("201 Created", json, r#"{"client_id":"c1"}"#),
        ]
    }

    /// Starts a sign-in at a server on this computer, whose pages name the address that `serve` picked.
    fn sign_in(change: impl Fn(&str) -> [String; 3], token: &str) -> (Result<Pending>, std::thread::JoinHandle<Vec<String>>) {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", server.local_addr().unwrap());
        let mut pages = change(&origin).to_vec();
        pages.push(token.into());
        let server = serve_on(server, pages);
        (start("notes", &format!("{origin}/mcp"), "", &["read".into()], "http://127.0.0.1:9/signed-in"), server)
    }

    #[test]
    fn a_sign_in_ends_with_tokens() {
        let token = answer("200 OK", "", r#"{"access_token":"t1","refresh_token":"r1","expires_in":30}"#);
        let (pending, server) = sign_in(|origin| pages(origin, &format!("{origin}/mcp"), origin, &json!({})), &token);
        let pending = pending.unwrap();
        for part in ["/authorize?response_type=code&client_id=c1&", "code_challenge_method=S256", "scope=read", "%2Fmcp"] {
            assert!(pending.url.contains(part), "{}", pending.url);
        }
        let state = pending.state.clone();
        assert!(pending.is_for(&state) && !pending.is_for("x"));
        let tokens = finish(pending, &[("code".into(), "a b".into()), ("state".into(), state)]).unwrap();
        assert!(tokens.access == "t1" && tokens.ends_soon());
        let got = server.join().unwrap();
        assert!(got[2].contains("127.0.0.1:9/signed-in"));
        assert!(got[3].contains("code=a%20b&") && got[3].contains("&code_verifier=") && got[3].contains("&client_id=c1&"));
        assert!(refresh(&Tokens::default(), true).is_none());
    }

    #[test]
    fn a_sign_in_page_of_someone_else_is_refused() {
        let fails = |change: &dyn Fn(&str) -> [String; 3]| {
            // The server still waits for a request that never comes, so this does not join it.
            let (pending, _server) = sign_in(change, "");
            pending.unwrap_err().to_string()
        };
        assert!(fails(&|o| pages(o, "https://other.example/mcp", o, &json!({}))).contains("another app"));
        assert!(fails(&|o| pages(o, &format!("{o}/mcp"), "https://other.example", &json!({}))).contains("another one"));
        assert!(fails(&|o| pages(o, &format!("{o}/mcp"), o, &json!({"code_challenge_methods_supported": ["plain"]}))).contains("PKCE"));
        assert!(fails(&|o| pages(o, &format!("{o}/mcp"), o, &json!({"registration_endpoint": null}))).contains("access token"));
        assert!(fails(&|o| pages(o, &format!("{o}/mcp"), o, &json!({"authorization_endpoint": "file:///x"}))).contains("http"));
    }

    #[test]
    fn an_app_on_the_web_sends_the_person_to_no_local_page() {
        for page in ["http://127.0.0.1:631/admin", "http://localhost/", "https://192.168.1.1/reset", "https://10.0.0.1/"] {
            assert!(check_page(page, false).unwrap_err().to_string().contains("private network"), "{page}");
        }
        check_page("http://127.0.0.1:9000/authorize", true).unwrap();
        check_page("https://1.1.1.1/authorize", false).unwrap();
    }

    #[test]
    fn an_answer_from_another_server_is_refused() {
        let pending = |needs_issuer| Pending {
            app: "a".into(),
            url: String::new(),
            state: "s".into(),
            verifier: String::new(),
            redirect: String::new(),
            issuer: "https://good.example".into(),
            needs_issuer,
            started: now(),
            local: false,
            tokens: Tokens::default(),
        };
        let answer = |iss: &str| [("code".to_string(), "c".to_string()), ("iss".into(), iss.into())];
        assert!(finish(pending(false), &answer("https://bad.example")).unwrap_err().to_string().contains("another sign-in"));
        assert!(finish(pending(true), &answer("x")[..1]).unwrap_err().to_string().contains("another sign-in"));
        let no = finish(pending(false), &[("error".into(), "access_denied".into())]).unwrap_err().to_string();
        assert!(no.contains("access_denied"));
    }
}
