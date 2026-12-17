"""Write golden.json: the spans the Python highlighters color for each sample line.

Run from the repository root:
    QT_QPA_PLATFORM=offscreen .venv/bin/python -I tests-path/make_highlight_fixtures.py
"""

import importlib
import json
import sys
from pathlib import Path

root = Path(__file__).resolve().parents[6]
sys.path.insert(0, str(root / "src"))
sys.path.insert(0, str(root.parent / "kubescope-sdk" / "src"))

json_view = importlib.import_module("kubescope.utils.json_view")
log_view = importlib.import_module("kubescope.utils.log_view")


class Recorder:
    def __init__(self):
        self.spans = []

    def setFormat(self, start, length, fmt):
        self.spans.append([start, start + length, fmt])


def run(highlighter_class, owner_names, text, yaml=False):
    recorder = Recorder()
    highlighter = highlighter_class.__new__(highlighter_class)
    highlighter.setFormat = recorder.setFormat
    highlighter.yaml = yaml
    if highlighter_class is json_view.JsonHighlighter:
        highlighter._rules = [
            (json_view._NUMBER, "number"),
            (json_view._LITERAL, "literal"),
            (json_view._STRING, "string"),
            (json_view._YAML_STRING, "string"),
            (json_view._KEY, "key"),
            (json_view._YAML_KEY, "key"),
        ]
    else:
        for name in ("key", "quoted", "timestamp", "number", "literal"):
            setattr(highlighter, "_" + name, name)
        highlighter._levels = {n: n for n in ("error", "warning", "info", "debug")}
    highlighter.highlightBlock(text)
    return recorder.spans


JSON_LINES = [
    '{"a": 1, "b": [true, null, -2.5e3], "c": "x 12 y"}',
    '  "name": "Zoë ✓", "n": 7',
    "metadata:",
    "  f:metadata: 'it''s 5'",
    "- name: web  # note",
    "  image: \"nginx:1.2\"",
    "key: value: more",
]
LOG_LINES = [
    "2026-01-02T03:04:05.123456789Z INFO started server port=8080 user=ann",
    "2026-01-02T03:04:05Z [error] failed: code=500",
    '{"level":"warn","msg":"slow \\"query\\"","took":12.5,"ok":false}',
    "level=debug msg=\"x\" a.b-c=1 ✓ ERROR WARNING",
    "line {'a': 'b', \"n\": None, 'l': [1, 2, True]} tail",
    "cut {\"a\": 1, \"b\": {",
    "plain text, no markup",
    "ünï 2026-01-02T03:04:05+02:00 TRACE x=1",
]
golden = {
    "json": [{"text": t, "yaml": y, "spans": run(json_view.JsonHighlighter, None, t, y)}
             for t in JSON_LINES for y in (False, True)],
    "log": [{"text": t, "spans": run(log_view.LogHighlighter, None, t)} for t in LOG_LINES],
}
out = Path(__file__).with_name("golden.json")
out.write_text(json.dumps(golden, indent=1, ensure_ascii=False) + "\n", encoding="utf-8")
print(out)
