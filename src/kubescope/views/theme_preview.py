"""A small drawing of the window in a theme, to see its colors before choosing
it."""

from PySide6.QtCore import QRectF, QSize, Qt
from PySide6.QtGui import QColor, QPainter, QPainterPath, QPen
from PySide6.QtWidgets import QSizePolicy, QWidget

from kubescope.theme import ON_ACCENT, Theme, theme_tokens

WIDTH = 300
HEIGHT = 150
TOPBAR = 26
SIDEBAR = 66


class ThemePreview(QWidget):
    """The top bar, the side menu, a table and a button, in the colors of a
    theme.

    It is a picture: the opacity of the theme is left out.
    """

    def __init__(self, parent: QWidget | None = None) -> None:
        super().__init__(parent)
        self._tokens: dict[str, str] = {}
        self.setFixedSize(QSize(WIDTH, HEIGHT))
        self.setSizePolicy(QSizePolicy.Policy.Fixed, QSizePolicy.Policy.Fixed)

    def set_theme(self, theme: Theme) -> None:
        self._tokens = theme_tokens(theme)
        self.setAccessibleName(theme.name)
        self.setToolTip(theme.name)
        self.update()

    def color(self, role: str) -> QColor:
        return QColor(self._tokens.get(role, "#00000000"))

    def paintEvent(self, _event: object) -> None:
        if not self._tokens:
            return
        painter = QPainter(self)
        painter.setRenderHint(QPainter.RenderHint.Antialiasing)
        frame = QRectF(0.5, 0.5, WIDTH - 1, HEIGHT - 1)
        painter.setPen(QPen(self.color("border"), 1))
        painter.setBrush(self.color("page"))
        painter.drawRoundedRect(frame, 6, 6)
        painter.setClipPath(self._rounded(frame))
        self._top_bar(painter)
        self._side_menu(painter)
        self._content(painter)

    @staticmethod
    def _rounded(frame: QRectF) -> QPainterPath:
        path = QPainterPath()
        path.addRoundedRect(frame, 6, 6)
        return path

    def _box(
        self, painter: QPainter, x: float, y: float, w: float, h: float, role: str
    ) -> None:
        painter.setPen(Qt.PenStyle.NoPen)
        painter.setBrush(self.color(role))
        painter.drawRoundedRect(QRectF(x, y, w, h), 2, 2)

    def _top_bar(self, painter: QPainter) -> None:
        painter.fillRect(QRectF(0, 0, WIDTH, TOPBAR), self.color("topbar"))
        painter.fillRect(QRectF(0, TOPBAR - 1, WIDTH, 1), self.color("topbar_border"))
        self._box(painter, 0, 0, SIDEBAR, TOPBAR - 1, "topbar_brand")
        self._box(painter, 12, 9, 40, 7, "topbar_text")
        self._box(painter, 78, 6, 110, 14, "topbar_field")
        self._box(painter, 84, 11, 50, 4, "topbar_text")
        self._box(painter, 200, 6, 22, 14, "topbar_selection")

    def _side_menu(self, painter: QPainter) -> None:
        painter.fillRect(
            QRectF(0, TOPBAR, SIDEBAR, HEIGHT - TOPBAR), self.color("surface")
        )
        painter.fillRect(
            QRectF(SIDEBAR, TOPBAR, 1, HEIGHT - TOPBAR), self.color("border")
        )
        for number in range(5):
            top = TOPBAR + 10 + number * 18
            if number == 1:
                self._box(painter, 6, top - 4, SIDEBAR - 12, 16, "selection")
            self._box(painter, 12, top, 34 - number * 2, 6, "muted")

    def _content(self, painter: QPainter) -> None:
        left = SIDEBAR + 14
        self._box(painter, left, TOPBAR + 12, 70, 8, "title")
        for number in range(4):
            top = TOPBAR + 32 + number * 17
            role = "surface" if number % 2 == 0 else "surface_alt"
            self._box(painter, left, top, WIDTH - left - 14, 15, role)
            self._box(painter, left + 8, top + 5, 46, 5, "text")
            self._box(painter, left + 70, top + 5, 30, 5, "subtle")
        self._box(painter, WIDTH - 62, HEIGHT - 24, 48, 15, "accent")
        painter.setPen(QPen(self.color(ON_ACCENT), 3))
        painter.drawLine(WIDTH - 52, HEIGHT - 16, WIDTH - 24, HEIGHT - 16)
        self._box(painter, left, HEIGHT - 22, 34, 11, "accent_soft")
        self._box(painter, left + 6, HEIGHT - 18, 22, 3, "badge_text")
        painter.setPen(QPen(self.color("focus"), 1))
        painter.setBrush(Qt.BrushStyle.NoBrush)
        painter.drawRoundedRect(QRectF(left + 44, HEIGHT - 22, 40, 11), 2, 2)
