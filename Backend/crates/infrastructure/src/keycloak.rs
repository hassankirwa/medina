//! Keycloak's user administration, as Medina's own service account (client credentials). The
//! account may manage the realm's users and nothing else
//! (`deploy/keycloak/setup-login-emails.sh`). Keycloak writes and sends the email itself, so
//! the link and the password never pass through Medina.

use std::time::Duration;

use medina_application::ports::login_emails::{
    LoginEmailPurpose, LoginEmailRecipient, LoginLinkError, LoginProvider,
};
use reqwest::{Method, StatusCode, Url};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::config::KeycloakAdminConfig;

/// Under the worker's shortest useful lease; Keycloak waits for its mail server meanwhile.
const TIMEOUT: Duration = Duration::from_secs(20);
/// Time to act on an invitation, over a weekend.
const INVITATION_LIFESPAN: Duration = Duration::from_secs(3 * 24 * 3600);
const RESET_LIFESPAN: Duration = Duration::from_secs(24 * 3600);
/// The browser app's client: where "Back to application" leads after the password is set.
const WEB_CLIENT: &str = "medina-web";

#[derive(Deserialize)]
struct Token {
    access_token: String,
}

#[derive(Deserialize)]
struct Login {
    id: String,
    email: Option<String>,
    #[serde(default)]
    enabled: bool,
}

/// Cheap to keep; asks for a token per email (volume is small).
#[derive(Debug, Clone)]
pub struct KeycloakAdmin {
    http: reqwest::Client,
    config: KeycloakAdminConfig,
}

fn unreachable(e: &reqwest::Error) -> LoginLinkError {
    tracing::warn!(error = %e, "Keycloak request failed");
    LoginLinkError::Unavailable("the login server (Keycloak) did not answer".into())
}

fn refused(why: &str) -> LoginLinkError {
    LoginLinkError::Refused(why.into())
}

/// What an unexpected answer means.
fn unexpected(status: StatusCode) -> LoginLinkError {
    match status {
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
            refused("the login server does not let Medina manage logins; check its setup")
        }
        s if s.is_server_error() || s == StatusCode::TOO_MANY_REQUESTS => {
            LoginLinkError::Unavailable("the login server (Keycloak) had a problem".into())
        }
        _ => refused("the login server refused the request"),
    }
}

/// First and last name as Keycloak accepts them: it refuses brackets and most symbols.
/// A missing part is left out; Keycloak then asks the person for it at sign-in.
fn names(display_name: &str) -> (String, String) {
    let clean: String = display_name
        .chars()
        .map(|c| match c {
            c if c.is_alphanumeric() || matches!(c, '\'' | '’' | '-' | '.') => c,
            _ => ' ',
        })
        .collect();
    let mut words = clean.split_whitespace();
    let first = words.next().unwrap_or_default().to_owned();
    (first, words.collect::<Vec<_>>().join(" "))
}

impl KeycloakAdmin {
    pub fn new(config: KeycloakAdminConfig) -> Result<Self, reqwest::Error> {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let http = reqwest::Client::builder()
            .timeout(TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        Ok(Self { http, config })
    }

    /// `{url}/{segments}`, each segment escaped.
    fn url(&self, segments: &[&str]) -> Result<Url, LoginLinkError> {
        let bad = || refused("KEYCLOAK_URL is not a usable address");
        let mut url = Url::parse(&self.config.url).map_err(|_| bad())?;
        url.path_segments_mut()
            .map_err(|()| bad())?
            .pop_if_empty()
            .extend(segments);
        Ok(url)
    }

    fn users(&self, rest: &[&str]) -> Result<Url, LoginLinkError> {
        let mut segments = vec!["admin", "realms", &self.config.realm, "users"];
        segments.extend(rest);
        self.url(&segments)
    }

    async fn token(&self) -> Result<String, LoginLinkError> {
        let mut form = self.url(&[
            "realms",
            &self.config.realm,
            "protocol",
            "openid-connect",
            "token",
        ])?;
        let url = form.clone();
        form.query_pairs_mut()
            .append_pair("grant_type", "client_credentials")
            .append_pair("client_id", &self.config.client_id)
            .append_pair("client_secret", &self.config.client_secret);
        let response = self
            .http
            .post(url)
            .header("Content-Type", "application/x-www-form-urlencoded")
            .body(form.query().unwrap_or_default().to_owned())
            .send()
            .await
            .map_err(|e| unreachable(&e))?;
        let status = response.status();
        if status.is_client_error() && status != StatusCode::TOO_MANY_REQUESTS {
            tracing::error!(%status, "Keycloak refused Medina's service account");
            return Err(refused(
                "the login server does not accept Medina's account; check KEYCLOAK_CLIENT_SECRET",
            ));
        }
        if !status.is_success() {
            return Err(unexpected(status));
        }
        let token: Token = response.json().await.map_err(|e| unreachable(&e))?;
        Ok(token.access_token)
    }

    async fn send(
        &self,
        token: &str,
        method: Method,
        url: Url,
        body: Option<Value>,
    ) -> Result<reqwest::Response, LoginLinkError> {
        let mut request = self.http.request(method, url).bearer_auth(token);
        if let Some(body) = body {
            request = request.json(&body);
        }
        request.send().await.map_err(|e| unreachable(&e))
    }

    async fn by_email(&self, token: &str, email: &str) -> Result<Option<Login>, LoginLinkError> {
        let mut url = self.users(&[])?;
        url.query_pairs_mut()
            .append_pair("email", email)
            .append_pair("exact", "true");
        let response = self.send(token, Method::GET, url, None).await?;
        if !response.status().is_success() {
            return Err(unexpected(response.status()));
        }
        let found: Vec<Login> = response.json().await.map_err(|e| unreachable(&e))?;
        Ok(found.into_iter().find(|l| same_email(l, email)))
    }

    async fn by_id(&self, token: &str, id: &str) -> Result<Login, LoginLinkError> {
        let response = self
            .send(token, Method::GET, self.users(&[id])?, None)
            .await?;
        match response.status() {
            StatusCode::NOT_FOUND => Err(refused("their login no longer exists in Keycloak")),
            s if !s.is_success() => Err(unexpected(s)),
            _ => response.json().await.map_err(|e| unreachable(&e)),
        }
    }

    /// A login with no password: nobody can use it until the person opens their link.
    async fn create(&self, token: &str, to: &LoginEmailRecipient) -> Result<(), LoginLinkError> {
        let (first, last) = names(&to.display_name);
        let mut login = json!({
            "username": to.email, "email": to.email, "enabled": true, "emailVerified": false,
        });
        for (field, value) in [("firstName", first), ("lastName", last)] {
            if !value.is_empty() {
                login[field] = json!(value);
            }
        }
        let response = self
            .send(token, Method::POST, self.users(&[])?, Some(login))
            .await?;
        match response.status() {
            // Conflict: someone made it just now; the caller looks it up again.
            s if s.is_success() || s == StatusCode::CONFLICT => Ok(()),
            s => {
                let body = response.text().await.unwrap_or_default();
                tracing::error!(status = %s, body, "Keycloak did not create the login");
                Err(unexpected(s))
            }
        }
    }

    async fn login_for(
        &self,
        token: &str,
        to: &LoginEmailRecipient,
    ) -> Result<Login, LoginLinkError> {
        if let Some(subject) = &to.subject {
            return self.by_id(token, subject).await;
        }
        if let Some(login) = self.by_email(token, &to.email).await? {
            return Ok(login);
        }
        self.create(token, to).await?;
        self.by_email(token, &to.email).await?.ok_or_else(|| {
            refused("another login in Keycloak already uses this email as its username")
        })
    }
}

fn same_email(login: &Login, email: &str) -> bool {
    login
        .email
        .as_ref()
        .is_some_and(|e| e.to_lowercase() == email.to_lowercase())
}

impl LoginProvider for KeycloakAdmin {
    async fn send_link(&self, to: &LoginEmailRecipient) -> Result<(), LoginLinkError> {
        let token = self.token().await?;
        let login = self.login_for(&token, to).await?;
        if !login.enabled {
            return Err(refused("their login is switched off in Keycloak"));
        }
        // Keycloak emails the address it holds: never send a link somewhere Medina does not show.
        if !same_email(&login, &to.email) {
            return Err(refused("their login in Keycloak has a different email"));
        }
        let (actions, lifespan) = match to.purpose {
            // Since Keycloak 26.8 the link only marks the email verified when asked to, and
            // Medina links an invitation by verified email alone.
            LoginEmailPurpose::Invitation => (
                json!(["VERIFY_EMAIL", "UPDATE_PASSWORD"]),
                INVITATION_LIFESPAN,
            ),
            LoginEmailPurpose::PasswordReset => (json!(["UPDATE_PASSWORD"]), RESET_LIFESPAN),
        };
        let mut url = self.users(&[&login.id, "execute-actions-email"])?;
        url.query_pairs_mut()
            .append_pair("client_id", WEB_CLIENT)
            .append_pair("redirect_uri", &self.config.web_app_url)
            .append_pair("lifespan", &lifespan.as_secs().to_string());
        let response = self.send(&token, Method::PUT, url, Some(actions)).await?;
        let status = response.status();
        if status.is_success() {
            return Ok(());
        }
        let body = response.text().await.unwrap_or_default();
        tracing::warn!(%status, body, "Keycloak did not send the login email");
        Err(if status.is_server_error() {
            LoginLinkError::Unavailable(
                "the login server could not send the email; check its mail settings".into(),
            )
        } else {
            unexpected(status)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_keep_only_what_keycloak_accepts() {
        let split = |s: &str| names(s);
        assert_eq!(
            split("Synthetic Clerk"),
            ("Synthetic".into(), "Clerk".into())
        );
        assert_eq!(
            split("Ann-Marie O'Demo Third (demo)"),
            ("Ann-Marie".into(), "O'Demo Third demo".into())
        );
        assert_eq!(split("Single"), ("Single".into(), String::new()));
        assert_eq!(split("<&>"), (String::new(), String::new()));
    }
}
