"""Makes golden.json from the Python updates of the app, running the scenarios of
scenarios.json with a fake GitHub. Run from the root of the repository:
.venv/bin/python -I src/kubescope/core/tests/fixtures/updates/make_updates_fixtures.py
"""
import email.message, json, os, pathlib, sys, urllib.error
os.environ["QT_QPA_PLATFORM"] = "offscreen"
sys.path[:0] = ["src", "../kubescope-sdk/src"]
from kubescope.utils import updates

here = pathlib.Path("src/kubescope/core/tests/fixtures/updates")
scenarios = json.loads((here / "scenarios.json").read_text())


def fake(table):
    def get(path):
        entry = table.get(path, {"http": {"code": 404}})
        if "ok" in entry:
            return entry["ok"]
        if "http" in entry:
            headers = email.message.Message()
            for key, name in (("remaining", "X-RateLimit-Remaining"), ("reset", "X-RateLimit-Reset")):
                if key in entry["http"]:
                    headers[name] = entry["http"][key]
            raise urllib.error.HTTPError("u", entry["http"]["code"], "x", headers, None)
        if "network" in entry:
            raise urllib.error.URLError(entry["network"])
        raise ValueError(entry["json"])
    return get


def shown(release):
    if release is None:
        return None
    return {"version": release.version, "url": release.url, "notes": release.notes,
            "assets": [[a.name, a.url, a.sha256] for a in release.assets]}


def attempt(call):
    try:
        return {"ok": shown(call())}
    except urllib.error.HTTPError as error:
        return {"http": error.code}
    except OSError:
        return {"network": True}
    except ValueError:
        return {"json": True}


out = {"pure": {}, "scenarios": {}}
TEXTS = ["1.2.3", "v1.2.3", " v1.2.3 ", "1.2", "1.2.3-rc1", "1.2.3rc1", "1.3.0-rc.1", "1.3.0a2", "1.3.0-beta1", "1.3.0.dev3",
         "1.3.0c", "1.3.0-alpha", "v1.3.0b", "1.2.3.4", "x", "", "1.2.3-final", "01.02.03", "99999999999999999999.0.0"]
for text in TEXTS:
    key = updates.release_key(text)
    out["pure"][text] = {"version": updates.parse_version(text), "key": key,
                         "package": updates.package_version(key) if key else None,
                         "pre": updates.is_pre_release(key) if key else None,
                         "tags": updates._tags_of(key) if key else None}
for name, table in scenarios.items():
    updates._get = fake(table)
    entry = {}
    entry["release_of"] = {v: attempt(lambda v=v: updates.release_of(v)) for v in ("1.2.0", "v1.2.0", "1.3.0rc1", "1.3.0-rc1", "0.0.1", "bad", "1.2.1")}
    entry["latest"] = {"stable": attempt(lambda: updates.latest_release()), "pre": attempt(lambda: updates.latest_release(True))}
    checks = {}
    for current in ("1.1.0", "1.2.0", "1.3.0rc1", "1.2.0rc2", "1.9.9", "unknown", "0.0.0"):
        result = updates.check_for_update(current)
        checks[current] = {"status": result.status, "release": shown(result.release), "limited_until": result.limited_until}
    entry["check"] = checks
    out["scenarios"][name] = entry
(here / "golden.json").write_text(json.dumps(out, indent=1, sort_keys=True, ensure_ascii=False), encoding="utf-8")
print(len(json.dumps(out)))
