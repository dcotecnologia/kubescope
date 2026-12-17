"""Makes golden.json from the Python i18n of the app: the real languages of the
app and the scenario of folders next to this file. Run from the root of the
repository: .venv/bin/python -I src/kubescope/core/tests/fixtures/i18n/make_i18n_fixtures.py
"""
import json, os, pathlib, sys, types
os.environ["QT_QPA_PLATFORM"] = "offscreen"
sys.path.insert(0, "src")
from kubescope import i18n
from PySide6.QtCore import QLocale

here = pathlib.Path("src/kubescope/core/tests/fixtures/i18n")
scenario = here / "scenario"
real_bundled = i18n.BUNDLED_DIRECTORY

CHOICES = ["auto", "en", "en_US", "en_GB", "pt", "pt_BR", "pt_PT", "zh", "zh_HK", "zh_CN", "zh_TW", "zh_MO",
           "fr_CA", "de_AT", "xx", "", "ES", "es_419", "he", "ja_JP"]
SYSTEMS = ["en_US", "pt_BR", "pt_PT", "zh_HK", "zh_MO", "zh_CN", "de_AT", "C", "ja_JP", "es_MX", "he_IL", "xx_YY"]


def resolve(choice, system):
    real = i18n.QLocale
    i18n.QLocale = types.SimpleNamespace(system=lambda: types.SimpleNamespace(name=lambda: system))
    try:
        return i18n.resolve_language(choice)
    finally:
        i18n.QLocale = real


def summary():
    langs = i18n.languages()
    return {
        "languages": {
            code: {
                "name": lang.name, "rtl": lang.right_to_left, "contexts": len(lang.strings),
                "strings": sum(len(v) for v in lang.strings.values()),
                "chars": sum(len(t) for v in lang.strings.values() for t in v.values()),
                "sample": {c: dict(sorted(v.items())[:2]) for c, v in sorted(lang.strings.items())[:3]},
            } for code, lang in langs.items()
        },
        "available": [[c, n] for c, n in i18n.available_languages().items()],
        "choices": [[c, n] for c, n in i18n.language_choices()],
        "english_names": i18n.english_names(),
        "language_names": {c: i18n.language_name(c) for c in ["en_US", "pt", "pt_BR", "zh_TW", "xx_YY", "ja"]
                           if i18n.resolve_language(c) in i18n.available_languages()},
        "resolve": {f"{c}|{s}": resolve(c, s) for c in CHOICES for s in SYSTEMS},
    }


golden = {"real": summary()}
i18n.BUNDLED_DIRECTORY = scenario / "bundled"
os.environ["KUBESCOPE_CONFIG_DIR"] = str(scenario / "config")
i18n.reload_languages()
i18n.set_extension_languages("a.ext", scenario / "ext1")
i18n.set_extension_languages("b.ext", scenario / "ext2")
golden["scenario"] = summary()
(here / "golden.json").write_text(json.dumps(golden, ensure_ascii=False, indent=1, sort_keys=True) + "\n", encoding="utf-8")
print({k: len(v["languages"]) for k, v in golden.items()})
