"""Writes the inputs and, from the Python Settings, the files the Rust one must
reproduce byte by byte."""
import json, pathlib, sys, tempfile
sys.path.insert(0, "src")
from kubescope.settings import Settings

out = pathlib.Path("src/kubescope/core/tests/fixtures/settings")
cases = {
    "empty": "{}",
    "not_a_mapping": "[1, 2, 3]",
    "invalid_json": "{ this is not json",
    "valid_full": json.dumps({
        "language": "pt_BR", "timezone": "America/Sao_Paulo", "theme": "light",
        "remember_last_context": False, "last_context": "prod", "last_screen": [2, "pods"],
        "context_namespaces": {"prod": "shop"}, "context_aliases": {"arn:aws:eks:x:1:cluster/a": "Produção"},
        "disabled_contexts": ["z", "a"], "hidden_columns": {"pods": [3, 1]}, "list_sort": {"pods": [2, "desc"]},
        "pinned_views": ["pods", "nodes"], "recent_screens": ["pods", "nodes"], "column_widths": {"pods": {"0": 120}},
        "write_mode": True, "text_size": 115, "sidebar_width": 300, "tray_icon": "dark", "terminal": " alacritty -e ",
        "kubeconfig_files": ["/a/config", "/b/config"], "update_checked_at": 1797500000.5, "window_geometry": "AdnQywAD",
        "unknown_key": "dropped"}, indent=2, ensure_ascii=False),
    "damaged": json.dumps({
        "language": "português!", "timezone": "Mars/Base", "theme": "   ", "remember_last_context": 0,
        "last_screen": [1], "context_namespaces": {"ok": "shop", "bad": "Not_Valid", "n": 5, "long": "a" * 64},
        "context_aliases": {"a": "  Alias ", "b": "   ", "c": 5, "d": True, "e": None},
        "disabled_contexts": ["b", "a", 3, "a"], "hidden_columns": {"ok": [2, 2, 1], "neg": [-1], "str": ["1"], "notlist": 4},
        "list_sort": {"ok": [1, "asc"], "bad1": [1, "up"], "bad2": [-1, "asc"], "bad3": [1], "bad4": "x", "bool": [True, "asc"]},
        "pinned_views": ["a", "a", "  ", 5, "b"], "recent_screens": [f"s{i}" for i in range(12)] + ["s1"],
        "column_widths": {"v": {"0": 10, "1": 20, "2": 2000, "3": 2001, "x": 100, "4": 50.5, "5": True}, "w": "bad"},
        "dismissed_checks": ["b", " ", "a", "b", 2], "kubeconfig_files": [" /a ", "", 3, "/b"],
        "sign_in_commands": {" oci ": " oci session authenticate ", "x": " ", "": "y", "n": 1},
        "shortcuts": {"refresh": " F9 ", "pods": 4, "kubescope.x.y": " K ", "typo": "Z"},
        "text_size": 99, "sidebar_width": 100, "tray_icon": "neon", "terminal": "x" * 301, "last_seen_version": "v" * 41,
        "extensions": {"good.id": {"a": 1}, "Bad": {}, "nodict": 1, "x" * 101: {}},
        "extensions_offered": ["a.b", "A", "a.b", 1], "extension_updates_seen": ["ok@1"] + ["x"] * 3,
        "menu_collapsed": ["network", "bogus", "workloads"], "folded_sections": ["B", "", "A", "B"],
        "section_order": ["b", "a", "b", ""], "update_checked_at": True, "extension_updates_checked_at": -5}, ensure_ascii=False),
    "old_assistant": json.dumps({
        "assistant_enabled": True, "assistant_panel": "right", "assistant_consent": {"a": 1}, "assistant": "x",
        "shortcuts": {"assistant": "Ctrl+G", "refresh": "F6"},
        "extensions": {"kubescope.gabi": {"enabled": False}, "other.ext": {"k": 1}}}),
    "old_search": json.dumps({"shortcuts": {"search": "Ctrl+K", "search_alt": "Ctrl+/", "kubescope.search.open": "Ctrl+Alt+K"}}),
    "accounts": json.dumps({"integration_accounts": [
        {"id": "a1", "provider": "aws", "name": "Prod", "fields": {"profile": "p", "n": 1, "r": "x"}},
        {"id": "a1", "provider": "aws", "name": "Dup"}, {"id": "", "provider": "aws", "name": "x"},
        {"id": "a2", "provider": "gcp", "name": "G", "fields": "bad"}, "text", {"id": 3, "provider": "x", "name": "y"}]}),
    "unicode": json.dumps({"context_aliases": {"ñ": "Ação", "日本": "テスト"}, "last_context": "contexto-ç",
                           "language": "zh_TW", "timezone": "Asia/Tokyo"}, ensure_ascii=True),
}
for name, text in cases.items():
    (out / f"{name}.in.json").write_text(text, encoding="utf-8")
    with tempfile.TemporaryDirectory() as folder:
        path = pathlib.Path(folder) / "settings.json"
        path.write_text(text, encoding="utf-8")
        settings = Settings(path)
        settings.save()
        (out / f"{name}.expected.json").write_text(path.read_text(encoding="utf-8"), encoding="utf-8")
print(len(cases), "cases")
