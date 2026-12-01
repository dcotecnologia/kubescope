import html
import json
from typing import Any

import yaml
from kubescope.sdk.models import (
    DetailRow,
    detail_sections,
    format_cpu,
    format_memory,
    safe_file_name,
)
from PySide6.QtCore import Qt, Signal
from PySide6.QtGui import QColor, QKeySequence, QShortcut
from PySide6.QtWidgets import (
    QAbstractItemView,
    QFrame,
    QHBoxLayout,
    QLabel,
    QPushButton,
    QScrollArea,
    QStackedWidget,
    QTableWidget,
    QTableWidgetItem,
    QVBoxLayout,
    QWidget,
)

from kubescope.theme import themed, themed_stylesheet
from kubescope.utils.fonts import code_font
from kubescope.utils.json_view import style_json_view
from kubescope.views.search_bar import SearchBar
from kubescope.views.widgets import LineNumberEditor, UsageChart

USAGE_REFRESH_MS = 5000
_STYLE = """
QLabel#sectionTitle { font-size: 16px; font-weight: 600; color: #16375f; }
QLabel#subTitle { font-size: 13px; font-weight: 600; color: #4f5966; }
QLabel#rowLabel { color: #4f5966; }
QLabel#rowValue { color: #20232a; }
QLabel#chip { color: #20232a; background: #f3f4f7; border: 1px solid #e1e3e9;
              border-radius: 4px; padding: 2px 8px; }
QLabel#note { color: #6b7380; }
QFrame#rowLine { background: #e1e3e9; max-height: 1px; border: none; }
"""


class DetailTab(QWidget):
    """The details of a resource: an overview laid out in sections (with the
    live usage of a Pod) and the raw JSON or YAML, one click apart."""

    link_clicked = Signal(str, str, str)  # kind, namespace and name to open

    def __init__(
        self, title: str, document: dict[str, Any], live_usage: bool = False
    ) -> None:
        super().__init__()
        self.document = document
        self.title = title
        self._json_text: str | None = None  # made when it is first shown: a large
        self._yaml_text: str | None = None  # document (a Helm release) is slow to
        # write out, and the page opens on the overview, which needs neither
        self.raw_format = "json"
        self.busy = False
        self.closed = False

        self.editor = LineNumberEditor()
        self.editor.setReadOnly(True)
        self.editor.setFont(code_font())
        self.editor.setLineWrapMode(LineNumberEditor.LineWrapMode.NoWrap)
        self.highlighter = style_json_view(self.editor)
        self._editor_format = ""  # what the editor holds: "", "json" or "yaml"

        self.cpu_chart = UsageChart(self.tr("CPU"), format_cpu)
        self.memory_chart = UsageChart(self.tr("Memory"), format_memory)
        self.usage_note = QLabel()
        self.usage_note.setObjectName("note")
        self.usage_box = QWidget()
        self.usage_box.setVisible(live_usage)

        self.overview = QScrollArea()
        self.overview.setWidgetResizable(True)
        self.overview.setFrameShape(QFrame.Shape.NoFrame)
        self.content = self._build_overview()
        self.overview.setWidget(self.content)

        self.stack = QStackedWidget()
        self.stack.addWidget(self.overview)
        self.stack.addWidget(self.editor)

        self.overview_button = QPushButton(self.tr("Overview"))
        self.raw_button = QPushButton(self.tr("Raw JSON"))
        self.yaml_button = QPushButton(self.tr("Raw YAML"))
        for index, button in enumerate(
            (self.overview_button, self.raw_button, self.yaml_button)
        ):
            button.setCheckable(True)
            button.setAutoExclusive(True)
            button.setProperty("variant", "secondary")
            button.clicked.connect(lambda _checked=False, i=index: self.show_page(i))
        header = QHBoxLayout()
        header.addWidget(self.overview_button)
        header.addWidget(self.raw_button)
        header.addWidget(self.yaml_button)
        header.addStretch()
        # the search looks in the raw JSON, which it shows when something is typed
        self.search = SearchBar(self.editor)
        self.search.edited.connect(self._show_raw)
        header.addWidget(self.search, 1)
        find = QShortcut(QKeySequence(QKeySequence.StandardKey.Find), self)
        find.setContext(Qt.ShortcutContext.WidgetWithChildrenShortcut)
        find.activated.connect(self.search.focus)
        layout = QVBoxLayout(self)
        layout.setContentsMargins(0, 0, 0, 0)
        layout.addLayout(header)
        layout.addWidget(self.stack)
        self.show_page(0)
        self.restyle()

    def _show_raw(self) -> None:
        # a search in the overview looks in the format shown last
        self.show_page(2 if self.raw_format == "yaml" else 1)

    @property
    def json_text(self) -> str:
        if self._json_text is None:
            self._json_text = json.dumps(self.document, ensure_ascii=False, indent=2)
        return self._json_text

    @property
    def yaml_text(self) -> str:
        if self._yaml_text is None:
            self._yaml_text = yaml.safe_dump(
                self.document,
                allow_unicode=True,
                sort_keys=False,
                default_flow_style=False,
            )
        return self._yaml_text

    @property
    def raw_text(self) -> str:
        """The text of the format shown last, whether or not its tab was
        shown."""
        return self.yaml_text if self.raw_format == "yaml" else self.json_text

    def _fill_editor(self, yaml_format: bool) -> None:
        """Put the raw text in the editor, once for each format."""
        wanted = "yaml" if yaml_format else "json"
        if self._editor_format == wanted:
            return
        self._editor_format = wanted
        self.editor.setPlainText(self.yaml_text if yaml_format else self.json_text)
        self.highlighter.yaml = yaml_format
        self.highlighter.rehighlight()
        self.search.refresh()

    @property
    def save_name(self) -> str:
        """The file name the shown text is saved under."""
        return safe_file_name(
            self.title, ".yaml" if self.raw_format == "yaml" else ".json"
        )

    def show_page(self, index: int) -> None:
        """Show the overview (0), the raw JSON (1) or the raw YAML (2)."""
        if index:
            self.raw_format = "yaml" if index == 2 else "json"
            self._fill_editor(index == 2)
        self.stack.setCurrentIndex(1 if index else 0)
        self.overview_button.setChecked(index == 0)
        self.raw_button.setChecked(index == 1)
        self.yaml_button.setChecked(index == 2)

    @property
    def showing_raw(self) -> bool:
        return self.stack.currentIndex() == 1

    def restyle(self) -> None:
        self.content.setStyleSheet(themed_stylesheet(_STYLE))
        self.cpu_chart.update()
        self.memory_chart.update()

    def add_usage(self, usage: tuple[float, float] | None) -> None:
        """Add a sample to the charts; None says metrics-server has none."""
        if usage is None:
            self.cpu_chart.setVisible(False)
            self.memory_chart.setVisible(False)
            self.usage_note.setText(
                self.tr("Live usage needs metrics-server in the cluster.")
            )
            return
        self.cpu_chart.setVisible(True)
        self.memory_chart.setVisible(True)
        self.usage_note.setText(
            self.tr("Live usage from the Kubernetes Metrics Server")
        )
        self.cpu_chart.add_sample(usage[0])
        self.memory_chart.add_sample(usage[1])

    def _build_overview(self) -> QWidget:
        content = QWidget()
        layout = QVBoxLayout(content)
        layout.setContentsMargins(0, 0, 12, 24)
        layout.setSpacing(0)
        usage = QVBoxLayout(self.usage_box)
        usage.setContentsMargins(0, 0, 0, 12)
        usage.addWidget(self._title(self.tr("Metrics")))
        usage.addWidget(self.usage_note)
        usage.addWidget(self.cpu_chart)
        usage.addWidget(self.memory_chart)
        layout.addWidget(self.usage_box)
        for section in detail_sections(self.document):
            indent = 0 if section.level == 1 else 16
            title = self._title(self._section_title(section.title), section.level)
            layout.addWidget(title)
            body = QVBoxLayout()
            body.setContentsMargins(indent, 0, 0, 0)
            body.setSpacing(0)
            for row in section.rows:
                body.addWidget(self._line())
                body.addLayout(self._row(row))
            layout.addLayout(body)
        layout.addStretch()
        return content

    def _section_title(self, title: str) -> str:
        return {
            "Properties": self.tr("Properties"),
            "Spec": self.tr("Spec"),
            "Status": self.tr("Status"),
            "Data": self.tr("Data"),
        }.get(title, title)

    @staticmethod
    def _title(text: str, level: int = 1) -> QLabel:
        label = QLabel(text)
        label.setObjectName("sectionTitle" if level == 1 else "subTitle")
        label.setContentsMargins(0, 22 if level == 1 else 14, 0, 8)
        return label

    @staticmethod
    def _line() -> QFrame:
        line = QFrame()
        line.setObjectName("rowLine")
        line.setFixedHeight(1)
        return line

    def _row(self, row: DetailRow) -> QHBoxLayout:
        layout = QHBoxLayout()
        layout.setContentsMargins(0, 8, 0, 8)
        layout.setSpacing(16)
        label = QLabel(row.label)
        label.setObjectName("rowLabel")
        label.setToolTip(row.label)
        label.setFixedWidth(260)
        label.setAlignment(Qt.AlignmentFlag.AlignLeft | Qt.AlignmentFlag.AlignTop)
        label.setTextInteractionFlags(Qt.TextInteractionFlag.TextSelectableByMouse)
        layout.addWidget(label)
        layout.addLayout(self._value(row), 1)
        return layout

    def _value(self, row: DetailRow) -> QVBoxLayout:
        layout = QVBoxLayout()
        layout.setContentsMargins(0, 0, 0, 0)
        if row.table:
            layout.addWidget(self._table(row))
            return layout
        for number, value in enumerate(row.values):
            link = row.links[number] if number < len(row.links) else None
            label = QLabel(self._link_html(value) if link else value)
            if link:
                label.setTextFormat(Qt.TextFormat.RichText)
                label.setToolTip(
                    self.tr("Open {kind} {name}").format(kind=link[0], name=link[2])
                )
                label.setCursor(Qt.CursorShape.PointingHandCursor)
                label.linkActivated.connect(
                    lambda _href, link=link: self.link_clicked.emit(*link)
                )
            label.setObjectName("chip" if len(row.values) > 1 else "rowValue")
            # wrapping every label makes Qt size short ones too tightly
            label.setWordWrap(len(value) > 60 or "\n" in value)
            flags = Qt.TextInteractionFlag.TextSelectableByMouse
            if link:  # without this flag the link is drawn but never clicked
                flags |= Qt.TextInteractionFlag.LinksAccessibleByMouse
            label.setTextInteractionFlags(flags)
            layout.addWidget(label, 0, Qt.AlignmentFlag.AlignLeft)
        return layout

    def _style_link(self, item: QTableWidgetItem, link: tuple[str, str, str]) -> None:
        font = item.font()
        font.setUnderline(True)
        item.setFont(font)
        item.setForeground(QColor(themed("#3220a0")))
        item.setToolTip(
            self.tr("Open {kind} {name}").format(kind=link[0], name=link[2])
        )

    def _table_link(self, row: DetailRow, y: int, x: int) -> None:
        link = row.links[y] if x == 0 and y < len(row.links) else None
        if link:
            self.link_clicked.emit(*link)

    @staticmethod
    def _link_html(value: str) -> str:
        color = themed("#3220a0")
        return f'<a href="open" style="color:{color}">{html.escape(value)}</a>'

    def _table(self, row: DetailRow) -> QTableWidget:
        table = QTableWidget(len(row.table), len(row.headers))
        table.setHorizontalHeaderLabels(row.headers)
        table.verticalHeader().setVisible(False)
        table.setEditTriggers(QAbstractItemView.EditTrigger.NoEditTriggers)
        table.setSelectionMode(QAbstractItemView.SelectionMode.NoSelection)
        table.setHorizontalScrollBarPolicy(Qt.ScrollBarPolicy.ScrollBarAsNeeded)
        table.setWordWrap(False)
        table.setShowGrid(False)
        table.setAlternatingRowColors(True)
        header = table.horizontalHeader()
        header.setDefaultAlignment(
            Qt.AlignmentFlag.AlignLeft | Qt.AlignmentFlag.AlignVCenter
        )
        header.setFixedHeight(32)
        table.verticalHeader().setDefaultSectionSize(30)
        table.setVerticalScrollBarPolicy(Qt.ScrollBarPolicy.ScrollBarAlwaysOff)
        for y, cells in enumerate(row.table):
            for x, cell in enumerate(cells):
                item = QTableWidgetItem(cell)
                link = row.links[y] if x == 0 and y < len(row.links) else None
                if link:
                    self._style_link(item, link)
                table.setItem(y, x, item)
        if row.links:
            table.setMouseTracking(True)
            table.cellClicked.connect(lambda y, x: self._table_link(row, y, x))
        table.resizeColumnsToContents()
        header.setStretchLastSection(True)
        scrollbar = table.horizontalScrollBar().sizeHint().height()
        table.setFixedHeight(32 + 30 * table.rowCount() + scrollbar + 4)
        return table
