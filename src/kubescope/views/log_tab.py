import re

from kubescope.sdk.models import PodInfo, safe_file_name
from kubescope.sdk.timezone import zone_now
from PySide6.QtCore import Qt
from PySide6.QtGui import QKeySequence, QShortcut
from PySide6.QtWidgets import QComboBox, QPlainTextEdit, QWidget

from kubescope.ui.ui_log_tab import Ui_LogTab
from kubescope.utils.fonts import code_font
from kubescope.utils.log_view import style_log_view
from kubescope.views.search_bar import SearchBar

LOG_REFRESH_MS = 3000
LOG_MAX_LINES = 5000  # what a log that keeps growing holds before the oldest go
# colors and cursor moves that coloredlogs and the like write: the editor would
# draw their escape character as a box
_ANSI = re.compile(r"\x1b\[[0-9;?]*[ -/]*[@-~]")
# the cluster puts the time of each line first (`timestamps=true`)
_LINE_TIME = re.compile(r"^\d{4}-\d\d-\d\dT[\d:.]+(?:Z|[+-]\d\d:\d\d)$")


class LogTab(QWidget):
    """A Pod log viewer that keeps following the end of the log."""

    def __init__(
        self,
        context: str,
        pod: PodInfo,
        container: str,
        wrap: bool = False,
        source: str = "current",
    ) -> None:
        super().__init__()
        self.ui = Ui_LogTab()
        self.ui.setupUi(self)
        self.ui.logText.setFont(code_font())
        # the lines can be selected by mouse and by keyboard (Ctrl+A, Ctrl+C)
        self.ui.logText.setTextInteractionFlags(
            Qt.TextInteractionFlag.TextSelectableByMouse
            | Qt.TextInteractionFlag.TextSelectableByKeyboard
        )
        self.highlighter = style_log_view(self.ui.logText)
        self.search = SearchBar(self.ui.logText)
        self.ui.logLayout.insertWidget(1, self.search)
        find = QShortcut(QKeySequence(QKeySequence.StandardKey.Find), self)
        find.setContext(Qt.ShortcutContext.WidgetWithChildrenShortcut)
        find.activated.connect(self.search.focus)
        self.save_name = safe_file_name(f"{pod.name}-{container}", ".log")
        self.context = context
        self.pod = pod
        self.container = container
        self.busy = False
        self.closed = False
        self.source = source  # current, previous or both: which run's log
        self.source_combo = QComboBox()
        self.source_combo.setProperty(
            "variant", "filter"
        )  # as the selects of the lists
        self.source_combo.setToolTip(
            self.tr(
                "The cluster keeps the log of the container that runs and of the "
                "one that ran before its last restart"
            )
        )
        for label, value in (
            (self.tr("Current"), "current"),
            (self.tr("Previous"), "previous"),
            (self.tr("Both"), "both"),
        ):
            self.source_combo.addItem(label, value)
        self.source_combo.setCurrentIndex(self.source_combo.findData(source))
        self.source_combo.setVisible(source != "current" or pod.restarts > 0)
        self.source_combo.currentIndexChanged.connect(self._source_changed)
        toolbar = self.ui.logToolbar
        toolbar.insertWidget(toolbar.indexOf(self.ui.wrapCheck) + 1, self.source_combo)
        # the last line shown and its time: the next read asks only for what follows
        self.last_line: str | None = None
        self.last_time: str | None = None
        self._empty = True
        self.ui.logText.setMaximumBlockCount(LOG_MAX_LINES)
        self.ui.logText.clear()
        self.ui.logStatus.setText("")
        self.set_wrap(wrap)

    def set_wrap(self, wrap: bool) -> None:
        """Break long lines to the width of the view, or let them run on."""
        self.ui.wrapCheck.blockSignals(True)
        self.ui.wrapCheck.setChecked(wrap)
        self.ui.wrapCheck.blockSignals(False)
        self.ui.logText.setLineWrapMode(
            QPlainTextEdit.LineWrapMode.WidgetWidth
            if wrap
            else QPlainTextEdit.LineWrapMode.NoWrap
        )

    def _source_changed(self, _index: int) -> None:
        """Another run's log is read from its start."""
        self.source = str(self.source_combo.currentData())
        self.last_line = None
        self.last_time = None

    @property
    def auto_refresh(self) -> bool:
        """The log of a run that ended does not grow."""
        return self.ui.autoCheck.isChecked() and self.source != "previous"

    def set_logs(self, text: str) -> None:
        """Replace the text, keeping the view pinned to the end only if it
        was."""
        editor = self.ui.logText
        scrollbar = editor.verticalScrollBar()
        was_at_end = scrollbar.value() >= scrollbar.maximum() - 2
        previous = scrollbar.value()
        self._remember_end(text.splitlines())
        shown = _ANSI.sub("", text)
        self._empty = not shown
        shown = shown or self.tr("No log lines returned.")
        if shown != editor.toPlainText():
            self._replace(shown)
            scrollbar.setValue(scrollbar.maximum() if was_at_end else previous)
            self.search.refresh()
        self._show_updated()

    def _replace(self, text: str) -> None:
        """Put a new text in the view; what was selected stays selected while
        the text before it is the same (a log only grows at its end)."""
        editor = self.ui.logText
        cursor = editor.textCursor()
        start, end = cursor.selectionStart(), cursor.selectionEnd()
        kept = start != end and text.startswith(editor.toPlainText()[:end])
        editor.setPlainText(text)
        if kept:
            cursor = editor.textCursor()
            cursor.setPosition(start)
            cursor.setPosition(end, cursor.MoveMode.KeepAnchor)
            editor.setTextCursor(cursor)

    def add_logs(self, text: str) -> None:
        """Add the lines that came after the ones shown, keeping the view
        pinned to the end only if it was."""
        lines = [line for line in text.splitlines() if line.strip()]
        if self.last_line in lines:  # the cluster repeats the line it was given
            lines = lines[lines.index(self.last_line) + 1 :]
        if lines:
            editor = self.ui.logText
            scrollbar = editor.verticalScrollBar()
            was_at_end = scrollbar.value() >= scrollbar.maximum() - 2
            previous = scrollbar.value()
            added = _ANSI.sub("", "\n".join(lines))
            if self._empty:  # the notice of an empty log gives way
                editor.setPlainText(added)
            else:
                editor.appendPlainText(added)
            self._empty = False
            self._remember_end(lines)
            scrollbar.setValue(scrollbar.maximum() if was_at_end else previous)
            self.search.refresh()
        self._show_updated()

    def _remember_end(self, lines: list[str]) -> None:
        """Note the last line and its time, to ask only for what follows."""
        last = next((line for line in reversed(lines) if line.strip()), None)
        if last is None:
            self.last_line = self.last_time = None
            return
        self.last_line = last
        stamp = last.split(" ", 1)[0]
        self.last_time = stamp if _LINE_TIME.match(stamp) else None

    def _show_updated(self) -> None:
        self.ui.logStatus.setText(
            self.tr("Updated at {time}").format(time=zone_now().strftime("%H:%M:%S"))
        )

    def set_error(self, message: str) -> None:
        self.ui.logStatus.setText(
            self.tr("Could not refresh logs: {message}").format(message=message)
        )
