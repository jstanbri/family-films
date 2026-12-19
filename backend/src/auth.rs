//! Firebase sign-in (Google, GitHub), server-side sessions, and per-route access control.
//!
//! Firebase only proves who someone is. Whether they get in is decided here,
//! from the `users` table, on every request, so a revoke takes effect at once.

use std::{collections::HashMap, sync::Arc, time::{Duration, Instant}};

use axum::{
    extract::{MatchedPath, Path, Request, State},
    http::{header, HeaderMap, Method, StatusCode},
    middleware::Next,
    response::{Html, IntoResponse, Redirect, Response},
    Extension, Json,
};
use axum_extra::extract::cookie::{Cookie, CookieJar, SameSite};
use jsonwebtoken::{decode, decode_header, jwk::JwkSet, Algorithm, DecodingKey, Validation};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tokio::sync::Mutex;
use uuid::Uuid;

use crate::state::AppState;

const COOKIE_NAME: &str = "ff_session";
const SESSION_DAYS: i64 = 30;
const GOOGLE_JWKS_URL: &str =
    "https://www.googleapis.com/service_accounts/v1/jwk/securetoken@system.gserviceaccount.com";

// ── Config ────────────────────────────────────────────────────────────────────

pub struct Auth {
    project_id: String,
    api_key: String,
    auth_domain: String,
    admin_email: String,
    public_origin: String,
    /// Short names ("google", "github") of the enabled sign-in methods.
    providers: Vec<&'static str>,
    jwks_url: String,
    http: reqwest::Client,
    keys: Mutex<Keys>,
    notifier: Option<Arc<crate::notify::Notifier>>,
}

#[derive(Default)]
struct Keys {
    by_kid: HashMap<String, DecodingKey>,
    fetched: Option<Instant>,
}

impl Auth {
    /// Returns the names of any missing variables. There is deliberately no
    /// "auth off" mode: without config the app serves nothing.
    pub fn from_env() -> Result<Arc<Self>, Vec<&'static str>> {
        let mut missing = Vec::new();
        let mut get = |name: &'static str| {
            let v = std::env::var(name).unwrap_or_default().trim().to_string();
            if v.is_empty() {
                missing.push(name);
            }
            v
        };
        let project_id = get("FIREBASE_PROJECT_ID");
        let api_key = get("FIREBASE_API_KEY");
        let admin_email = get("ADMIN_EMAIL").to_lowercase();
        let public_origin = get("PUBLIC_URL").trim_end_matches('/').to_string();
        if !missing.is_empty() {
            return Err(missing);
        }

        let auth_domain = std::env::var("FIREBASE_AUTH_DOMAIN")
            .ok()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("{project_id}.firebaseapp.com"));

        #[allow(unused_mut)]
        let mut jwks_url = GOOGLE_JWKS_URL.to_string();
        // For end-to-end tests only. Not compiled into release builds.
        #[cfg(debug_assertions)]
        if let Ok(url) = std::env::var("FIREBASE_JWKS_URL") {
            jwks_url = url;
        }

        let notifier = crate::notify::Notifier::from_env(&public_origin, &admin_email);
        let providers = parse_providers(&std::env::var("SIGN_IN_PROVIDERS").unwrap_or_default());

        Ok(Arc::new(Self {
            notifier,
            providers,
            project_id,
            api_key,
            auth_domain,
            admin_email,
            public_origin,
            jwks_url,
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(10))
                .build()
                .expect("http client"),
            keys: Mutex::default(),
        }))
    }

    fn is_admin(&self, email: &str) -> bool {
        email.to_lowercase() == self.admin_email
    }

    async fn key(&self, kid: &str) -> anyhow::Result<DecodingKey> {
        let mut keys = self.keys.lock().await;
        let age = keys.fetched.map(|t| t.elapsed());
        let stale = age.map_or(true, |a| a > Duration::from_secs(3600));
        // An unknown kid may mean Google rotated keys, but don't let junk
        // tokens make us refetch on every request.
        let may_retry = age.map_or(true, |a| a > Duration::from_secs(60));
        if stale || (!keys.by_kid.contains_key(kid) && may_retry) {
            let set: JwkSet = self.http.get(&self.jwks_url).send().await?
                .error_for_status()?.json().await?;
            let mut fresh = HashMap::new();
            for jwk in &set.keys {
                if let Some(id) = &jwk.common.key_id {
                    fresh.insert(id.clone(), DecodingKey::from_jwk(jwk)?);
                }
            }
            *keys = Keys { by_kid: fresh, fetched: Some(Instant::now()) };
        }
        keys.by_kid.get(kid).cloned().ok_or_else(|| anyhow::anyhow!("unknown signing key"))
    }

    async fn verify(&self, token: &str) -> anyhow::Result<Claims> {
        let head = decode_header(token)?;
        anyhow::ensure!(head.alg == Algorithm::RS256, "wrong algorithm");
        let kid = head.kid.ok_or_else(|| anyhow::anyhow!("token has no kid"))?;
        let key = self.key(&kid).await?;

        let mut v = Validation::new(Algorithm::RS256);
        v.set_audience(&[&self.project_id]);
        v.set_issuer(&[format!("https://securetoken.google.com/{}", self.project_id)]);
        v.set_required_spec_claims(&["exp", "aud", "iss", "sub"]);
        v.leeway = 30;
        let claims = decode::<Claims>(token, &key, &v)?.claims;

        let now = chrono::Utc::now().timestamp();
        anyhow::ensure!(!claims.sub.is_empty(), "empty subject");
        anyhow::ensure!(claims.iat <= now + 30 && claims.auth_time <= now + 30, "issued in the future");
        anyhow::ensure!(!claims.email.is_empty(), "the account has no email address");
        let provider = claims.firebase.sign_in_provider.as_str();
        anyhow::ensure!(
            self.providers.iter().any(|p| provider_id(p) == provider),
            "sign-in method {provider} is not enabled"
        );
        // Admin is whoever owns ADMIN_EMAIL, so never trust an unconfirmed address.
        anyhow::ensure!(claims.email_verified, "email not verified");
        Ok(claims)
    }
}

/// Firebase's name for each sign-in method we know how to offer.
fn provider_id(short: &str) -> &'static str {
    match short {
        "google" => "google.com",
        "github" => "github.com",
        _ => "",
    }
}

/// `SIGN_IN_PROVIDERS=google,github` → the known ones, in the order given.
/// Unset means Google only. Unknown names are dropped.
fn parse_providers(list: &str) -> Vec<&'static str> {
    let mut out: Vec<&'static str> = Vec::new();
    for name in list.split(',').map(|s| s.trim().to_lowercase()) {
        let known = ["google", "github"].into_iter().find(|k| *k == name);
        match known {
            Some(k) if !out.contains(&k) => out.push(k),
            Some(_) => {}
            None if name.is_empty() => {}
            None => tracing::warn!("Ignoring unknown SIGN_IN_PROVIDERS entry {name:?}"),
        }
    }
    if out.is_empty() {
        out.push("google");
    }
    out
}

#[derive(Deserialize)]
struct Claims {
    sub: String,
    iat: i64,
    auth_time: i64,
    #[serde(default)]
    email: String,
    #[serde(default)]
    email_verified: bool,
    #[serde(default)]
    name: String,
    firebase: FirebaseClaims,
}

#[derive(Deserialize)]
struct FirebaseClaims {
    sign_in_provider: String,
}

// ── Access policy ─────────────────────────────────────────────────────────────

#[derive(Debug, PartialEq)]
enum Access {
    Public,
    Member,
    Admin,
}

/// Anything not listed here is admin-only, including routes added in future.
fn required_access(method: &Method, route: Option<&str>) -> Access {
    let read = method == Method::GET || method == Method::HEAD;
    let Some(route) = route else { return Access::Admin };
    match route {
        "/login" | "/pending" | "/assets/:name" | "/favicon.ico" if read => Access::Public,
        "/auth/session" | "/auth/logout" if method == Method::POST => Access::Public,
        "/" | "/videos" | "/videos/search" | "/videos/:id" | "/videos/:id/stream"
        | "/people" | "/people/search" | "/people/:id" if read => Access::Member,
        "/videos/:id/tags" if method == Method::POST => Access::Member,
        _ => Access::Admin,
    }
}

#[derive(Clone)]
pub struct CurrentUser {
    pub is_admin: bool,
}

#[derive(sqlx::FromRow)]
struct SessionUser {
    email: String,
    status: String,
}

async fn session_user(state: &AppState, jar: &CookieJar) -> Result<Option<SessionUser>, StatusCode> {
    let Some(cookie) = jar.get(COOKIE_NAME) else { return Ok(None) };
    sqlx::query_as::<_, SessionUser>(
        "SELECT u.email, u.status FROM sessions s JOIN users u ON u.uid = s.uid
         WHERE s.token_hash = $1 AND s.expires_at > NOW()",
    )
    .bind(hash(cookie.value()))
    .fetch_optional(&state.db)
    .await
    .map_err(internal)
}

/// Browsers label cross-site requests; refuse any state change that isn't ours.
fn same_origin(auth: &Auth, headers: &HeaderMap) -> bool {
    if let Some(site) = headers.get("sec-fetch-site") {
        return site == "same-origin";
    }
    headers.get(header::ORIGIN).is_some_and(|o| o.as_bytes() == auth.public_origin.as_bytes())
}

pub async fn guard(
    State(state): State<AppState>,
    jar: CookieJar,
    mut req: Request,
    next: Next,
) -> Result<Response, StatusCode> {
    let method = req.method().clone();
    if !matches!(method, Method::GET | Method::HEAD) && !same_origin(&state.auth, req.headers()) {
        return Err(StatusCode::FORBIDDEN);
    }

    let route = req.extensions().get::<MatchedPath>().map(|p| p.as_str().to_owned());
    let access = required_access(&method, route.as_deref());
    if access == Access::Public {
        return Ok(private(next.run(req).await));
    }

    let user = session_user(&state, &jar).await?;
    let admin = user.as_ref().is_some_and(|u| state.auth.is_admin(&u.email));
    let approved = admin || user.as_ref().is_some_and(|u| u.status == "approved");

    if !approved {
        let to = if user.is_some() { "/pending" } else { "/login" };
        let response = if req.headers().contains_key("hx-request") {
            (StatusCode::UNAUTHORIZED, [("HX-Redirect", to)]).into_response()
        } else if matches!(method, Method::GET | Method::HEAD) {
            Redirect::to(to).into_response()
        } else {
            StatusCode::UNAUTHORIZED.into_response()
        };
        return Ok(private(response));
    }
    if access == Access::Admin && !admin {
        return Err(StatusCode::FORBIDDEN);
    }

    req.extensions_mut().insert(CurrentUser { is_admin: admin });
    Ok(private(next.run(req).await))
}

fn private(mut response: Response) -> Response {
    // Public static assets set their own caching; everything else is never cached.
    if !response.headers().contains_key(header::CACHE_CONTROL) {
        response.headers_mut().insert(header::CACHE_CONTROL, "private, no-store".parse().unwrap());
    }
    response
}

fn hash(token: &str) -> Vec<u8> {
    Sha256::digest(token.as_bytes()).to_vec()
}

fn internal<E: std::fmt::Display>(e: E) -> StatusCode {
    tracing::error!("auth: {e}");
    StatusCode::INTERNAL_SERVER_ERROR
}

fn render(state: &AppState, name: &str, ctx: minijinja::Value) -> Result<Html<String>, StatusCode> {
    let tmpl = state.templates.get_template(name).map_err(internal)?;
    Ok(Html(tmpl.render(ctx).map_err(internal)?))
}

// ── Public handlers ───────────────────────────────────────────────────────────

pub async fn login_page(State(state): State<AppState>) -> Result<Html<String>, StatusCode> {
    let a = &state.auth;
    render(&state, "auth/login.html", minijinja::context! {
        api_key => a.api_key, auth_domain => a.auth_domain, project_id => a.project_id,
        providers => a.providers,
    })
}

pub async fn pending_page(
    State(state): State<AppState>,
    jar: CookieJar,
) -> Result<Response, StatusCode> {
    Ok(match session_user(&state, &jar).await? {
        None => Redirect::to("/login").into_response(),
        Some(u) if u.status == "approved" || state.auth.is_admin(&u.email) => {
            Redirect::to("/").into_response()
        }
        Some(u) => render(&state, "auth/pending.html", minijinja::context! {
            email => u.email, rejected => u.status == "rejected",
        })?.into_response(),
    })
}

#[derive(Deserialize)]
pub struct SessionRequest {
    id_token: String,
}

pub async fn create_session(
    State(state): State<AppState>,
    jar: CookieJar,
    Json(body): Json<SessionRequest>,
) -> Result<(CookieJar, StatusCode), StatusCode> {
    let claims = state.auth.verify(&body.id_token).await.map_err(|e| {
        tracing::warn!("rejected sign-in: {e}");
        StatusCode::UNAUTHORIZED
    })?;

    let initial = if state.auth.is_admin(&claims.email) { "approved" } else { "pending" };
    let mut tx = state.db.begin().await.map_err(internal)?;
    // Signing in again never changes an existing approval or rejection.
    // xmax is 0 only for a freshly inserted row, i.e. their very first sign-in.
    let first_time: bool = sqlx::query_scalar(
        "INSERT INTO users (uid, email, name, status, provider)
         VALUES ($1, $2, $3, $4, $5)
         ON CONFLICT (uid) DO UPDATE SET email = EXCLUDED.email, name = EXCLUDED.name,
             provider = EXCLUDED.provider
         RETURNING (xmax = 0)",
    )
    .bind(&claims.sub)
    .bind(claims.email.to_lowercase())
    .bind(&claims.name)
    .bind(initial)
    .bind(&claims.firebase.sign_in_provider)
    .fetch_one(&mut *tx).await.map_err(internal)?;

    sqlx::query("DELETE FROM sessions WHERE expires_at <= NOW()")
        .execute(&mut *tx).await.map_err(internal)?;

    let token = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
    sqlx::query(
        "INSERT INTO sessions (token_hash, uid, expires_at)
         VALUES ($1, $2, NOW() + make_interval(days => $3))",
    )
    .bind(hash(&token))
    .bind(&claims.sub)
    .bind(SESSION_DAYS as i32)
    .execute(&mut *tx).await.map_err(internal)?;
    tx.commit().await.map_err(internal)?;

    if first_time && initial == "pending" {
        if let Some(n) = &state.auth.notifier {
            n.new_signup(&claims.name, &claims.email);
        }
    }

    let cookie = Cookie::build((COOKIE_NAME, token))
        .path("/")
        .http_only(true)
        .secure(state.auth.public_origin.starts_with("https://"))
        .same_site(SameSite::Lax)
        .max_age(time::Duration::days(SESSION_DAYS));
    Ok((jar.add(cookie), StatusCode::NO_CONTENT))
}

pub async fn logout(
    State(state): State<AppState>,
    jar: CookieJar,
) -> Result<(CookieJar, Redirect), StatusCode> {
    if let Some(cookie) = jar.get(COOKIE_NAME) {
        sqlx::query("DELETE FROM sessions WHERE token_hash = $1")
            .bind(hash(cookie.value()))
            .execute(&state.db).await.map_err(internal)?;
    }
    Ok((jar.remove(Cookie::build(COOKIE_NAME).path("/")), Redirect::to("/login")))
}

// ── Admin handlers ────────────────────────────────────────────────────────────

#[derive(sqlx::FromRow, serde::Serialize)]
struct UserRow {
    uid: String,
    email: String,
    name: String,
    status: String,
    provider: String,
    is_admin: bool,
}

pub async fn admin_page(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
) -> Result<Html<String>, StatusCode> {
    let users = sqlx::query_as::<_, UserRow>(
        "SELECT uid, email, name, status, provider, email = $1 AS is_admin FROM users
         ORDER BY (status = 'pending') DESC, created_at DESC",
    )
    .bind(&state.auth.admin_email)
    .fetch_all(&state.db).await.map_err(internal)?;
    render(&state, "auth/admin.html", minijinja::context! { users, is_admin => user.is_admin })
}

pub async fn approve(
    State(state): State<AppState>,
    Path(uid): Path<String>,
) -> Result<Redirect, StatusCode> {
    set_status(&state, &uid, "approved").await
}

/// Rejects a pending user or revokes an approved one.
pub async fn reject(
    State(state): State<AppState>,
    Path(uid): Path<String>,
) -> Result<Redirect, StatusCode> {
    set_status(&state, &uid, "rejected").await
}

async fn set_status(state: &AppState, uid: &str, status: &str) -> Result<Redirect, StatusCode> {
    let done = sqlx::query("UPDATE users SET status = $1 WHERE uid = $2")
        .bind(status)
        .bind(uid)
        .execute(&state.db).await.map_err(internal)?;
    if done.rows_affected() == 0 {
        return Err(StatusCode::NOT_FOUND);
    }
    Ok(Redirect::to("/admin"))
}

#[cfg(test)]
mod tests {
    use super::{parse_providers, required_access, Access::*};
    use axum::http::Method;

    #[test]
    fn route_policy() {
        let cases = [
            (Method::GET, Some("/login"), Public),
            (Method::GET, Some("/assets/:name"), Public),
            (Method::HEAD, Some("/favicon.ico"), Public),
            (Method::POST, Some("/assets/:name"), Admin),
            (Method::POST, Some("/auth/session"), Public),
            (Method::GET, Some("/"), Member),
            (Method::GET, Some("/videos/:id/stream"), Member),
            (Method::HEAD, Some("/videos/:id/stream"), Member),
            (Method::POST, Some("/videos/:id/tags"), Member),
            (Method::GET, Some("/videos/upload"), Admin),
            (Method::POST, Some("/videos/upload"), Admin),
            (Method::DELETE, Some("/videos/:id"), Admin),
            (Method::POST, Some("/videos/:id/edit"), Admin),
            (Method::DELETE, Some("/people/:id"), Admin),
            (Method::POST, Some("/people/new"), Admin),
            (Method::GET, Some("/admin"), Admin),
            (Method::POST, Some("/admin/users/:uid/approve"), Admin),
            (Method::GET, Some("/some/future/route"), Admin),
            (Method::GET, None, Admin),
        ];
        for (method, route, expected) in cases {
            assert_eq!(required_access(&method, route), expected, "{method} {route:?}");
        }
    }

    #[test]
    fn provider_list() {
        assert_eq!(parse_providers(""), ["google"]);
        assert_eq!(parse_providers("github, Google ,github,nonsense"), ["github", "google"]);
        assert_eq!(parse_providers("nonsense"), ["google"]);
    }
}
