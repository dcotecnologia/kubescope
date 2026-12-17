//! Plug the clusters of cloud accounts into the app with a login made in it,
//! ported from `kubescope.integrations`. No Qt.
//!
//! A cloud account (AWS, Azure or Google Cloud) is given its keys once. The
//! keys that are secret are kept in the memory of the app only, the rest (the
//! name, the regions, the project) is saved, and the clusters the cloud lists
//! are written to a kubeconfig of their own for each account, in the
//! configuration folder, that the app reads besides the others. The keys are
//! handed to the cloud's command line program through its environment, and only
//! to the programs of a cluster of that account: its kubeconfig names the
//! account, never holds a key. The keys last until the app quits.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use chrono::{DateTime, NaiveDate, NaiveDateTime, Utc};
use regex::Regex;
use serde_json::Value;

use crate::ini::Ini;
use crate::kubeconfig::{find_program, find_program_in};
use crate::paths::config_directory;
use crate::pyish::{plain, truthy};
use crate::redact::{first_line, redact};

pub const TIMEOUT: Duration = Duration::from_secs(120);
/// Names the account in a kubeconfig user.
pub const ACCOUNT_VARIABLE: &str = "KUBESCOPE_ACCOUNT";

/// The cloud cannot be reached or refused; the message says why.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct IntegrationError(pub String);

fn fail<T>(message: impl Into<String>) -> Result<T, IntegrationError> {
    Err(IntegrationError(message.into()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Field {
    pub key: &'static str,
    pub label: &'static str,
    pub secret: bool,
    pub optional: bool,
    pub default: &'static str,
    /// The value is the path of a file the person picks.
    pub file: bool,
}

const fn field(key: &'static str, label: &'static str) -> Field {
    Field {
        key,
        label,
        secret: false,
        optional: false,
        default: "",
        file: false,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Provider {
    pub id: &'static str,
    pub name: &'static str,
    /// The heading of its section.
    pub title: &'static str,
    /// What has to be installed.
    pub programs: &'static [&'static str],
    pub fields: &'static [Field],
}

pub const PROVIDERS: &[Provider] = &[
    Provider {
        id: "aws",
        name: "Amazon Web Services",
        title: "AMAZON EKS",
        programs: &["aws"],
        fields: &[
            Field {
                optional: true,
                ..field("profile", "AWS profile (instead of keys)")
            },
            Field {
                optional: true,
                ..field("access_key_id", "Access key ID")
            },
            Field {
                secret: true,
                optional: true,
                ..field("secret_access_key", "Secret access key")
            },
            Field {
                secret: true,
                optional: true,
                ..field("session_token", "Session token")
            },
            Field {
                default: "us-east-1",
                ..field("regions", "Regions (comma separated)")
            },
        ],
    },
    Provider {
        id: "azure",
        name: "Microsoft Azure",
        title: "AZURE AKS",
        programs: &["az", "kubelogin"],
        fields: &[
            field("tenant_id", "Tenant ID"),
            field("client_id", "Client ID"),
            Field {
                secret: true,
                ..field("client_secret", "Client secret")
            },
            field("subscription_id", "Subscription ID"),
        ],
    },
    Provider {
        id: "gcp",
        name: "Google Cloud",
        title: "GOOGLE GKE",
        programs: &["gcloud"],
        fields: &[
            field("project_id", "Project ID"),
            Field {
                file: true,
                ..field("key_file", "Service account key (JSON file)")
            },
        ],
    },
];

pub fn provider(id: &str) -> Option<&'static Provider> {
    PROVIDERS.iter().find(|p| p.id == id)
}

/// The fields of an account as typed, or as saved plus the keys of this run.
pub type Values = BTreeMap<String, String>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub id: String,
    pub provider: String,
    pub name: String,
    /// The ones that are not secret.
    pub fields: Values,
}

impl Account {
    /// What the settings keep of an account.
    pub fn saved(&self) -> Value {
        serde_json::json!({"id": self.id, "provider": self.provider, "name": self.name, "fields": self.fields})
    }
}

/// A cluster a cloud lists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub provider: String,
    pub name: String,
    /// The region or the location.
    pub place: String,
    /// The resource group of an Azure cluster.
    pub group: String,
}

impl Found {
    pub fn new(provider: &str, name: &str, place: &str, group: &str) -> Self {
        Self {
            provider: provider.into(),
            name: name.into(),
            place: place.into(),
            group: group.into(),
        }
    }

    pub fn context(&self) -> String {
        format!("{}.{}", self.name, self.place)
    }
}

/// A profile of the AWS CLI that signs in with SSO.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SsoProfile {
    pub name: String,
    /// The account number, when the file says.
    pub account: String,
    pub region: String,
    /// Its sign-in has not expired.
    pub signed_in: bool,
}

/// Where the files of the AWS CLI are: the home of the person and the two
/// variables that move them.
#[derive(Debug, Clone, Default)]
pub struct AwsFiles {
    pub home: PathBuf,
    pub config_file: Option<String>,
    pub credentials_file: Option<String>,
}

impl AwsFiles {
    /// From the environment of the process.
    pub fn from_environment() -> Self {
        let home = std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map_or_else(|| PathBuf::from("."), PathBuf::from);
        Self {
            home,
            config_file: std::env::var("AWS_CONFIG_FILE").ok(),
            credentials_file: std::env::var("AWS_SHARED_CREDENTIALS_FILE").ok(),
        }
    }

    fn config(&self) -> PathBuf {
        match self.config_file.as_deref().filter(|f| !f.is_empty()) {
            Some(file) => PathBuf::from(file),
            None => self.home.join(".aws").join("config"),
        }
    }

    fn credentials(&self) -> PathBuf {
        match self.credentials_file.as_deref().filter(|f| !f.is_empty()) {
            Some(file) => PathBuf::from(file),
            None => self.home.join(".aws").join("credentials"),
        }
    }
}

/// An INI file that is missing is empty, one that cannot be read or is not
/// valid is `None`.
fn read_ini(path: &Path) -> Option<Ini> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ini::parse(&text).ok(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Some(Ini::default()),
        Err(_) => None,
    }
}

/// The profiles of the AWS CLI on this computer, with the account each one
/// names when its file says (an SSO profile, or a role); only the names and the
/// account numbers are read, never a key.
pub fn aws_profiles(files: &AwsFiles) -> Vec<(String, String)> {
    let mut found: BTreeMap<String, String> = BTreeMap::new();
    for (path, prefix) in [(files.config(), "profile "), (files.credentials(), "")] {
        let Some(ini) = read_ini(&path) else {
            continue;
        };
        for section in ini.sections() {
            let name = if prefix.is_empty() {
                section
            } else {
                section.strip_prefix(prefix).unwrap_or(section)
            };
            if name == section && !prefix.is_empty() && section != "default" {
                continue; // a section of another kind, such as [sso-session x]
            }
            let mut account = ini.get(section, "sso_account_id", "");
            let role = ini.get(section, "role_arn", "");
            let role: Vec<&str> = role.split(':').collect();
            if account.is_empty() && role.len() > 4 {
                account = role[4].to_string();
            }
            let known = found.get(name).cloned().unwrap_or_default();
            found.insert(
                name.to_string(),
                if known.is_empty() { account } else { known },
            );
        }
    }
    found.into_iter().collect()
}

static ISO: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(\d{4})-?(\d{2})-?(\d{2})(?:[T ](\d{2})(?::?(\d{2}))?(?::?(\d{2}))?(?:[.,]\d+)?)?(?:([+-])(\d{2})(?::?(\d{2}))?(?::?(\d{2}))?)?$",
    )
    .unwrap()
});

/// `datetime.fromisoformat` for the forms a cached sign-in has; a time without
/// an offset is UTC.
fn moment(text: &str) -> Option<DateTime<Utc>> {
    let found = ISO.captures(text)?;
    let number = |at: usize| {
        found
            .get(at)
            .map_or(Some(0), |m| m.as_str().parse::<u32>().ok())
    };
    let date = NaiveDate::from_ymd_opt(found[1].parse().ok()?, number(2)?, number(3)?)?;
    let (hour, minute, second) = (number(4)?, number(5)?, number(6)?);
    // 24:00:00 is the end of the day, which Python takes as the start of the next
    let local: NaiveDateTime = if (hour, minute, second) == (24, 0, 0) {
        date.succ_opt()?.and_hms_opt(0, 0, 0)?
    } else {
        date.and_hms_opt(hour, minute, second)?
    };
    let offset = match found.get(7) {
        None => 0,
        Some(sign) => {
            let seconds =
                i64::from(number(8)?) * 3600 + i64::from(number(9)?) * 60 + i64::from(number(10)?);
            if sign.as_str() == "-" {
                -seconds
            } else {
                seconds
            }
        }
    };
    Some(DateTime::from_naive_utc_and_offset(local, Utc) - chrono::Duration::seconds(offset))
}

/// Whether the `expiresAt` of a cached SSO sign-in is past.
pub fn expired(text: Option<&Value>, now: DateTime<Utc>) -> bool {
    let Some(Value::String(text)) = text else {
        return true;
    };
    let text = text.replace('Z', "+00:00").replace("UTC", "+00:00");
    moment(&text).is_none_or(|at| at <= now)
}

/// Whether the AWS CLI renews this sign-in by itself: the sessions of a profile
/// with an `sso-session` carry a refresh token, good while the registration of
/// the CLI with the portal lasts.
fn renewable(document: &Value, now: DateTime<Utc>) -> bool {
    truthy(document.get("refreshToken")).is_some()
        && !expired(document.get("registrationExpiresAt"), now)
}

/// The SSO portals this computer is signed in to: only the address, the expiry
/// and whether it can be renewed are read from each cached sign-in, never a
/// token.
fn signed_in_urls(home: &Path, now: DateTime<Utc>) -> Vec<String> {
    let cache = home.join(".aws").join("sso").join("cache");
    let Ok(entries) = std::fs::read_dir(cache) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = entries.filter_map(Result::ok).map(|e| e.path()).collect();
    paths.sort();
    let mut urls = Vec::new();
    for path in paths
        .iter()
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
    {
        let Some(document) = std::fs::read_to_string(path)
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        else {
            continue;
        };
        if document.is_object()
            && (!expired(document.get("expiresAt"), now) || renewable(&document, now))
            && let Some(Value::String(url)) = document.get("startUrl")
        {
            urls.push(url.clone());
        }
    }
    urls
}

/// The profiles of the AWS CLI that sign in with SSO, and whether each one is
/// signed in at `now`.
pub fn sso_profiles(files: &AwsFiles, now: DateTime<Utc>) -> Vec<SsoProfile> {
    let Some(ini) = read_ini(&files.config()) else {
        return Vec::new();
    };
    let urls = signed_in_urls(&files.home, now);
    let mut found = Vec::new();
    for section in ini.sections() {
        if section != "default" && !section.starts_with("profile ") {
            continue;
        }
        let name = section.strip_prefix("profile ").unwrap_or(section);
        let mut url = ini.get(section, "sso_start_url", "");
        let session = ini.get(section, "sso_session", "");
        if !session.is_empty() && url.is_empty() {
            url = ini.get(&format!("sso-session {session}"), "sso_start_url", "");
        }
        if url.is_empty() {
            continue; // not an SSO profile
        }
        found.push(SsoProfile {
            name: name.to_string(),
            account: ini.get(section, "sso_account_id", ""),
            region: ini.get(section, "region", ""),
            signed_in: urls.contains(&url),
        });
    }
    found.sort_by(|a, b| a.name.cmp(&b.name));
    found
}

/// The variables the cloud's programs need to act with these keys.
pub fn environment(account: &Account, values: &Values, config: &Path) -> Values {
    let base = config.join("integrations").join(&account.id);
    let get = |key: &str| values.get(key).cloned().unwrap_or_default();
    let mut env = Values::new();
    match account.provider.as_str() {
        "aws" => {
            let first = regions(values).remove(0);
            if !get("profile").is_empty() {
                // the keys stay in the files of the AWS CLI
                env.insert("AWS_PROFILE".into(), get("profile"));
            } else {
                env.insert("AWS_ACCESS_KEY_ID".into(), get("access_key_id"));
                env.insert("AWS_SECRET_ACCESS_KEY".into(), get("secret_access_key"));
                if !get("session_token").is_empty() {
                    env.insert("AWS_SESSION_TOKEN".into(), get("session_token"));
                }
            }
            env.insert("AWS_DEFAULT_REGION".into(), first);
        }
        "azure" => {
            env.insert(
                "AZURE_CONFIG_DIR".into(),
                base.join("azure").to_string_lossy().into_owned(),
            );
            env.insert("AZURE_TENANT_ID".into(), get("tenant_id"));
            env.insert("AZURE_CLIENT_ID".into(), get("client_id"));
            env.insert("AZURE_CLIENT_SECRET".into(), get("client_secret"));
            env.insert("AAD_SERVICE_PRINCIPAL_CLIENT_ID".into(), get("client_id"));
            env.insert(
                "AAD_SERVICE_PRINCIPAL_CLIENT_SECRET".into(),
                get("client_secret"),
            );
        }
        _ => {
            env.insert(
                "CLOUDSDK_CONFIG".into(),
                base.join("gcloud").to_string_lossy().into_owned(),
            );
            env.insert("CLOUDSDK_CORE_PROJECT".into(), get("project_id"));
            env.insert("GOOGLE_APPLICATION_CREDENTIALS".into(), get("key_file"));
        }
    }
    env
}

/// The regions typed, without the empty ones; `us-east-1` when none.
pub fn regions(values: &Values) -> Vec<String> {
    let list: Vec<String> = values
        .get("regions")
        .map_or("", String::as_str)
        .split(',')
        .map(|part| part.trim().to_string())
        .filter(|region| !region.is_empty())
        .collect();
    if list.is_empty() {
        vec!["us-east-1".into()]
    } else {
        list
    }
}

/// The label of the first field that is required and empty.
pub fn missing(provider_id: &str, values: &Values) -> Option<String> {
    let value = |key: &str| values.get(key).map_or("", |v| v.trim());
    if provider_id == "aws" {
        // a profile, or both keys
        if !value("profile").is_empty() {
            return None;
        }
        return [
            ("access_key_id", "Access key ID"),
            ("secret_access_key", "Secret access key"),
        ]
        .iter()
        .find(|(key, _)| value(key).is_empty())
        .map(|(_, label)| (*label).to_string());
    }
    provider(provider_id)?
        .fields
        .iter()
        .find(|item| {
            let typed = values
                .get(item.key)
                .filter(|v| !v.is_empty())
                .map_or(item.default, String::as_str);
            !item.optional && typed.trim().is_empty()
        })
        .map(|item| item.label.to_string())
}

/// The error of the system as Python's `strerror` says it.
fn strerror(error: &std::io::Error) -> String {
    let text = error.to_string();
    text.split(" (os error").next().unwrap_or(&text).to_string()
}

/// The accounts the app knows, the keys of this run, and where its files are.
pub struct Integrations {
    config: PathBuf,
    accounts: Vec<Account>,
    secrets: BTreeMap<String, Values>,
    /// The folders to look for programs in; the path of the system when empty.
    path: Option<OsString>,
    aws: AwsFiles,
}

impl Integrations {
    pub fn new() -> Self {
        Self::in_folder(&config_directory(), AwsFiles::from_environment())
    }

    pub fn in_folder(config: &Path, aws: AwsFiles) -> Self {
        Self {
            config: config.into(),
            accounts: Vec::new(),
            secrets: BTreeMap::new(),
            path: None,
            aws,
        }
    }

    /// Look for programs only in these folders (for the tests).
    pub fn with_path(mut self, path: impl Into<OsString>) -> Self {
        self.path = Some(path.into());
        self
    }

    fn find(&self, program: &str) -> Option<PathBuf> {
        match &self.path {
            Some(path) => find_program_in(program, path),
            None => find_program(program),
        }
    }

    /// Know the accounts saved in the settings; the keys of a previous run are
    /// gone, so each one asks for them again.
    pub fn load(&mut self, saved: &[Value]) -> Vec<Account> {
        self.accounts.clear();
        for item in saved {
            let text = |key: &str| item.get(key).and_then(Value::as_str).map(String::from);
            let (Some(id), Some(provider_id), Some(name)) =
                (text("id"), text("provider"), text("name"))
            else {
                continue;
            };
            let fields = item
                .get("fields")
                .and_then(Value::as_object)
                .map(|map| map.iter().map(|(k, v)| (k.clone(), plain(v))).collect())
                .unwrap_or_default();
            if provider(&provider_id).is_some() {
                self.accounts.push(Account {
                    id,
                    provider: provider_id,
                    name,
                    fields,
                });
            }
        }
        self.accounts()
    }

    pub fn account_named(&self, id: &str) -> Option<&Account> {
        self.accounts.iter().find(|a| a.id == id)
    }

    pub fn accounts(&self) -> Vec<Account> {
        self.accounts.clone()
    }

    pub fn accounts_of(&self, provider_id: &str) -> Vec<Account> {
        self.accounts
            .iter()
            .filter(|a| a.provider == provider_id)
            .cloned()
            .collect()
    }

    fn put(&mut self, account: Account) {
        match self.accounts.iter_mut().find(|a| a.id == account.id) {
            Some(slot) => *slot = account,
            None => self.accounts.push(account),
        }
    }

    fn public(provider: &Provider, values: &Values) -> Values {
        provider
            .fields
            .iter()
            .filter(|item| !item.secret)
            .map(|item| {
                (
                    item.key.to_string(),
                    values.get(item.key).map_or("", |v| v.trim()).to_string(),
                )
            })
            .collect()
    }

    /// A new account: its public fields are kept to be saved, its secrets only
    /// in memory.
    pub fn add_account(
        &mut self,
        provider_id: &str,
        name: &str,
        values: &Values,
        account_id: Option<&str>,
    ) -> Result<Account, IntegrationError> {
        let Some(kind) = provider(provider_id) else {
            return fail(format!("unknown provider {provider_id}"));
        };
        let id = account_id.map_or_else(|| new_account_id(provider_id), String::from);
        let account = Account {
            id,
            provider: provider_id.into(),
            name: name.into(),
            fields: Self::public(kind, values),
        };
        self.put(account.clone());
        self.remember(&account.id, values);
        Ok(account)
    }

    /// The account with the fields typed again.
    pub fn update_account(&mut self, account: &Account, values: &Values) -> Account {
        let fields = provider(&account.provider)
            .map(|kind| Self::public(kind, values))
            .unwrap_or_default();
        let changed = Account {
            fields,
            ..account.clone()
        };
        self.put(changed.clone());
        self.remember(&account.id, values);
        changed
    }

    pub fn remember(&mut self, account: &str, values: &Values) {
        let Some(kind) = self
            .account_named(account)
            .and_then(|a| provider(&a.provider))
        else {
            return;
        };
        let kept = kind
            .fields
            .iter()
            .filter(|item| item.secret)
            .map(|item| {
                (
                    item.key.to_string(),
                    values.get(item.key).map_or("", |v| v.trim()).to_string(),
                )
            })
            .collect();
        self.secrets.insert(account.into(), kept);
    }

    /// The fields of an account: the ones saved and the keys of this run.
    pub fn values_of(&self, account: &Account) -> Values {
        let mut values = account.fields.clone();
        values.extend(self.secrets.get(&account.id).cloned().unwrap_or_default());
        values
    }

    /// Whether the keys of this run are there for every secret that is needed;
    /// an account of an AWS profile needs none.
    pub fn has_keys(&self, account: &Account) -> bool {
        if account.fields.get("profile").is_some_and(|p| !p.is_empty()) {
            return true;
        }
        let empty = Values::new();
        let kept = self.secrets.get(&account.id).unwrap_or(&empty);
        let has = |key: &str| kept.get(key).is_some_and(|v| !v.is_empty());
        if account.provider == "aws" {
            return has("secret_access_key");
        }
        provider(&account.provider).is_some_and(|kind| {
            kind.fields
                .iter()
                .filter(|f| f.secret && !f.optional)
                .all(|f| has(f.key))
        })
    }

    pub fn aws_profiles(&self) -> Vec<(String, String)> {
        aws_profiles(&self.aws)
    }

    pub fn sso_profiles(&self, now: DateTime<Utc>) -> Vec<SsoProfile> {
        sso_profiles(&self.aws, now)
    }

    /// The SSO profiles that are signed in, as accounts of the integrations
    /// without having been added: they count as plugged in, unless an account
    /// already uses the profile.
    pub fn sso_accounts(&self, now: DateTime<Utc>) -> Vec<Account> {
        let used: Vec<String> = self
            .accounts_of("aws")
            .iter()
            .filter_map(|a| a.fields.get("profile").cloned())
            .collect();
        self.sso_profiles(now)
            .into_iter()
            .filter(|profile| profile.signed_in && !used.contains(&profile.name))
            .map(|profile| Account {
                id: format!("sso-{}", profile.name),
                provider: "aws".into(),
                fields: Values::from([
                    ("profile".to_string(), profile.name.clone()),
                    (
                        "regions".to_string(),
                        if profile.region.is_empty() {
                            "us-east-1".into()
                        } else {
                            profile.region
                        },
                    ),
                ]),
                name: profile.name,
            })
            .collect()
    }

    pub fn integrations_directory(&self) -> PathBuf {
        self.config.join("integrations")
    }

    pub fn account_directory(&self, account: &str) -> PathBuf {
        self.integrations_directory().join(account)
    }

    pub fn kubeconfig_path(&self, account: &str) -> PathBuf {
        self.account_directory(account).join("kubeconfig")
    }

    /// The kubeconfigs the accounts wrote, for the cluster layer to read.
    pub fn kubeconfig_files(&self) -> Vec<String> {
        self.accounts
            .iter()
            .map(|a| self.kubeconfig_path(&a.id))
            .filter(|p| p.is_file())
            .map(|p| p.to_string_lossy().into_owned())
            .collect()
    }

    pub fn environment(&self, account: &Account, values: &Values) -> Values {
        environment(account, values, &self.config)
    }

    /// The environment of a sign-in program of a kubeconfig, with the keys of
    /// the account it names; unchanged for any other program.
    pub fn exec_environment(&self, env: Option<&Values>) -> Option<Values> {
        let env = env?;
        let Some(name) = env.get(ACCOUNT_VARIABLE) else {
            return Some(env.clone());
        };
        match self.account_named(name) {
            Some(account) if self.has_keys(account) => {
                let mut full = env.clone();
                full.extend(self.environment(account, &self.values_of(account)));
                Some(full)
            }
            _ => Some(env.clone()),
        }
    }

    /// Run a program of the cloud and give what it printed; the message of a
    /// failure never repeats the command line, which can hold a secret.
    fn run(&self, command: &[String], env: &Values) -> Result<String, IntegrationError> {
        let name = &command[0];
        let Some(program) = self.find(name) else {
            return fail(format!("{name} is not installed"));
        };
        let mut child = Command::new(program)
            .args(&command[1..])
            .envs(env)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| {
                IntegrationError(format!("Could not start {name}: {}", strerror(&error)))
            })?;
        let read = |pipe: Option<Box<dyn Read + Send>>| {
            std::thread::spawn(move || {
                let mut bytes = Vec::new();
                if let Some(mut pipe) = pipe {
                    let _ = pipe.read_to_end(&mut bytes);
                }
                String::from_utf8_lossy(&bytes).into_owned()
            })
        };
        let stdout = read(
            child
                .stdout
                .take()
                .map(|p| Box::new(p) as Box<dyn Read + Send>),
        );
        let stderr = read(
            child
                .stderr
                .take()
                .map(|p| Box::new(p) as Box<dyn Read + Send>),
        );
        let started = Instant::now();
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if started.elapsed() >= TIMEOUT => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return fail(format!("{name} timed out"));
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(10)),
                Err(error) => return fail(format!("Could not start {name}: {}", strerror(&error))),
            }
        };
        let (out, err) = (
            stdout.join().unwrap_or_default(),
            stderr.join().unwrap_or_default(),
        );
        if !status.success() {
            let detail = redact(if err.trim().is_empty() {
                out.trim()
            } else {
                err.trim()
            });
            let line = first_line(&detail);
            return fail(if line.is_empty() {
                format!("{name} failed")
            } else {
                line
            });
        }
        Ok(out)
    }

    /// The clusters the cloud lists for these keys.
    pub fn discover(
        &self,
        account: &Account,
        values: &Values,
    ) -> Result<Vec<Found>, IntegrationError> {
        let provider_id = account.provider.as_str();
        if let Some(problem) = missing(provider_id, values) {
            return fail(format!("{problem} is required"));
        }
        let Some(kind) = provider(provider_id) else {
            return fail(format!("unknown provider {provider_id}"));
        };
        for program in kind.programs {
            if self.find(program).is_none() {
                return fail(format!("{program} is not installed"));
            }
        }
        let env = self.environment(account, values);
        let get = |key: &str| values.get(key).cloned().unwrap_or_default();
        let words = |list: &[&str]| list.iter().map(ToString::to_string).collect::<Vec<_>>();
        match provider_id {
            "aws" => {
                let mut found = Vec::new();
                for region in regions(values) {
                    let command = words(&[
                        "aws",
                        "eks",
                        "list-clusters",
                        "--region",
                        &region,
                        "--output",
                        "json",
                    ]);
                    let document = parse_json(&self.run(&command, &env)?)?;
                    let names = document.get("clusters").and_then(Value::as_array);
                    found.extend(
                        names
                            .into_iter()
                            .flatten()
                            .map(|name| Found::new("aws", &plain(name), &region, "")),
                    );
                }
                Ok(found)
            }
            "azure" => {
                let login = words(&[
                    "az",
                    "login",
                    "--service-principal",
                    "--username",
                    &get("client_id"),
                    "--password",
                    &get("client_secret"),
                    "--tenant",
                    &get("tenant_id"),
                ]);
                self.run(&login, &env)?;
                let list = words(&[
                    "az",
                    "aks",
                    "list",
                    "--subscription",
                    &get("subscription_id"),
                    "--output",
                    "json",
                ]);
                let listed = parse_json(&self.run(&list, &env)?)?;
                Ok(items(&listed)
                    .into_iter()
                    .filter(|item| truthy(item.get("name")).is_some())
                    .map(|item| {
                        let text = |key: &str| item.get(key).map_or_else(String::new, plain);
                        Found::new(
                            "azure",
                            &text("name"),
                            &text("location"),
                            &text("resourceGroup"),
                        )
                    })
                    .collect())
            }
            _ => {
                let activate = words(&[
                    "gcloud",
                    "auth",
                    "activate-service-account",
                    "--key-file",
                    &get("key_file"),
                ]);
                self.run(&activate, &env)?;
                let list = words(&[
                    "gcloud",
                    "container",
                    "clusters",
                    "list",
                    "--project",
                    &get("project_id"),
                    "--format",
                    "json",
                ]);
                let listed = parse_json(&self.run(&list, &env)?)?;
                Ok(items(&listed)
                    .into_iter()
                    .filter(|item| truthy(item.get("name")).is_some())
                    .map(|item| {
                        let text = |key: &str| item.get(key).map_or_else(String::new, plain);
                        Found::new("gcp", &text("name"), &text("location"), "")
                    })
                    .collect())
            }
        }
    }

    /// Write the clusters to the kubeconfig of the account; the first one that
    /// cannot be written is an error.
    pub fn plug(
        &self,
        found: &[Found],
        account: &Account,
        values: &Values,
    ) -> Result<Vec<Found>, IntegrationError> {
        if found.is_empty() {
            return Ok(Vec::new());
        }
        let target = self.kubeconfig_path(&account.id);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|e| IntegrationError(e.to_string()))?;
        }
        let target_text = target.to_string_lossy().into_owned();
        let mut env = self.environment(account, values);
        env.insert("KUBECONFIG".into(), target_text.clone());
        let get = |key: &str| values.get(key).cloned().unwrap_or_default();
        let words = |list: &[&str]| list.iter().map(ToString::to_string).collect::<Vec<_>>();
        for cluster in found {
            let command = match account.provider.as_str() {
                "aws" => words(&[
                    "aws",
                    "eks",
                    "update-kubeconfig",
                    "--name",
                    &cluster.name,
                    "--region",
                    &cluster.place,
                    "--kubeconfig",
                    &target_text,
                    "--alias",
                    &cluster.context(),
                ]),
                "azure" => words(&[
                    "az",
                    "aks",
                    "get-credentials",
                    "--name",
                    &cluster.name,
                    "--resource-group",
                    &cluster.group,
                    "--subscription",
                    &get("subscription_id"),
                    "--file",
                    &target_text,
                    "--overwrite-existing",
                ]),
                _ => words(&[
                    "gcloud",
                    "container",
                    "clusters",
                    "get-credentials",
                    &cluster.name,
                    "--location",
                    &cluster.place,
                    "--project",
                    &get("project_id"),
                ]),
            };
            self.run(&command, &env)?;
        }
        if account.provider == "azure" {
            let convert = words(&[
                "kubelogin",
                "convert-kubeconfig",
                "--login",
                "spn",
                "--kubeconfig",
                &target_text,
            ]);
            self.run(&convert, &env)?;
        }
        name_the_account(&target, &account.id)?;
        Ok(found.to_vec())
    }

    /// Forget an account: its keys, its clusters and what its programs kept.
    pub fn remove(&mut self, account: &Account) {
        self.secrets.remove(&account.id);
        self.accounts.retain(|a| a.id != account.id);
        let _ = std::fs::remove_dir_all(self.account_directory(&account.id));
    }
}

impl Default for Integrations {
    fn default() -> Self {
        Self::new()
    }
}

/// An id for a new account: the provider and six hexadecimal digits.
pub fn new_account_id(provider_id: &str) -> String {
    use std::hash::{BuildHasher, Hasher, RandomState};
    let random = RandomState::new().build_hasher().finish();
    format!("{provider_id}-{:06x}", random & 0xff_ffff)
}

fn parse_json(output: &str) -> Result<Value, IntegrationError> {
    serde_json::from_str(output).or_else(|_| fail("The cloud answered with something unexpected"))
}

fn items(document: &Value) -> Vec<&serde_json::Map<String, Value>> {
    document
        .as_array()
        .map(|list| list.iter().filter_map(Value::as_object).collect())
        .unwrap_or_default()
}

/// Add to the sign-in program of every user of a kubeconfig the name of the
/// account, so the app knows which keys to hand to it. No key is written.
fn name_the_account(path: &Path, account: &str) -> Result<(), IntegrationError> {
    let unreadable =
        |error: String| IntegrationError(format!("Could not read the kubeconfig: {error}"));
    let text = std::fs::read_to_string(path).map_err(|e| unreadable(e.to_string()))?;
    let mut document: serde_yaml::Value =
        serde_yaml::from_str(&text).map_err(|e| unreadable(e.to_string()))?;
    if document.is_null() {
        document = serde_yaml::Value::Mapping(serde_yaml::Mapping::new());
    }
    let Some(root) = document.as_mapping_mut() else {
        return Err(unreadable("the file is not a mapping".into()));
    };
    if let Some(users) = root
        .get_mut("users")
        .and_then(serde_yaml::Value::as_sequence_mut)
    {
        for item in users {
            let sign_in = item
                .get_mut("user")
                .and_then(|user| user.get_mut("exec"))
                .and_then(serde_yaml::Value::as_mapping_mut);
            let Some(sign_in) = sign_in else {
                continue;
            };
            let mut variables: Vec<serde_yaml::Value> = sign_in
                .get("env")
                .and_then(serde_yaml::Value::as_sequence)
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .filter(|entry| {
                    entry.get("name").and_then(serde_yaml::Value::as_str) != Some(ACCOUNT_VARIABLE)
                })
                .collect();
            let mut entry = serde_yaml::Mapping::new();
            entry.insert("name".into(), ACCOUNT_VARIABLE.into());
            entry.insert("value".into(), account.into());
            variables.push(serde_yaml::Value::Mapping(entry));
            sign_in.insert("env".into(), serde_yaml::Value::Sequence(variables));
        }
    }
    let text = serde_yaml::to_string(&document).map_err(|e| unreadable(e.to_string()))?;
    std::fs::write(path, text).map_err(|e| unreadable(e.to_string()))
}
