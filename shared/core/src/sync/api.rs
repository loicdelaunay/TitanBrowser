//! Client HTTP de l'API du serveur de synchronisation (server/PROTOCOLE.md,
//! §§ 2 à 4). Appels bloquants : à lancer hors du fil de l'interface.

use std::fmt;
use std::time::Duration;

use anyhow::{Context, Result};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

/// Erreur rendue par le serveur : code stable et message en français.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerError {
    pub status: u16,
    pub code: String,
    pub message: String,
}

impl fmt::Display for ServerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ServerError {}

/// Code d'erreur du serveur porté par une erreur, s'il y en a un.
pub fn error_code(error: &anyhow::Error) -> Option<&str> {
    error.downcast_ref::<ServerError>().map(|e| e.code.as_str())
}

/// Octets en Base64 standard dans le JSON.
pub mod b64 {
    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&STANDARD.encode(bytes))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<u8>, D::Error> {
        let text = String::deserialize(deserializer)?;
        STANDARD.decode(text).map_err(serde::de::Error::custom)
    }

    pub mod option {
        use super::*;

        pub fn serialize<S: Serializer>(bytes: &Option<Vec<u8>>, serializer: S) -> Result<S::Ok, S::Error> {
            match bytes {
                Some(bytes) => serializer.serialize_str(&STANDARD.encode(bytes)),
                None => serializer.serialize_none(),
            }
        }

        pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Vec<u8>>, D::Error> {
            Option::<String>::deserialize(deserializer)?
                .map(|text| STANDARD.decode(text).map_err(serde::de::Error::custom))
                .transpose()
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Kdf {
    pub algorithm: String,
    pub iterations: u32,
    #[serde(with = "b64")]
    pub salt: Vec<u8>,
}

#[derive(Clone, Debug, Serialize)]
pub struct DeviceInfo {
    pub name: String,
    pub platform: String,
}

impl DeviceInfo {
    pub fn new(name: &str) -> Self {
        Self { name: name.to_owned(), platform: std::env::consts::OS.to_owned() }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Info {
    pub name: String,
    pub version: String,
    pub protocol: u32,
    pub registration: String,
    /// Optimisation réseau disponible (serveur 0.5.23 ou plus récent, et activée).
    #[serde(default)]
    pub optimize: bool,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    pub account_id: String,
    pub device_id: String,
    pub token: String,
    #[serde(default, with = "b64::option")]
    pub wrapped_key: Option<Vec<u8>>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecoveryStart {
    #[serde(with = "b64")]
    pub recovery_wrapped_key: Vec<u8>,
    pub recovery_token: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Usage {
    pub bytes: u64,
    pub records: u64,
    pub quota_bytes: u64,
}

/// Compte vu du serveur : seul l'espace utilisé sert ici.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    pub usage: Usage,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Device {
    pub id: String,
    pub name: String,
    pub platform: String,
    pub created: i64,
    pub last_seen: i64,
    pub current: bool,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Record {
    pub collection: String,
    pub id: String,
    pub revision: i64,
    pub modified: i64,
    pub deleted: bool,
    #[serde(default, with = "b64::option")]
    pub payload: Option<Vec<u8>>,
    pub device: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Page {
    pub records: Vec<Record>,
    pub revision: i64,
    pub more: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordWrite {
    pub collection: String,
    pub id: String,
    #[serde(with = "b64::option")]
    pub payload: Option<Vec<u8>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub if_revision: Option<i64>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WriteResult {
    pub revision: i64,
    pub status: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WriteResponse {
    /// Révision du compte après l'écriture (lue par les essais de bout en bout).
    #[cfg_attr(not(test), allow(dead_code))]
    pub revision: i64,
    pub results: Vec<WriteResult>,
}

#[derive(Deserialize)]
struct ErrorBody {
    error: String,
    message: String,
}

#[derive(Deserialize)]
struct RevisionBody {
    revision: i64,
}

/// Adresse du serveur telle que saisie (« sync.exemple.fr », « 192.168.1.2:8787 »…)
/// ramenée à une URL de base, sans barre finale : HTTPS par défaut, HTTP
/// pour une adresse du réseau local (IP, localhost, .local, .lan…).
pub fn normalize_server(input: &str) -> Result<String> {
    let trimmed = input.trim().trim_end_matches('/');
    let with_scheme = if trimmed.contains("://") {
        trimmed.to_owned()
    } else {
        let host = trimmed.split(['/', ':']).next().unwrap_or_default().to_ascii_lowercase();
        let local = host.parse::<std::net::IpAddr>().is_ok()
            || host.starts_with('[')
            || !host.contains('.')
            || [".local", ".lan", ".home", ".internal"].iter().any(|suffix| host.ends_with(suffix));
        format!("{}://{trimmed}", if local { "http" } else { "https" })
    };
    let url = url::Url::parse(&with_scheme).context("adresse de serveur invalide")?;
    anyhow::ensure!(matches!(url.scheme(), "http" | "https"), "le serveur doit être en http:// ou https://");
    anyhow::ensure!(url.host_str().is_some_and(|h| !h.is_empty()), "adresse de serveur invalide");
    Ok(with_scheme.trim_end_matches('/').to_owned())
}

/// Connexion au serveur, avec ou sans jeton d'appareil.
#[derive(Clone)]
pub struct Api {
    base: String,
    token: Option<String>,
    agent: ureq::Agent,
}

impl Api {
    pub fn new(server: &str, token: Option<&str>) -> Result<Self> {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(60)))
            .user_agent(concat!("TitanFox/", env!("CARGO_PKG_VERSION")))
            .http_status_as_error(false)
            .build()
            .into();
        Ok(Self { base: normalize_server(server)?, token: token.map(str::to_owned), agent })
    }

    pub fn server(&self) -> &str {
        &self.base
    }

    fn url(&self, path: &str) -> String {
        format!("{}/api/v1{path}", self.base)
    }

    fn authorization(&self) -> Option<String> {
        self.token.as_ref().map(|token| format!("Bearer {token}"))
    }

    fn finish<T: DeserializeOwned>(response: Result<ureq::http::Response<ureq::Body>, ureq::Error>) -> Result<T> {
        let mut response = response.map_err(network_error)?;
        let status = response.status().as_u16();
        if (200..300).contains(&status) {
            if status == 204 {
                return serde_json::from_str("null").context("réponse vide inattendue");
            }
            return response.body_mut().read_json::<T>().context("réponse du serveur illisible");
        }
        let body = response.body_mut().read_to_string().unwrap_or_default();
        Err(match serde_json::from_str::<ErrorBody>(&body) {
            Ok(error) => ServerError { status, code: error.error, message: error.message }.into(),
            Err(_) => ServerError {
                status,
                code: "http".into(),
                message: format!("le serveur a répondu {status} : est-ce bien un serveur TitanFox Sync ?"),
            }
            .into(),
        })
    }

    fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T> {
        let mut request = self.agent.get(self.url(path));
        if let Some(auth) = self.authorization() {
            request = request.header("Authorization", auth);
        }
        Self::finish(request.call())
    }

    fn send<B: Serialize, T: DeserializeOwned>(&self, method: &str, path: &str, body: Option<&B>) -> Result<T> {
        let url = self.url(path);
        let auth = self.authorization();
        macro_rules! with_auth {
            ($request:expr) => {{
                let request = $request;
                match &auth {
                    Some(auth) => request.header("Authorization", auth),
                    None => request,
                }
            }};
        }
        let response = match (method, body) {
            ("POST", Some(body)) => with_auth!(self.agent.post(&url)).send_json(body),
            ("PUT", Some(body)) => with_auth!(self.agent.put(&url)).send_json(body),
            ("PATCH", Some(body)) => with_auth!(self.agent.patch(&url)).send_json(body),
            ("DELETE", Some(body)) => with_auth!(self.agent.delete(&url).force_send_body()).send_json(body),
            ("DELETE", None) => with_auth!(self.agent.delete(&url)).call(),
            _ => unreachable!("méthode {method} sans corps"),
        };
        Self::finish(response)
    }

    pub fn info(&self) -> Result<Info> {
        self.get("/info")
    }

    pub fn prelogin(&self, login: &str) -> Result<Kdf> {
        #[derive(Deserialize)]
        struct Response {
            kdf: Kdf,
        }
        Ok(self.send::<_, Response>("POST", "/prelogin", Some(&serde_json::json!({ "login": login })))?.kdf)
    }

    pub fn register(&self, request: &serde_json::Value) -> Result<Session> {
        self.send("POST", "/accounts", Some(request))
    }

    pub fn login(&self, login: &str, auth_key: &[u8], device: &DeviceInfo, device_id: Option<&str>) -> Result<Session> {
        self.send(
            "POST",
            "/sessions",
            Some(&serde_json::json!({
                "login": login,
                "authKey": encode(auth_key),
                "device": device,
                "deviceId": device_id,
            })),
        )
    }

    pub fn logout(&self) -> Result<()> {
        self.send::<(), ()>("DELETE", "/sessions/current", None)
    }

    pub fn recovery_start(&self, login: &str, recovery_auth_key: &[u8]) -> Result<RecoveryStart> {
        self.send(
            "POST",
            "/recovery/start",
            Some(&serde_json::json!({ "login": login, "recoveryAuthKey": encode(recovery_auth_key) })),
        )
    }

    pub fn recovery_finish(&self, request: &serde_json::Value) -> Result<Session> {
        self.send("POST", "/recovery/finish", Some(request))
    }

    pub fn reset(&self, request: &serde_json::Value) -> Result<Session> {
        self.send("POST", "/reset", Some(request))
    }

    pub fn change_password(&self, request: &serde_json::Value) -> Result<()> {
        self.send("PUT", "/account/password", Some(request))
    }

    pub fn change_recovery(&self, request: &serde_json::Value) -> Result<()> {
        self.send("PUT", "/account/recovery", Some(request))
    }

    pub fn delete_account(&self, auth_key: &[u8]) -> Result<()> {
        self.send("DELETE", "/account", Some(&serde_json::json!({ "authKey": encode(auth_key) })))
    }

    pub fn account(&self) -> Result<Account> {
        self.get("/account")
    }

    pub fn devices(&self) -> Result<Vec<Device>> {
        self.get("/devices")
    }

    pub fn rename_device(&self, id: &str, name: &str) -> Result<()> {
        self.send("PATCH", &format!("/devices/{id}"), Some(&serde_json::json!({ "name": name })))
    }

    pub fn delete_device(&self, id: &str) -> Result<()> {
        self.send::<(), ()>("DELETE", &format!("/devices/{id}"), None)
    }

    pub fn records(&self, since: i64, limit: u32) -> Result<Page> {
        self.get(&format!("/records?since={since}&limit={limit}"))
    }

    pub fn write(&self, records: &[RecordWrite]) -> Result<WriteResponse> {
        self.send("POST", "/records", Some(&serde_json::json!({ "records": records })))
    }

    pub fn delete_collection(&self, collection: &str) -> Result<i64> {
        Ok(self.send::<(), RevisionBody>("DELETE", &format!("/collections/{collection}"), None)?.revision)
    }

    /// Adresse WebSocket du temps réel (ws:// ou wss://).
    pub fn live_url(&self) -> String {
        let base = self.base.replacen("https://", "wss://", 1).replacen("http://", "ws://", 1);
        format!("{base}/api/v1/live")
    }

}

pub fn encode(bytes: &[u8]) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

fn network_error(error: ureq::Error) -> anyhow::Error {
    let text = error.to_string();
    if text.contains("InvalidContentType") || text.contains("corrupt message") || text.contains("WrongVersion") {
        return anyhow::anyhow!("ce serveur ne répond pas en HTTPS : essayez son adresse en http://");
    }
    anyhow::anyhow!("serveur injoignable : {text}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_addresses_are_normalized() {
        assert_eq!(normalize_server("sync.exemple.fr/").unwrap(), "https://sync.exemple.fr");
        assert_eq!(normalize_server("127.0.0.1:8799").unwrap(), "http://127.0.0.1:8799");
        assert_eq!(normalize_server("nas.local:8787").unwrap(), "http://nas.local:8787");
        assert_eq!(normalize_server("localhost:8787").unwrap(), "http://localhost:8787");
        assert_eq!(normalize_server(" http://192.168.1.2:8787 ").unwrap(), "http://192.168.1.2:8787");
        assert_eq!(normalize_server("https://exemple.fr/sync/").unwrap(), "https://exemple.fr/sync");
        assert!(normalize_server("ftp://exemple.fr").is_err());
        assert!(normalize_server("").is_err());
        let api = Api::new("http://localhost:8787", None).unwrap();
        assert_eq!(api.live_url(), "ws://localhost:8787/api/v1/live");
        assert_eq!(Api::new("exemple.fr", None).unwrap().live_url(), "wss://exemple.fr/api/v1/live");
    }

    #[test]
    fn records_read_their_base64_payloads() {
        let page: Page = serde_json::from_str(
            r#"{"records":[{"collection":"tabs","id":"a","revision":3,"modified":1,"deleted":false,"payload":"AQID","device":"d"},
                {"collection":"tabs","id":"b","revision":4,"modified":1,"deleted":true,"payload":null,"device":null}],"revision":4,"more":false}"#,
        )
        .unwrap();
        assert_eq!(page.records[0].payload.as_deref(), Some(&[1, 2, 3][..]));
        assert!(page.records[1].payload.is_none());
        let write = serde_json::to_value(RecordWrite { collection: "tabs".into(), id: "a".into(), payload: None, if_revision: None }).unwrap();
        assert_eq!(write, serde_json::json!({ "collection": "tabs", "id": "a", "payload": null }));
    }
}
