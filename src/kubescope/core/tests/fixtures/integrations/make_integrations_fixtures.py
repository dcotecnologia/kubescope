"""Makes golden.json from the Python integrations of the app, by running the
same steps the Rust test runs. Run from the root of the repository:
.venv/bin/python -I src/kubescope/core/tests/fixtures/integrations/make_integrations_fixtures.py
"""
import json, os, pathlib, shutil, stat, sys, tempfile
os.environ["QT_QPA_PLATFORM"] = "offscreen"
sys.path.insert(0, "src")
sys.path.insert(0, "../kubescope-sdk/src")
import yaml

here = pathlib.Path("src/kubescope/core/tests/fixtures/integrations")
homes = here / "homes"
shutil.rmtree(homes, ignore_errors=True)

FAR = "2999-01-01T00:00:00Z"
PAST = "2000-01-01T00:00:00Z"

SCENARIOS = {
    "plain": {
        ".aws/config": "[default]\nregion = eu-west-1\n\n[profile dev]\nsso_account_id = 111111111111\nsso_start_url = https://dev.example/start\nregion = us-east-2\n\n[profile role]\nrole_arn = arn:aws:iam::222222222222:role/x\n\n[sso-session shared]\nsso_start_url = https://shared.example/start\n\n[profile viasession]\nsso_session = shared\nsso_account_id = 333333333333\nregion = sa-east-1\n\n[profile expired]\nsso_start_url = https://old.example/start\n",
        ".aws/credentials": "[default]\naws_access_key_id = AKIAXXXXXXXXXXXXXXXX\n[dev]\naws_access_key_id = x\n[extra]\nfoo: bar\n",
        ".aws/sso/cache/a.json": json.dumps({"startUrl": "https://dev.example/start", "expiresAt": FAR, "accessToken": "never read"}),
        ".aws/sso/cache/b.json": json.dumps({"startUrl": "https://shared.example/start", "expiresAt": PAST, "refreshToken": "r", "registrationExpiresAt": FAR}),
        ".aws/sso/cache/c.json": json.dumps({"startUrl": "https://old.example/start", "expiresAt": PAST, "refreshToken": "r", "registrationExpiresAt": PAST}),
        ".aws/sso/cache/d.json": "{broken",
        ".aws/sso/cache/e.txt": json.dumps({"startUrl": "https://dev.example/start", "expiresAt": FAR}),
        ".aws/sso/cache/f.json": json.dumps([1, 2]),
    },
    "none": {},
    "tricky": {
        ".aws/config": "# a comment\n; another\n[DEFAULT]\nregion = ap-south-1\nsso_account_id = 999\n\n[profile  spaced ]\nsso_start_url=https://s.example\n\n[profile a]\nsso_start_url: https://a.example/\n  continued\nregion = \n\n  indented comment-ish\n[profile Upper]\nSSO_START_URL = https://u.example\nrole_arn = a:b:c:d:444444444444:e\n[PROFILE nope]\nsso_start_url = https://n.example\n[profile é]\nsso_start_url = https://é.example\n",
        ".aws/sso/cache/x.json": json.dumps({"startUrl": "https://a.example/\ncontinued", "expiresAt": FAR}),
        ".aws/sso/cache/y.json": json.dumps({"startUrl": "https://u.example", "expiresAt": "garbage"}),
    },
    "duplicate-section": {".aws/config": "[profile a]\nx = 1\n[profile a]\ny = 2\n", ".aws/credentials": "[solo]\nk = v\n"},
    "duplicate-option": {".aws/config": "[profile a]\nx = 1\nx = 2\n", ".aws/credentials": "[solo]\nk = v\n"},
    "no-header": {".aws/config": "x = 1\n[profile a]\n", ".aws/credentials": "[solo]\nk = v\n"},
    "no-delimiter": {".aws/config": "[profile a]\njust a line\n", ".aws/credentials": "[solo]\nk = v\n"},
    "crlf": {".aws/config": "[profile a]\r\nsso_start_url = https://a\r\nregion = r1\r\n", ".aws/sso/cache/a.json": json.dumps({"startUrl": "https://a", "expiresAt": FAR})},
    "bad-utf8": {},
    "moved": {"elsewhere/cfg": "[profile moved]\nsso_start_url = https://m\n", "elsewhere/cred": "[cr]\nk=v\n"},
}
for name, files in SCENARIOS.items():
    for rel, text in files.items():
        path = homes / name / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")
    (homes / name).mkdir(parents=True, exist_ok=True)
(homes / "bad-utf8/.aws").mkdir(parents=True, exist_ok=True)
(homes / "bad-utf8/.aws/config").write_bytes(b"[profile a]\nsso_start_url = \xff\xfe\n")
(homes / "none/.keep").write_text("")

work = pathlib.Path(tempfile.mkdtemp())
os.environ["KUBESCOPE_CONFIG_DIR"] = str(work / "config")
from kubescope import integrations as I

out = {}
out["ini"] = {}
for name in SCENARIOS:
    os.environ["HOME"] = str((homes / name).resolve())
    os.environ.pop("AWS_CONFIG_FILE", None); os.environ.pop("AWS_SHARED_CREDENTIALS_FILE", None)
    if name == "moved":
        os.environ["AWS_CONFIG_FILE"] = str((homes / name / "elsewhere/cfg").resolve())
        os.environ["AWS_SHARED_CREDENTIALS_FILE"] = str((homes / name / "elsewhere/cred").resolve())
    try:
        aws = I.aws_profiles()
    except Exception as error:
        aws = f"crash {type(error).__name__}"
    try:
        sso = [[p.name, p.account, p.region, p.signed_in] for p in I.sso_profiles()]
    except Exception as error:
        sso = f"crash {type(error).__name__}"
    out["ini"][name] = {"aws": aws, "sso": sso}

EXPIRES = ["2999-01-01T00:00:00Z", "2000-01-01T00:00:00UTC", "2999-01-01T00:00:00", "2999-01-01", "garbage", "", "2999-01-01T00:00:00.123456Z",
           "2999-01-01 00:00:00+02:00", "29991231T000000Z", "2000-01-01T00:00:00+00:00", "2999-01-01T00:00:00+0000", "2999-01-01T00:00",
           "2999-13-01", "2999-02-30", "2999-01-01T24:00:00", "2999-01-01T10", "2999-01-01T00:00:00.5Z", "2999-01-01T00:00:00-05:00",
           "2000-01-01T00:00:00-23:59", "2999-01-01T00:00:00,5Z", "  2999-01-01", "2999-01-01T00:00:00.1234567Z", "1999-12-31T23:59:59+0100"]
out["expired"] = {e: I._expired(e) for e in EXPIRES} | {"<number>": I._expired(5), "<none>": I._expired(None)}

VALUES = {
    "aws-keys": ("aws", {"access_key_id": "AKIA1", "secret_access_key": "s3", "session_token": "tok", "regions": " us-west-2 , ,eu-west-1,"}),
    "aws-keys-notoken": ("aws", {"access_key_id": "AKIA1", "secret_access_key": "s3"}),
    "aws-profile": ("aws", {"profile": "dev", "regions": "sa-east-1"}),
    "aws-empty": ("aws", {}),
    "aws-onekey": ("aws", {"access_key_id": "AKIA1"}),
    "aws-blank-profile": ("aws", {"profile": "   ", "secret_access_key": "x", "access_key_id": "y"}),
    "azure-full": ("azure", {"tenant_id": "t", "client_id": "c", "client_secret": "s", "subscription_id": "sub"}),
    "azure-partial": ("azure", {"tenant_id": "t", "client_id": " "}),
    "gcp-full": ("gcp", {"project_id": "p", "key_file": "/k.json"}),
    "gcp-empty": ("gcp", {"project_id": "p"}),
}
out["values"] = {}
for name, (prov, values) in VALUES.items():
    account = I.Account("acc-1", prov, "n", {})
    entry = {"missing": I.missing(prov, values), "regions": I.regions(values)}
    try:
        entry["environment"] = {k: v.replace(str(work), "<config>") for k, v in I.environment(account, values).items()}
    except KeyError as error:
        entry["environment"] = f"keyerror {error}"
    out["values"][name] = entry

# accounts and keys
I.load([{"id": "aws-1", "provider": "aws", "name": "One", "fields": {"profile": "p", "regions": "us-east-1"}},
        {"id": "gcp-1", "provider": "gcp", "name": "Two", "fields": {"project_id": "p", "key_file": "/k"}},
        {"id": "x-1", "provider": "other", "name": "Skipped", "fields": {}}])
steps = {}
steps["loaded"] = [a.id for a in I.accounts()]
steps["by_provider"] = {p: [a.id for a in I.accounts(p)] for p in ("aws", "gcp", "azure")}
one = I.account_named("aws-1"); two = I.account_named("gcp-1")
steps["has_keys"] = {"aws-profile": I.has_keys(one), "gcp-before": I.has_keys(two)}
I.remember("gcp-1", {"project_id": "p", "key_file": "/k"})
steps["has_keys"]["gcp-after"] = I.has_keys(two)
azure = I.add_account("azure", "Az", {"tenant_id": " t ", "client_id": "c", "client_secret": " s ", "subscription_id": "sub"}, "azure-1")
steps["azure"] = {"saved": azure.saved(), "has_keys": I.has_keys(azure), "values_of": I.values_of(azure)}
steps["azure_update"] = I.update_account(azure, {"tenant_id": "t2", "client_id": "c2", "client_secret": "", "subscription_id": "s2"}).saved()
steps["azure_update_keys"] = [I.has_keys(I.account_named("azure-1")), I.values_of(I.account_named("azure-1"))]
aws_keys = I.add_account("aws", "Keys", {"access_key_id": "A", "secret_access_key": "S", "regions": "us-east-1"}, "aws-keys")
steps["aws_keys"] = [aws_keys.saved(), I.has_keys(aws_keys)]
env = {"A": "1", I.ACCOUNT_VARIABLE: "aws-keys"}
steps["exec_environment"] = {
    "none": I.exec_environment(None),
    "other": I.exec_environment({"A": "1"}),
    "known": {k: v for k, v in (I.exec_environment(env) or {}).items()},
    "unknown": I.exec_environment({I.ACCOUNT_VARIABLE: "nope"}),
    "nokeys": I.exec_environment({I.ACCOUNT_VARIABLE: "azure-1"}),
}
steps["sso_accounts_used"] = None
out["accounts"] = steps

# the programs: fakes that write down how they were called
bin_dir = work / "bin"; bin_dir.mkdir()
log = work / "calls.log"
SCRIPT = (here / "fake_program.sh").read_text().replace("@LOG@", str(log))
for program in ("aws", "az", "kubelogin", "gcloud"):
    path = bin_dir / program
    path.write_text(SCRIPT)
    path.chmod(path.stat().st_mode | stat.S_IEXEC)
real_path = os.environ["PATH"]


def calls():
    text = log.read_text() if log.exists() else ""
    log.write_text("")
    return [line.replace(str(work), "<work>").split("\t") for line in text.splitlines()]


def run(name, account, values, expect_plug=True, path=str(bin_dir)):
    os.environ["PATH"] = path
    entry = {}
    try:
        found = I.discover(account, values)
        entry["found"] = [[f.provider, f.name, f.place, f.group, f.context] for f in found]
    except I.IntegrationError as error:
        found = None
        entry["error"] = str(error)
    entry["discover_calls"] = calls()
    if found:
        try:
            plugged = I.plug(found, account, values)
            entry["plugged"] = len(plugged)
        except I.IntegrationError as error:
            entry["plug_error"] = str(error)
        entry["plug_calls"] = calls()
        target = I.kubeconfig_path(account.id)
        entry["kubeconfig"] = yaml.safe_load(target.read_text()) if target.exists() else None
    os.environ["PATH"] = real_path
    return entry


flows = {}
def acct(i, p): return I.Account(i, p, "n", {})
flows["aws-keys"] = run("aws-keys", acct("f-aws", "aws"), {"access_key_id": "AKIA1", "secret_access_key": "s3", "regions": "us-west-2, eu-west-1"})
flows["aws-profile"] = run("aws-profile", acct("f-aws2", "aws"), {"profile": "dev", "regions": "us-east-1"})
flows["aws-empty-list"] = run("x", acct("f-aws3", "aws"), {"profile": "dev", "regions": "empty"})
flows["aws-boom"] = run("x", acct("f-aws4", "aws"), {"profile": "dev", "regions": "boom"})
flows["aws-missing"] = run("x", acct("f-aws5", "aws"), {})
flows["aws-no-program"] = run("x", acct("f-aws6", "aws"), {"profile": "dev"}, path=str(work / "nowhere"))
flows["azure"] = run("azure", acct("f-az", "azure"), {"tenant_id": "t", "client_id": "c", "client_secret": "s", "subscription_id": "sub"})
flows["azure-denied"] = run("x", acct("f-az2", "azure"), {"tenant_id": "t", "client_id": "denied", "client_secret": "s", "subscription_id": "sub"})
flows["gcp"] = run("gcp", acct("f-gcp", "gcp"), {"project_id": "proj", "key_file": "/key.json"})
flows["gcp-badjson"] = run("x", acct("f-gcp2", "gcp"), {"project_id": "badjson", "key_file": "/key.json"})
out["flows"] = flows

# the SSO accounts that count as plugged in
os.environ["HOME"] = str((homes / "plain").resolve())
os.environ.pop("AWS_CONFIG_FILE", None)
I.load([{"id": "mine", "provider": "aws", "name": "mine", "fields": {"profile": "viasession"}}])
out["sso_accounts"] = [a.saved() for a in I.sso_accounts()]
# remove
I.remember("mine", {})
a = I.account_named("mine")
I.account_directory("mine").mkdir(parents=True, exist_ok=True)
I.kubeconfig_path("mine").write_text("x")
out["kubeconfig_files_before"] = [p.replace(str(work), "<work>") for p in I.kubeconfig_files()]
I.remove(a)
out["after_remove"] = {"accounts": [x.id for x in I.accounts()], "dir": I.account_directory("mine").exists(), "files": I.kubeconfig_files()}

(here / "golden.json").write_text(json.dumps(out, indent=1, sort_keys=True, ensure_ascii=False), encoding="utf-8")
print(len(json.dumps(out)))
