"""Makes golden.json from the Python theme module of the app. Run from the root
of the repository: .venv/bin/python -I src/kubescope/core/tests/fixtures/theme/make_theme_fixtures.py
"""
import hashlib, json, os, pathlib, shutil, sys, tempfile
os.environ["QT_QPA_PLATFORM"] = "offscreen"
sys.path.insert(0, "src")
here = pathlib.Path("src/kubescope/core/tests/fixtures/theme")
scenario = here / "scenario"
real = pathlib.Path("src/kubescope/themes")

# the folders of the scenario: what the app ships and what the person has
for folder in ("bundled", "user"):
    shutil.rmtree(scenario / folder, ignore_errors=True)
    (scenario / folder).mkdir(parents=True)
for name in ("dark", "light"):
    shutil.copyfile(real / f"{name}.json", scenario / "bundled" / f"{name}.json")
W = lambda p, text: p.write_text(text, encoding="utf-8")
W(scenario / "bundled/alpha.json", json.dumps({"name": "Alpha", "base": "dark", "colors": {"page": "#101010", "on_accent": "#FAFAFA"}}, indent=4, sort_keys=True) + "\n")
W(scenario / "bundled/beta.json", json.dumps({"name": "beta ünï", "colors": {"accent": "#112233"}, "opacity": {"page": 0.5}}, indent=4) + "\n")
W(scenario / "bundled/broken.json", "{not json")
W(scenario / "bundled/invalid.json", json.dumps({"name": "Invalid", "colors": {"page": "red"}}))
W(scenario / "bundled/mine.json", json.dumps({"name": "Bundled mine"}))
W(scenario / "user/mine.json", json.dumps({"name": "Mine", "base": "dark", "colors": {"text": "#ABCDEF"}, "opacity": {"surface": 0.25}}))
W(scenario / "user/zebra.json", json.dumps({"name": "zebra"}))
W(scenario / "user/Apple.json", json.dumps({"name": "Äpfel"}))
W(scenario / "user/apple2.json", json.dumps({"name": "apple"}))
W(scenario / "user/dark.json", json.dumps({"name": "Fake dark"}))
W(scenario / "user/damaged.json", "[1, 2")
W(scenario / "user/noname.json", json.dumps({"colors": {}}))
W(scenario / "user/badcolor.json", json.dumps({"name": "Bad", "colors": {"page": "#12"}}))
W(scenario / "user/notes.txt", "not a theme")

work = pathlib.Path(tempfile.mkdtemp())
os.environ["KUBESCOPE_CONFIG_DIR"] = str(work)
from kubescope import theme

shutil.copytree(scenario / "user", work / "themes")
theme.BUNDLED_DIRECTORY = scenario / "bundled"


def dump(t):
    return {"id": t.id, "name": t.name, "base": t.base, "colors": t.colors, "on_accent": t.on_accent,
            "builtin": t.builtin, "opacity": t.opacity}


def attempt(f):
    try:
        return {"ok": f()}
    except ValueError as error:
        return {"error": str(error)}


out = {"steps": {}}
S = out["steps"]
S["builtins"] = {"light": dump(theme.LIGHT_THEME), "dark": dump(theme.DARK_THEME),
                 "surface": theme.SURFACE}
S["tokens"] = {t.id: theme.theme_tokens(t) for t in (theme.LIGHT_THEME, theme.DARK_THEME)}
S["opacity"] = {t.id: theme.theme_opacity(t) for t in (theme.LIGHT_THEME, theme.DARK_THEME)}

DOCS = [
    ("min", {"name": "A"}), ("dark", {"name": " Spaced ", "base": "dark", "colors": {"page": "#0A0B0C", "on_accent": "#ABCDEF"}}),
    ("nobase", {"name": "x", "base": "nope"}), ("colors-list", {"name": "x", "colors": []}),
    ("short", {"name": "x", "colors": {"page": "#12345"}}), ("long", {"name": "x", "colors": {"page": "#abcdef1"}}),
    ("word", {"name": "x", "colors": {"page": "red"}}), ("token", {"name": "x", "colors": {"nothing": "#000000"}}),
    ("num", {"name": "x", "colors": {"page": 5}}),
    ("op-list", {"name": "x", "opacity": []}), ("op-bool", {"name": "x", "opacity": {"page": True}}),
    ("op-big", {"name": "x", "opacity": {"page": 1.5}}), ("op-neg", {"name": "x", "opacity": {"page": -0.1}}),
    ("op-role", {"name": "x", "opacity": {"nothing": 0.5}}), ("op-int", {"name": "x", "opacity": {"page": 1, "text": 0}}),
    ("op-str", {"name": "x", "opacity": {"page": "0.5"}}), ("op-on", {"name": "x", "opacity": {"on_accent": 0.5}}),
    ("blank", {"name": "   "}), ("name-num", {"name": 3}), ("list", [1]), ("none", None), ("str", "x"),
    ("all", {"name": "All", "base": "light", "colors": {"surface_alt": "#010203", "border": "#040506", "topbar_text": "#070809"}, "opacity": {"topbar": 0.9}}),
]
S["parse"] = {i: attempt(lambda d=d: dump(theme.parse_theme(i, d))) for i, d in DOCS}

S["custom_loaded"] = {k: dump(v) for k, v in theme.load_custom_themes().items()}
S["available_1"] = [t.id for t in theme.available_themes()]
offered = [("zeta", {"name": "Zeta", "base": "dark"}), ("light", {"name": "Not light"}), ("bad", {"name": 1}),
           ("mine", {"name": "Contributed mine"}), ("Ångström", {"name": "ångström"})]
theme.set_contributed_themes(offered)
S["contributed"] = {i: theme.is_contributed(i) for i in ("zeta", "light", "bad", "mine", "dark", "Ångström")}
S["available_2"] = [[t.id, t.name] for t in theme.available_themes()]
S["bundled_ids"] = sorted(theme.bundled_theme_ids())
S["install_1"] = theme.install_bundled_themes()
S["install_2"] = theme.install_bundled_themes()
S["files_after_install"] = {p.name: p.read_text(encoding="utf-8") for p in sorted((work / "themes").glob("*"))}
S["can_delete"] = {i: theme.can_delete_theme(i) for i in ("dark", "light", "alpha", "beta", "zeta", "mine", "zebra", "nope", "broken")}
S["available_3"] = [[t.id, t.name] for t in theme.available_themes()]

COLORS = ["#ffffff", "#FFFFFF", "#f7f7fa", "#F7F7FA", "#20232a", "#3220a0", "#123456", "#e1e3e9", "#fff"]
SHEET = ("QWidget { background: #f7f7fa; color: #20232a; border: 1px solid #E1E3E9; }\n"
         "QPushButton:hover{background-color:#ffffff;color:#FFFFFF;selection-color:#ffffff}\n"
         "QLabel { font-size: 12px; min-height: 20px; border-color : #3220a0 ; background: qlineargradient(x1:0, stop:0 #ffffff, stop:1 #f3f4f7) }\n"
         "QFrame { color: #ffffff; padding: 2px; margin: 0px #fffffff; }")
uis = sorted(pathlib.Path("src/kubescope/ui").glob("*.ui"))
THEMES = ["dark", "light", "nope", "mine", "zeta", "alpha", "beta"]
S["active"] = {}
for name in THEMES:
    theme.set_theme(name)
    S["active"][name] = {
        "id": theme.active_theme(),
        "themed": [[c, theme.themed(c), theme.themed(c, text=True)] for c in COLORS],
        "translucent": theme.translucent(),
        "sheet": theme.themed_stylesheet(SHEET),
        "ui": {p.name: hashlib.sha256(theme.themed_stylesheet(p.read_text(encoding="utf-8")).encode()).hexdigest() for p in uis},
    }
S["scale"] = {str(p): theme.scale_stylesheet(SHEET + " QX { font-size: 13px; min-height: 7px; font-size:0px}", p)
              for p in (-5, 0, 1, 33, 50, 99, 100, 101, 110, 125, 150, 250)}
S["scale_ui"] = {str(p): {u.name: hashlib.sha256(theme.scale_stylesheet(u.read_text(encoding="utf-8"), p).encode()).hexdigest() for u in uis} for p in (90, 100, 115, 140)}
S["slugify"] = {n: theme.slugify(n) for n in ("Midnight Blue", "  --x--  ", "", "Ünï Çode", "ß straße", "日本語", "a_b.c", "ſ K Kelvin", "UPPER 42")}

theme.set_theme("dark")
OP = {"page": 0.5, "surface": 1.0, "text": 0.0, "topbar": 0.125, "border": 0.285, "good": 0.995, "bad": 0.333333}
SAVES = [
    ("New one", "dark", {"page": "#000000", "text": "#E6E9EE"}, None, None),
    ("New one", "dark", {"page": "#101010", "on_accent": "#ffffff"}, None, OP),
    ("New one", "light", {}, None, {"page": 1.0}),
    ("Ünï ✓ 𝄞", "light", {"accent": "#ABCDEF"}, None, {"page": 0.7}),
    ("Replaced", "dark", {"page": "#111111"}, "mine", {"topbar": 0.4}),
    ("Plain", "light", theme.theme_tokens(theme.LIGHT_THEME), None, None),
    ("Dark again", "dark", theme.theme_tokens(theme.DARK_THEME), "dark-again", {}),
    ("Bad", "light", {"page": "bad"}, "bad-one", None),
    ("Nobase", "none", {}, None, None),
    ("Dark", "dark", {}, None, None),
]
S["saves"] = []
for name, base, tokens, tid, op in SAVES:
    try:
        result = attempt(lambda: dump(theme.save_custom_theme(name, base, tokens, tid, op)))
    except KeyError as error:
        result = {"keyerror": str(error)}
    files = {p.name: p.read_text(encoding="utf-8") for p in sorted((work / "themes").glob("*.json"))}
    S["saves"].append({"result": result, "files": files})
S["delete"] = {}
for tid in ("new-one", "alpha", "dark", "mine", "zeta", "never-there", "new-one-2"):
    S["delete"][tid] = attempt(lambda tid=tid: theme.delete_custom_theme(tid) or True)
S["files_end"] = sorted(p.name for p in (work / "themes").glob("*"))
(here / "golden.json").write_text(json.dumps(out, indent=1, sort_keys=True, ensure_ascii=False), encoding="utf-8")
print(len(json.dumps(out)))
