//! The integrations of the Rust port do what the Python ones do. `golden.json`
//! was made by `kubescope.integrations` (see
//! `tests/fixtures/integrations/make_integrations_fixtures.py`) running the same
//! steps: the files of the AWS CLI, the keys, and fake `aws`, `az`, `kubelogin`
//! and `gcloud` programs that write down how they were called.

#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use chrono::Utc;
use kubescope_core::integrations::{
    ACCOUNT_VARIABLE, Account, AwsFiles, Integrations, Values, aws_profiles, environment, expired,
    missing, regions, sso_profiles,
};
use serde_json::{Map, Value, json};

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/integrations")
}

fn golden() -> Value {
    serde_json::from_str(&std::fs::read_to_string(fixtures().join("golden.json")).unwrap()).unwrap()
}

fn values(pairs: &[(&str, &str)]) -> Values {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

fn account(id: &str, provider: &str) -> Account {
    Account {
        id: id.into(),
        provider: provider.into(),
        name: "n".into(),
        fields: Values::new(),
    }
}

#[test]
fn the_files_of_the_aws_cli_are_read_as_python_reads_them() {
    let expected = golden();
    let homes = fixtures().join("homes");
    for entry in std::fs::read_dir(&homes).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let mut files = AwsFiles {
            home: path.clone(),
            ..AwsFiles::default()
        };
        if name == "moved" {
            files.config_file = Some(path.join("elsewhere/cfg").to_string_lossy().into_owned());
            files.credentials_file =
                Some(path.join("elsewhere/cred").to_string_lossy().into_owned());
        }
        let want = &expected["ini"][&name];
        if want["aws"].is_string() {
            // Python crashes on a file that is not UTF-8; the Rust port skips it
            assert!(
                aws_profiles(&files).is_empty() && sso_profiles(&files, Utc::now()).is_empty(),
                "{name}"
            );
            continue;
        }
        let aws: Vec<Value> = aws_profiles(&files)
            .into_iter()
            .map(|(n, a)| json!([n, a]))
            .collect();
        assert_eq!(Value::Array(aws), want["aws"], "aws profiles of {name}");
        let sso: Vec<Value> = sso_profiles(&files, Utc::now())
            .into_iter()
            .map(|p| json!([p.name, p.account, p.region, p.signed_in]))
            .collect();
        assert_eq!(Value::Array(sso), want["sso"], "sso profiles of {name}");
    }
}

#[test]
fn a_sign_in_that_is_past_is_expired() {
    let now = Utc::now();
    for (text, want) in golden()["expired"].as_object().unwrap() {
        let value = match text.as_str() {
            "<number>" => json!(5),
            "<none>" => Value::Null,
            other => json!(other),
        };
        let given = if text == "<none>" { None } else { Some(&value) };
        assert_eq!(&json!(expired(given, now)), want, "{text:?}");
    }
}

fn provider_of(name: &str) -> &str {
    name.split('-').next().unwrap()
}

#[test]
fn the_fields_typed_give_the_same_environment_and_the_same_missing_one() {
    let table: Vec<(&str, Values)> = vec![
        (
            "aws-keys",
            values(&[
                ("access_key_id", "AKIA1"),
                ("secret_access_key", "s3"),
                ("session_token", "tok"),
                ("regions", " us-west-2 , ,eu-west-1,"),
            ]),
        ),
        (
            "aws-keys-notoken",
            values(&[("access_key_id", "AKIA1"), ("secret_access_key", "s3")]),
        ),
        (
            "aws-profile",
            values(&[("profile", "dev"), ("regions", "sa-east-1")]),
        ),
        ("aws-empty", values(&[])),
        ("aws-onekey", values(&[("access_key_id", "AKIA1")])),
        (
            "aws-blank-profile",
            values(&[
                ("profile", "   "),
                ("secret_access_key", "x"),
                ("access_key_id", "y"),
            ]),
        ),
        (
            "azure-full",
            values(&[
                ("tenant_id", "t"),
                ("client_id", "c"),
                ("client_secret", "s"),
                ("subscription_id", "sub"),
            ]),
        ),
        (
            "azure-partial",
            values(&[("tenant_id", "t"), ("client_id", " ")]),
        ),
        (
            "gcp-full",
            values(&[("project_id", "p"), ("key_file", "/k.json")]),
        ),
        ("gcp-empty", values(&[("project_id", "p")])),
    ];
    let config = Path::new("/cfg/config");
    let expected = golden();
    for (name, typed) in table {
        let want = &expected["values"][name];
        assert_eq!(
            json!(missing(provider_of(name), &typed)),
            want["missing"],
            "{name}"
        );
        assert_eq!(json!(regions(&typed)), want["regions"], "{name}");
        if want["environment"].is_string() {
            // Python crashes with a KeyError for a key that was not typed; the
            // Rust port uses an empty value, which the program then refuses
            continue;
        }
        let env = environment(&account("acc-1", provider_of(name)), &typed, config);
        let shown: Map<String, Value> = env
            .iter()
            .map(|(k, v)| (k.clone(), json!(v.replace("/cfg", "<config>"))))
            .collect();
        assert_eq!(Value::Object(shown), want["environment"], "{name}");
    }
}

#[test]
fn the_accounts_and_their_keys() {
    let want = &golden()["accounts"];
    let folder = tempfile::tempdir().unwrap();
    let mut integrations = Integrations::in_folder(folder.path(), AwsFiles::default());
    let loaded = integrations.load(&[
        json!({"id": "aws-1", "provider": "aws", "name": "One", "fields": {"profile": "p", "regions": "us-east-1"}}),
        json!({"id": "gcp-1", "provider": "gcp", "name": "Two", "fields": {"project_id": "p", "key_file": "/k"}}),
        json!({"id": "x-1", "provider": "other", "name": "Skipped", "fields": {}}),
    ]);
    assert_eq!(
        json!(loaded.iter().map(|a| &a.id).collect::<Vec<_>>()),
        want["loaded"]
    );
    let by: Map<String, Value> = ["aws", "gcp", "azure"]
        .iter()
        .map(|p| {
            (
                p.to_string(),
                json!(
                    integrations
                        .accounts_of(p)
                        .iter()
                        .map(|a| &a.id)
                        .collect::<Vec<_>>()
                ),
            )
        })
        .collect();
    assert_eq!(Value::Object(by), want["by_provider"]);
    let one = integrations.account_named("aws-1").unwrap().clone();
    let two = integrations.account_named("gcp-1").unwrap().clone();
    let mut has = Map::new();
    has.insert("aws-profile".into(), json!(integrations.has_keys(&one)));
    has.insert("gcp-before".into(), json!(integrations.has_keys(&two)));
    integrations.remember("gcp-1", &values(&[("project_id", "p"), ("key_file", "/k")]));
    has.insert("gcp-after".into(), json!(integrations.has_keys(&two)));
    assert_eq!(Value::Object(has), want["has_keys"]);

    let azure = integrations
        .add_account(
            "azure",
            "Az",
            &values(&[
                ("tenant_id", " t "),
                ("client_id", "c"),
                ("client_secret", " s "),
                ("subscription_id", "sub"),
            ]),
            Some("azure-1"),
        )
        .unwrap();
    assert_eq!(
        json!({"saved": azure.saved(), "has_keys": integrations.has_keys(&azure), "values_of": integrations.values_of(&azure)}),
        want["azure"]
    );
    let updated = integrations.update_account(
        &azure,
        &values(&[
            ("tenant_id", "t2"),
            ("client_id", "c2"),
            ("client_secret", ""),
            ("subscription_id", "s2"),
        ]),
    );
    assert_eq!(updated.saved(), want["azure_update"]);
    let again = integrations.account_named("azure-1").unwrap().clone();
    assert_eq!(
        json!([
            integrations.has_keys(&again),
            integrations.values_of(&again)
        ]),
        want["azure_update_keys"]
    );
    let keys = integrations
        .add_account(
            "aws",
            "Keys",
            &values(&[
                ("access_key_id", "A"),
                ("secret_access_key", "S"),
                ("regions", "us-east-1"),
            ]),
            Some("aws-keys"),
        )
        .unwrap();
    assert_eq!(
        json!([keys.saved(), integrations.has_keys(&keys)]),
        want["aws_keys"]
    );

    let with = |pairs: &[(&str, &str)]| Some(values(pairs));
    let shown = |env: Option<Values>| json!(env);
    let exec = want["exec_environment"].clone();
    assert_eq!(shown(integrations.exec_environment(None)), exec["none"]);
    assert_eq!(
        shown(integrations.exec_environment(with(&[("A", "1")]).as_ref())),
        exec["other"]
    );
    assert_eq!(
        shown(
            integrations
                .exec_environment(with(&[("A", "1"), (ACCOUNT_VARIABLE, "aws-keys")]).as_ref())
        ),
        exec["known"]
    );
    assert_eq!(
        shown(integrations.exec_environment(with(&[(ACCOUNT_VARIABLE, "nope")]).as_ref())),
        exec["unknown"]
    );
    assert_eq!(
        shown(integrations.exec_environment(with(&[(ACCOUNT_VARIABLE, "azure-1")]).as_ref())),
        exec["nokeys"]
    );
}

struct Cloud {
    work: tempfile::TempDir,
    bin: PathBuf,
    log: PathBuf,
    integrations: Integrations,
}

fn cloud() -> Cloud {
    let work = tempfile::tempdir().unwrap();
    let bin = work.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    let log = work.path().join("calls.log");
    let script = std::fs::read_to_string(fixtures().join("fake_program.sh"))
        .unwrap()
        .replace("@LOG@", &log.to_string_lossy());
    for program in ["aws", "az", "kubelogin", "gcloud"] {
        let path = bin.join(program);
        std::fs::write(&path, &script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let integrations =
        Integrations::in_folder(&work.path().join("config"), AwsFiles::default()).with_path(&bin);
    Cloud {
        work,
        bin,
        log,
        integrations,
    }
}

impl Cloud {
    fn calls(&self) -> Value {
        let text = std::fs::read_to_string(&self.log).unwrap_or_default();
        std::fs::write(&self.log, "").unwrap();
        let work = self.work.path().to_string_lossy().into_owned();
        Value::Array(
            text.lines()
                .map(|line| {
                    Value::Array(
                        line.replace(&work, "<work>")
                            .split('\t')
                            .map(|p| json!(p))
                            .collect(),
                    )
                })
                .collect(),
        )
    }

    fn flow(&mut self, account: &Account, typed: &Values, lonely: bool) -> Value {
        if lonely {
            self.integrations =
                Integrations::in_folder(&self.work.path().join("config"), AwsFiles::default())
                    .with_path(self.work.path().join("nowhere"));
        }
        let mut entry = Map::new();
        let found = match self.integrations.discover(account, typed) {
            Ok(found) => {
                entry.insert(
                    "found".into(),
                    json!(
                        found
                            .iter()
                            .map(|f| json!([f.provider, f.name, f.place, f.group, f.context()]))
                            .collect::<Vec<_>>()
                    ),
                );
                Some(found)
            }
            Err(error) => {
                entry.insert("error".into(), json!(error.0));
                None
            }
        };
        entry.insert("discover_calls".into(), self.calls());
        if let Some(found) = found.filter(|f| !f.is_empty()) {
            match self.integrations.plug(&found, account, typed) {
                Ok(plugged) => entry.insert("plugged".into(), json!(plugged.len())),
                Err(error) => entry.insert("plug_error".into(), json!(error.0)),
            };
            entry.insert("plug_calls".into(), self.calls());
            let target = self.integrations.kubeconfig_path(&account.id);
            let document = std::fs::read_to_string(&target)
                .ok()
                .map(|text| serde_yaml::from_str::<Value>(&text).unwrap());
            entry.insert("kubeconfig".into(), document.unwrap_or(Value::Null));
        }
        let _ = &self.bin;
        Value::Object(entry)
    }
}

#[test]
fn discovering_and_plugging_call_the_programs_as_the_python_app_does() {
    let want = golden()["flows"].clone();
    let mut cloud = cloud();
    let cases: Vec<(&str, &str, Values, bool)> = vec![
        (
            "aws-keys",
            "f-aws",
            values(&[
                ("access_key_id", "AKIA1"),
                ("secret_access_key", "s3"),
                ("regions", "us-west-2, eu-west-1"),
            ]),
            false,
        ),
        (
            "aws-profile",
            "f-aws2",
            values(&[("profile", "dev"), ("regions", "us-east-1")]),
            false,
        ),
        (
            "aws-empty-list",
            "f-aws3",
            values(&[("profile", "dev"), ("regions", "empty")]),
            false,
        ),
        (
            "aws-boom",
            "f-aws4",
            values(&[("profile", "dev"), ("regions", "boom")]),
            false,
        ),
        ("aws-missing", "f-aws5", values(&[]), false),
        (
            "aws-no-program",
            "f-aws6",
            values(&[("profile", "dev")]),
            true,
        ),
        (
            "azure",
            "f-az",
            values(&[
                ("tenant_id", "t"),
                ("client_id", "c"),
                ("client_secret", "s"),
                ("subscription_id", "sub"),
            ]),
            false,
        ),
        (
            "azure-denied",
            "f-az2",
            values(&[
                ("tenant_id", "t"),
                ("client_id", "denied"),
                ("client_secret", "s"),
                ("subscription_id", "sub"),
            ]),
            false,
        ),
        (
            "gcp",
            "f-gcp",
            values(&[("project_id", "proj"), ("key_file", "/key.json")]),
            false,
        ),
        (
            "gcp-badjson",
            "f-gcp2",
            values(&[("project_id", "badjson"), ("key_file", "/key.json")]),
            false,
        ),
    ];
    for (name, id, typed, lonely) in cases {
        let provider = match name.split('-').next().unwrap() {
            "azure" => "azure",
            "gcp" => "gcp",
            _ => "aws",
        };
        let mut found = cloud.flow(&account(id, provider), &typed, lonely);
        if lonely {
            cloud = self::cloud();
        }
        // the folder of the run is not the same as the one of the golden
        found = serde_json::from_str(&found.to_string()).unwrap();
        assert_eq!(found, want[name], "flow {name}");
    }
}

#[test]
fn the_sso_accounts_that_count_as_plugged_in_and_forgetting_an_account() {
    let want = golden();
    let folder = tempfile::tempdir().unwrap();
    let files = AwsFiles {
        home: fixtures().join("homes/plain"),
        ..AwsFiles::default()
    };
    let mut integrations = Integrations::in_folder(folder.path(), files);
    integrations.load(&[json!({"id": "mine", "provider": "aws", "name": "mine", "fields": {"profile": "viasession"}})]);
    let sso: Vec<Value> = integrations
        .sso_accounts(Utc::now())
        .iter()
        .map(Account::saved)
        .collect();
    assert_eq!(Value::Array(sso), want["sso_accounts"]);

    integrations.remember("mine", &Values::new());
    let mine = integrations.account_named("mine").unwrap().clone();
    std::fs::create_dir_all(integrations.account_directory("mine")).unwrap();
    std::fs::write(integrations.kubeconfig_path("mine"), "x").unwrap();
    assert_eq!(integrations.kubeconfig_files().len(), 1);
    integrations.remove(&mine);
    assert!(integrations.accounts().is_empty());
    assert!(!integrations.account_directory("mine").exists());
    assert!(integrations.kubeconfig_files().is_empty());
}
