import dataclasses
import datetime
import html
import json
import logging
import math
import re
import sys
import tempfile
import time
import zlib
from collections.abc import Callable, Sequence
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass
from functools import partial
from pathlib import Path
from typing import Any, cast

import shiboken6
from kubescope.sdk import (
    CONTEXT_CHANGED,
    LANGUAGE_CHANGED,
    NOTIFICATION,
    SETTINGS_SHOWN,
    SHUTDOWN,
    THEME_CHANGED,
    WRITE_MODE_CHANGED,
    SettingsPanel,
)
from kubescope.sdk.errors import first_line
from kubescope.sdk.models import (
    EKS_VIEWS,
    RESOURCE_VIEWS,
    WORKLOAD_VIEWS,
    ClusterInfo,
    ClusterOverview,
    ClusterResource,
    PodInfo,
    Workload,
    WorkloadsOverview,
    event_link,
    format_bytes,
    format_cores,
    format_cpu,
    format_memory,
    natural_key,
    pod_sort_key,
    resource_sort_key,
    workload_sort_key,
)
from kubescope.sdk.timezone import set_timezone, timezone_choices, to_zone
from PySide6.QtCore import (
    QByteArray,
    QCoreApplication,
    QEasingCurve,
    QEvent,
    QMimeData,
    QObject,
    QPoint,
    QPointF,
    QPropertyAnimation,
    QRect,
    QRectF,
    QSize,
    Qt,
    QThread,
    QTimer,
    QUrl,
    Signal,
)
from PySide6.QtGui import (
    QAction,
    QCloseEvent,
    QColor,
    QCursor,
    QDesktopServices,
    QDrag,
    QFont,
    QFontMetrics,
    QHideEvent,
    QIcon,
    QKeySequence,
    QMouseEvent,
    QPainter,
    QPen,
    QPixmap,
    QPolygonF,
    QShortcut,
    QShowEvent,
)
from PySide6.QtWidgets import (
    QApplication,
    QButtonGroup,
    QCheckBox,
    QComboBox,
    QCompleter,
    QDialog,
    QFileDialog,
    QFrame,
    QGraphicsOpacityEffect,
    QHBoxLayout,
    QHeaderView,
    QKeySequenceEdit,
    QLabel,
    QLineEdit,
    QMainWindow,
    QMenu,
    QMessageBox,
    QPlainTextEdit,
    QProgressBar,
    QPushButton,
    QScrollArea,
    QSpinBox,
    QSystemTrayIcon,
    QTableWidget,
    QTableWidgetItem,
    QToolButton,
    QVBoxLayout,
    QWidget,
)
from shiboken6 import isValid

from kubescope import about, forwards, integrations
from kubescope.about import (
    COMPANY_URL,
    LICENSE_URL,
    PROJECT_URL,
    __version__,
)
from kubescope.cluster import (
    ClusterError,
    KubeProblem,
    LoginAction,
    available_terminals,
    cancel_running,
    check_login,
    context_environment,
    forget_clients,
    get_cluster_info,
    get_cluster_overview,
    get_forward_sources,
    get_node_instance,
    get_pod_logs,
    get_pod_logs_of,
    get_pod_logs_to_open,
    get_pod_usage,
    get_pods,
    get_resource_details,
    get_resources,
    get_usage,
    get_workload_pods,
    get_workloads,
    get_workloads_overview,
    is_eks_context,
    kube_problems,
    list_contexts,
    open_in_terminal,
    parse_command,
    retry_sign_in,
    run_login,
)
from kubescope.cluster import (
    configure as configure_cluster,
)
from kubescope.dialogs.account_dialog import AccountDialog
from kubescope.dialogs.changelog_dialog import ChangelogDialog
from kubescope.dialogs.notices_dialog import NoticesDialog
from kubescope.dialogs.pick_row_dialog import PickRowDialog
from kubescope.dialogs.theme_editor import ThemeEditor
from kubescope.dialogs.update_dialog import UpdateDialog
from kubescope.extensions.cluster_access import ClusterBridge
from kubescope.extensions.components import UiComponents
from kubescope.extensions.context import Host, data_directory
from kubescope.extensions.loader import ExtensionLoader
from kubescope.extensions.palette import SearchEntry
from kubescope.extensions.registries import CommandRegistry
from kubescope.extensions.store import ExtensionStore, Installed
from kubescope.extensions.watcher import FolderWatcher
from kubescope.extensions.window_ui import WindowUi
from kubescope.forwards import Forward
from kubescope.i18n import (
    apply_language,
    english_names,
    language_choices,
    language_name,
    resolve_language,
    set_extension_languages,
)
from kubescope.screen import (
    Screen,
    describe_cluster_overview,
    describe_workloads_overview,
)
from kubescope.screen import (
    describe as describe_screen,
)
from kubescope.settings import (
    TEXT_SIZES,
    Settings,
    config_directory,
    default_context_name,
    log_directory,
)
from kubescope.theme import (
    DEFAULT_THEME,
    Theme,
    active_theme,
    apply_theme,
    available_themes,
    can_delete_theme,
    delete_custom_theme,
    save_custom_theme,
    scale_stylesheet,
    set_contributed_themes,
    theme_opacity,
    theme_tokens,
    themed,
    themed_stylesheet,
    themes_directory,
    translucent,
)
from kubescope.ui.ui_forwards_page import Ui_ForwardsPage
from kubescope.ui.ui_main_window import Ui_MainWindow
from kubescope.ui.ui_overview_page import Ui_OverviewPage
from kubescope.ui.ui_pods_dialog import Ui_PodsDialog
from kubescope.ui.ui_settings_page import Ui_SettingsPage
from kubescope.ui.ui_viewer_page import Ui_ViewerPage
from kubescope.ui.ui_workloads_overview_page import Ui_WorkloadsOverviewPage
from kubescope.utils import shortcuts
from kubescope.utils.accessibility import name_icon_buttons
from kubescope.utils.changelog import news_since, parse_changelog, read_changelog
from kubescope.utils.diagnostics import configure_logging, log_file
from kubescope.utils.errors import (
    describe_error,
    forbidden_action,
    is_auth_error,
    is_forbidden,
)
from kubescope.utils.fonts import apply_text_size, code_font
from kubescope.utils.json_view import restyle
from kubescope.utils.replacement import POLL_SECONDS, WATCH_SECONDS, replacement_for
from kubescope.utils.selfupdate import detect_install, restart
from kubescope.utils.updates import Release, UpdateCheck, check_for_update
from kubescope.views import motion
from kubescope.views.access_badge import AccessBadge
from kubescope.views.chat_icons import check_icon, close_icon, icon_only, save_icon
from kubescope.views.check_header import CheckHeader
from kubescope.views.container_states import (
    BADGE_ROLE,
    LINK_ROLE,
    STATES_ROLE,
    TINT_ROLE,
    TIPS_ROLE,
    BadgeDelegate,
    ContainerStatesDelegate,
    stamp_age,
    tick_ages,
)
from kubescope.views.detail_tab import USAGE_REFRESH_MS, DetailTab
from kubescope.views.dialog_frame import frames
from kubescope.views.drop_down import open_below
from kubescope.views.error_banner import ErrorBanner
from kubescope.views.extension_pages import (
    SECTION_GAP,
    ExtensionPages,
    SectionBlock,
)
from kubescope.views.extensions_panel import ExtensionsPanel
from kubescope.views.flow_layout import FlowLayout
from kubescope.views.forward_runner import ForwardRunner
from kubescope.views.health_dot import COLORS, HealthDot
from kubescope.views.loading_shimmer import LoadingShimmer
from kubescope.views.log_tab import LOG_REFRESH_MS, LogTab
from kubescope.views.nav_chevron import NavChevron
from kubescope.views.nav_section import SectionFold
from kubescope.views.pulse import pulse
from kubescope.views.row_actions import RowActions
from kubescope.views.row_menu_button import RowMenuButton
from kubescope.views.search_bar import compile_query, embed_switches, switch_button
from kubescope.views.shortcut_edit import ShortcutEdit
from kubescope.views.sidebar_resizer import SidebarResizer
from kubescope.views.sidebar_toggle import SidebarToggle
from kubescope.views.table_sort import HeaderSorter
from kubescope.views.theme_preview import ThemePreview
from kubescope.views.welcome_page import Overlay, WelcomePage
from kubescope.views.widgets import TabScrollArea
from kubescope.views.window_frame import WindowFrame
from kubescope.writes import (
    MAX_REPLICAS,
    allowed_actions,
    container_ports,
    delete_pod,
    delete_resource,
    evict_pod,
    for_each,
    forward_commands,
    forward_run,
    may_reveal_secret,
    node_shell_arguments,
    node_shell_commands,
    replace_resource,
    restart_deployment,
    reveal_secret,
    scale_deployment,
    service_ports,
    shell_commands,
    shell_run,
)

# The buttons of the write mode that each list view shows.
WRITE_VIEWS = {
    "pods": ("shell", "evict", "delete", "forward"),
    "deployments": ("scale", "reload", "delete"),
    "statefulsets": ("forward", "delete"),
    "services": ("forward", "delete"),
    "events": ("edit", "delete"),
}
WRITE_VIEWS.update(
    {
        view: ("delete",)
        for view in (*WORKLOAD_VIEWS, *RESOURCE_VIEWS)
        if view not in WRITE_VIEWS
    }
)

ACCESS_PULSE = "#e8a23b"  # the ring around the write mode, from the badge
CONTEXT_PULSE = "#9b8cff"  # the ring around the context on a switch

logger = logging.getLogger(__name__)

PICK_SEARCH_FROM = 6  # a pick of more items than this has a field to narrow it
PIN_MIME = "application/x-kubescope-pin"  # what a dragged pinned tab carries
VIEWER_MIME = "application/x-kubescope-viewer"  # the same, for a Details/Logs tab
LIST_COLUMN_WIDTHS = (  # the usual width of each column of a list
    (0, 160),
    (1, 150),
    (2, 260),
    (3, 110),
    (4, 130),
    (5, 90),
    (6, 100),
    (7, 90),
)
DESIGNED_COLUMNS = 6  # the columns the table has in main_window.ui
LIST_DEBOUNCE_MS = 150
LIST_REFRESH_MS = 5_000  # the list on screen is read again this often
LIST_REFRESH_MAX_MS = 60_000  # ... and this rarely while the cluster keeps failing
BULK_SHAPES = frozenset({"evict", "reload", "delete"})  # what works on many rows
POD_NAMES_SHOWN = 10  # of the rows a confirmation names
DIVIDER_HEIGHT = 16  # px, of the line between the columns of a table header
# Added to the style sheet by `_apply_style`, not written in main_window.ui: the
# icon is made for the theme, and Qt complains when it reads the name before that.
HEADER_DIVIDER_STYLE = """
QHeaderView::section:horizontal {
    background-image: url(DIVIDER_ICON); background-repeat: no-repeat;
    background-position: right center;
}
QHeaderView::section:horizontal:last { background-image: none; }
"""
EVENTS_COLUMN_WIDTHS = (96, 200, 150, 340)  # of the events of the workloads overview
PERMISSIONS_TTL_S = 300  # what the cluster allows is asked again after this long
CUSTOM_TERMINAL = "?custom"  # the entry of the terminals for a command of their own
MONITORING_FOLD = "section:monitoring"  # how the settings call that block folded
MENU_OPEN = 16777215  # no limit: a section of the side menu that shows all its entries
SIDEBAR_WIDTH = 240  # the usual width of the side menu, which can be dragged
EXTENSION_SCREEN = 99  # the page of an extension, in the screen the app was left on
SIDEBAR_MAX = 420  # the widest the names of the menu make it by themselves
UPDATE_RECHECK_MS = 60 * 60 * 1000  # look for a new version again every hour
UPDATE_FRESH_SECONDS = 3600  # an "up to date" that a start trusts, in seconds
UPDATE_SEARCH_MS = 5000  # an update check shows as searching for at least this long
UPDATE_NOTICE_MS = 4000  # how long "Up to date" stays next to the icon

LOGO_PATH = Path(__file__).resolve().parent / "assets" / "icon.png"
TRAY_ICON_PATH = LOGO_PATH.with_name("tray.png")  # tighter, for a 22 px slot
TRAY_ICON_DARK_PATH = LOGO_PATH.with_name("tray-dark.png")  # for a dark panel


def _tray_icon(choice: str = "auto") -> QIcon:
    """The tray icon for the panel the person chose: "dark" and "light" keep
    one; "auto" follows the desktop theme on Linux, since the panel follows it
    (the other systems keep the one icon)."""
    if choice == "original":
        return QIcon(str(LOGO_PATH))
    dark = choice == "dark" or (
        choice == "auto"
        and sys.platform.startswith("linux")
        and QApplication.styleHints().colorScheme() == Qt.ColorScheme.Dark
    )
    return QIcon(str(TRAY_ICON_DARK_PATH if dark else TRAY_ICON_PATH))


# Overview rows that open a list when clicked, and the list each opens.
WORKLOAD_LINKS = {
    "pods": "pods",
    "deployments": "deployments",
    "statefulsets": "statefulsets",
    "daemonsets": "daemonsets",
    "replicasets": "replicasets",
    "jobs": "jobs",
    "cronjobs": "cronjobs",
}


def _icon_path(name: str, draw: Callable[[QPainter], None], size: QSize) -> str:
    """Render a small PNG once; Qt style sheets cannot draw shapes
    themselves."""
    path = Path(tempfile.gettempdir()) / f"kubescope-{active_theme()}-{name}.png"
    pixmap = QPixmap(size)
    pixmap.fill(Qt.GlobalColor.transparent)
    painter = QPainter(pixmap)
    painter.setRenderHint(QPainter.RenderHint.Antialiasing)
    draw(painter)
    painter.end()
    pixmap.save(str(path), "PNG")
    return path.as_posix()


def _chevron_icon_path(color: str = "#6b7380", name: str = "chevron-down") -> str:
    def draw(painter: QPainter) -> None:
        painter.setPen(Qt.PenStyle.NoPen)
        painter.setBrush(QColor(themed(color)))
        painter.drawPolygon(QPolygonF([QPointF(0, 0), QPointF(10, 0), QPointF(5, 6)]))

    return _icon_path(name, draw, QSize(10, 6))


def _sort_icon_path(up: bool) -> str:
    def draw(painter: QPainter) -> None:
        painter.setPen(Qt.PenStyle.NoPen)
        painter.setBrush(QColor(themed("#3220a0")))
        points = [QPointF(0, 6), QPointF(9, 6), QPointF(4.5, 0)]
        if not up:
            points = [QPointF(0, 0), QPointF(9, 0), QPointF(4.5, 6)]
        painter.drawPolygon(QPolygonF(points))

    return _icon_path("sort-up" if up else "sort-down", draw, QSize(9, 6))


def _close_icon_path(color: str, name: str) -> str:
    def draw(painter: QPainter) -> None:
        pen = QPen(QColor(themed(color)), 1.6)
        pen.setCapStyle(Qt.PenCapStyle.RoundCap)
        painter.setPen(pen)
        painter.drawLine(QPointF(1.5, 1.5), QPointF(8.5, 8.5))
        painter.drawLine(QPointF(8.5, 1.5), QPointF(1.5, 8.5))

    return _icon_path(name, draw, QSize(10, 10))


def _check_icon_path() -> str:
    """The tick inside a checked box: white, on the accent color of every
    theme."""

    def draw(painter: QPainter) -> None:
        pen = QPen(QColor("#ffffff"), 2.0)
        pen.setCapStyle(Qt.PenCapStyle.RoundCap)
        pen.setJoinStyle(Qt.PenJoinStyle.RoundJoin)
        painter.setPen(pen)
        painter.drawPolyline(
            [QPointF(2.5, 7.0), QPointF(5.5, 10.0), QPointF(11.5, 3.5)]
        )

    return _icon_path("check", draw, QSize(14, 14))


def _divider_icon_path() -> str:
    """The short line between two columns of a table header, which shows where to
    drag to resize one: a style sheet can only draw a border as tall as the
    section, so the line is an image the section puts at its right edge."""

    def draw(painter: QPainter) -> None:
        color = QColor(themed("#8a919c"))
        color.setAlpha(110)
        painter.setRenderHint(QPainter.RenderHint.Antialiasing, False)
        painter.fillRect(QRectF(1, 0, 1, DIVIDER_HEIGHT), color)

    return _icon_path("divider", draw, QSize(2, DIVIDER_HEIGHT))


def _group_icon(name: str) -> QIcon:
    """The icon of the header of a group of an extension: the plug for Plugins,
    which the app had itself, else a monogram."""
    if name == "Plugins":
        return _nav_icon("plugins")
    return _monogram_icon(name)


def _monogram_icon(name: str) -> QIcon:
    """An icon for a group of an extension, which the app cannot know
    beforehand (the API groups of a cluster): its first two letters on a square
    of a color made from the whole name, so the groups tell from each other and
    the same name has the same icon at every start, in every theme."""
    scale = 3  # drawn three times larger so the edges stay smooth
    dark = QColor(themed("#ffffff")).lightness() < 128
    accent = QColor.fromHsl(zlib.crc32(name.encode()) % 360, 150, 165 if dark else 95)
    fill, border = QColor(accent), QColor(accent)
    fill.setAlpha(45)
    border.setAlpha(150)
    pixmap = QPixmap(18 * scale, 18 * scale)
    pixmap.fill(Qt.GlobalColor.transparent)
    painter = QPainter(pixmap)
    painter.setRenderHint(QPainter.RenderHint.Antialiasing)
    box = QRectF(1.5 * scale, 1.5 * scale, 15 * scale, 15 * scale)
    painter.setPen(QPen(border, 1.2 * scale))
    painter.setBrush(fill)
    painter.drawRoundedRect(box, 4 * scale, 4 * scale)
    font = painter.font()
    font.setBold(True)
    font.setPixelSize(8 * scale)
    painter.setFont(font)
    painter.setPen(accent)
    letters = "".join(char for char in name if char.isalnum())[:2]
    painter.drawText(
        box, Qt.AlignmentFlag.AlignCenter, letters[:1].upper() + letters[1:]
    )
    painter.end()
    return QIcon(pixmap)


def _sidebar_icon(collapsed: bool) -> QIcon:
    """A window with its side panel: the panel is drawn solid while the menu is
    shown and only outlined while it is hidden."""

    def draw(painter: QPainter) -> None:
        color = QColor(themed("#4f5966", text=True))
        pen = QPen(color, 1.4)
        pen.setJoinStyle(Qt.PenJoinStyle.RoundJoin)
        painter.setPen(pen)
        painter.setBrush(Qt.BrushStyle.NoBrush)
        painter.drawRoundedRect(QRectF(1.5, 2.5, 15, 13), 2.5, 2.5)
        painter.drawLine(QPointF(7, 2.5), QPointF(7, 15.5))
        if not collapsed:
            painter.setPen(Qt.PenStyle.NoPen)
            painter.setBrush(color)
            painter.drawRoundedRect(QRectF(2.2, 3.2, 4.1, 11.6), 1.4, 1.4)

    name = "sidebar-hidden" if collapsed else "sidebar-shown"
    return QIcon(_icon_path(name, draw, QSize(18, 18)))


def _gear_icon() -> QIcon:
    """A white gear for the top bar, which is dark in every theme."""
    scale, teeth = 3, 8  # drawn three times larger so the edges stay smooth
    pixmap = QPixmap(18 * scale, 18 * scale)
    pixmap.fill(Qt.GlobalColor.transparent)
    painter = QPainter(pixmap)
    painter.setRenderHint(QPainter.RenderHint.Antialiasing)
    painter.translate(9 * scale, 9 * scale)
    painter.scale(scale, scale)
    outline = QPolygonF()
    step = 360 / teeth
    for tooth in range(teeth):
        # a tooth: wide at its root, narrower at its tip, then the rim to the next
        for offset, radius in (
            (-0.30, 6.6),
            (-0.17, 8.6),
            (0.17, 8.6),
            (0.30, 6.6),
            (0.5, 6.6),
        ):
            angle = math.radians((tooth + offset) * step - 90)
            outline.append(QPointF(radius * math.cos(angle), radius * math.sin(angle)))
    painter.setPen(Qt.PenStyle.NoPen)
    painter.setBrush(QColor(themed("#ffffff", text=True)))
    painter.drawPolygon(outline)
    painter.setCompositionMode(QPainter.CompositionMode.CompositionMode_Clear)
    painter.drawEllipse(QPointF(0, 0), 2.7, 2.7)
    painter.end()
    pixmap.setDevicePixelRatio(scale)
    icon = QIcon()
    icon.addPixmap(pixmap, QIcon.Mode.Normal)
    icon.addPixmap(pixmap, QIcon.Mode.Disabled)
    return icon


def _pair(color: str) -> tuple[str, str]:
    return color, color


_GOOD_STATUSES = {"NORMAL", "ACTIVE", "DEPLOYED", "AVAILABLE", "RUNNING", "ENABLED"}
_WARNING_STATUSES = {
    "WARNING",
    "CREATING",
    "UPDATING",
    "DELETING",
    "UNINSTALLING",
    "MODIFYING",
    "BACKING-UP",
    "REBOOTING",
    "STARTING",
    "STOPPING",
    "UPGRADING",
    "RENAMING",
    "OUTDATED",
}
_BAD_WORDS = ("FAIL", "ERROR", "DEGRADED", "INCOMPATIBLE")


def _badge_colors(status: str) -> tuple[str, str]:
    """The text and fill colors of the badge of an event type or an AWS or Helm
    status, whatever its case: green when fine, amber while it changes, red
    when it failed."""
    word = status.upper()
    if any(bad in word for bad in _BAD_WORDS):
        return themed("#a33d45"), themed("#fce9ea")
    if word in _GOOD_STATUSES:
        return themed("#176b58"), themed("#e5f4eb")
    if word in _WARNING_STATUSES or word.startswith("PENDING"):
        return themed("#985415"), themed("#fff2de")
    return themed("#505963"), themed("#eff1f3")


MANY_RESTARTS = 10  # a count of restarts this high is shown as a failure


def _restart_colors(restarts: int) -> tuple[str, str] | None:
    """The badge of a count of restarts: none for zero, amber for some, red for
    many."""
    if restarts <= 0:
        return None
    if restarts >= MANY_RESTARTS:
        return themed("#a33d45"), themed("#fce9ea")
    return themed("#985415"), themed("#fff2de")


# a button that did what was asked, for a moment
DONE_STYLE = (
    "QPushButton { background: #1e8e4e; border-color: #1e8e4e; }"
    "QPushButton:hover { background: #23a35a; border-color: #23a35a; }"
)


def _nav_icon(shape: str, colors: tuple[str, str] | None = None) -> QIcon:
    """A line icon in the theme's colors.

    By default it is muted at rest and the accent while its page is
    open, as in the side menu; `colors` gives the resting and the
    checked color for a button.
    """
    scale = 3  # drawn three times larger so the edges stay smooth
    icon = QIcon()
    off, on = colors or (themed("#4f5966"), themed("#3220a0"))
    for state, color in ((QIcon.State.Off, off), (QIcon.State.On, on)):
        pixmap = QPixmap(18 * scale, 18 * scale)
        pixmap.fill(Qt.GlobalColor.transparent)
        painter = QPainter(pixmap)
        painter.setRenderHint(QPainter.RenderHint.Antialiasing)
        painter.scale(scale, scale)
        pen = QPen(QColor(color), 1.6)
        pen.setCapStyle(Qt.PenCapStyle.RoundCap)
        pen.setJoinStyle(Qt.PenJoinStyle.RoundJoin)
        painter.setPen(pen)
        painter.setBrush(Qt.BrushStyle.NoBrush)
        if shape == "overview":  # a screen on its stand
            painter.drawRoundedRect(QRectF(2.5, 3, 13, 9), 1.5, 1.5)
            painter.drawLine(QPointF(9, 12), QPointF(9, 15))
            painter.drawLine(QPointF(6, 15), QPointF(12, 15))
        elif shape == "workloads":  # four tiles
            for x, y in ((3, 3), (10, 3), (3, 10), (10, 10)):
                painter.drawRoundedRect(QRectF(x, y, 5, 5), 1.2, 1.2)
        elif shape == "plugins":  # a plug: two prongs, its body and the cable
            painter.drawLine(QPointF(6.5, 2.5), QPointF(6.5, 6.5))
            painter.drawLine(QPointF(11.5, 2.5), QPointF(11.5, 6.5))
            painter.drawRoundedRect(QRectF(4.5, 6.5, 9, 5), 1.5, 1.5)
            painter.drawLine(QPointF(9, 11.5), QPointF(9, 15.5))
        elif shape == "details":  # an "i" in a circle
            painter.drawEllipse(QPointF(9, 9), 6.5, 6.5)
            painter.drawLine(QPointF(9, 8.3), QPointF(9, 12.3))
            painter.drawPoint(QPointF(9, 5.6))
        elif shape == "document":  # a page with lines of text
            painter.drawRoundedRect(QRectF(3.8, 2.5, 10.4, 13), 1.5, 1.5)
            for y in (6.3, 9, 11.7):
                painter.drawLine(QPointF(6.4, y), QPointF(11.6, y))
        elif shape == "pods":  # stacked layers
            painter.drawPolygon(
                QPolygonF(
                    [
                        QPointF(2.5, 6.5),
                        QPointF(9, 3),
                        QPointF(15.5, 6.5),
                        QPointF(9, 10),
                    ]
                )
            )
            painter.drawPolyline(
                QPolygonF([QPointF(2.5, 9.7), QPointF(9, 13.2), QPointF(15.5, 9.7)])
            )
            painter.drawPolyline(
                QPolygonF([QPointF(2.5, 12.9), QPointF(9, 16.4), QPointF(15.5, 12.9)])
            )
        elif shape == "reload":  # an arrow going round
            painter.drawArc(QRectF(3.5, 3.5, 11, 11), 40 * 16, 280 * 16)
            painter.drawPolyline(
                QPolygonF([QPointF(11.8, 3.1), QPointF(14.6, 5.2), QPointF(11.6, 7.2)])
            )
        elif shape == "save":  # an arrow down into a tray
            painter.drawPolyline(
                QPolygonF(
                    [
                        QPointF(3, 11.5),
                        QPointF(3, 15),
                        QPointF(15, 15),
                        QPointF(15, 11.5),
                    ]
                )
            )
            painter.drawLine(QPointF(9, 2.5), QPointF(9, 11))
            painter.drawPolyline(
                QPolygonF([QPointF(5.5, 7.5), QPointF(9, 11), QPointF(12.5, 7.5)])
            )
        elif shape == "nodegroups":  # two stacked servers
            painter.drawRoundedRect(QRectF(3, 3, 12, 5), 1.2, 1.2)
            painter.drawRoundedRect(QRectF(3, 10, 12, 5), 1.2, 1.2)
            painter.drawPoint(QPointF(5.8, 5.5))
            painter.drawPoint(QPointF(5.8, 12.5))
        elif shape == "config":  # two sliders
            painter.drawLine(QPointF(3, 6), QPointF(15, 6))
            painter.drawLine(QPointF(3, 12), QPointF(15, 12))
            painter.setBrush(QColor(color))
            painter.drawEllipse(QPointF(6.5, 6), 1.8, 1.8)
            painter.drawEllipse(QPointF(11.5, 12), 1.8, 1.8)
        elif shape == "shell":  # a terminal window with a prompt
            painter.drawRoundedRect(QRectF(2.5, 3.5, 13, 11), 1.5, 1.5)
            painter.drawPolyline(
                QPolygonF([QPointF(5.5, 7), QPointF(8, 9), QPointF(5.5, 11)])
            )
            painter.drawLine(QPointF(9.5, 11.2), QPointF(12.5, 11.2))
        elif shape == "evict":  # an arrow leaving a box
            painter.drawPolyline(
                QPolygonF([QPointF(8, 3.5), QPointF(3, 3.5), QPointF(3, 14.5)])
            )
            painter.drawPolyline(QPolygonF([QPointF(3, 14.5), QPointF(8, 14.5)]))
            painter.drawLine(QPointF(7, 9), QPointF(15, 9))
            painter.drawPolyline(
                QPolygonF([QPointF(12, 6), QPointF(15, 9), QPointF(12, 12)])
            )
        elif shape == "events":  # a bell
            painter.drawPolyline(
                QPolygonF(
                    [
                        QPointF(4.5, 12.5),
                        QPointF(5.5, 11),
                        QPointF(5.5, 8),
                    ]
                )
            )
            painter.drawArc(QRectF(5.5, 3, 7, 8), 0, 180 * 16)
            painter.drawPolyline(
                QPolygonF([QPointF(12.5, 8), QPointF(12.5, 11), QPointF(13.5, 12.5)])
            )
            painter.drawLine(QPointF(4.5, 12.5), QPointF(13.5, 12.5))
            painter.drawArc(QRectF(7.5, 12.5, 3, 3), 180 * 16, 180 * 16)
        elif shape == "edit":  # a pencil
            painter.drawPolyline(
                QPolygonF(
                    [
                        QPointF(3.5, 14.5),
                        QPointF(4, 11.5),
                        QPointF(11.5, 4),
                        QPointF(14, 6.5),
                        QPointF(6.5, 14),
                        QPointF(3.5, 14.5),
                    ]
                )
            )
            painter.drawLine(QPointF(10, 5.5), QPointF(12.5, 8))
        elif shape == "delete":  # a trash can
            painter.drawLine(QPointF(3, 5), QPointF(15, 5))
            painter.drawPolyline(
                QPolygonF(
                    [QPointF(7, 5), QPointF(7, 3), QPointF(11, 3), QPointF(11, 5)]
                )
            )
            painter.drawPolyline(
                QPolygonF(
                    [
                        QPointF(4.5, 5),
                        QPointF(5.3, 15),
                        QPointF(12.7, 15),
                        QPointF(13.5, 5),
                    ]
                )
            )
        elif shape == "forward":  # an arrow into a wall
            painter.drawLine(QPointF(3, 9), QPointF(12, 9))
            painter.drawPolyline(
                QPolygonF([QPointF(9, 6), QPointF(12, 9), QPointF(9, 12)])
            )
            painter.drawLine(QPointF(15, 4), QPointF(15, 14))
        elif shape == "scale":  # arrows growing apart
            painter.drawLine(QPointF(9, 3), QPointF(9, 15))
            painter.drawPolyline(
                QPolygonF([QPointF(6, 6), QPointF(9, 3), QPointF(12, 6)])
            )
            painter.drawPolyline(
                QPolygonF([QPointF(6, 12), QPointF(9, 15), QPointF(12, 12)])
            )
        else:  # network: three linked nodes
            top, left, right = QPointF(9, 3.5), QPointF(3.5, 14), QPointF(14.5, 14)
            painter.drawLine(top, left)
            painter.drawLine(top, right)
            painter.drawLine(left, right)
            painter.setBrush(QColor(color))
            for node in (top, left, right):
                painter.drawEllipse(node, 2, 2)
        painter.end()
        pixmap.setDevicePixelRatio(scale)
        icon.addPixmap(pixmap, QIcon.Mode.Normal, state)
        icon.addPixmap(pixmap, QIcon.Mode.Active, state)
    return icon


def _spinner_icon(angle: int, color: str) -> QIcon:
    """Draw one frame of the loading spinner; the disabled state keeps its
    color."""
    pixmap = QPixmap(16, 16)
    pixmap.fill(Qt.GlobalColor.transparent)
    painter = QPainter(pixmap)
    painter.setRenderHint(QPainter.RenderHint.Antialiasing)
    pen = QPen(QColor(color), 2)
    pen.setCapStyle(Qt.PenCapStyle.RoundCap)
    painter.setPen(pen)
    painter.drawArc(QRectF(2, 2, 12, 12), -angle * 16, 270 * 16)
    painter.end()
    icon = QIcon()
    icon.addPixmap(pixmap, QIcon.Mode.Normal)
    icon.addPixmap(pixmap, QIcon.Mode.Disabled)
    return icon


def _update_icon(state: str, opacity: float = 1.0) -> QIcon:
    """The footer icon of the update check: a circle with a check when up to
    date, an exclamation mark when the check failed, an arrow up in the accent
    color when there is a new version, and the reload arrow before any
    check."""
    muted = themed("#6b7380", text=True)
    if state == "idle":
        return _nav_icon("reload", (muted, muted))
    scale = 3  # drawn three times larger so the edges stay smooth
    pixmap = QPixmap(18 * scale, 18 * scale)
    pixmap.fill(Qt.GlobalColor.transparent)
    painter = QPainter(pixmap)
    painter.setRenderHint(QPainter.RenderHint.Antialiasing)
    painter.scale(scale, scale)
    color = QColor(themed("#3220a0") if state == "available" else muted)
    color.setAlphaF(opacity)
    pen = QPen(color, 1.6)
    pen.setCapStyle(Qt.PenCapStyle.RoundCap)
    pen.setJoinStyle(Qt.PenJoinStyle.RoundJoin)
    painter.setPen(pen)
    painter.setBrush(Qt.BrushStyle.NoBrush)
    painter.drawEllipse(QPointF(9, 9), 6.5, 6.5)
    if state == "current":
        painter.drawPolyline(
            QPolygonF([QPointF(5.9, 9.2), QPointF(8, 11.3), QPointF(12.1, 6.9)])
        )
    elif state == "failed":
        painter.drawLine(QPointF(9, 5.6), QPointF(9, 9.8))
        painter.drawPoint(QPointF(9, 12.3))
    else:  # available
        painter.drawLine(QPointF(9, 12.2), QPointF(9, 6))
        painter.drawPolyline(
            QPolygonF([QPointF(6.2, 8.6), QPointF(9, 5.8), QPointF(11.8, 8.6)])
        )
    painter.end()
    pixmap.setDevicePixelRatio(scale)
    icon = QIcon()
    icon.addPixmap(pixmap, QIcon.Mode.Normal)
    icon.addPixmap(pixmap, QIcon.Mode.Active)
    return icon


class RefreshWorker(QThread):
    completed = Signal(list, list)
    failed = Signal(str)

    def __init__(
        self, context: str, namespace: str | None, view: str = "deployments"
    ) -> None:
        super().__init__()
        self.context = context
        self.namespace = namespace
        self.view = view
        self.key: tuple[str, str | None, str] | None = None

    def _usage(self, kind: str) -> dict:
        try:
            return (
                {}  # a CronJob's Pods belong to the Jobs it creates
                if kind == "CronJob"
                else get_usage(self.context, self.namespace)
            )
        except ClusterError as error:  # metrics-server is optional
            logger.debug("No Pod usage for %s: %s", self.context, error)
        except Exception:
            logger.exception("Could not load Pod usage for %s", self.context)
        return {}

    def run(self) -> None:
        try:
            if self.view == "pods":
                namespaces, items = get_pods(self.context, self.namespace)
            elif self.view in RESOURCE_VIEWS:
                namespaces, items = get_resources(
                    self.context, self.namespace, RESOURCE_VIEWS[self.view]
                )
            else:
                kind = WORKLOAD_VIEWS[self.view]
                with ThreadPoolExecutor(max_workers=1) as pool:
                    # the Pods are read while the workloads are
                    usage_call = pool.submit(self._usage, kind)
                    namespaces, items = get_workloads(
                        self.context, self.namespace, (kind,)
                    )
                    usage = usage_call.result()
                items = [
                    dataclasses.replace(
                        item,
                        restarts=restarts,
                        cpu=cpu,
                        memory=memory,
                    )
                    for item in items
                    for restarts, cpu, memory in [
                        usage.get((item.namespace, item.kind, item.name))
                        or (0, None, None)
                    ]
                ]
        except ClusterError as error:  # expected: the window explains it
            logger.debug(
                "Could not load %s from %s: %s", self.view, self.context, error
            )
            self.failed.emit(str(error))
            return
        except Exception as error:
            logger.exception(
                "Could not load %s from context %s", self.view, self.context
            )
            self.failed.emit(str(error))
            return
        self.completed.emit(namespaces, items)


class ActionWorker(QThread):
    completed = Signal(object)
    failed = Signal(str)

    def __init__(
        self,
        operation: Callable[..., Any],
        arguments: tuple[Any, ...],
    ) -> None:
        super().__init__()
        self.operation = operation
        self.arguments = arguments

    def run(self) -> None:
        try:
            result = self.operation(*self.arguments)
        except ClusterError as error:  # expected: the window explains it
            logger.debug("Kubernetes action failed: %s", error)
            self.failed.emit(str(error))
            return
        except Exception as error:
            logger.exception("Kubernetes detail action failed")
            self.failed.emit(str(error))
            return
        self.completed.emit(result)


EXTENSION_UPDATE_DELAY_MS = 8000  # after the start, to look for newer extensions
EXTENSION_WATCH_MS = 1000  # how often the folders of extensions in development are read
EXTENSION_SECTION_FIRST = 100  # the id of the first section that an extension adds


@dataclass
class _ExtensionSection:
    """A section of the Settings that an extension added."""

    extension: str
    title: str
    id: int
    button: QPushButton
    card: QFrame
    panel: SettingsPanel


class WorkloadWindow(QMainWindow):
    def nativeEvent(self, eventType, message):  # noqa: N802
        hit = self._frame.native_hit(eventType, message)
        if hit is not None:
            return True, hit
        return super().nativeEvent(eventType, message)

    def __init__(self, settings: Settings | None = None) -> None:
        super().__init__()
        self.settings = settings or Settings()
        self.setMinimumSize(980, 640)
        self._contexts: list[str] = []
        self._namespaces: list[str] = []
        self._sort: tuple[int, Qt.SortOrder] | None = None
        self._cards_risen_for = ""  # the context whose cards have risen
        self._offered: set[QPushButton] = set()  # the actions for the row picked
        self._pending_screen = ""  # the page of an extension to open when it exists
        self._kube_checked = False  # whether this run looked at what the clusters need
        self._check_shown = ""  # the check the banner tells, so dismissing it is kept
        self._overview: ClusterOverview | None = None
        # the last overview of each context, shown at once when it is chosen again
        self._overviews: dict[str, ClusterOverview] = {}
        self._workloads_overviews: dict[str, WorkloadsOverview] = {}
        self._status_message: Callable[[], str] | None = None
        self._workers: dict[str, RefreshWorker] = {}  # one request per list
        self._retired: list[RefreshWorker] = []  # cancelled, still winding down
        # the last answer per (context, namespace, list), shown at once while the
        # list is requested again
        self._answers: dict[tuple[str, str | None, str], tuple[list, list]] = {}
        # clicking through the lists quickly asks for the last one only
        self._list_timer = QTimer(self)
        self._list_timer.setSingleShot(True)
        self._list_timer.setInterval(LIST_DEBOUNCE_MS)
        self._list_timer.timeout.connect(self.refresh)
        # the list on screen follows the cluster: Pods come and go on their own
        self._live_timer = QTimer(self)
        self._live_timer.setInterval(LIST_REFRESH_MS)
        self._live_timer.timeout.connect(self._refresh_live)
        self._live_timer.start()
        self._away = False  # hidden or minimized: nobody is looking at the lists
        # the Age columns count the seconds on their own
        self._age_timer = QTimer(self)
        self._age_timer.setInterval(1000)
        self._age_timer.timeout.connect(self._tick_ages)
        self._age_timer.start()
        self._action_workers: list[ActionWorker] = []
        self._close_when_worker_stops = False
        self._workloads: list[Workload] = []
        self._pods: list[PodInfo] = []
        self._resources: list[ClusterResource] = []
        self._view = "deployments"  # which list the shared table shows
        self._update_state = "idle"  # idle, checking, current, available or failed
        self._cluster_info: ClusterInfo | None = None
        self._eks_context: str | None = None  # the open context, when it is EKS
        self._update_release: Release | None = None
        self._update_phase = 0  # frame of the icon animation
        self._update_timer = QTimer(self)
        self._update_timer.setInterval(60)
        self._update_timer.timeout.connect(self._tick_update)
        self._update_started = 0.0
        self._update_result = UpdateCheck("current")
        # a check shows as searching for a while, so it reads as a real look
        self._update_delay = QTimer(self)
        self._update_delay.setSingleShot(True)
        self._update_delay.timeout.connect(self._update_checked)
        self._update_recheck = QTimer(self)
        self._update_recheck.setInterval(UPDATE_RECHECK_MS)
        self._update_recheck.timeout.connect(self._recheck_updates)
        self._update_recheck.start()
        self._rechecking = False  # an hourly check says nothing when up to date
        self._update_notice_timer = QTimer(self)  # hides "Up to date" again
        self._update_notice_timer.setSingleShot(True)
        self._update_notice_timer.setInterval(UPDATE_NOTICE_MS)
        integrations.load(self.settings.integration_accounts)
        self._apply_cluster_settings()
        self._build_ui()
        self._restore_geometry()
        self._load_contexts()

    @staticmethod
    def _flow_the_filters(bar: QWidget) -> None:
        """The widgets of the bar of filters go in rows that wrap, so none of
        them is over another when the window is made narrower."""
        old = bar.layout()
        assert old is not None
        widgets: list[QWidget] = []
        for index in range(old.count()):
            item = old.itemAt(index)
            if item is not None and (widget := item.widget()) is not None:
                widgets.append(widget)
        for widget in widgets:
            old.removeWidget(widget)  # they stay children of the bar
        shiboken6.delete(old)
        flow = FlowLayout(bar, horizontal=12, vertical=8)
        for widget in widgets:
            flow.addWidget(widget)
        policy = bar.sizePolicy()
        policy.setHeightForWidth(True)
        bar.setSizePolicy(policy)

    def _build_ui(self) -> None:
        self.ui = Ui_MainWindow()
        self.ui.setupUi(self)
        ui = self.ui
        self.context_combo = ui.contextCombo
        top_bar = ui.contextCombo.parentWidget()
        assert top_bar is not None
        self.health_dot = HealthDot(top_bar)
        self._health = "unknown"
        bar = cast(QHBoxLayout, top_bar.layout())
        bar.insertWidget(bar.indexOf(ui.contextCombo), self.health_dot)
        self._show_health("unknown")
        self.namespace_combo = ui.namespaceCombo
        self.search_input = ui.searchInput
        # the switches of the search: Aa matches the case, .* reads a regular expression
        self.search_case_button = switch_button("Aa", self.tr("Match case"))
        self.search_regex_button = switch_button(".*", self.tr("Regular expression"))
        # the switches sit inside the end of the box, as one control with it
        embed_switches(
            ui.searchInput, [self.search_regex_button, self.search_case_button]
        )
        filters = cast(QHBoxLayout, ui.filtersBar.layout())
        at = filters.indexOf(ui.searchInput) + 1
        self.event_type_combo = QComboBox()  # the events list only
        self.event_type_combo.setProperty("variant", "filter")
        for label, event_type in (
            (self.tr("All types"), ""),
            (self.tr("Normal"), "Normal"),
            (self.tr("Warning"), "Warning"),
        ):
            self.event_type_combo.addItem(label, event_type)
        self.event_type_combo.setVisible(False)
        self.event_type_combo.currentIndexChanged.connect(self._filter_rows)
        filters.insertWidget(at, self.event_type_combo)
        self.event_reason_combo = QComboBox()  # the reasons the events list shows
        self.event_reason_combo.setProperty("variant", "filter")
        self.event_reason_combo.addItem(self.tr("All reasons"), "")
        self.event_reason_combo.setVisible(False)
        self.event_reason_combo.currentIndexChanged.connect(self._filter_rows)
        filters.insertWidget(at + 1, self.event_reason_combo)
        self._flow_the_filters(ui.filtersBar)
        self.refresh_button = ui.refreshButton
        self.summary_label = ui.summaryLabel
        self.pods_button = ui.podsButton
        self.details_button = ui.detailsButton
        self.logs_button = ui.logsButton
        # the write mode's buttons; each view shows its own, and only in that mode
        self.write_buttons: dict[str, QPushButton] = {}
        self._shown_shapes: set[str] = set()  # the ones this view and mode offer
        # (context, namespace) -> when it was read, what the cluster allows there
        self._permissions: dict[tuple[str, str], tuple[float, frozenset[str]]] = {}
        self._permissions_loading: set[tuple[str, str]] = set()
        for shape in (
            "shell",
            "evict",
            "scale",
            "reload",
            "forward",
            "edit",
            "delete",
        ):
            button = QPushButton()
            button.setProperty("variant", "secondary")
            button.setEnabled(False)
            button.clicked.connect(partial(self._write_button_clicked, shape))
            ui.summaryRow.addWidget(button)
            self.write_buttons[shape] = button
        self.table = ui.workloadTable
        self.check_header = CheckHeader(self.table)  # to check every Pod at once
        self.table.setHorizontalHeader(self.check_header)
        self.check_header.toggled.connect(self._check_all_rows)
        self._checked: set[tuple[str, str, str]] = set()  # (kind, namespace, name)
        self._filling = False  # the boxes are being set by the window, not the person
        self._stamped_column = -1  # the column that has the boxes now
        self.table.itemChanged.connect(self._item_changed)
        states_delegate = ContainerStatesDelegate(self.table)
        # the containers of a Pod and the replicas of a workload, in READY
        self.table.setItemDelegate(BadgeDelegate(self.table))  # badges and row tints
        self.table.setItemDelegateForColumn(3, states_delegate)
        self.status_label = ui.statusLabel
        self.login_button = ui.loginButton
        ui.topLogo.setPixmap(QPixmap(str(LOGO_PATH)))
        self._frame = WindowFrame(
            self,
            ui.topBar,
            ui.windowControls,
            ui.minimizeButton,
            ui.maximizeButton,
            ui.windowCloseButton,
        )
        self._frame.set_custom(not self.settings.system_title_bar)
        frames(
            cast(QObject, QApplication.instance())
        ).custom = not self.settings.system_title_bar
        self.no_contexts_banner = ui.noContextsBanner
        self.permission_banner = ui.permissionBanner
        self.error_banner = ErrorBanner(
            ui.permissionBanner,
            ui.permissionLabel,
            ui.permissionDetails,
            ui.permissionDismiss,
            ui.permissionDetailsText,
            retry_button=ui.permissionRetry,
        )
        self.error_banner.retry_requested.connect(self.refresh)
        self.error_banner.dismiss_button.clicked.connect(self._remember_dismissed_check)
        self.pages = ui.pages
        self.nav_overview = ui.navOverview
        self.nav_workloads = ui.navWorkloads
        self.submenu = ui.workloadsSubmenu
        self.nav_workloads_overview = ui.navWorkloadsOverview
        self.nav_pods = ui.navPods
        self.nav_deployments = ui.navDeployments
        self.nav_statefulsets = ui.navStatefulSets
        self.nav_daemonsets = ui.navDaemonSets
        self.nav_replicasets = ui.navReplicaSets
        self.nav_replicationcontrollers = ui.navReplicationControllers
        self.nav_jobs = ui.navJobs
        self.nav_cronjobs = ui.navCronJobs
        self.nav_network = ui.navNetwork
        self.network_submenu = ui.networkSubmenu
        self.nav_config = ui.navConfig
        self._pinned_buttons: list[QPushButton] = []
        self._tray: QSystemTrayIcon | None = None
        self._notice_tray: QSystemTrayIcon | None = None  # only to carry a notice
        self._notice_click: Callable[[], None] | None = None
        self._notice_count = 0  # makes the key of each notice it tells unique
        self._quitting = False
        self._name_fitted: set[str] = set()  # the lists whose NAME column was fitted
        self._viewer_contexts: dict[QWidget | None, str] = {}  # the context of each tab
        # widget -> (what the gesture does, the list it is about)
        self._pin_gestures: dict[QObject, tuple[str, str]] = {}
        # every tab shown in the top bar, left to right, parallel to the buttons:
        # ("pin", the list) or ("viewer", the Details/Logs widget)
        self._bar_items: list[tuple[str, Any]] = []
        self._bar_order: list[tuple[str, Any]] = []  # the order the person chose
        self._drag_start: QPoint | None = None
        # more tabs than room: the bar scrolls instead of cutting the first ones
        self.pinned_scroll = TabScrollArea(ui.topBar)
        position = ui.topLayout.indexOf(ui.pinnedBar)
        ui.topLayout.removeWidget(ui.pinnedBar)
        self.pinned_scroll.setWidget(ui.pinnedBar)
        ui.topLayout.insertWidget(position, self.pinned_scroll)
        self.pinned_scroll.setVisible(False)
        ui.pinnedBar.setAcceptDrops(True)  # a pinned tab dropped here moves
        ui.pinnedBar.installEventFilter(self)
        self._drop_marker = QFrame(ui.pinnedBar)  # the line a dragged tab aims at
        self._drop_marker.setObjectName("dropMarker")
        self._drop_marker.hide()
        self.config_submenu = ui.configSubmenu
        # the two overview pages pin like a list does, by the page they show
        self._nav_pages = {
            "cluster-overview": (self.nav_overview, 0),
            "workloads-overview": (self.nav_workloads_overview, 4),
        }
        self._nav_views = {
            "pods": self.nav_pods,
            "deployments": self.nav_deployments,
            "statefulsets": self.nav_statefulsets,
            "daemonsets": self.nav_daemonsets,
            "replicasets": self.nav_replicasets,
            "replicationcontrollers": self.nav_replicationcontrollers,
            "jobs": self.nav_jobs,
            "cronjobs": self.nav_cronjobs,
            "services": ui.navServices,
            "endpointslices": ui.navEndpointSlices,
            "endpoints": ui.navEndpoints,
            "ingresses": ui.navIngresses,
            "ingressclasses": ui.navIngressClasses,
            "networkpolicies": ui.navNetworkPolicies,
            "configmaps": ui.navConfigMaps,
            "secrets": ui.navSecrets,
            "resourcequotas": ui.navResourceQuotas,
            "limitranges": ui.navLimitRanges,
            "horizontalpodautoscalers": ui.navHorizontalPodAutoscalers,
            "poddisruptionbudgets": ui.navPodDisruptionBudgets,
            "priorityclasses": ui.navPriorityClasses,
            "runtimeclasses": ui.navRuntimeClasses,
            "events": ui.navEvents,
            "leases": ui.navLeases,
            "mutatingwebhooks": ui.navMutatingWebhooks,
            "validatingwebhooks": ui.navValidatingWebhooks,
            "nodegroups": ui.navNodeGroups,
        }

        self.overview_ui = Ui_OverviewPage()
        overview_content = QWidget()
        overview_content.setObjectName("overviewContent")
        self.overview_ui.setupUi(overview_content)
        overview_scroll = QScrollArea()  # the cards can be taller than the window
        overview_scroll.setWidgetResizable(True)
        overview_scroll.setFrameShape(QFrame.Shape.NoFrame)
        overview_scroll.viewport().setAutoFillBackground(False)
        overview_content.setAutoFillBackground(False)
        overview_scroll.setWidget(overview_content)
        overview_layout = QVBoxLayout(ui.overviewHost)
        overview_layout.setContentsMargins(0, 0, 0, 0)
        overview_layout.addWidget(overview_scroll)
        self.overview_refresh_button = ui.overviewRefreshButton
        self.nodes_table = ui.nodesTable
        self.nodes_table.setItemDelegateForColumn(1, BadgeDelegate(self.nodes_table))
        self.nodes_heading = ui.nodesHeading
        self.workloads_ui = Ui_WorkloadsOverviewPage()
        self.workloads_ui.setupUi(ui.workloadsOverviewHost)
        self.forwards_ui = Ui_ForwardsPage()
        self.forwards_ui.setupUi(ui.forwardsHost)
        self.forward_runner = ForwardRunner(self)
        self.forwards_sorter = HeaderSorter(
            self.forwards_ui.forwardsTable,
            lambda _column, _order: self._render_forwards(),
        )
        self.nav_forwards = ui.navForwards
        self.forwards_ui.forwardsTable.setItemDelegateForColumn(
            4,
            BadgeDelegate(self.forwards_ui.forwardsTable),  # the status, as a badge
        )
        for column, width in enumerate((200, 80, 150, 280, 110)):
            self.forwards_ui.forwardsTable.setColumnWidth(column, width)
        self.forward_runner.changed.connect(self._render_forwards)
        self.forward_runner.failed.connect(self._forward_failed)
        self.nav_forwards.clicked.connect(lambda: self._show_page(5))
        self.forwards_ui.stopButton.clicked.connect(self._stop_selected_forward)
        self.forwards_ui.stopAllButton.clicked.connect(self.forward_runner.stop_all)
        self.forwards_ui.clearButton.clicked.connect(self.forward_runner.clear_finished)
        self.forwards_ui.forwardsTable.itemSelectionChanged.connect(
            self._render_forwards_buttons
        )
        self.forward_runner.adopt()  # the ones an earlier run left running
        self._render_forwards()
        self.nodes_table.setContextMenuPolicy(Qt.ContextMenuPolicy.CustomContextMenu)
        self.nodes_table.customContextMenuRequested.connect(self._show_node_menu)
        self._aws_accounts: tuple[str, ...] = ()  # the ones the Integrations show
        self.workloads_refresh_button = ui.workloadsRefreshButton
        self.extension_refresh_button = QPushButton()  # of the page of an extension
        self.extension_refresh_button.setToolTip(self.tr("Refresh"))
        self.extension_refresh_button.setProperty("iconOnly", "true")
        self.extension_refresh_button.setProperty("variant", "primary")
        header_row = ui.refreshButton.parentWidget()
        header = header_row.layout() if header_row is not None else None
        assert header is not None
        header.addWidget(self.extension_refresh_button)
        self.extension_refresh_button.hide()
        self._extension_refresh: Callable[[], None] | None = None
        # a method of the window, not a lambda: the button spins only when
        # `sender()` names it, and that works for the slots of the window
        self.extension_refresh_button.clicked.connect(self._refresh_extension_page)
        self.workloads_table = self.workloads_ui.eventsTable
        self.workloads_table.setItemDelegateForColumn(
            0, BadgeDelegate(self.workloads_table)
        )
        self.nodes_sorter = HeaderSorter(self.nodes_table)  # a click on a header sorts
        self.events_sorter = HeaderSorter(self.workloads_table)
        for linked in (self.table, self.nodes_table, self.workloads_table):
            self._enable_links(linked)
        # every column can be dragged; the last one (the message) takes the room
        # the others leave
        events_header = self.workloads_table.horizontalHeader()
        for column in range(self.workloads_table.columnCount()):
            events_header.setSectionResizeMode(
                column, QHeaderView.ResizeMode.Interactive
            )
        events_header.setStretchLastSection(True)
        for column, width in enumerate(EVENTS_COLUMN_WIDTHS):
            self.workloads_table.setColumnWidth(column, width)
        self.viewer_ui = Ui_ViewerPage()
        self.viewer_ui.setupUi(ui.viewerHost)
        self.viewer_tabs = self.viewer_ui.viewerTabs
        self.save_button = self.viewer_ui.saveButton
        self.save_button.clicked.connect(self._save_viewer_tab)
        while self.viewer_tabs.count():  # drop the sample tab used in Designer
            sample = self.viewer_tabs.widget(0)
            assert sample is not None
            self.viewer_tabs.removeTab(0)
            sample.deleteLater()
        self.viewer_tabs.tabCloseRequested.connect(self._close_viewer_tab)
        self.viewer_tabs.tabBar().hide()  # the top bar shows them
        self.settings_ui = Ui_SettingsPage()
        self.settings_ui.setupUi(ui.settingsHost)
        self.theme_preview = ThemePreview(ui.settingsHost)  # the theme picked
        self.settings_ui.appearanceForm.insertRow(1, "", self.theme_preview)
        self.settings_ui.contextsTable.setRowCount(0)
        self.settings_ui.saveButton.clicked.connect(self._save_preferences)
        self._settings_sections = QButtonGroup(self)
        self._filled_cards: set[QWidget] = set()  # settings cards with a tail spacer
        self._page_before_settings = 0  # where the gear takes the person back to
        self._settings_shown = False  # what the extensions were last told
        self._settings_sections.addButton(self.settings_ui.generalSectionButton, 0)
        self._settings_sections.addButton(self.settings_ui.kubeSectionButton, 2)
        self._settings_sections.addButton(self.settings_ui.shortcutsSectionButton, 3)
        self._settings_sections.addButton(self.settings_ui.integrationsSectionButton, 4)
        self._settings_sections.addButton(self.settings_ui.extensionsSectionButton, 5)
        self._join_section_tabs()
        self.extension_store = ExtensionStore(config_directory() / "extensions")
        self.extension_store.prune_installed()  # what an older version kept whole
        self._extension_loader: ExtensionLoader | None = None  # made below
        self._warned_incompatible: set[str] = set()  # told to the person already
        self._extension_sections: list[_ExtensionSection] = []
        self.monitoring_fold = self._fold_the_monitoring_block()
        self.extension_pages = ExtensionPages(
            ui.sidebarNavLayout,
            self.pages,
            self._show_page,
            lambda: self._show_page(0),
            lambda name: name in self.settings.folded_sections,
            lambda: motion.ENABLED,
            self._keep_section_fold,
            group_icon=_group_icon,
            on_changed=self._sections_changed,
            builtin={"monitoring": self.monitoring_body},
            on_entry=self._pin_extension_entry,
        )
        monitoring_gap = QWidget()  # the air above a block, as the other blocks have
        monitoring_gap.setFixedHeight(SECTION_GAP)
        ui.sidebarNavLayout.insertWidget(
            ui.sidebarNavLayout.indexOf(ui.navSection), monitoring_gap
        )
        self.monitoring_block = SectionBlock(
            ui.navSection, [monitoring_gap, ui.navSection, self.monitoring_fold.body]
        )
        self._connect_section_menu(MONITORING_FOLD, ui.navSection)
        self._arrange_sections()  # the order of the person, from the start
        self._extension_shortcuts: dict[str, QShortcut] = {}
        self._extension_watchers: dict[str, FolderWatcher] = {}
        self.extensions_panel = ExtensionsPanel(
            self.settings_ui,
            self.extension_store,
            self,
            self._run_action,
            self._show_message,
            changed=lambda: self._sync_extensions(),
            load_errors=lambda: self._extension_errors(),
            save_settings=lambda: self._save_settings(),
        )
        QTimer.singleShot(
            EXTENSION_UPDATE_DELAY_MS,
            self,
            lambda: self.extensions_panel.check_updates(self.settings),
        )  # a while after the start, so that it does not slow it down
        self.settings_ui.shortcutsResetButton.clicked.connect(
            lambda: self._fill_shortcuts(self._shortcut_defaults())
        )
        self._settings_sections.idClicked.connect(self._show_settings_section)
        self._show_settings_section(0)
        self.settings_ui.openLogsButton.clicked.connect(self._open_log_folder)
        self.settings_ui.clearCacheButton.clicked.connect(self._clear_cache)
        self.settings_ui.kubeconfigAddButton.clicked.connect(self._add_kubeconfig_file)
        self.settings_ui.kubeconfigRemoveButton.clicked.connect(
            self._remove_kubeconfig_file
        )
        self.settings_ui.loginAddButton.clicked.connect(self._add_login_row)
        self.settings_ui.loginRemoveButton.clicked.connect(self._remove_login_row)
        self.settings_ui.newThemeButton.clicked.connect(self._new_theme)
        self.settings_ui.editThemeButton.clicked.connect(self._edit_theme)
        self.settings_ui.deleteThemeButton.clicked.connect(self._delete_theme)
        self.settings_ui.openThemesButton.clicked.connect(self._open_themes_folder)
        self.settings_ui.terminalCombo.currentIndexChanged.connect(
            self._sync_terminal_edit
        )
        self.settings_ui.themeCombo.currentIndexChanged.connect(
            self._update_theme_buttons
        )
        self._overview_context: str | None = None
        self._overview_busy = False

        for button in (
            self.nav_overview,
            ui.navEvents,
            self.nav_workloads,
            self.nav_network,
            self.nav_config,
            self.nav_forwards,
            self.nav_workloads_overview,
            *self._nav_views.values(),
            ui.settingsButton,
        ):
            button.setAutoExclusive(False)  # _show_page keeps the checked state
        self.nav_workloads.setCheckable(False)
        self.nav_network.setCheckable(False)
        self.nav_config.setCheckable(False)
        ui.navNodeGroups.setVisible(False)  # only EKS contexts have Node Groups
        for button in (
            self.refresh_button,
            self.workloads_refresh_button,
        ):
            button.setVisible(False)  # the Overview opens first
        self._render_pinned()
        self._submenus = {}
        for submenu in (
            self.submenu,
            self.network_submenu,
            self.config_submenu,
        ):
            animation = QPropertyAnimation(submenu, b"maximumHeight")
            animation.setDuration(180)
            animation.setEasingCurve(QEasingCurve.Type.InOutCubic)
            self._submenus[submenu] = animation
        self._name_the_menu_entries()
        self._menu_names = {
            self.submenu: "workloads",
            self.network_submenu: "network",
            self.config_submenu: "config",
        }
        closed = self.settings.menu_collapsed
        headers = {
            self.submenu: self.nav_workloads,
            self.network_submenu: self.nav_network,
            self.config_submenu: self.nav_config,
        }
        self._chevrons = {
            submenu: NavChevron(header) for submenu, header in headers.items()
        }
        self._sync_aws_menu()
        for submenu, name in self._menu_names.items():
            if name not in closed:  # every section starts open, unless it was closed
                submenu.setMaximumHeight(MENU_OPEN)
            self._chevrons[submenu].set_open(name not in closed)
        # The .ui files carry sample data for Qt Designer; the app starts empty.
        self.context_combo.clear()
        self.namespace_combo.clear()
        self.table.setRowCount(0)
        self.summary_label.setText(self.tr("0 Deployments"))
        self.nodes_table.setRowCount(0)
        self._reset_overview()
        # every column stays user-resizable; the last one takes the spare room
        self.nodes_table.horizontalHeader().setStretchLastSection(True)
        for column, width in (
            (0, 220),
            (1, 100),
            (2, 80),
            (3, 105),
            (4, 90),
            (5, 140),
            (6, 70),
            (7, 60),
        ):
            self.nodes_table.setColumnWidth(column, width)
        self.namespace_combo.addItem(self.tr("All namespaces"), "")
        header = self.table.horizontalHeader()
        header.setStretchLastSection(True)
        header.setSectionsClickable(True)
        header.setDefaultAlignment(
            Qt.AlignmentFlag.AlignLeft | Qt.AlignmentFlag.AlignVCenter
        )  # the headers line up with the cells below them
        header.sectionClicked.connect(self._sort_rows)
        self.table.setShowGrid(False)  # the rows draw their own divider
        self._apply_view_columns()
        self._widths_applying = False  # true while the app sets widths, not the person
        self._widths_timer = QTimer(self)
        self._widths_timer.setSingleShot(True)
        self._widths_timer.setInterval(400)  # one write for a whole drag
        self._widths_timer.timeout.connect(self._save_settings)
        self._set_default_widths()
        self._apply_saved_widths()
        header.sectionResized.connect(self._column_resized)
        header.setContextMenuPolicy(Qt.ContextMenuPolicy.CustomContextMenu)
        header.customContextMenuRequested.connect(self._show_column_menu)
        self.table.setContextMenuPolicy(Qt.ContextMenuPolicy.CustomContextMenu)
        self.table.customContextMenuRequested.connect(self._show_row_menu)
        self.row_menu_button = RowMenuButton(self.table)
        self.row_menu_button.requested.connect(self._show_row_menu)
        self._style_template = self.styleSheet()
        self._apply_style()
        self._sync_tray()
        self._show_version()
        self.access_badge = AccessBadge(self.ui.appFooter)  # read-only, or write mode
        self.access_badge.clicked.connect(self._choose_access)
        self._show_access_note()
        self._update_notice_timer.timeout.connect(self.ui.updateNotice.hide)
        self.ui.updateLink.clicked.connect(self._update_app)
        self.ui.updateButton.clicked.connect(self._update_clicked)
        self.ui.updateButton.setContextMenuPolicy(
            Qt.ContextMenuPolicy.CustomContextMenu
        )
        self.ui.updateButton.customContextMenuRequested.connect(self._show_update_menu)
        self.ui.githubLink.clicked.connect(self._open_project)
        self.ui.thirdPartyLink.clicked.connect(self._show_notices)
        self.ui.footerVersion.clicked.connect(self._show_changelog)
        self.ui.companyLink.clicked.connect(self._open_company)

        self._spinner_angle = 0
        self._spinner_button: QPushButton | None = None
        self._extension_busy = 0  # actions of extensions running
        self._shimmers: dict[QTableWidget, LoadingShimmer] = {}  # tables loading
        self._extension_tables: list[QTableWidget] = []  # the ones an extension loads
        self._attempted: set[QTableWidget] = set()  # the tables that tried to load
        self._extension_spin_end: Callable[..., Any] | None = None
        self._spinner_saved: tuple[QIcon, str] | None = None
        self._load_ok = True  # false once the work the spinner shows failed
        self._done_buttons: dict[
            QPushButton, QIcon
        ] = {}  # green: the icon to go back to
        self._spinner_timer = QTimer(self)
        self._spinner_timer.setInterval(70)
        self._spinner_timer.timeout.connect(self._tick_spinner)

        self._workloads_overview: WorkloadsOverview | None = None
        self._shown_key: tuple[str, str | None, str] | None = None  # what the table has
        # the rows the table was last filled with, so a read that changed a few
        # of them rewrites only those
        self._rendered: tuple[str, list] | None = None
        self._workloads_overview_context: str | None = None
        self._workloads_overview_busy = False
        self._login_action: LoginAction | None = None
        self._login_checking = False
        self.login_button.clicked.connect(self._sign_in)
        self.refresh_button.clicked.connect(self._refresh_or_cancel)
        self.pods_button.clicked.connect(self._view_workload_pods)
        self.details_button.clicked.connect(self._view_details)
        self.logs_button.clicked.connect(self._view_logs)
        self.table.itemSelectionChanged.connect(self._update_workload_actions)
        self.table.cellDoubleClicked.connect(lambda _row, _column: self._view_details())
        motion.ENABLED = self.settings.animations
        self._shown_once = False
        self.commands = CommandRegistry()
        self._register_commands()
        self.sidebar_resizer = SidebarResizer(ui.sidebar, SIDEBAR_WIDTH)
        if self.settings.sidebar_width:
            self.sidebar_resizer.set_width(self.settings.sidebar_width)
        self.sidebar_resizer.width_changed.connect(self._keep_sidebar_width)
        self.sidebar_toggle = SidebarToggle(
            ui.sidebar,
            ui.sidebarToggleButton,
            lambda: self.settings.sidebar_width or self.sidebar_resizer.default,
            lambda: motion.ENABLED,
            self.settings.sidebar_collapsed,
        )
        self.sidebar_toggle.toggled.connect(self._keep_sidebar_collapsed)
        # the menu never scrolls sideways: it fits, or the person narrows it
        bar = ui.sidebarScroll.horizontalScrollBar()
        bar.valueChanged.connect(lambda _value: bar.setValue(0))
        QTimer.singleShot(0, self, self._fit_sidebar)
        self._style_sidebar_toggle()
        self._corner_owners: dict[str, int] = {}  # pixels each one keeps clear
        self._menu_hiders: set[str] = set()  # the extensions that hide the side menu
        self._hiding_menu = False  # the menu moves for an extension, not the person
        self._welcome: WelcomePage | None = None  # the page of the first minutes
        self._top_bar_buttons: dict[str, list[QWidget]] = {}  # by extension
        self._corner_margins = {
            layout: layout.contentsMargins()
            for layout in (ui.footerRow, ui.appFooterLayout)
        }
        central = self.centralWidget()
        assert central is not None
        self.extension_host = Host(
            cluster=ClusterBridge(lambda: self.settings.disabled_contexts),
            snapshot=lambda: self._screen_snapshot(),
            current_context=lambda: self._context() or None,
            write_mode=lambda: self.settings.write_mode,
            settings_data=self.settings.extension_data,
            save_settings=lambda: self._save_settings(),
            language=lambda: self.settings.language,
            resolved_language=lambda: resolve_language(self.settings.language),
            language_name=lambda: language_name(self.settings.language),
            language_names=lambda: tuple(english_names()),
            data_directory=data_directory,
            pages_changed=lambda: self.extension_pages.apply(
                self.extension_host.contributions.pages
            ),
            ui=WindowUi(
                self,
                central,
                lambda icon, title, text: self._show_message(icon, title, text),
                lambda *args, **kwargs: self._run_extension_action(*args, **kwargs),
                lambda box: self._style_box_buttons(box),
                lambda section: self._show_extension_settings(section),
                lambda owner, pixels: self._reserve_corner_for(owner, pixels),
                lambda color, text: themed(color, text=text),
                lambda title, label, items: self._pick_item(title, label, items),
                lambda title, document: self._show_json_dialog(title, document),
                lambda title, name, read: self._open_text_log(title, name, read),
                lambda owner, button: self._add_top_bar_button(owner, button),
                lambda title, message, click, category: self._tell(
                    title, message, click, category
                ),
                lambda owner, hidden: self._hide_side_menu_for(owner, hidden),
                lambda: self._content_area(),
                _badge_colors,
                lambda title, label, headers, rows, moments: self._pick_row(
                    title, label, headers, rows, moments
                ),
                lambda: self._palette_actions(),
                lambda: self._menu_icons(),
                lambda: self._row_keys(),
            ),
            begin_forward=lambda *args: self._begin_forward(*args),
            commands=self.commands,
        )
        self._extension_loader = ExtensionLoader(self.extension_host)
        QTimer.singleShot(0, self, self._sync_extensions)  # once the window is built
        self._extension_timer = QTimer(self)  # an extension run from its folder
        self._extension_timer.setInterval(EXTENSION_WATCH_MS)  # follows its files
        self._extension_timer.timeout.connect(self._reload_changed_extensions)
        self._extension_timer.start()
        ui.settingsButton.setIcon(_gear_icon())
        ui.settingsButton.clicked.connect(self._toggle_settings)
        # "/" is left to the text fields: typing in one does not open the search
        actions = {
            "refresh": self._press_refresh,
            "refresh_alt": self._press_refresh,
            "overview": lambda: self._show_page(0),
            "pods": lambda: self._open_list_view("pods"),
            "deployments": lambda: self._open_list_view("deployments"),
            "services": lambda: self._open_list_view("services"),
            "settings": lambda: self._show_page(2),
            "filter": self._focus_filter,
            "context": self._focus_context,
            "help": self._show_shortcuts,
        }
        self._shortcuts: dict[str, QShortcut] = {}
        for action, run in actions.items():
            shortcut = QShortcut(self)
            shortcut.activated.connect(run)
            self._shortcuts[action] = shortcut
        # the keys of the list: they act on the row picked, as the buttons that
        # show for it do, and only while the list has the focus
        row_actions = {
            "row_details": self.details_button,
            "row_details_alt": self.details_button,
            "row_edit": self.write_buttons["edit"],
            "row_delete": self.write_buttons["delete"],
        }
        for action, button in row_actions.items():
            row_key = QShortcut(self.table)
            row_key.setContext(Qt.ShortcutContext.WidgetShortcut)
            row_key.activated.connect(partial(self._press, button))
            self._shortcuts[action] = row_key
        self._apply_shortcuts()
        self.nav_overview.clicked.connect(lambda: self._show_page(0))
        self.nav_workloads.clicked.connect(lambda: self._toggle_submenu(self.submenu))
        self.nav_network.clicked.connect(
            lambda: self._toggle_submenu(self.network_submenu)
        )
        self.nav_config.clicked.connect(
            lambda: self._toggle_submenu(self.config_submenu)
        )
        for view, button in self._nav_views.items():
            button.clicked.connect(
                lambda _checked=False, view=view: self._open_list_view(view)
            )
            button.setContextMenuPolicy(Qt.ContextMenuPolicy.CustomContextMenu)
            button.customContextMenuRequested.connect(
                lambda position, view=view, button=button: self._show_pin_menu(
                    view, button.mapToGlobal(position)
                )
            )
            button.installEventFilter(self)
            self._pin_gestures[button] = ("pin", view)
        self.nav_workloads_overview.clicked.connect(lambda: self._show_page(4))
        for view, (button, _page) in self._nav_pages.items():
            button.setContextMenuPolicy(Qt.ContextMenuPolicy.CustomContextMenu)
            button.customContextMenuRequested.connect(
                lambda position, view=view, button=button: self._show_pin_menu(
                    view, button.mapToGlobal(position)
                )
            )
            button.installEventFilter(self)
            self._pin_gestures[button] = ("pin", view)
        self.workloads_refresh_button.clicked.connect(self.refresh_workloads_overview)
        # the overview names each kind; the ones that have a list link to it
        for key, view in WORKLOAD_LINKS.items():
            getattr(self.workloads_ui, f"{key}Link").clicked.connect(
                lambda _checked=False, view=view: self._open_list_view(view)
            )
        self.overview_refresh_button.clicked.connect(self.refresh_overview)
        open_below(self.context_combo, lambda color, text: themed(color, text=text))
        self.context_combo.currentTextChanged.connect(self._context_changed)
        self.context_combo.currentTextChanged.connect(self.refresh)
        self.namespace_combo.currentIndexChanged.connect(self.refresh)
        self.search_input.textChanged.connect(self._filter_rows)
        self.search_case_button.toggled.connect(self._filter_rows)
        self.search_regex_button.toggled.connect(self._filter_rows)

    def _press_refresh(self) -> None:
        """Ctrl+R and F5: press the refresh button of the page on screen, if it
        has one and it can be pressed now."""
        page = self.pages.currentIndex()
        tab = self.viewer_tabs.currentWidget()
        button = {
            0: self.overview_refresh_button,
            1: self.refresh_button,
            3: tab.ui.refreshButton if isinstance(tab, LogTab) else None,
            4: self.workloads_refresh_button,
        }.get(page)
        if button is not None:
            button.click()

    def _load_contexts(self) -> None:
        """Read the kubeconfig contexts in a worker; reading them can take a
        while and must not freeze the window."""
        self._set_status(lambda: self.tr("Loading contexts..."))
        self.refresh_button.setEnabled(False)
        self._run_action(
            list_contexts, self._contexts_loaded, on_error=self._contexts_failed
        )

    def _run_kube_checks(self) -> None:
        """Once a run, look for what the clusters of the kubeconfig need and
        the computer lacks, and say so before the first request fails."""
        if self._kube_checked:
            return
        self._kube_checked = True
        self._run_action(kube_problems, self._show_kube_problems, quiet=True)

    def _show_kube_problems(self, problems: list[KubeProblem]) -> None:
        """Tell the first problem the person has not dismissed, in the banner
        of the window, unless it is showing another."""
        pending = [
            one for one in problems if not self.settings.check_dismissed(one.key)
        ]
        if not pending or not self.error_banner.frame.isHidden():
            return
        problem = pending[0]
        self._check_shown = problem.key
        logger.info("Check: %s is missing", problem.program)
        self.error_banner.show_error(
            self.tr(
                "“{program}” signs you in to {count} of your clusters, but it is not "
                "installed or not on the PATH. Install it, then refresh."
            ).format(program=problem.program, count=len(problem.contexts)),
            ", ".join(problem.contexts),
            self._banner_words(),
        )

    def _remember_dismissed_check(self) -> None:
        """The person dismissed the banner: if it was a check, never again."""
        if self._check_shown:
            self.settings.dismiss_check(self._check_shown)
            self._save_settings()
            self._check_shown = ""

    def _contexts_failed(self, reason: str) -> None:
        logger.warning("Could not load kubeconfig: %s", first_line(reason))
        self._set_status(
            lambda: self.tr("Could not load kubeconfig: {error}").format(
                error=self._error_line(reason)
            )
        )
        self.status_label.setToolTip(describe_error(reason).details)
        self.context_combo.setEnabled(False)
        self.namespace_combo.setEnabled(False)
        self.refresh_button.setEnabled(False)

    def _contexts_loaded(self, result: tuple[list[str], str | None]) -> None:
        contexts, active_context = result
        self._contexts = contexts
        remembered = self.settings.last_context
        if self.settings.remember_last_context and remembered in contexts:
            selected = remembered
        else:
            selected = active_context
        logger.info("Loaded %d context(s); selected %s", len(contexts), selected)
        self._fill_contexts(selected)
        self._select_default_namespace()
        self.no_contexts_banner.setVisible(not contexts)
        if contexts:
            self._run_kube_checks()
        if not self.context_combo.count():
            self._set_status(
                lambda: (
                    self.tr("No contexts found in kubeconfig")
                    if not contexts
                    else self.tr("No context is connected")
                )
            )
            self.refresh_button.setEnabled(False)
            self._apply_connections()
            return
        self._apply_connections()
        self.refresh()
        self._ensure_overview()
        self._check_login()
        self._update_eks_entries()
        self._restore_screen()

    def _connected_box(self, row: int) -> QCheckBox:
        """The checkbox that says whether the context of a row is connected."""
        holder = self.settings_ui.contextsTable.cellWidget(row, 3)
        assert holder is not None
        return cast(QCheckBox, holder.findChild(QCheckBox))

    def _apply_connections(self) -> None:
        """With no context connected there is nothing for the side menu to open:
        it goes away with its button and with the selector of contexts, and the
        Kube section of the Settings, where contexts are found and connected,
        opens."""
        connected = self.context_combo.count() > 0
        self.ui.sidebarToggleButton.setVisible(connected)
        self.context_combo.setVisible(connected)
        self.health_dot.setVisible(connected)
        self.ui.sidebar.setVisible(connected and not self.sidebar_toggle.collapsed)
        if not connected and self.pages.currentIndex() != 2:
            self._show_page(2)
            self._show_settings_section(2)

    def _restore_screen(self) -> None:
        """Back to the page and list the app was left on, when it remembers the
        last context."""
        if not self.settings.remember_last_context:
            return
        page, view = self.settings.last_screen
        if page == 1 and view in self._nav_views:
            self._open_list_view(view)
        elif page in (0, 2, 4):
            self._show_page(page)
        elif page == EXTENSION_SCREEN:
            self._pending_screen = view  # its extension runs a moment later
            self._open_pending_screen()

    def _open_pending_screen(self) -> None:
        """Open the page of an extension the app was left on, once the
        extension has put it in the menu."""
        key, self._pending_screen = self._pending_screen, ""
        if not key:
            return
        if self.extension_pages.button_for(key) is None:
            self._pending_screen = key  # not there yet: asked again when it is
            return
        self.extension_pages.open_key(key)

    def _remember_screen(self) -> None:
        """Keep the page and list on screen; a viewer tab keeps the last
        list."""
        page = self.pages.currentIndex()
        if not self.settings.remember_last_context:
            return
        if page in (0, 1, 2, 4):
            view = self._view if page == 1 else self.settings.last_screen[1]
            self.settings.last_screen = (page, view)
            self._save_settings()
        elif key := self.extension_pages.current_key():
            self.settings.last_screen = (EXTENSION_SCREEN, key)
            self.settings.add_recent_screen(key)
            self._save_settings()

    def _update_eks_entries(self) -> None:
        """Node Groups belong to Amazon EKS: show the entry only for a context
        that is one."""
        context = self._context()
        if not context:
            self._show_eks_entries(context, False)
            return
        self._run_action(
            is_eks_context,
            lambda available: self._show_eks_entries(context, available),
            context,
            on_error=lambda _reason: self._show_eks_entries(context, False),
            quiet=True,
        )

    def _pin_extension_entry(self, key: str, button: QPushButton) -> None:
        """A page of an extension pins as a list does: right-click or two quick
        clicks on its entry."""
        button.setContextMenuPolicy(Qt.ContextMenuPolicy.CustomContextMenu)
        button.customContextMenuRequested.connect(
            lambda position: self._show_pin_menu(key, button.mapToGlobal(position))
        )
        button.installEventFilter(self)
        self._pin_gestures[button] = ("pin", key)

    def _show_pin_menu(self, view: str, position: QPoint) -> None:
        """Right-click on a list's entry: pin it to the top of the menu, or
        take it back."""
        pinned = view in self.settings.pinned_views()
        menu = QMenu(self)
        action = menu.addAction(
            self.tr("Unpin from the top") if pinned else self.tr("Pin to the top")
        )
        action.triggered.connect(lambda: self._toggle_pin(view))
        menu.exec(position)

    def _tab_context_menu(self, button: QPushButton, close: Callable[[], None]) -> None:
        """Right-click on a tab of the top bar: close it, or close them all."""
        button.setContextMenuPolicy(Qt.ContextMenuPolicy.CustomContextMenu)
        button.customContextMenuRequested.connect(
            lambda position: self._show_tab_menu(close, button.mapToGlobal(position))
        )

    def _show_tab_menu(self, close: Callable[[], None], position: QPoint) -> None:
        menu = QMenu(self)
        menu.addAction(self.tr("Close")).triggered.connect(
            lambda _checked=False: close()
        )
        menu.addAction(self.tr("Close all")).triggered.connect(
            lambda _checked=False: self._close_all_tabs()
        )
        menu.exec(position)

    def _close_all_tabs(self) -> None:
        """Unpin every list and close every Details and Logs of this
        context."""
        context = self._context()
        self.settings.set_pinned_views([])
        self._save_settings()
        for index in reversed(range(self.viewer_tabs.count())):
            if self._viewer_contexts.get(self.viewer_tabs.widget(index)) == context:
                self._close_viewer_tab(index)
        self._render_pinned()

    def _toggle_pin(self, view: str) -> None:
        pinned = self.settings.pinned_views()
        if view in pinned:
            pinned.remove(view)
        else:
            pinned.append(view)
        self.settings.set_pinned_views(pinned)
        self._save_settings()
        self._render_pinned()

    def eventFilter(self, watched: QObject, event: QEvent) -> bool:
        """Two quick clicks on a list's entry pin it; the middle button on a
        pinned tab unpins it and on an open Details or Logs closes it; dragging
        any tab of the top bar moves it."""
        if watched is self.ui.pinnedBar and event.type() in (
            QEvent.Type.DragEnter,
            QEvent.Type.DragMove,
            QEvent.Type.DragLeave,
            QEvent.Type.Drop,
        ):
            return self._drag_over_pins(event)
        gesture, view = self._pin_gestures.get(watched, ("", ""))
        draggable = gesture in ("unpin", "viewer")
        mouse = cast(QMouseEvent, event)  # only read once `event.type()` says so
        if draggable and event.type() == QEvent.Type.MouseButtonPress:
            self._drag_start = (
                mouse.position().toPoint()
                if mouse.button() == Qt.MouseButton.LeftButton
                else None
            )
        elif draggable and event.type() == QEvent.Type.MouseButtonRelease:
            self._drag_start = None  # a click that ended is not a drag to come
        if (
            draggable
            and event.type() == QEvent.Type.MouseMove
            and mouse.buttons() & Qt.MouseButton.LeftButton
            and self._drag_start is not None
            and (mouse.position().toPoint() - self._drag_start).manhattanLength()
            >= QApplication.startDragDistance()
        ):
            self._drag_start = None
            self._drag_pin(view, watched, viewer=gesture == "viewer")
            return True
        if (
            gesture == "pin"
            and event.type() == QEvent.Type.MouseButtonDblClick
            and mouse.button() == Qt.MouseButton.LeftButton
        ):
            if view not in self.settings.pinned_views():
                self._toggle_pin(view)
        elif (
            draggable
            and event.type() == QEvent.Type.MouseButtonPress
            and mouse.button() == Qt.MouseButton.MiddleButton
        ):
            if gesture == "viewer":
                self._close_viewer_tab(int(view))
            else:
                self._toggle_pin(view)
            return True
        return super().eventFilter(watched, event)

    def _drag_pin(self, view: str, widget: QObject, viewer: bool = False) -> None:
        """Drag a tab of the top bar: its picture follows the cursor,
        translucent, while the tab stays behind faded.

        `view` is the pinned list, or the index of the Details or Logs
        when `viewer`.
        """
        tab = (
            widget
            if isinstance(widget, QFrame)
            else cast(QWidget, widget).parentWidget()
        )
        assert tab is not None
        picture = QPixmap(tab.size())
        picture.fill(Qt.GlobalColor.transparent)
        painter = QPainter(picture)
        painter.setOpacity(0.85)
        painter.drawPixmap(0, 0, tab.grab())
        painter.end()
        mime = QMimeData()
        mime.setData(VIEWER_MIME if viewer else PIN_MIME, view.encode())
        drag = QDrag(tab)
        drag.setMimeData(mime)
        drag.setPixmap(picture)
        drag.setHotSpot(tab.mapFromGlobal(QCursor.pos()))
        fade = QGraphicsOpacityEffect(tab)
        fade.setOpacity(0.35)
        tab.setGraphicsEffect(fade)
        drag.exec(Qt.DropAction.MoveAction)
        self._drop_marker.hide()
        if tab.graphicsEffect() is fade:  # the move may have redrawn the tabs
            tab.setGraphicsEffect(cast(Any, None))  # the stubs do not allow None

    def _pin_slot(self, item: tuple[str, Any], left: int) -> tuple[int, int]:
        """Where a tab dropped at `left` (a position in the top bar) would
        land: its place among the other tabs, and the x of the edge it goes
        against."""
        bar = self.ui.pinnedBar
        tabs = [
            tab
            for other, button in zip(self._bar_items, self._pinned_buttons, strict=True)
            if other != item and (tab := button.parentWidget()) is not None
        ]
        slot = sum(1 for tab in tabs if tab.mapTo(bar, tab.rect().center()).x() < left)
        if slot < len(tabs):
            return slot, tabs[slot].mapTo(bar, QPoint(0, 0)).x()
        return slot, tabs[-1].mapTo(bar, QPoint(tabs[-1].width(), 0)).x()

    def _dragged_item(self, mime: QMimeData) -> tuple[str, Any] | None:
        """The tab a drag carries, when it is one of the top bar's."""
        if mime.hasFormat(PIN_MIME):
            return "pin", bytes(mime.data(PIN_MIME).data()).decode()
        if mime.hasFormat(VIEWER_MIME):
            index = int(bytes(mime.data(VIEWER_MIME).data()).decode())
            widget = self.viewer_tabs.widget(index)
            return ("viewer", widget) if widget is not None else None
        return None

    def _drag_over_pins(self, event: Any) -> bool:
        """Show where a dragged tab would land, a line between the tabs;
        dropping it moves it there."""
        if event.type() == QEvent.Type.DragLeave:
            self._drop_marker.hide()
            return False
        item = self._dragged_item(event.mimeData())
        if item is None:
            return False
        event.acceptProposedAction()
        left = event.position().toPoint().x()
        if event.type() == QEvent.Type.Drop:
            self._drop_marker.hide()
            # after the drag ends: the tab it came from is redrawn by the move
            QTimer.singleShot(0, lambda: self._move_tab(item, left))
        elif any(other != item for other in self._bar_items):
            _slot, edge = self._pin_slot(item, left)
            bar = self.ui.pinnedBar
            self._drop_marker.setGeometry(max(edge - 1, 0), 6, 2, bar.height() - 12)
            self._drop_marker.show()
            self._drop_marker.raise_()
        return True

    def _move_tab(self, item: tuple[str, Any], left: int) -> None:
        """Put a tab where it was dropped: before the first other tab whose
        middle is right of `left`, or last.

        The pinned lists keep the order they now have among themselves.
        """
        others = [other for other in self._bar_items if other != item]
        if item not in self._bar_items or not others:
            return
        slot, _edge = self._pin_slot(item, left)
        order = others[:slot] + [item] + others[slot:]
        if order == self._bar_items:
            return
        self._bar_order = order
        shown = [name for kind, name in order if kind == "pin"]
        pinned = self.settings.pinned_views()
        ranked = iter(shown)  # the pinned lists out of sight keep their places
        reordered = [next(ranked) if name in shown else name for name in pinned]
        if reordered != pinned:
            self.settings.set_pinned_views(reordered)
            self._save_settings()
        self._render_pinned()

    def _render_pinned(self) -> None:
        """The pinned lists, as tabs in the top bar, each with a × to unpin.

        A list that is not available now (Node Groups outside Amazon
        EKS) stays out.
        """
        layout = self.ui.pinnedLayout
        for button in self._pinned_buttons:
            tab = button.parentWidget()
            assert tab is not None
            layout.removeWidget(tab)
            tab.deleteLater()
        self._pinned_buttons = []
        built: dict[tuple[str, Any], tuple[QFrame, QPushButton]] = {}
        self._pin_gestures = {
            widget: gesture
            for widget, gesture in self._pin_gestures.items()
            if gesture[0] == "pin"  # the tabs are gone; the menu entries stay
        }
        for view in self.settings.pinned_views():
            page = self._nav_pages.get(view)
            extension = view.startswith("extension:")
            source = (
                self.extension_pages.button_for(view)
                if extension
                else page[0]
                if page
                else self._nav_views.get(view)
            )
            if source is None or source.isHidden():
                continue
            active = (
                self.extension_pages.is_open(view)
                if extension
                else self.pages.currentIndex() == page[1]
                if page
                else self.pages.currentIndex() == 1 and self._view == view
            )
            show = (
                (lambda _checked=False, view=view: self.extension_pages.open_key(view))
                if extension
                else (lambda _checked=False, index=page[1]: self._show_page(index))
                if page
                else (lambda _checked=False, view=view: self._open_list_view(view))
            )
            tab = QFrame()
            tab.setProperty("pinTab", "true")
            tab.setProperty("active", "true" if active else "false")
            row = QHBoxLayout(tab)
            row.setContentsMargins(10, 0, 4, 0)
            row.setSpacing(0)
            button = QPushButton(source.text())
            button.setCheckable(True)
            button.setChecked(active)
            button.setCursor(Qt.CursorShape.PointingHandCursor)
            button.clicked.connect(show)
            self._tab_context_menu(button, lambda view=view: self._toggle_pin(view))
            close = QPushButton("×")
            close.setProperty("closeTab", "true")
            close.setToolTip(self.tr("Unpin from the top"))
            close.setCursor(Qt.CursorShape.PointingHandCursor)
            close.clicked.connect(
                lambda _checked=False, view=view: self._toggle_pin(view)
            )
            for widget in (tab, button, close):
                widget.installEventFilter(self)
                self._pin_gestures[widget] = ("unpin", view)
            row.addWidget(button)
            row.addWidget(close)
            built[("pin", view)] = (tab, button)
        for index in range(self.viewer_tabs.count()):
            widget = self.viewer_tabs.widget(index)
            if self._viewer_contexts.get(widget) != self._context():
                continue  # kept open, but shown only in its own context
            built[("viewer", widget)] = self._viewer_top_tab(index)
        # the order the person gave them, then the ones that came after
        self._bar_items = [item for item in self._bar_order if item in built]
        self._bar_items += [item for item in built if item not in self._bar_items]
        # the pinned lists keep the order of the settings among themselves
        pins = iter(("pin", view) for view in self.settings.pinned_views())
        pins = iter(item for item in pins if item in built)
        self._bar_items = [
            next(pins) if item[0] == "pin" else item for item in self._bar_items
        ]
        self._bar_order = list(self._bar_items)
        for item in self._bar_items:
            tab, button = built[item]
            layout.addWidget(tab)
            self._pinned_buttons.append(button)
        self.ui.pinnedBar.setVisible(bool(self._pinned_buttons))
        self.pinned_scroll.setVisible(bool(self._pinned_buttons))
        QTimer.singleShot(0, self._reveal_current_tab)

    def _reveal_current_tab(self) -> None:
        """Scroll the top bar to the tab that is open."""
        for button in self._pinned_buttons:
            if button.isChecked():
                self.pinned_scroll.ensureWidgetVisible(button.parentWidget() or button)
                return

    def _viewer_top_tab(self, index: int) -> tuple[QFrame, QPushButton]:
        """A tab of the top bar for an open Details or Logs, with a × to close
        it."""
        title = self.viewer_tabs.tabText(index)
        active = self.pages.currentIndex() == 3 and (
            self.viewer_tabs.currentIndex() == index
        )
        tab = QFrame()
        tab.setProperty("pinTab", "true")
        tab.setProperty("active", "true" if active else "false")
        row = QHBoxLayout(tab)
        row.setContentsMargins(10, 0, 4, 0)
        row.setSpacing(0)
        short = title if len(title) <= 32 else f"{title[:31]}…"
        button = QPushButton(short.replace("&", "&&"))
        button.setToolTip(title)
        button.setCheckable(True)
        button.setChecked(active)
        button.setCursor(Qt.CursorShape.PointingHandCursor)
        button.clicked.connect(lambda _checked=False, i=index: self._open_viewer_tab(i))
        self._tab_context_menu(button, lambda i=index: self._close_viewer_tab(i))
        close = QPushButton("×")
        close.setProperty("closeTab", "true")
        close.setToolTip(self.tr("Close"))
        close.setCursor(Qt.CursorShape.PointingHandCursor)
        close.clicked.connect(lambda _checked=False, i=index: self._close_viewer_tab(i))
        for widget in (tab, button, close):
            widget.installEventFilter(self)
            self._pin_gestures[widget] = ("viewer", str(index))
        row.addWidget(button)
        row.addWidget(close)
        return tab, button

    def _open_viewer_tab(self, index: int) -> None:
        self.viewer_tabs.setCurrentIndex(index)
        self._show_page(3)

    def _load_cluster_info(self, context: str) -> None:
        """What AWS says about an EKS cluster, for the card on the overview;
        when it cannot be read the card stays hidden and the rest is
        unaffected."""
        self._run_action(
            get_cluster_info,
            lambda info: self._show_cluster_info(context, info),
            context,
            on_error=lambda reason: self._cluster_info_failed(context, reason),
            quiet=True,
        )

    def _cluster_info_failed(self, context: str, reason: str) -> None:
        logger.info("Cluster info unavailable: %s", first_line(reason))
        self._show_cluster_info(context, None)

    def _show_cluster_info(self, context: str, info: ClusterInfo | None) -> None:
        if context != self._context():
            return  # the answer of a context that is no longer open
        self._cluster_info = info
        self._render_cluster_info()

    def _render_cluster_info(self) -> None:
        info = self._cluster_info
        overview = self.overview_ui
        for card, grid in (
            (overview.clusterInfoCard, overview.clusterInfoGrid),
            (overview.networkingCard, overview.networkingGrid),
        ):
            card.setVisible(info is not None)
            while (item := grid.takeAt(0)) is not None:
                widget = item.widget()
                assert widget is not None
                widget.hide()  # gone from the screen now, deleted a moment later
                widget.deleteLater()
        if info is None:
            return
        short = (
            (self.tr("Status"), self._aws_value(info.status)),
            (self.tr("Kubernetes version"), info.version),
            (self.tr("Platform version"), info.platform_version),
            (self.tr("Created"), info.created),
            (self.tr("Provider"), info.provider),
        )
        long = (
            (self.tr("API server endpoint"), info.endpoint),
            (self.tr("Cluster ARN"), info.arn),
            (self.tr("Cluster IAM role ARN"), info.role_arn),
            (self.tr("OpenID Connect provider URL"), info.oidc_issuer),
        )
        grid = overview.clusterInfoGrid
        for index, (title, value) in enumerate(short):
            grid.addWidget(self._info_cell(title, value), index // 4, index % 4)
        for index, (title, value) in enumerate(long):
            grid.addWidget(self._info_cell(title, value), 2 + index, 0, 1, 4)
        networking = (
            (self.tr("VPC"), info.vpc_id),
            (self.tr("Cluster security group"), info.security_group),
            (
                self.tr("Additional security groups"),
                ", ".join(info.additional_security_groups) or self.tr("None"),
            ),
            (
                self.tr("API server endpoint access"),
                self._aws_value(info.endpoint_access),
            ),
            (self.tr("Cluster IP address family"), info.ip_family),
            (self.tr("Service IPv4 range"), info.service_cidr),
            (
                self.tr("Public access source allowlist"),
                ", ".join(info.public_access_cidrs) or "—",
            ),
            (self.tr("Subnets"), "\n".join(info.subnets) or "—"),
        )
        grid = overview.networkingGrid
        for index, (title, value) in enumerate(networking):
            grid.addWidget(self._info_cell(title, value), index // 4, index % 4)

    def _aws_value(self, value: str) -> str:
        """A status or access mode as AWS words it, in the interface language;
        a word it does not know stays as it came."""
        known = {
            "ACTIVE": self.tr("Active"),
            "CREATING": self.tr("Creating"),
            "UPDATING": self.tr("Updating"),
            "DELETING": self.tr("Deleting"),
            "DEGRADED": self.tr("Degraded"),
            "FAILED": self.tr("Failed"),
            "CREATE_FAILED": self.tr("Creation failed"),
            "UPDATE_FAILED": self.tr("Update failed"),
            "DELETE_FAILED": self.tr("Deletion failed"),
            "PENDING": self.tr("Pending"),
            "DEPLOYED": self.tr("Deployed"),
            "SUPERSEDED": self.tr("Superseded"),
            "UNINSTALLED": self.tr("Uninstalled"),
            "UNINSTALLING": self.tr("Uninstalling"),
            "PENDING_INSTALL": self.tr("Pending install"),
            "PENDING_UPGRADE": self.tr("Pending upgrade"),
            "PENDING_ROLLBACK": self.tr("Pending rollback"),
            "PUBLIC": self.tr("Public"),
            "PRIVATE": self.tr("Private"),
            "PUBLIC_AND_PRIVATE": self.tr("Public and private"),
        }
        key = value.strip().upper().replace(" ", "_").replace("-", "_")
        return known.get(key, value)

    @staticmethod
    def _info_cell(title: str, value: str) -> QLabel:
        body = html.escape(value).replace("\n", "<br>")
        cell = QLabel(f"<b>{html.escape(title)}</b><br>{body}")
        cell.setTextFormat(Qt.TextFormat.RichText)
        cell.setTextInteractionFlags(Qt.TextInteractionFlag.TextSelectableByMouse)
        cell.setMinimumHeight(cell.sizeHint().height())  # never squeezed by the page
        return cell

    def _show_eks_entries(self, context: str, available: bool) -> None:
        if context != self._context():
            return  # the answer of a context that is no longer open
        self.ui.navNodeGroups.setVisible(available)
        self._eks_context = context if available else None
        self._render_pinned()
        if available:
            self._load_cluster_info(context)
        else:
            self._show_cluster_info(context, None)
        if not available and self._view in EKS_VIEWS:
            self._open_list_view("deployments")

    def _fill_contexts(self, selected: str | None) -> None:
        """Show contexts under their custom names while keeping the real
        name."""
        self.context_combo.blockSignals(True)
        self.context_combo.clear()
        off = self.settings.disabled_contexts
        for context in sorted(
            (name for name in self._contexts if name not in off),
            key=lambda name: (self.settings.display_name(name).casefold(), name),
        ):
            self.context_combo.addItem(self.settings.display_name(context), context)
            if self.settings.display_name(context) != context:
                self.context_combo.setItemData(
                    self.context_combo.count() - 1,
                    context,
                    Qt.ItemDataRole.ToolTipRole,
                )
        index = self.context_combo.findData(selected)
        self.context_combo.setCurrentIndex(max(index, 0))
        self.context_combo.blockSignals(False)
        # the closed box is narrow, but the list must show whole names
        metrics = self.context_combo.fontMetrics()
        widest = (
            max(
                (metrics.horizontalAdvance(self.context_combo.itemText(i)) + 48)
                for i in range(self.context_combo.count())
            )
            if self.context_combo.count()
            else 0
        )
        self.context_combo.view().setMinimumWidth(widest)

    def _context(self) -> str:
        """Real kubeconfig context name, whatever the combo displays."""
        return self.context_combo.currentData() or self.context_combo.currentText()

    @staticmethod
    def _error_line(message: str) -> str:
        info = describe_error(message)
        return f"{info.title}. {info.hint}" if info.hint else info.title

    def _set_status(self, message: Callable[[], str]) -> None:
        self.status_label.setToolTip("")
        self._status_message = message
        self.status_label.setText(message())

    def _toggle_settings(self) -> None:
        """The gear opens the Settings, and on the Settings it takes the person
        back to the page they came from, as the bell does with its panel."""
        if self.pages.currentIndex() != 2:
            self._show_page(2)
            return
        if not self.context_combo.count():  # nowhere else to go
            return
        back = self._page_before_settings
        self._show_page(back if 0 <= back < self.pages.count() and back != 2 else 0)

    def _tell_settings_shown(self, shown: bool) -> None:
        """Tell the extensions when the Settings are opened or left."""
        host = getattr(self, "extension_host", None)
        if shown == self._settings_shown or host is None:
            return
        self._settings_shown = shown
        host.events.emit(SETTINGS_SHOWN, shown=shown)

    def _show_page(self, index: int) -> None:
        if index == 2 and self.pages.currentIndex() != 2:
            self._page_before_settings = self.pages.currentIndex()
        self.pages.setCurrentIndex(index)
        self._tell_settings_shown(index == 2)
        self.nav_overview.setChecked(index == 0)
        for view, button in self._nav_views.items():
            active = index == 1 and self._view == view
            button.setChecked(active)
            if active:
                self._reveal_in_menu(button)
        self.ui.settingsButton.setChecked(index == 2)
        self.nav_workloads_overview.setChecked(index == 4)
        self.nav_forwards.setChecked(index == 5)
        if index == 4:
            self._reveal_in_menu(self.nav_workloads_overview)
        self._apply_page_titles()
        from_extension = self.extension_pages.shown(index)
        if from_extension is not None:
            self._hide_permission_banner()  # the error of the list that was open
            self.ui.pageTitle.setText(from_extension[0])
            self.ui.pageSubtitle.setText(from_extension[1])
        self._extension_refresh = from_extension[2] if from_extension else None
        self.extension_refresh_button.setVisible(self._extension_refresh is not None)
        self._render_pinned()
        self._remember_screen()
        for page, button in (
            (0, self.overview_refresh_button),
            (1, self.refresh_button),
            (4, self.workloads_refresh_button),
        ):
            button.setVisible(index == page)  # the page's own, next to its title
        if index == 0:
            self._ensure_overview()
        elif index == 4:
            self._ensure_workloads_overview()
        elif index == 2:
            self._load_settings_form()

    def _viewer_title(self) -> str:
        """`Details: object` or `Logs: object` for the tab open; the pair when
        none is."""
        index = self.viewer_tabs.currentIndex()
        if index < 0:
            return self.tr("Details & Logs")
        title = self.viewer_tabs.tabText(index)
        if isinstance(self.viewer_tabs.widget(index), LogTab):
            return title  # already `Logs: pod / container`
        details = self.tr("Details")
        return f"{details}: {title.replace(': ', ' / ', 1)}"

    def _monitoring_name(self) -> str:
        """The Monitoring section, as the side menu names it."""
        return self.ui.navSection.text().capitalize()

    def _menu_group(self, view: str) -> str:
        """The menu group a list is in (Workloads, Network, Config), or nothing
        for the lists that stand alone."""
        button = self._nav_views.get(view)
        headers = {
            self.submenu: self.nav_workloads,
            self.network_submenu: self.nav_network,
            self.config_submenu: self.nav_config,
        }
        parent = button.parentWidget() if button is not None else None
        while parent is not None:
            if isinstance(parent, QFrame) and parent in headers:
                return headers[parent].text().strip()
            parent = parent.parentWidget()
        return ""

    def _apply_page_titles(self) -> None:
        if self.pages.currentIndex() == 0:
            overview = self.tr("Overview")
            self.ui.pageTitle.setText(f"{self._monitoring_name()}: {overview}")
            self.ui.pageSubtitle.setText(self.tr("Cluster resources and capacity"))
        elif self.pages.currentIndex() == 3:
            self.ui.pageTitle.setText(self._viewer_title())
            self.ui.pageSubtitle.setText(
                self.tr("Resource details and Pod logs, one tab each")
            )
        elif self.pages.currentIndex() == 2:
            self.ui.pageTitle.setText(self.tr("Settings"))
            self.ui.pageSubtitle.setText(self.tr("Preferences and context names"))
        elif self.pages.currentIndex() == 6:
            self.ui.pageTitle.setText(self.tr("Catalog"))
            self.ui.pageSubtitle.setText(
                self.tr("Helm charts of Artifact Hub to install in a cluster")
            )
        elif self.pages.currentIndex() == 5:
            forwards = self.tr("Port forwards")
            self.ui.pageTitle.setText(f"{self._monitoring_name()}: {forwards}")
            self.ui.pageSubtitle.setText(self.tr("The forwards started from KubeScope"))
        elif self.pages.currentIndex() == 4:
            overview = self.tr("Overview")
            self.ui.pageTitle.setText(
                f"{self.nav_workloads.text().strip()}: {overview}"
            )
            self.ui.pageSubtitle.setText(
                self.tr("Health of every workload kind and the latest events")
            )
        else:
            title, subtitle = {
                "pods": (self.tr("Pods"), self.tr("Pods of the cluster")),
                "deployments": (
                    self.tr("Deployments"),
                    self.tr("Deployments of the cluster"),
                ),
                "statefulsets": (
                    self.tr("StatefulSets"),
                    self.tr("StatefulSets of the cluster"),
                ),
                "daemonsets": (
                    self.tr("DaemonSets"),
                    self.tr("DaemonSets of the cluster"),
                ),
                "replicasets": (
                    self.tr("ReplicaSets"),
                    self.tr("ReplicaSets of the cluster"),
                ),
                "replicationcontrollers": (
                    self.tr("ReplicationControllers"),
                    self.tr("ReplicationControllers of the cluster"),
                ),
                "jobs": (self.tr("Jobs"), self.tr("Jobs of the cluster")),
                "cronjobs": (self.tr("CronJobs"), self.tr("CronJobs of the cluster")),
                "services": (self.tr("Services"), self.tr("Services of the cluster")),
                "endpointslices": (
                    self.tr("Endpoint Slices"),
                    self.tr("Endpoint Slices of the cluster"),
                ),
                "endpoints": (
                    self.tr("Endpoints"),
                    self.tr("Endpoints of the cluster"),
                ),
                "ingresses": (
                    self.tr("Ingresses"),
                    self.tr("Ingresses of the cluster"),
                ),
                "ingressclasses": (
                    self.tr("Ingress Classes"),
                    self.tr("Ingress Classes of the cluster"),
                ),
                "networkpolicies": (
                    self.tr("Network Policies"),
                    self.tr("Network Policies of the cluster"),
                ),
                "configmaps": (
                    self.tr("Config Maps"),
                    self.tr("Config Maps of the cluster"),
                ),
                "secrets": (
                    self.tr("Secrets"),
                    self.tr("Secrets of the cluster"),
                ),
                "resourcequotas": (
                    self.tr("Resource Quotas"),
                    self.tr("Resource Quotas of the cluster"),
                ),
                "limitranges": (
                    self.tr("Limit Ranges"),
                    self.tr("Limit Ranges of the cluster"),
                ),
                "horizontalpodautoscalers": (
                    self.tr("Horizontal Pod Autoscalers"),
                    self.tr("Horizontal Pod Autoscalers of the cluster"),
                ),
                "poddisruptionbudgets": (
                    self.tr("Pod Disruption Budgets"),
                    self.tr("Pod Disruption Budgets of the cluster"),
                ),
                "priorityclasses": (
                    self.tr("Priority Classes"),
                    self.tr("Priority Classes of the cluster"),
                ),
                "runtimeclasses": (
                    self.tr("Runtime Classes"),
                    self.tr("Runtime Classes of the cluster"),
                ),
                "events": (
                    self.tr("Events"),
                    self.tr("Events of the cluster"),
                ),
                "leases": (
                    self.tr("Leases"),
                    self.tr("Leases of the cluster"),
                ),
                "mutatingwebhooks": (
                    self.tr("Mutating Webhook Configurations"),
                    self.tr("Mutating Webhook Configurations of the cluster"),
                ),
                "validatingwebhooks": (
                    self.tr("Validating Webhook Configurations"),
                    self.tr("Validating Webhook Configurations of the cluster"),
                ),
                "nodegroups": (
                    self.tr("Node Groups"),
                    self.tr("Node Groups of the cluster"),
                ),
            }[self._view]
            group = self._menu_group(self._view)
            if group:
                title = f"{group}: {title}"
            self.ui.pageTitle.setText(title)
            self.ui.pageSubtitle.setText(subtitle)

    def _show_version(self) -> None:
        """The version in the footer's corner; the link opens the project."""
        self.ui.footerVersion.setText(f"v{about.__version__}")
        self.ui.githubLink.setToolTip(
            self.tr("Open the project on GitHub") + f"\n{PROJECT_URL}"
        )

    def start_update_check(self) -> None:
        """Look for a new version when the app starts, if Settings allow it."""
        if not self.settings.check_updates:
            return
        if self.settings.update_check_is_fresh(
            __version__, time.time(), UPDATE_FRESH_SECONDS
        ):
            # GitHub limits what is asked without signing in: a start that follows
            # a recent "up to date" does not ask again
            self._set_update_state("current")
            return
        self.check_updates()

    def _recheck_updates(self) -> None:
        if self.settings.check_updates and self._update_state != "checking":
            self._rechecking = True
            self.check_updates()

    def check_updates(self) -> None:
        if self._update_state == "checking":
            return
        self._update_started = time.monotonic()
        self._set_update_state("checking")
        self._run_action(
            check_for_update,
            self._update_answered,
            quiet=True,
            on_error=lambda _message: self._update_answered(UpdateCheck("failed")),
        )

    def _update_answered(self, result: UpdateCheck) -> None:
        """Show the answer once the icon has searched for long enough."""
        self._update_result = result
        remaining = UPDATE_SEARCH_MS / 1000 - (time.monotonic() - self._update_started)
        if remaining > 0:
            self._update_delay.start(int(remaining * 1000))
        else:
            self._update_checked()

    def _update_checked(self) -> None:
        result = self._update_result
        self._update_release = result.release
        self._set_update_state(result.status)
        if result.status == "current":
            self.settings.record_update_check(__version__, time.time())
            self._save_settings()
        rechecking, self._rechecking = self._rechecking, False
        if result.release is not None:
            self._tell_extensions(
                "info",
                self.tr("KubeScope update available"),
                self.tr("Version {version} is available").format(
                    version=result.release.version
                ),
                f"update:{result.release.version}",
                False,
                about_context=False,
            )
            self._notify_update(result.release, daily=rechecking)
        notice = {
            "current": self.tr("Up to date"),
            "failed": self.tr("Could not check"),
        }.get(result.status)
        if result.limited_until is not None:
            when = to_zone(
                datetime.datetime.fromtimestamp(result.limited_until)
            ).strftime("%H:%M")
            notice = self.tr("GitHub limited the checks; try again at {time}").format(
                time=when
            )
            self.ui.updateButton.setToolTip(
                notice + ". " + self.tr("Click to try again.")
            )
        if notice is not None and not rechecking:
            self.ui.updateNotice.setText(notice)
            self.ui.updateNotice.show()
            self._update_notice_timer.start()

    def _notify_update(self, release: Release, daily: bool) -> None:
        """Tell the operating system about a new version through the tray icon:
        a check the person asked for always says so, the hourly one only once
        a day. Without a tray the icon in the footer is the notice."""
        if self._tray is None:
            return
        if daily:
            today = datetime.date.today().isoformat()
            if self.settings.last_update_notice == today:
                return
            self.settings.last_update_notice = today
            self._save_settings()
        self._notice_click = None
        self._tray.showMessage(
            self.tr("KubeScope update available"),
            self.tr("Version {version} is available").format(version=release.version),
            QSystemTrayIcon.MessageIcon.Information,
        )

    def _system_notification(
        self, title: str, message: str, on_click: Callable[[], None] | None
    ) -> bool:
        """Show a notification of the operating system through a tray icon, the
        one of the background mode or, without it, one made to carry the
        notice; clicking it brings the window forward and calls `on_click`.

        False when the desktop has no tray to show it with.
        """
        tray = self._tray
        if tray is None:
            if not QSystemTrayIcon.isSystemTrayAvailable():
                return False
            if self._notice_tray is None:
                self._notice_tray = QSystemTrayIcon(
                    _tray_icon(self.settings.tray_icon), self
                )
                self._notice_tray.setToolTip("KubeScope")
                self._notice_tray.messageClicked.connect(self._message_clicked)
                self._notice_tray.show()
            tray = self._notice_tray
        self._notice_click = on_click
        tray.showMessage(title, message, QSystemTrayIcon.MessageIcon.Warning, 10000)
        return True

    def _tell(
        self,
        title: str,
        message: str,
        on_click: Callable[[], None] | None,
        category: str = "",
    ) -> bool:
        """Tell the person something that happened, as one of the `category` of
        notice (an action done, a Pod replaced, a task finished).

        An extension that lists the notices (the notifications) takes
        it, keeps it and decides whether the system is told; without one
        it is a notice of the system at once. Without a category it is
        that notice too.
        """
        bus = self.extension_host.events
        if category and bus.listening(NOTIFICATION):
            self._notice_count += 1
            bus.emit(
                NOTIFICATION,
                level="info",
                title=title,
                message=message,
                key=f"{category}:{time.time():.3f}:{self._notice_count}",
                repeat=True,
                context=self._context(),
                category=category,
                click=on_click,
                system=True,
            )
            return True
        return self._system_notification(title, message, on_click)

    def _message_clicked(self) -> None:
        """The person clicked a notification of the system."""
        self.bring_to_front()
        click, self._notice_click = self._notice_click, None
        if click is not None:
            click()

    def _set_update_state(self, state: str) -> None:
        self._update_state = state
        self._update_phase = 0
        tips = {
            "idle": self.tr("Check for updates"),
            "checking": self.tr("Checking for updates..."),
            "current": self.tr("KubeScope is up to date. Click to check again."),
            "failed": self.tr("Could not check for updates. Click to try again."),
        }
        release = self._update_release
        available = state == "available" and release is not None
        if release is not None and available:
            tip = self.tr(
                "Update available: {version}. Click to update; "
                "right-click to check again."
            ).format(version=release.version)
        else:
            tip = tips.get(state, tips["idle"])
        self.ui.updateButton.setToolTip(tip)
        self.ui.updateLink.setVisible(available)
        if release is not None and available:
            self.ui.updateLink.setText(self.tr("Update available"))
            self.ui.updateLink.setToolTip(
                self.tr("Update KubeScope to {version}").format(version=release.version)
            )
        self.ui.updateNotice.hide()
        self._update_notice_timer.stop()
        if state in ("checking", "available"):
            self._update_timer.start()
        else:
            self._update_timer.stop()
        self._tick_update(advance=False)

    def _tick_update(self, advance: bool = True) -> None:
        """Draw the next frame of the footer icon: it spins while checking and
        pulses while an update waits."""
        self._update_phase += 1 if advance else 0
        state, phase = self._update_state, self._update_phase
        if state == "checking":
            icon = _spinner_icon(phase * 30 % 360, themed("#6b7380", text=True))
        elif state == "available":
            icon = _update_icon(state, 0.6 + 0.4 * math.sin(phase / 6) ** 2)
        else:
            icon = _update_icon(state)
        self.ui.updateButton.setIcon(icon)

    def _update_clicked(self) -> None:
        if self._update_state == "available":
            self._update_app()
        else:
            self.check_updates_by_hand()

    def check_updates_by_hand(self) -> None:
        """The person asked to look: for a new version of the app and for newer
        versions of the extensions, whatever was looked at today."""
        self.check_updates()
        self.extensions_panel.check_updates(self.settings, force=True)

    def _update_app(self) -> None:
        """Confirm the update, install it as this app was installed, and start
        the new version."""
        release = self._update_release
        if release is None:
            return
        dialog = UpdateDialog(self, __version__, release, detect_install())
        if dialog.exec() != QDialog.DialogCode.Accepted or not dialog.restart_command:
            return
        restart(dialog.restart_command)
        self.close()
        QApplication.quit()

    def _show_update_menu(self, position: QPoint) -> None:
        menu = QMenu(self)
        menu.addAction(self.tr("Check for updates again"), self.check_updates_by_hand)
        menu.exec(self.ui.updateButton.mapToGlobal(position))

    def _open_project(self) -> None:
        QDesktopServices.openUrl(QUrl(PROJECT_URL))

    def _open_company(self) -> None:
        QDesktopServices.openUrl(QUrl(COMPANY_URL))

    def _show_changelog(self) -> None:
        ChangelogDialog(self).exec()

    def _open_license(self) -> None:
        QDesktopServices.openUrl(QUrl(LICENSE_URL))

    def _show_notices(self) -> None:
        """The licenses of the software KubeScope uses, read in the app."""
        NoticesDialog(self).exec()

    def _apply_style(self) -> None:
        """Style the window for the active theme; the icons Qt style sheets
        cannot draw are rendered in the theme's colors."""
        glass = translucent() or self._frame.alpha  # smooth corners need it too
        if glass != self.testAttribute(Qt.WidgetAttribute.WA_TranslucentBackground):
            visible = self.isVisible()
            self.setAttribute(Qt.WidgetAttribute.WA_TranslucentBackground, glass)
            if visible:
                self.show()  # the attribute needs the window to be created again
        self.setStyleSheet(
            scale_stylesheet(
                themed_stylesheet(self._style_template), self.settings.text_size
            )
            .replace("SORT_UP", _sort_icon_path(up=True))
            .replace("SORT_DOWN", _sort_icon_path(up=False))
            .replace("CHEVRON_LIGHT", _chevron_icon_path("#b8c7dc", "chevron-light"))
            .replace("CHEVRON", _chevron_icon_path())
            .replace("CHECK_ICON", _check_icon_path())
            .replace("CLOSE_ICON_HOVER", _close_icon_path("#3220a0", "close-hover"))
            .replace("CLOSE_ICON", _close_icon_path("#6b7380", "close"))
            + HEADER_DIVIDER_STYLE.replace("DIVIDER_ICON", _divider_icon_path())
        )
        for chevron in self._chevrons.values():
            chevron.refresh()  # the colors of the theme
        self.nav_overview.setIcon(_nav_icon("overview"))
        self.nav_workloads.setIcon(_nav_icon("workloads"))
        self.ui.navEvents.setIcon(_nav_icon("events"))
        self.ui.navNodeGroups.setIcon(_nav_icon("nodegroups"))
        self.nav_network.setIcon(_nav_icon("network"))
        self.nav_config.setIcon(_nav_icon("config"))
        self.extension_pages.restyle()
        self.nav_forwards.setIcon(_nav_icon("forward"))
        self.save_button.setIcon(_nav_icon("save"))
        icon_only(
            self.settings_ui.saveButton,
            self.settings_ui.saveButton.toolTip(),
            save_icon(themed("#ffffff", text=True)),
        )
        self._set_update_state(self._update_state)  # redraw its icon in this theme
        light = _pair(themed("#ffffff", text=True))  # on the filled buttons
        for button in (
            self.workloads_refresh_button,
            self.overview_refresh_button,
            self.refresh_button,
            self.extension_refresh_button,
        ):
            button.setIcon(_nav_icon("reload", light))
        accent = _pair(themed("#3220a0"))
        self.pods_button.setIcon(_nav_icon("pods", accent))
        self.details_button.setIcon(_nav_icon("details", accent))
        self.logs_button.setIcon(_nav_icon("document", accent))
        for shape, button in self.write_buttons.items():
            button.setIcon(_nav_icon(shape, accent))

    def _apply_theme(self) -> None:
        """Switch to the theme in the settings and redraw what was drawn with
        the old colors."""
        apply_theme(cast(QApplication, QApplication.instance()), self.settings.theme)
        self._apply_style()
        open_below(self.context_combo, lambda color, text: themed(color, text=text))
        self._show_access_note()  # the badge in the footer takes the colors
        self._style_sidebar_toggle()
        accent = _pair(themed("#3220a0"))
        for index in range(self.viewer_tabs.count()):
            tab = self.viewer_tabs.widget(index)
            if isinstance(tab, LogTab):
                tab.ui.refreshButton.setIcon(_nav_icon("reload", accent))
                restyle(tab.ui.logText, tab.highlighter)
            else:
                assert isinstance(tab, DetailTab)
                restyle(tab.editor, tab.highlighter)
                tab.restyle()
        self.extension_host.events.emit(THEME_CHANGED)
        self._render_rows()
        if self._overview is not None:
            self._render_overview(self._overview)
        if self._workloads_overview is not None:
            self._render_workloads_overview(self._workloads_overview)

    def _reveal_in_menu(self, button: QWidget) -> None:
        """Open the section of the side menu that holds an entry and scroll to
        it, so a screen reached by a shortcut or by the search shows where it
        is.

        Unlike a click on the section, it is not kept for the next run.
        """
        self._unfold_around(button)
        parent = button.parentWidget()
        while parent is not None and parent not in self._submenus:
            parent = parent.parentWidget()
        if isinstance(parent, QFrame):
            self._toggle_submenu(parent, expand=True, remember=False)
        scroll = button.parentWidget()
        while scroll is not None and not isinstance(scroll, QScrollArea):
            scroll = scroll.parentWidget()
        if scroll is not None:
            # with the scroll area as receiver, the call is dropped with it
            QTimer.singleShot(0, scroll, partial(scroll.ensureWidgetVisible, button))

    def _fold_the_monitoring_block(self) -> SectionFold:
        """Put the entries under the title MONITORING in a block of their own,
        which the title folds."""
        layout = self.ui.sidebarNavLayout
        body = QFrame()
        inner = QVBoxLayout(body)
        inner.setContentsMargins(0, 0, 0, 0)
        inner.setSpacing(0)
        start = layout.indexOf(self.ui.navSection) + 1
        while (item := layout.itemAt(start)) is not None and not item.spacerItem():
            layout.takeAt(start)
            if (widget := item.widget()) is not None:
                inner.addWidget(widget)
        layout.insertWidget(start, body)
        self.monitoring_body = inner  # where the pages of an extension for it go
        fold = SectionFold(
            self.ui.navSection,
            body,
            MONITORING_FOLD in self.settings.folded_sections,
            lambda: motion.ENABLED,
        )
        fold.toggled.connect(
            lambda folded: self._keep_section_fold(MONITORING_FOLD, folded)
        )
        return fold

    def _section_blocks(self) -> dict[str, SectionBlock]:
        """The blocks of the side menu, the one of the app first, as they are
        without an order of the person."""
        return {MONITORING_FOLD: self.monitoring_block, **self.extension_pages.blocks}

    def _section_order(self, blocks: dict[str, SectionBlock]) -> list[str]:
        """The names of the blocks in the order the person gave them; the ones
        they did not place come after, in the usual order."""
        placed = [name for name in self.settings.section_order if name in blocks]
        return placed + [name for name in blocks if name not in placed]

    def _arrange_sections(self) -> None:
        """Put the blocks of the side menu in the order of the person."""
        blocks = self._section_blocks()
        layout = self.ui.sidebarNavLayout
        widgets = [widget for block in blocks.values() for widget in block.widgets]
        index = min(layout.indexOf(widget) for widget in widgets)
        for widget in widgets:
            layout.removeWidget(widget)
        for name in self._section_order(blocks):
            for widget in blocks[name].widgets:
                layout.insertWidget(index, widget)
                index += 1
        self._space_sections()

    def _sections_changed(self) -> None:
        """The blocks of the extensions were built again, or some show or hide:

        they go to their place, their titles get the menu and the air
        goes where it belongs.
        """
        for name, block in self.extension_pages.blocks.items():
            self._connect_section_menu(name, block.label)
        self._arrange_sections()
        self._render_pinned()  # the pages of an extension that came or went

    def _space_sections(self) -> None:
        """Air above every block that shows, except the first one."""
        blocks = self._section_blocks()
        first = True
        for name in self._section_order(blocks):
            block = blocks[name]
            gap = block.widgets[0]
            gap.setVisible(not first and not block.label.isHidden())
            first = first and block.label.isHidden()

    def _connect_section_menu(self, name: str, label: QLabel) -> None:
        label.setContextMenuPolicy(Qt.ContextMenuPolicy.CustomContextMenu)
        label.customContextMenuRequested.connect(
            lambda position: self._section_menu(name, label, position)
        )

    def _visible_sections(self) -> list[str]:
        blocks = self._section_blocks()
        return [
            name
            for name in self._section_order(blocks)
            if not blocks[name].label.isHidden()
        ]

    def _section_menu(self, name: str, label: QLabel, position: QPoint) -> None:
        """Right click on the title of a block of the side menu: move it."""
        visible = self._visible_sections()
        if name not in visible:
            return
        index = visible.index(name)
        menu = QMenu(self)
        submenu = menu.addMenu(self.tr("Reorganize"))
        up = submenu.addAction(self.tr("Move up"), lambda: self._move_section(name, -1))
        up.setEnabled(index > 0)
        down = submenu.addAction(
            self.tr("Move down"), lambda: self._move_section(name, 1)
        )
        down.setEnabled(index < len(visible) - 1)
        self._open_section_menu(menu, label.mapToGlobal(position))

    def _open_section_menu(self, menu: QMenu, position: QPoint) -> None:
        menu.exec(position)

    def _move_section(self, name: str, step: int) -> None:
        """Move a block of the side menu past the next one that shows, up or
        down, and keep the order."""
        visible = self._visible_sections()
        if name not in visible:
            return
        target = visible.index(name) + step
        if not 0 <= target < len(visible):
            return
        order = self._section_order(self._section_blocks())
        first, second = order.index(name), order.index(visible[target])
        order[first], order[second] = order[second], order[first]
        self.settings.section_order = order
        self._save_settings()
        self._arrange_sections()

    def _keep_section_fold(self, name: str, folded: bool) -> None:
        """Write down that a block of the side menu was folded or unfolded."""
        closed = set(self.settings.folded_sections)
        if folded:
            closed.add(name)
        else:
            closed.discard(name)
        self.settings.folded_sections = sorted(closed)
        self._save_settings()

    def _unfold_around(self, button: QWidget) -> None:
        """Bring back the folded block that an entry is in, for a screen
        reached by a shortcut; it is not kept for the next run."""
        folds = [self.monitoring_fold, *self.extension_pages.folds.values()]
        parent = button.parentWidget()
        while parent is not None:
            for fold in folds:
                if fold.body is parent:
                    fold.set_folded(False, remember=False)
            parent = parent.parentWidget()

    def _toggle_submenu(
        self,
        submenu: QFrame,
        expand: bool | None = None,
        remember: bool = True,
    ) -> None:
        """Slide a menu's entries open or closed, whatever the other one does.

        `expand` says which way instead of flipping it.
        """
        animation = self._submenus[submenu]
        opening = submenu.maximumHeight() == 0 or (
            animation.state() == QPropertyAnimation.State.Running
            and animation.endValue() == 0
        )
        if expand is not None and expand != opening:
            return  # already as asked
        expand = opening
        animation.stop()
        animation.setStartValue(
            min(submenu.maximumHeight(), submenu.sizeHint().height())
        )
        animation.setEndValue(submenu.sizeHint().height() if expand else 0)
        animation.start()
        self._chevrons[submenu].set_open(expand)
        if not remember:
            return
        closed = set(self.settings.menu_collapsed)
        if expand:
            closed.discard(self._menu_names[submenu])
        else:
            closed.add(self._menu_names[submenu])
        self.settings.menu_collapsed = sorted(closed)  # kept for the next run
        self._save_settings()

    def _open_list_view(self, view: str) -> None:
        """Show a Pods or workload list; they all share one table."""
        if view in self._nav_views:
            self.settings.add_recent_screen(view)
        changed = view != self._view
        if changed and view in WORKLOAD_VIEWS and self._view in WORKLOAD_VIEWS:
            self._workloads = []  # another kind: do not show these rows meanwhile
        if changed and view in RESOURCE_VIEWS and self._view in RESOURCE_VIEWS:
            self._resources = []  # other columns: do not show these rows meanwhile
        logger.debug("Opening the %s list", view)
        self._view = view
        if changed:
            self._checked.clear()  # the rows of another list are other rows
            self._sort = None
            header = self.table.horizontalHeader()
            header.setSortIndicatorShown(False)
            self._apply_view_columns()
            self._apply_saved_widths()
            self._restore_sort(view)
            self._render_rows()
            key = (self._context(), self._list_namespace(view), view)
            known = self._answers.get(key)
            self._shown_key = key if known else None
            if known:  # the last answer, until the fresh one arrives
                self._show_answer(view, *known)
        self._show_page(1)
        if changed:
            self._set_status(lambda: self.tr("Loading resources..."))
            self._sync_loading()
            self._list_timer.start()

    def _resource_headers(self) -> list[str]:
        """The columns a network kind shows between its name and its age."""
        translate = QCoreApplication.translate
        return {
            "services": [
                translate("MainWindow", "TYPE"),
                translate("MainWindow", "CLUSTER IP"),
                translate("MainWindow", "EXTERNAL IP"),
                translate("MainWindow", "PORTS"),
            ],
            "endpointslices": [
                translate("MainWindow", "ADDRESS TYPE"),
                translate("MainWindow", "PORTS"),
                translate("MainWindow", "ENDPOINTS"),
            ],
            "endpoints": [translate("MainWindow", "ENDPOINTS")],
            "ingresses": [
                translate("MainWindow", "CLASS"),
                translate("MainWindow", "HOSTS"),
                translate("MainWindow", "ADDRESS"),
                translate("MainWindow", "PORTS"),
            ],
            "ingressclasses": [
                translate("MainWindow", "CONTROLLER"),
                translate("MainWindow", "PARAMETERS"),
            ],
            "networkpolicies": [
                translate("MainWindow", "POD SELECTOR"),
                translate("MainWindow", "POLICY TYPES"),
            ],
            "configmaps": [
                translate("MainWindow", "DATA"),
            ],
            "secrets": [
                translate("MainWindow", "TYPE"),
                translate("MainWindow", "DATA"),
            ],
            "resourcequotas": [
                translate("MainWindow", "USAGE"),
            ],
            "limitranges": [
                translate("MainWindow", "TYPES"),
            ],
            "horizontalpodautoscalers": [
                translate("MainWindow", "REFERENCE"),
                translate("MainWindow", "MIN PODS"),
                translate("MainWindow", "MAX PODS"),
                translate("MainWindow", "REPLICAS"),
            ],
            "poddisruptionbudgets": [
                translate("MainWindow", "MIN AVAILABLE"),
                translate("MainWindow", "MAX UNAVAILABLE"),
                translate("MainWindow", "ALLOWED DISRUPTIONS"),
            ],
            "priorityclasses": [
                translate("MainWindow", "VALUE"),
                translate("MainWindow", "GLOBAL DEFAULT"),
            ],
            "runtimeclasses": [
                translate("MainWindow", "HANDLER"),
            ],
            "events": [
                translate("MainWindow", "TYPE"),
                translate("MainWindow", "REASON"),
                translate("MainWindow", "OBJECT"),
                translate("MainWindow", "MESSAGE"),
                translate("MainWindow", "COUNT"),
            ],
            "leases": [
                translate("MainWindow", "HOLDER"),
            ],
            "mutatingwebhooks": [
                translate("MainWindow", "WEBHOOKS"),
            ],
            "validatingwebhooks": [
                translate("MainWindow", "WEBHOOKS"),
            ],
            "nodegroups": [
                translate("MainWindow", "STATUS"),
                translate("MainWindow", "INSTANCE TYPES"),
                translate("MainWindow", "NODES"),
                translate("MainWindow", "AMI TYPE"),
                translate("MainWindow", "AMI VERSION"),
            ],
        }[self._view]

    def _apply_view_columns(self) -> None:
        if self._view in RESOURCE_VIEWS:
            self._apply_resource_columns()
            return
        second = "CONTAINERS" if self._view == "pods" else "KIND"
        ready_header = {
            "jobs": QCoreApplication.translate("MainWindow", "COMPLETIONS"),
            "cronjobs": QCoreApplication.translate("MainWindow", "SCHEDULE"),
        }.get(self._view) or QCoreApplication.translate("MainWindow", "READY")
        context = "PodsDialog" if self._view == "pods" else "MainWindow"
        extra_columns = (
            [
                QCoreApplication.translate("MainWindow", "CONTROLLED BY"),
                QCoreApplication.translate("MainWindow", "NODE"),
                QCoreApplication.translate("MainWindow", "QOS"),
            ]
            if self._view == "pods"
            else [QCoreApplication.translate("MainWindow", "NODE SELECTOR")]
        )
        headers = [
            QCoreApplication.translate("MainWindow", "NAMESPACE"),
            QCoreApplication.translate(context, second),
            QCoreApplication.translate("MainWindow", "NAME"),
            ready_header,
            QCoreApplication.translate("MainWindow", "STATUS"),
            QCoreApplication.translate("MainWindow", "CPU"),
            QCoreApplication.translate("MainWindow", "MEMORY"),
            QCoreApplication.translate("MainWindow", "RESTARTS"),
            *extra_columns,
            QCoreApplication.translate("MainWindow", "AGE"),
        ]
        self.table.setColumnCount(len(headers))
        self.table.setHorizontalHeaderLabels(headers)
        self._apply_view_buttons()

    def _apply_resource_columns(self) -> None:
        translate = QCoreApplication.translate
        headers = [
            translate("MainWindow", "NAMESPACE"),
            translate("MainWindow", "KIND"),
            translate("MainWindow", "NAME"),
            *self._resource_headers(),
            translate("MainWindow", "AGE"),
        ]
        self.table.setColumnCount(len(headers))
        self.table.setHorizontalHeaderLabels(headers)
        self._apply_view_buttons()

    def _always_hidden(self) -> set[int]:
        """The namespace column, and the kind column of every list that has one
        (the count of containers, for Pods, which READY shows as squares):

        the page and the filter already say what the rows are.
        """
        return {0, 1}

    def _apply_view_buttons(self) -> None:
        """Pods and logs belong to workloads; a network resource has details
        only."""
        self.ui.filtersBar.setVisible(self._view not in EKS_VIEWS)  # nothing to filter
        for widget in (self.nodes_heading, self.nodes_table):
            widget.setVisible(self._view == "nodegroups")
        self.event_type_combo.setVisible(self._view == "events")
        self.event_reason_combo.setVisible(self._view == "events")
        self._update_write_buttons()
        hidden = self.settings.hidden_columns(self._view) | self._always_hidden()
        for column in range(self.table.columnCount()):
            self.table.setColumnHidden(column, column in hidden)
        self._stamp_checks()  # the boxes are in the first column that shows

    def _update_write_buttons(self) -> None:
        """The buttons of the write mode: the ones of this view, only while the
        mode is on."""
        names = {
            "shell": self.tr("Shell command"),
            "evict": self.tr("Evict"),
            "delete": self.tr("Delete"),
            "edit": self.tr("Edit"),
            "scale": self.tr("Scale"),
            "reload": self.tr("Restart"),
            "forward": self.tr("Forward"),
        }
        shown = WRITE_VIEWS.get(self._view, ()) if self.settings.write_mode else ()
        self._shown_shapes = set(shown)
        for shape, button in self.write_buttons.items():
            button.setText(names[shape])
        self._update_workload_actions()

    def _write_button_clicked(self, shape: str) -> None:
        rows = self._checked_rows()
        if rows:  # rows with the box checked: only what works on all of them
            for entry_shape, _text, callback in self._bulk_entries(rows):
                if entry_shape == shape:
                    callback()
            return
        for entry_shape, _text, callback in self._write_entries():
            if entry_shape == shape:
                callback()

    def _show_bulk_menu(self, position: QPoint) -> None:
        """Right click on a row with the box checked: what works on all of
        them."""
        entries = (
            self._bulk_entries(self._checked_rows()) if self.settings.write_mode else []
        )
        if not entries:
            return
        menu = QMenu(self)
        self._add_entries(menu, entries)
        menu.exec(self.table.viewport().mapToGlobal(position))

    def _show_row_menu(self, position: QPoint) -> None:
        """Row right-click: select the row and offer what the buttons above the
        table do for it."""
        row = self.table.rowAt(position.y())
        if row < 0:
            return
        rows = self._current_rows()
        checked = self._checked_rows()
        if checked and 0 <= row < len(rows) and rows[row] in checked:
            self._show_bulk_menu(position)  # a row with the box checked: for all
            return
        self.table.selectRow(row)
        menu = QMenu(self)
        for button in (self.pods_button, self.details_button, self.logs_button):
            if button in self._offered:
                action = menu.addAction(button.icon(), button.text())
                action.setEnabled(button.isEnabled())
                action.triggered.connect(button.click)
        entries = self._write_entries() if self.settings.write_mode else []
        if entries:
            menu.addSeparator()
            self._add_entries(menu, entries)
        menu.exec(self.table.viewport().mapToGlobal(position))

    def _show_column_menu(self, position: QPoint) -> None:
        """Header right-click: tick the columns to show; the choice is
        saved."""
        menu = QMenu(self)
        hidden = self.settings.hidden_columns(self._view)
        for column in range(self.table.columnCount()):
            if column in self._always_hidden():
                continue
            label = self._cell_text(self.table.horizontalHeaderItem(column))
            action = QAction(label, menu, checkable=True)
            action.setChecked(column not in hidden)
            action.setEnabled(column != 2)  # the name stays, rows need an identity
            action.toggled.connect(
                lambda visible, column=column: self._set_column_visible(column, visible)
            )
            menu.addAction(action)
        menu.addSeparator()
        menu.addAction(self.tr("Reset the widths"), self._reset_column_widths)
        menu.exec(self.table.horizontalHeader().mapToGlobal(position))

    def _set_column_visible(self, column: int, visible: bool) -> None:
        hidden = self.settings.hidden_columns(self._view)
        hidden.discard(column) if visible else hidden.add(column)
        self.settings.set_hidden_columns(self._view, hidden)
        self._save_settings()
        self.table.setColumnHidden(column, not visible)
        self._stamp_checks()  # the first column that shows may be another

    def _context_changed(self, *_args: object) -> None:
        logger.info("Context changed to %s", self._context())
        pulse(self.context_combo, CONTEXT_PULSE)  # says that the context changed
        self._show_health("unknown")  # until the new cluster answers
        self.extension_host.events.emit(
            CONTEXT_CHANGED, context=self._context() or None
        )
        self._sync_aws_menu()  # an EKS context brings the AWS part of the menu
        self._select_default_namespace()
        self._hide_permission_banner()
        self._overview_context = None
        self._workloads_overview_context = None
        self._show_cached_overviews()
        self._hide_login()
        self._check_login()
        self._show_eks_entries(self._context(), False)  # AWS data of the last context
        self._update_eks_entries()
        if self.pages.currentIndex() == 4:
            self._ensure_workloads_overview()
        if self.settings.remember_last_context and self._contexts:
            self.settings.last_context = self._context()
            self._save_settings()
        if self.pages.currentIndex() == 0:
            self._ensure_overview()
        self._leave_other_context_tab()
        self._render_pinned()

    def _leave_other_context_tab(self) -> None:
        """Move off a Details or Logs tab that belongs to the context just
        left; the tab stays open for when that context comes back."""
        current = self.viewer_tabs.currentWidget()
        if (
            self.pages.currentIndex() == 3
            and self._viewer_contexts.get(current) != self._context()
        ):
            for index in range(self.viewer_tabs.count()):
                if (
                    self._viewer_contexts.get(self.viewer_tabs.widget(index))
                    == self._context()
                ):
                    self.viewer_tabs.setCurrentIndex(index)
                    return
            self._show_page(1)

    def _hide_login(self) -> None:
        self._login_action = None
        self.login_button.setVisible(False)

    def _check_login(self) -> None:
        """Ask the cluster whether this context still needs a sign-in; the
        button appears only when it does and the kubeconfig names an AWS,
        Google Cloud or Azure sign-in."""
        context = self._context()
        if not context or self._login_checking:
            return
        self._login_checking = True

        def finished(_result: object = None) -> None:
            self._login_checking = False

        def show(result: tuple[bool, LoginAction | None]) -> None:
            finished()
            self._show_login(context, result)

        self._run_action(check_login, show, context, on_error=finished, quiet=True)

    def _show_login(
        self, context: str, result: tuple[bool, LoginAction | None]
    ) -> None:
        needs_login, action = result
        if context != self._context():
            return  # the person switched contexts while this was running
        self._login_action = action if needs_login else None
        self.login_button.setVisible(self._login_action is not None)
        if self._login_action is None:
            return
        provider = self._login_action.provider
        profile = self._login_action.profile or (
            "default" if provider == "AWS" else None
        )
        if self._login_action.interactive:
            self.login_button.setText(
                self.tr("Configure AWS credentials ({profile})").format(profile=profile)
            )
            self._set_status(
                lambda: self.tr(
                    "AWS credentials for profile {profile} are missing or invalid"
                ).format(profile=profile)
            )
        elif profile is None:
            self.login_button.setText(self.tr("Sign in"))
            self._set_status(
                lambda: self.tr("Not signed in to {provider}").format(provider=provider)
            )
        else:
            # the status says which profile; the button only says what it does
            self.login_button.setText(self.tr("Sign in"))
            self._set_status(
                lambda: self.tr(
                    "Not signed in to {provider} (profile {profile})"
                ).format(provider=provider, profile=profile)
            )

    def _sign_in(self) -> None:
        action = self._login_action
        if action is None:
            return
        logger.info("Sign-in requested for profile %s", action.profile or "default")
        self._run_action(
            run_login,
            lambda _result: self._signed_in(action),
            action,
            on_error=self._show_action_error,
        )

    def _signed_in(self, action: LoginAction) -> None:
        if action.interactive:
            # the keys are typed in the terminal that opened; nothing to wait for
            self._set_status(
                lambda: self.tr(
                    "Finish in the terminal that opened, then press Refresh."
                )
            )
            return
        self._hide_login()
        self.refresh()
        self._overview_context = None
        self._ensure_overview()
        self._update_eks_entries()  # the AWS data could not be read before

    def _ensure_workloads_overview(self) -> None:
        context = self._context()
        if context and context != self._workloads_overview_context:
            self.refresh_workloads_overview()

    def refresh_workloads_overview(self, *_args: object) -> None:
        context = self._context()
        if not context or self._workloads_overview_busy:
            return
        self._workloads_overview_busy = True
        self._table_loading(self.workloads_table, True)
        self.workloads_ui.noticeLabel.setText(self.tr("Loading workloads..."))
        self._run_action(
            get_workloads_overview,
            lambda result: self._show_workloads_overview(context, result),
            context,
            on_error=self._show_workloads_overview_error,
        )

    def _show_workloads_overview_error(self, message: str) -> None:
        logger.info("Workloads overview failed: %s", first_line(message))
        self._workloads_overview_busy = False
        self._table_loading(self.workloads_table, False)
        if is_auth_error(message):
            self._check_login()
        self.workloads_ui.noticeLabel.setText("")
        self._show_error_banner(message)

    def _show_workloads_overview(
        self, context: str, overview: WorkloadsOverview
    ) -> None:
        self._workloads_overview_busy = False
        self._table_loading(self.workloads_table, False)
        self._workloads_overviews[context] = overview
        if context != self._context():
            self._workloads_overview_context = None
            self.refresh_workloads_overview()
            return
        self._workloads_overview_context = context
        self._workloads_overview = overview
        logger.info(
            "Workloads overview loaded: %d kind(s), %d event(s)",
            len(overview.kinds),
            len(overview.events),
        )
        self._render_workloads_overview(overview)

    def _render_workloads_overview(self, overview: WorkloadsOverview) -> None:
        page = self.workloads_ui
        labels = {
            "pods": ("Pod", self.tr("Pods")),
            "deployments": ("Deployment", self.tr("Deployments")),
            "daemonsets": ("DaemonSet", self.tr("DaemonSets")),
            "statefulsets": ("StatefulSet", self.tr("StatefulSets")),
            "replicasets": ("ReplicaSet", self.tr("ReplicaSets")),
            "jobs": ("Job", self.tr("Jobs")),
            "cronjobs": ("CronJob", self.tr("CronJobs")),
        }
        for key, (kind, label) in labels.items():
            summary = overview.kinds.get(kind)
            link, bar = getattr(page, f"{key}Link"), getattr(page, f"{key}Bar")
            if summary is None:  # this user cannot read it
                link.setText(f"{label} (—)")
                bar.set_summary(0, 0, 0, 0)
            else:
                link.setText(f"{label} ({summary.total})")
                bar.set_summary(summary.ok, summary.warning, summary.bad, summary.total)
        self._render_events(overview)
        page.noticeLabel.setTextFormat(Qt.TextFormat.PlainText)
        page.noticeLabel.setToolTip("")
        page.noticeLabel.setText(
            self.tr("Could not read: {names}").format(
                names=", ".join(overview.unreadable)
            )
            if overview.unreadable
            else ""
        )

    def _reveal(self, table: QTableWidget, arriving: bool) -> None:
        """Let a list that had no rows rise into place as they arrive."""
        if arriving and table.rowCount() > 0:
            motion.slide_up(table)

    def _render_events(self, overview: WorkloadsOverview) -> None:
        table = self.workloads_table
        arriving = table.rowCount() == 0
        table.setRowCount(len(overview.events))
        for row, event in enumerate(overview.events):
            values = (
                event.type,
                event.source,
                event.namespace,
                event.involved,
                event.message,
                str(event.count),
                event.age,
                event.last_seen,
            )
            for column, value in enumerate(values):
                item = QTableWidgetItem(value)
                item.setToolTip(event.message)
                if column == 3 and (link := event_link(event)):
                    self._link_item(item, link)
                if column in (6, 7):
                    stamp_age(item, value)
                item.setForeground(QColor(themed("#242a33")))
                if column == 0:
                    item.setData(BADGE_ROLE, _badge_colors(event.type))
                table.setItem(row, column, item)
        self.events_sorter.reapply()
        self._table_empty(table)
        self._reveal(table, arriving)

    def _show_cached_overviews(self) -> None:
        """Another context was chosen: show what was last read from it, or
        nothing, never the numbers of the context left behind.

        The pages still load fresh data.
        """
        context = self._context()
        self._overview = self._overviews.get(context)
        if self._overview is not None:
            self._render_overview(self._overview)
        else:
            self._reset_overview()
        self._workloads_overview = self._workloads_overviews.get(context)
        self._render_workloads_overview(
            self._workloads_overview or WorkloadsOverview({})
        )

    def _ensure_overview(self) -> None:
        context = self._context()
        if context and context != self._overview_context:
            self.refresh_overview()

    def refresh_overview(self, *_args: object) -> None:
        context = self._context()
        if not context or self._overview_busy:
            return
        self._overview_busy = True
        self.overview_ui.noticeLabel.setText(self.tr("Loading cluster data..."))
        self._run_action(
            get_cluster_overview,
            lambda result: self._show_overview(context, result),
            context,
            on_error=self._show_overview_error,
        )

    def _show_overview_error(self, message: str) -> None:
        logger.info("Overview failed: %s", first_line(message))
        self._overview_busy = False
        if is_auth_error(message):
            self._check_login()
        self.overview_ui.noticeLabel.setText("")
        self._show_health_error(message)
        self._show_error_banner(message)

    def _reset_overview(self) -> None:
        overview = self.overview_ui
        for name in ("nodes", "pods", "cpu", "mem"):
            getattr(overview, f"{name}Value").setText("—")
            getattr(overview, f"{name}Caption").setText("")
        for name in ("namespaces", "deployments", "statefulsets", "daemonsets"):
            getattr(overview, f"{name}Value").setText("—")
            getattr(overview, f"{name}Caption").setText("")
        for bar in (overview.podsBar, overview.cpuBar, overview.memBar):
            self._set_bar(bar, 0)
        overview.noticeLabel.setText("")

    @staticmethod
    def _set_bar(bar: QProgressBar, percent: float) -> None:
        percent = max(0, min(100, round(percent)))
        motion.fill_bar(bar, percent)
        level = "high" if percent >= 90 else "warn" if percent >= 75 else ""
        bar.setProperty("level", level)
        bar.style().unpolish(bar)
        bar.style().polish(bar)

    @staticmethod
    def _ratio(part: float, whole: float) -> float:
        return part / whole * 100 if whole else 0

    def _show_overview(self, context: str, overview: ClusterOverview) -> None:
        self._overview_busy = False
        self._overviews[context] = overview
        if context != self._context():
            self._overview_context = None
            self.refresh_overview()
            return
        self._overview_context = context
        self._overview = overview
        logger.info(
            "Overview loaded: %d node(s), %s Pod(s)",
            len(overview.nodes),
            overview.pods_total,
        )
        self._render_overview(overview)
        self._show_health("ok")
        self._rise_overview_cards(context)
        if self._eks_context == context and self._cluster_info is None:
            self._load_cluster_info(context)  # it failed before the sign-in

    def _show_health(self, state: str, detail: str = "") -> None:
        """Tell by the dot beside the selector whether the cluster answers; it
        rings when the state turns bad or comes back."""
        words = {
            "unknown": self.tr("Checking the cluster..."),
            "ok": self.tr("The cluster answers"),
            "error": self.tr("The cluster could not be reached"),
            "auth": self.tr("Sign in to reach the cluster"),
        }
        text = f"{words[state]}\n{detail}" if detail else words[state]
        changed = state != self._health
        self._health = state
        self.health_dot.set_state(state, text)
        if changed and state in ("error", "auth"):
            pulse(self.health_dot, COLORS[state], 4)

    def _show_health_error(self, message: str) -> None:
        """A list or the overview failed: the cluster does not answer, or it
        wants the person to sign in."""
        self._show_health(
            "auth" if is_auth_error(message) else "error", first_line(message)
        )

    def _rise_overview_cards(self, context: str) -> None:
        """The first time a cluster shows its numbers, the cards rise one after
        the other, left to right and top to bottom."""
        if self._cards_risen_for == context:
            return
        self._cards_risen_for = context
        page = self.overview_ui
        for index, name in enumerate(
            (
                "nodes",
                "pods",
                "cpu",
                "mem",
                "namespaces",
                "deployments",
                "statefulsets",
                "daemonsets",
            )
        ):
            motion.slide_up(getattr(page, f"{name}Card"), delay_ms=index * 50)

    def _render_overview(self, overview: ClusterOverview) -> None:
        translate = QCoreApplication.translate
        page = self.overview_ui
        motion.count_up(
            page.nodesValue, f"{overview.nodes_ready} / {len(overview.nodes)}"
        )
        page.nodesCaption.setText(translate("OverviewPage", "nodes ready"))
        if overview.pods_total is None:
            motion.count_up(page.podsValue, "—")
            page.podsCaption.setText("")
        else:
            motion.count_up(
                page.podsValue, f"{overview.pods_running} / {overview.pods_capacity}"
            )
            page.podsCaption.setText(
                self.tr("running · {pending} pending · {failed} failed").format(
                    pending=overview.pods_pending, failed=overview.pods_failed
                )
            )
        running = overview.pods_running or 0
        self._set_bar(page.podsBar, self._ratio(running, overview.pods_capacity))

        cpu_text = translate("OverviewPage", "cores requested / allocatable")
        if overview.cpu_usage is not None:
            cpu_text += self.tr(" · usage {value}").format(
                value=format_cores(overview.cpu_usage)
            )
        motion.count_up(
            page.cpuValue,
            f"{format_cores(overview.cpu_requests)} / "
            f"{format_cores(overview.cpu_allocatable)}",
        )
        page.cpuCaption.setText(cpu_text)
        self._set_bar(
            page.cpuBar, self._ratio(overview.cpu_requests, overview.cpu_allocatable)
        )

        memory_text = translate("OverviewPage", "requested / allocatable")
        if overview.memory_usage is not None:
            memory_text += self.tr(" · usage {value}").format(
                value=format_bytes(overview.memory_usage)
            )
        motion.count_up(
            page.memValue,
            f"{format_bytes(overview.memory_requests)} / "
            f"{format_bytes(overview.memory_allocatable)}",
        )
        page.memCaption.setText(memory_text)
        self._set_bar(
            page.memBar,
            self._ratio(overview.memory_requests, overview.memory_allocatable),
        )

        for name in ("namespaces", "deployments", "statefulsets", "daemonsets"):
            value = getattr(overview, name)
            motion.count_up(
                getattr(page, f"{name}Value"), "—" if value is None else str(value)
            )
            getattr(page, f"{name}Caption").setText(
                translate("OverviewPage", "in the cluster")
                if name == "namespaces"
                else translate("OverviewPage", "workloads")
            )

        notices = list(overview.warnings)
        if overview.nodes and not overview.metrics_available:
            notices.append(self.tr("Real usage unavailable: metrics-server not found."))
        page.noticeLabel.setTextFormat(Qt.TextFormat.PlainText)
        page.noticeLabel.setToolTip("")
        page.noticeLabel.setText("  ·  ".join(notices))

    def _load_nodes(self, context: str) -> None:
        """The Nodes shown under the Node Groups; when they cannot be read the
        table stays as it was."""
        self._run_action(
            get_cluster_overview,
            lambda overview: self._show_nodes(context, overview),
            context,
            on_error=lambda reason: logger.info(
                "Nodes unavailable: %s", first_line(reason)
            ),
            quiet=True,
        )

    def _show_nodes(self, context: str, overview: ClusterOverview) -> None:
        if context != self._context() or self._view != "nodegroups":
            return  # the answer of a list that is no longer open
        arriving = self.nodes_table.rowCount() == 0
        self.nodes_table.setRowCount(len(overview.nodes))
        for row, node in enumerate(overview.nodes):
            values = (
                node.name,
                self.tr("Ready") if node.ready else self.tr("Not ready"),
                node.roles,
                node.version,
                f"{format_cores(node.cpu_requests)} / "
                f"{format_cores(node.cpu_allocatable)}",
                f"{format_bytes(node.memory_requests)} / "
                f"{format_bytes(node.memory_allocatable)}",
                f"{node.pods_running} / {node.pods_allocatable}",
                node.age,
            )
            for column, value in enumerate(values):
                item = QTableWidgetItem(value)
                item.setForeground(QColor(themed("#242a33")))
                if column == len(values) - 1:
                    stamp_age(item, value)
                if column == 1:
                    text_color, background = (
                        (themed("#176b58"), themed("#e5f4eb"))
                        if node.ready
                        else (themed("#a33d45"), themed("#fce9ea"))
                    )
                    item.setData(BADGE_ROLE, (text_color, background))
                if column == 0:
                    self._link_item(item, ("Node", "", node.name))
                self.nodes_table.setItem(row, column, item)
        self.nodes_sorter.reapply()
        self._table_empty(self.nodes_table)
        self._reveal(self.nodes_table, arriving)

    def _begin_loading(self, button: QPushButton | None, label: str) -> Callable:
        """Spin the button while work runs in the background; return a one-shot
        finisher.

        The cursor is left alone so the window never looks frozen.
        """
        if button is not None and self._spinner_button is None:
            self._end_flash(button)  # it must not keep the tick as its own icon
            self._spinner_button = button
            self._load_ok = True
            self._spinner_saved = (button.icon(), button.text())
            if button.text():  # icon-only buttons just spin
                button.setText(label)
            self._spinner_timer.start()
            self._tick_spinner()
        finished = False

        def end(*_args: object) -> None:
            nonlocal finished
            if not finished:
                finished = True
                self._end_loading(button)

        return end

    def _end_loading(self, button: QPushButton | None) -> None:
        if button is not None and button is self._spinner_button:
            self._spinner_timer.stop()
            if self._spinner_saved is not None:
                button.setIcon(self._spinner_saved[0])
                button.setText(self._spinner_saved[1])
            self._spinner_button = None
            self._spinner_saved = None
            if self._load_ok and button in (
                self.refresh_button,
                self.overview_refresh_button,
                self.workloads_refresh_button,
                self.extension_refresh_button,  # of the page of an extension
            ):
                self._flash_done(button)

    def _flash_done(self, button: QPushButton) -> None:
        """Tell the reload ended well: the button is green, with a tick, for a
        moment."""
        self._done_buttons.setdefault(button, button.icon())
        button.setIcon(check_icon(themed("#ffffff", text=True)))
        button.setStyleSheet(DONE_STYLE)
        QTimer.singleShot(1200, lambda: self._end_flash(button))

    def _end_flash(self, button: QPushButton) -> None:
        """Put a button back as it was before the tick."""
        icon = self._done_buttons.pop(button, None)
        if icon is not None and button is not self._spinner_button:
            button.setStyleSheet("")
            button.setIcon(icon)

    def _tick_spinner(self) -> None:
        if self._spinner_button is None:
            return
        self._spinner_angle = (self._spinner_angle + 30) % 360
        primary = (
            self.refresh_button,
            self.overview_refresh_button,
            self.workloads_refresh_button,
        )
        color = "#ffffff" if self._spinner_button in primary else themed("#3220a0")
        self._spinner_button.setIcon(_spinner_icon(self._spinner_angle, color))

    def _refresh_or_cancel(self) -> None:
        """The refresh button stops the list that is loading, and refreshes
        otherwise."""
        if self._loading(self._view):
            self._cancel_refreshes()
            self._load_ok = False  # given up, not done
            self._set_status(lambda: self.tr("Loading cancelled"))
            self._sync_loading()
            return
        self.refresh()
        self._check_login()

    def _cancel_refreshes(self) -> None:
        """Give up on every list that is loading: the requests stop at once,
        and whatever they answer is ignored."""
        for view, worker in list(self._workers.items()):
            if worker.isRunning():
                self._retired.append(worker)
                del self._workers[view]
        cancel_running()

    def _refresh_running(self) -> bool:
        return any(worker.isRunning() for worker in self._retired) or any(
            self._loading(view) for view in self._workers
        )

    def _refresh_live(self) -> None:
        """Read the list on screen again, quietly, while the person is looking
        at it."""
        if (
            self.pages.currentIndex() == 1
            and self.isVisible()
            and not self.isMinimized()
            and not self._loading(self._view)
        ):
            self.refresh(quiet=True)

    def _sync_presence(self) -> None:
        """Stop the live reads while the window is hidden or minimized, and
        bring the data up to date the moment it is seen again."""
        away = not self.isVisible() or self.isMinimized()
        if away == self._away:
            return
        self._away = away
        if away:
            self._live_timer.stop()
            return
        self._live_timer.setInterval(LIST_REFRESH_MS)  # a fresh start, not a backoff
        self._live_timer.start()
        self._refresh_live()
        if self.pages.currentIndex() == 0:
            self.refresh_overview()

    def refresh(self, *_args: object, quiet: bool = False) -> None:
        context = self._context()
        if not context:
            return
        namespace = self._list_namespace(self._view)
        key = (context, namespace, self._view)
        if self._loading(self._view):
            if self._workers[self._view].key == key:
                return
            self._cancel_refreshes()  # the person moved on: do not wait
        if key != self._shown_key:  # another context or namespace than on screen
            self._show_cached(key)
        logger.info(
            "Refreshing %s in %s (namespace %s)",
            self._view,
            context,
            namespace or "all",
        )
        view = self._view
        worker = RefreshWorker(context, namespace, view)
        worker.key = key
        self._workers[view] = worker
        # An answer for a list the person has left is kept, not shown: it appears
        # at once when they come back.
        worker.completed.connect(
            lambda namespaces, items: (
                self._answered(context, namespace, view, namespaces, items, quiet)
                if self._workers.get(view) is worker
                else None
            )
        )
        worker.failed.connect(
            lambda message: (
                self._failed(message, quiet)
                if view == self._view and self._workers.get(view) is worker
                else None
            )
        )
        worker.finished.connect(lambda: self._refresh_finished(worker))
        if not quiet:  # a background read leaves the status and the spinner be
            retry_sign_in()  # the person asked: they may have signed in elsewhere
            self._set_status(lambda: self.tr("Loading resources..."))
        worker.start()
        if not quiet:
            self._sync_loading()

    def _list_namespace(self, view: str) -> str | None:
        """The namespace a list is asked for."""
        return self.namespace_combo.currentData() or None

    def _loading(self, view: str) -> bool:
        worker = self._workers.get(view)
        return worker is not None and worker.isRunning()

    def _shimmer_for(self, table: QTableWidget) -> LoadingShimmer:
        shimmer = self._shimmers.get(table)
        if shimmer is None:
            shimmer = LoadingShimmer(
                table,
                lambda: themed("#3220a0"),
                lambda: motion.ENABLED,
                lambda: themed("#8a919c"),
                lambda: themed("#7b8089"),
            )
            self._shimmers[table] = shimmer
        return shimmer

    def _table_loading(self, table: QTableWidget, loading: bool) -> None:
        """Grey bars with a band of light on them stand where the rows will be
        while the table has none and loads; when it is done and still has none,
        it says so."""
        if not isValid(table):  # a page built again while its read was running
            self._shimmers.pop(table, None)
            return
        if loading:
            self._attempted.add(table)
            self._shimmer_for(table).set_active(True)
            return
        shimmer = self._shimmers.get(table)
        if shimmer is not None and isValid(shimmer):
            shimmer.set_active(False)
        self._table_empty(table)

    def _table_empty(self, table: QTableWidget, message: str = "") -> None:
        """Say in the middle of a table that tried to load why it shows no row.

        The text stays with the table and is drawn only while no row
        shows, so a search that hides every row of a table of an
        extension says so too.
        """
        if table not in self._attempted:
            return  # it has not tried yet: it is not empty, it is waiting
        self._shimmer_for(table).set_message(message or self.tr("Nothing to show here"))

    def _empty_text(self, shown: int, total: int) -> str:
        """Why the list on screen shows no row, and what to do: it could not be
        read, it has none (in one namespace, another may have), or the search
        hides every one."""
        if shown:
            return ""
        if total:
            return self.tr(
                "No result matches the search. Clear it to see the {total} hidden."
            ).format(total=total)
        if not self._load_ok:
            return self.tr("Could not load this list. Use Try again or refresh.")
        namespace = self._list_namespace(self._view)
        if namespace:
            return self.tr(
                "Nothing here in the namespace {namespace}. "
                "Choose All namespaces to look in the others."
            ).format(namespace=namespace)
        return ""

    def _sync_loading(self) -> None:
        """Spin the refresh button while the list on screen loads; the context
        and namespace stay fixed while any list is loading."""
        loading = self._loading(self._view)
        self._table_loading(self.table, loading and self._view != "nodegroups")
        self._table_loading(self.nodes_table, loading and self._view == "nodegroups")
        self.refresh_button.setEnabled(True)
        if loading:  # the button stops the load
            self._begin_loading(self.refresh_button, self.tr("Cancel"))
        else:
            self._end_loading(self.refresh_button)

    def _show_cached(self, key: tuple[str, str | None, str]) -> None:
        """Put the last answer for this context, namespace and list on screen
        while the fresh one loads, or an empty table when there is none."""
        known = self._answers.get(key)
        if known:
            self._show_answer(key[2], *known)
        else:
            self._workloads, self._pods, self._resources = [], [], []
            self._render_rows()
        self._shown_key = key

    def _answered(
        self,
        context: str,
        namespace: str | None,
        view: str,
        namespaces: list,
        items: list,
        quiet: bool = False,
    ) -> None:
        key = (context, namespace, view)
        if context == self._context():
            self._show_health("ok")
        unchanged = self._answers.get(key) == (namespaces, items)
        self._answers[key] = (namespaces, items)
        if view == self._view:
            self._live_timer.setInterval(LIST_REFRESH_MS)  # the cluster answers
            self._hide_permission_banner()  # this list loaded: access is fine
            if quiet and unchanged and self._shown_key == key:
                return  # the table already shows exactly this: leave it be
            self._shown_key = key
            self._show_answer(view, namespaces, items)

    def _failed(self, message: str, quiet: bool) -> None:
        """A list could not be read; a background read that keeps failing is
        tried less and less often."""
        self._load_ok = False
        if quiet:
            self._live_timer.setInterval(
                min(self._live_timer.interval() * 2, LIST_REFRESH_MAX_MS)
            )
        self._show_error(message)

    def _show_answer(self, view: str, namespaces: list, items: list) -> None:
        selected = self._selected_identity()
        if view == "pods":
            self._show_pods(namespaces, items)
        elif view in RESOURCE_VIEWS:
            self._show_resources(namespaces, items)
        else:
            self._show_workloads(namespaces, items)
        self._reselect(selected)

    def _selected_identity(self) -> tuple[str, str, str] | None:
        """What the selected row is, to find it again when the rows change."""
        row = self._selected_row()
        if row is None:
            return None
        return (row.namespace, getattr(row, "kind", ""), row.name)

    def _reselect(self, identity: tuple[str, str, str] | None) -> None:
        """Select the row that was selected, wherever it is now; a Pod that is
        gone leaves nothing selected rather than its neighbour."""
        if identity is None:
            return
        rows = {"pods": self._pods}.get(
            self._view,
            self._resources if self._view in RESOURCE_VIEWS else self._workloads,
        )
        for index, row in enumerate(rows):
            if (row.namespace, getattr(row, "kind", ""), row.name) == identity:
                self.table.selectRow(index)
                return
        self.table.clearSelection()
        self.table.setCurrentCell(-1, -1)

    def _show_resources(self, namespaces: list, resources: list) -> None:
        logger.info(
            "Loaded %d network resource(s) in %d namespace(s)",
            len(resources),
            len(namespaces),
        )
        self._resources = resources
        self._apply_sort()
        if self._view == "events":
            self._fill_event_reasons(resources)
        if self._view not in EKS_VIEWS:  # not namespaced: keep the filter as it is
            self._fill_namespaces(namespaces)
        if self._view in RESOURCE_VIEWS:
            self._render_resources()
        if self._view == "nodegroups":
            self._load_nodes(self._context())

    def _fill_event_reasons(self, resources: list) -> None:
        """List the reasons of the events, keeping the chosen one while it is
        still there."""
        combo = self.event_reason_combo
        chosen = combo.currentData()
        reasons = sorted({row.values[1] for row in resources}, key=str.casefold)
        combo.blockSignals(True)
        combo.clear()
        combo.addItem(self.tr("All reasons"), "")
        for reason in reasons:
            combo.addItem(reason, reason)
        combo.setCurrentIndex(max(combo.findData(chosen), 0))
        combo.blockSignals(False)

    def _show_workloads(self, namespaces: list, workloads: list) -> None:
        logger.info(
            "Loaded %d workload(s) in %d namespace(s)", len(workloads), len(namespaces)
        )
        self._workloads = workloads
        self._apply_sort()
        self._fill_namespaces(namespaces)
        if self._view in WORKLOAD_VIEWS:
            self._render_workloads()

    def _show_pods(self, namespaces: list, pods: list) -> None:
        logger.info("Loaded %d Pod(s) in %d namespace(s)", len(pods), len(namespaces))
        self._pods = pods
        self._apply_sort()
        self._fill_namespaces(namespaces)
        if self._view == "pods":
            self._render_pods()

    def _select_default_namespace(self) -> None:
        """Start on the namespace chosen in Settings; the list is still to be
        loaded, so it is added until the cluster names its own."""
        default = self.settings.default_namespace(self._context())
        combo = self.namespace_combo
        combo.blockSignals(True)
        index = combo.findData(default) if default else 0
        if index < 0:
            combo.addItem(default, default)
            index = combo.count() - 1
        combo.setCurrentIndex(index)
        combo.blockSignals(False)

    def _fill_namespaces(self, namespaces: list) -> None:
        self._namespaces = namespaces
        selected_namespace = self.namespace_combo.currentData()
        self.namespace_combo.blockSignals(True)
        self.namespace_combo.clear()
        self.namespace_combo.addItem(self.tr("All namespaces"), "")
        for namespace in namespaces:
            self.namespace_combo.addItem(namespace, namespace)
        index = self.namespace_combo.findData(selected_namespace)
        self.namespace_combo.setCurrentIndex(max(index, 0))
        self.namespace_combo.blockSignals(False)
        if selected_namespace and index < 0:
            self._list_timer.start()  # this cluster has no such namespace: show all

    def _apply_sort(self) -> None:
        """Order self._workloads by the chosen header; no-op until one is
        clicked."""
        if self._sort is None:
            return
        column, order = self._sort
        descending = order == Qt.SortOrder.DescendingOrder
        if self._view == "pods":
            self._pods.sort(
                key=lambda pod: pod_sort_key(pod, column), reverse=descending
            )
        elif self._view in RESOURCE_VIEWS:
            self._resources.sort(
                key=lambda resource: resource_sort_key(resource, column),
                reverse=descending,
            )
        else:
            self._workloads.sort(
                key=lambda workload: workload_sort_key(workload, column),
                reverse=descending,
            )

    def _restore_sort(self, view: str) -> None:
        """Sort a list as the person left it, when the column is still
        there."""
        saved = self.settings.list_sort(view)
        if saved is None or saved[0] >= self.table.columnCount():
            return
        column, descending = saved
        order = (
            Qt.SortOrder.DescendingOrder if descending else Qt.SortOrder.AscendingOrder
        )
        self._sort = (column, order)
        header = self.table.horizontalHeader()
        header.setSortIndicatorShown(True)
        header.setSortIndicator(column, order)

    def _sort_rows(self, column: int) -> None:
        """Header click: sort ascending, click again to reverse."""
        if self._sort is not None and self._sort[0] == column:
            flipped = self._sort[1] == Qt.SortOrder.AscendingOrder
            order = (
                Qt.SortOrder.DescendingOrder if flipped else Qt.SortOrder.AscendingOrder
            )
        else:
            order = Qt.SortOrder.AscendingOrder
        self._sort = (column, order)
        self.settings.set_list_sort(
            self._view, column, order == Qt.SortOrder.DescendingOrder
        )
        self._save_settings()
        selected = self._selected_row()
        self._apply_sort()
        header = self.table.horizontalHeader()
        header.setSortIndicatorShown(True)
        header.setSortIndicator(column, order)
        self._render_rows()
        rows = self._current_rows()
        if selected in rows:
            self.table.selectRow(rows.index(selected))
        self._update_workload_actions()

    def _current_rows(self) -> list:
        if self._view == "pods":
            return self._pods
        return self._resources if self._view in RESOURCE_VIEWS else self._workloads

    @staticmethod
    def _cell_text(item: QTableWidgetItem | None) -> str:
        return item.text() if item is not None else ""

    def _selected_row(self) -> Workload | PodInfo | ClusterResource | None:
        if self._view == "pods":
            return self._selected_pod()
        if self._view in RESOURCE_VIEWS:
            return self._selected_resource()
        return self._selected_workload()

    def _tick_ages(self) -> None:
        for table in self.findChildren(QTableWidget):
            if table.isVisible():
                tick_ages(table)

    def _kept_rows(self, rows: list) -> list:
        """The rows the table already shows for this list, to leave as they
        are; nothing when it was cleared or draws another list."""
        if self._rendered is None or self._rendered[0] != self._view:
            return []
        shown = self._rendered[1]
        return shown if self.table.rowCount() == len(shown) else []

    def _render_rows(self) -> None:
        self._rendered = None  # a full redraw: the theme, language or order changed
        # one repaint for the whole batch instead of one per cell and row
        self.table.setUpdatesEnabled(False)
        try:
            if self._view == "pods":
                self._render_pods()
                self._fit_states_column()
            elif self._view in RESOURCE_VIEWS:
                self._render_resources()
            else:
                self._render_workloads()
                self._fit_states_column()
        finally:
            self.table.setUpdatesEnabled(True)
        self._fit_name_column()

    def _set_default_widths(self) -> None:
        self._widths_applying = True
        for column, width in LIST_COLUMN_WIDTHS:
            self.table.setColumnWidth(column, width)
        self._widths_applying = False

    def _apply_saved_widths(self) -> None:
        """Give the columns of the list the widths the person left them
        with."""
        saved = self.settings.column_widths(self._view)
        self._widths_applying = True
        for column, width in saved.items():
            if column < self.table.columnCount():
                self.table.setColumnWidth(column, width)
        self._widths_applying = False
        if 2 in saved:
            self._name_fitted.add(self._view)  # the name has the width it was given

    def _column_resized(self, column: int, _old: int, width: int) -> None:
        """The person dragged the edge of a column: keep its width for the
        list."""
        dragging = QApplication.mouseButtons() & Qt.MouseButton.LeftButton
        if self._widths_applying or not dragging or self.table.isColumnHidden(column):
            return
        self.settings.set_column_width(self._view, column, width)
        self._widths_timer.start()

    def _reset_column_widths(self) -> None:
        """Back to the usual widths of the list on screen."""
        self.settings.reset_column_widths(self._view)
        self._save_settings()
        self._name_fitted.discard(self._view)
        self._apply_view_columns()
        self._set_default_widths()
        self._fit_name_column()

    def _fit_states_column(self) -> None:
        """READY grows to hold the squares and the count of its widest row; a
        width the person made larger is kept."""
        needed = self.table.sizeHintForColumn(3) + 2 * 8
        if needed > self.table.columnWidth(3):
            self.table.setColumnWidth(3, needed)

    def _fit_name_column(self) -> None:
        """Start each list with the whole of its names showing; after that the
        width is the person's to drag."""
        if self._view in self._name_fitted or self.table.rowCount() == 0:
            return
        self._name_fitted.add(self._view)
        self.table.resizeColumnToContents(2)
        self.table.setColumnWidth(2, min(max(self.table.columnWidth(2), 260), 700))

    def _render_resources(self) -> None:
        resources = self._resources
        kept = self._kept_rows(resources)
        arriving = self.table.rowCount() == 0
        self.table.setRowCount(len(resources))
        for row_index, resource in enumerate(resources):
            if row_index < len(kept) and kept[row_index] == resource:
                continue
            shown = resource.values
            if self._view in EKS_VIEWS:  # the first value is a status
                shown = (self._aws_value(shown[0]), *shown[1:])
            values = (
                resource.namespace or "—",
                resource.kind,
                resource.name,
                *shown,
                resource.age,
            )
            for column, value in enumerate(values):
                item = QTableWidgetItem(value)
                item.setForeground(QColor(themed("#242a33")))
                if column == len(values) - 1:
                    stamp_age(item, value)
                # a badge: the type of an event, the status of an AWS or Helm one
                if (self._view == "events" or self._view in EKS_VIEWS) and column == 3:
                    item.setData(BADGE_ROLE, _badge_colors(resource.values[0]))
                self.table.setItem(row_index, column, item)
        self._rendered = (self._view, list(resources))
        self._reveal(self.table, arriving)
        self._filter_rows()
        summaries = {
            "services": lambda: self.tr("{count} Services in {namespaces} namespaces"),
            "endpointslices": lambda: self.tr(
                "{count} Endpoint Slices in {namespaces} namespaces"
            ),
            "endpoints": lambda: self.tr(
                "{count} Endpoints in {namespaces} namespaces"
            ),
            "ingresses": lambda: self.tr(
                "{count} Ingresses in {namespaces} namespaces"
            ),
            "ingressclasses": lambda: self.tr("{count} Ingress Classes in the cluster"),
            "networkpolicies": lambda: self.tr(
                "{count} Network Policies in {namespaces} namespaces"
            ),
            "configmaps": lambda: self.tr(
                "{count} Config Maps in {namespaces} namespaces"
            ),
            "secrets": lambda: self.tr("{count} Secrets in {namespaces} namespaces"),
            "resourcequotas": lambda: self.tr(
                "{count} Resource Quotas in {namespaces} namespaces"
            ),
            "limitranges": lambda: self.tr(
                "{count} Limit Ranges in {namespaces} namespaces"
            ),
            "horizontalpodautoscalers": lambda: self.tr(
                "{count} Horizontal Pod Autoscalers in {namespaces} namespaces"
            ),
            "poddisruptionbudgets": lambda: self.tr(
                "{count} Pod Disruption Budgets in {namespaces} namespaces"
            ),
            "events": lambda: self.tr("{count} Events in {namespaces} namespaces"),
            "leases": lambda: self.tr("{count} Leases in {namespaces} namespaces"),
            "priorityclasses": lambda: self.tr(
                "{count} Priority Classes in the cluster"
            ),
            "runtimeclasses": lambda: self.tr("{count} Runtime Classes in the cluster"),
            "mutatingwebhooks": lambda: self.tr(
                "{count} Mutating Webhook Configurations in the cluster"
            ),
            "validatingwebhooks": lambda: self.tr(
                "{count} Validating Webhook Configurations in the cluster"
            ),
            "nodegroups": lambda: self.tr("{count} Node Groups in the cluster"),
        }
        summary = summaries[self._view]
        self._set_status(
            lambda: summary().format(
                count=len(resources), namespaces=len(self._namespaces)
            )
        )

    def _phase_label(self, phase: str) -> str:
        labels = {
            "Running": self.tr("Running"),
            "Pending": self.tr("Pending"),
            "Succeeded": self.tr("Succeeded"),
            "Failed": self.tr("Failed"),
            "Unknown": self.tr("Unknown"),
        }
        return labels.get(phase, phase)

    def _container_state_label(self, state: str) -> str:
        labels = {
            "running": self.tr("Running"),
            "pending": self.tr("Pending"),
            "error": self.tr("Error"),
            "terminated": self.tr("Terminated"),
        }
        return labels.get(state, state)

    def _render_pods(self) -> None:
        pods = self._pods
        colors = {
            "Running": (themed("#176b58"), themed("#e5f4eb")),
            "Pending": (themed("#985415"), themed("#fff2de")),
            "Succeeded": (themed("#505963"), themed("#eff1f3")),
            "Failed": (themed("#a33d45"), themed("#fce9ea")),
        }
        # a Pod of a StatefulSet, when nothing else: the alternate surface, the
        # same tone as the background but a little different
        stateful = QColor(themed("#f3f4f7"))
        kept = self._kept_rows(pods)
        arriving = self.table.rowCount() == 0
        self.table.setRowCount(len(pods))
        for row_index, pod in enumerate(pods):
            if row_index < len(kept) and kept[row_index] == pod:
                continue
            tint = stateful if pod.owner and pod.owner[0] == "StatefulSet" else None
            values = (
                pod.namespace,
                str(len(pod.containers)),
                pod.name,
                f"{pod.ready}/{pod.total}",
                self._phase_label(pod.phase),
                format_cpu(pod.cpu),
                format_memory(pod.memory),
                str(pod.restarts),
                pod.owner[0] if pod.owner else "",
                pod.node,
                pod.qos,
                pod.age,
            )
            for column, value in enumerate(values):
                item = QTableWidgetItem(value)
                item.setForeground(QColor(themed("#242a33")))
                if tint is not None:
                    item.setData(TINT_ROLE, tint)
                if column == len(values) - 1:
                    stamp_age(item, value)
                if column == 8 and pod.owner:
                    self._link_item(item, (*pod.owner[:1], pod.namespace, pod.owner[1]))
                if column == 9 and pod.node:
                    self._link_item(item, ("Node", "", pod.node))
                if column == 3 and pod.container_states:
                    item.setData(STATES_ROLE, pod.container_states)
                    item.setTextAlignment(
                        Qt.AlignmentFlag.AlignRight | Qt.AlignmentFlag.AlignVCenter
                    )
                    item.setData(
                        TIPS_ROLE,
                        tuple(
                            f"{name}: {self._container_state_label(state)}"
                            for name, state in zip(
                                pod.containers, pod.container_states, strict=True
                            )
                        ),
                    )
                if column == 7 and (badge := _restart_colors(pod.restarts)):
                    item.setData(BADGE_ROLE, badge)
                if column == 4:
                    foreground, background = colors.get(
                        pod.phase, (themed("#a33d45"), themed("#fce9ea"))
                    )
                    item.setData(BADGE_ROLE, (foreground, background))
                self.table.setItem(row_index, column, item)
        self._rendered = (self._view, list(pods))
        self._reveal(self.table, arriving)
        self._filter_rows()
        self._set_status(
            lambda: self.tr("{count} Pods in {namespaces} namespaces").format(
                count=len(pods), namespaces=len(self._namespaces)
            )
        )

    def _render_workloads(self) -> None:
        workloads = self._workloads
        statuses = {
            "Healthy": self.tr("Healthy"),
            "Degraded": self.tr("Degraded"),
            "Unavailable": self.tr("Unavailable"),
            "Scaled to zero": self.tr("Scaled to zero"),
            "Complete": self.tr("Complete"),
            "Failed": self.tr("Failed"),
            "Pending": self.tr("Pending"),
            "Suspended": self.tr("Suspended"),
            "Active": self.tr("Active"),
            "Scheduled": self.tr("Scheduled"),
            "Running": self.tr("Running"),
        }
        good = (themed("#176b58"), themed("#e5f4eb"))
        warning = (themed("#985415"), themed("#fff2de"))
        bad = (themed("#a33d45"), themed("#fce9ea"))
        muted = (themed("#505963"), themed("#eff1f3"))
        colors = {
            "Healthy": good,
            "Complete": good,
            "Running": good,
            "Active": good,
            "Degraded": warning,
            "Pending": warning,
            "Unavailable": bad,
            "Failed": bad,
            "Scaled to zero": muted,
            "Suspended": muted,
            "Scheduled": muted,
        }
        kept = self._kept_rows(workloads)
        arriving = self.table.rowCount() == 0
        self.table.setRowCount(len(workloads))
        for row_index, workload in enumerate(workloads):
            if row_index < len(kept) and kept[row_index] == workload:
                continue
            values = (
                workload.namespace,
                workload.kind,
                workload.name,
                workload.schedule or ""
                if workload.kind == "CronJob"
                else f"{workload.ready}/{workload.desired}",
                statuses[workload.status],
                format_cpu(workload.cpu),
                format_memory(workload.memory),
                str(workload.restarts),
                workload.node_selector,
                workload.age,
            )
            for column, value in enumerate(values):
                item = QTableWidgetItem(value)
                item.setForeground(QColor(themed("#242a33")))
                if column == len(values) - 1:
                    stamp_age(item, value)
                if column == 3 and workload.kind != "CronJob":
                    item.setData(STATES_ROLE, workload.states)
                    item.setData(
                        TIPS_ROLE,
                        tuple(
                            self._container_state_label(state)
                            for state in workload.states
                        ),
                    )
                    item.setTextAlignment(
                        Qt.AlignmentFlag.AlignRight | Qt.AlignmentFlag.AlignVCenter
                    )
                if column == 4:
                    item.setData(BADGE_ROLE, colors[workload.status])
                if column == 7 and (badge := _restart_colors(workload.restarts)):
                    item.setData(BADGE_ROLE, badge)
                self.table.setItem(row_index, column, item)
        self._rendered = (self._view, list(workloads))
        self._reveal(self.table, arriving)
        self._filter_rows()
        summaries = {
            "deployments": lambda: self.tr(
                "{count} Deployments in {namespaces} namespaces"
            ),
            "statefulsets": lambda: self.tr(
                "{count} StatefulSets in {namespaces} namespaces"
            ),
            "daemonsets": lambda: self.tr(
                "{count} DaemonSets in {namespaces} namespaces"
            ),
            "replicasets": lambda: self.tr(
                "{count} ReplicaSets in {namespaces} namespaces"
            ),
            "replicationcontrollers": lambda: self.tr(
                "{count} ReplicationControllers in {namespaces} namespaces"
            ),
            "jobs": lambda: self.tr("{count} Jobs in {namespaces} namespaces"),
            "cronjobs": lambda: self.tr("{count} CronJobs in {namespaces} namespaces"),
        }
        summary = summaries[self._view]
        self._set_status(
            lambda: summary().format(
                count=len(workloads), namespaces=len(self._namespaces)
            )
        )

    def _row_matches(self, row: int, pattern: re.Pattern[str]) -> bool:
        """Whether any column of the row shows what the search looks for."""
        return any(
            pattern.search(self._cell_text(self.table.item(row, column)))
            for column in range(self.table.columnCount())
        )

    def _filter_rows(self, *_args: object) -> None:
        pattern = None
        self.search_input.setToolTip("")
        if self._view not in EKS_VIEWS:
            text = self.search_input.text()
            try:
                pattern = compile_query(
                    text if self.search_regex_button.isChecked() else text.strip(),
                    self.search_case_button.isChecked(),
                    self.search_regex_button.isChecked(),
                )
            except re.error as error:  # every row stays until it compiles
                self.search_input.setToolTip(str(error))
        visible_rows = 0
        rows = self._current_rows()
        self.table.setUpdatesEnabled(False)  # hiding rows one by one relays out
        for row_index, row in enumerate(rows):
            matches = pattern is None or self._row_matches(row_index, pattern)
            event_type = self.event_type_combo.currentData()
            if (
                matches
                and self._view == "events"
                and event_type
                and isinstance(row, ClusterResource)
            ):
                matches = row.values[0] == event_type
            reason = self.event_reason_combo.currentData()
            if (
                matches
                and self._view == "events"
                and reason
                and isinstance(row, ClusterResource)
            ):
                matches = row.values[1] == reason
            self.table.setRowHidden(row_index, not matches)
            visible_rows += matches
        self._stamp_checks()  # the boxes, in the rows that show
        if not self._loading(self._view):
            self._table_empty(self.table, self._empty_text(visible_rows, len(rows)))
        self.table.setUpdatesEnabled(True)
        self._sync_checks()  # the rows that show may not be the ones that did
        template = {
            "pods": self.tr("{visible} of {total} Pods"),
            "deployments": self.tr("{visible} of {total} Deployments"),
            "statefulsets": self.tr("{visible} of {total} StatefulSets"),
            "daemonsets": self.tr("{visible} of {total} DaemonSets"),
            "replicasets": self.tr("{visible} of {total} ReplicaSets"),
            "replicationcontrollers": self.tr(
                "{visible} of {total} ReplicationControllers"
            ),
            "jobs": self.tr("{visible} of {total} Jobs"),
            "cronjobs": self.tr("{visible} of {total} CronJobs"),
            "services": self.tr("{visible} of {total} Services"),
            "endpointslices": self.tr("{visible} of {total} Endpoint Slices"),
            "endpoints": self.tr("{visible} of {total} Endpoints"),
            "ingresses": self.tr("{visible} of {total} Ingresses"),
            "ingressclasses": self.tr("{visible} of {total} Ingress Classes"),
            "networkpolicies": self.tr("{visible} of {total} Network Policies"),
            "configmaps": self.tr("{visible} of {total} Config Maps"),
            "secrets": self.tr("{visible} of {total} Secrets"),
            "resourcequotas": self.tr("{visible} of {total} Resource Quotas"),
            "limitranges": self.tr("{visible} of {total} Limit Ranges"),
            "horizontalpodautoscalers": self.tr(
                "{visible} of {total} Horizontal Pod Autoscalers"
            ),
            "poddisruptionbudgets": self.tr(
                "{visible} of {total} Pod Disruption Budgets"
            ),
            "priorityclasses": self.tr("{visible} of {total} Priority Classes"),
            "runtimeclasses": self.tr("{visible} of {total} Runtime Classes"),
            "events": self.tr("{visible} of {total} Events"),
            "leases": self.tr("{visible} of {total} Leases"),
            "mutatingwebhooks": self.tr(
                "{visible} of {total} Mutating Webhook Configurations"
            ),
            "validatingwebhooks": self.tr(
                "{visible} of {total} Validating Webhook Configurations"
            ),
            "nodegroups": self.tr("{visible} of {total} Node Groups"),
        }[self._view]
        self.summary_label.setText(
            template.format(visible=visible_rows, total=len(rows))
        )

    def _selected_workload(self) -> Workload | None:
        row = self.table.currentRow()
        if 0 <= row < len(self._workloads) and not self.table.isRowHidden(row):
            return self._workloads[row]
        return None

    def _selected_resource(self) -> ClusterResource | None:
        row = self.table.currentRow()
        if 0 <= row < len(self._resources) and not self.table.isRowHidden(row):
            return self._resources[row]
        return None

    def _selected_pod(self) -> PodInfo | None:
        row = self.table.currentRow()
        if 0 <= row < len(self._pods) and not self.table.isRowHidden(row):
            return self._pods[row]
        return None

    @staticmethod
    def _row_key(row: Workload | PodInfo | ClusterResource) -> tuple[str, str, str]:
        """What tells a row from the others of its list, to keep it checked."""
        return (getattr(row, "kind", "Pod"), row.namespace, row.name)

    def _bulk_shapes(self) -> frozenset[str]:
        """What the person can do to many rows of this list at once: only in
        the write mode, and only what the list offers (Evict, Restart,
        Delete)."""
        return frozenset(self._shown_shapes) & BULK_SHAPES

    def _checks_available(self) -> bool:
        """The boxes are there to act on many rows at a time: a list that has
        such an action has them."""
        return bool(self._bulk_shapes())

    def _check_column(self) -> int:
        """The column of the boxes: the first one the list shows."""
        for column in range(self.table.columnCount()):
            if not self.table.isColumnHidden(column):
                return column
        return -1

    def _apply_checks(self) -> None:
        """The write mode went on or off: the boxes come or go."""
        self._update_write_buttons()  # what is for many depends on the mode
        if not self.settings.write_mode:
            self._checked.clear()
        self._render_rows()  # the list is drawn again, with or without them

    def _stamp_checks(self) -> None:
        """Put the boxes in the rows of the list, or take them away, and forget
        the rows that are gone.

        The header has the box of them all.
        """
        rows = self._current_rows()
        column = self._check_column() if self._checks_available() else -1
        self._checked &= {self._row_key(row) for row in rows}
        self._filling = True
        try:
            for old in {self._stamped_column} - {column, -1}:
                for index in range(self.table.rowCount()):
                    if (item := self.table.item(index, old)) is not None:
                        item.setData(Qt.ItemDataRole.CheckStateRole, None)
            if column >= 0:
                for index, row in enumerate(rows[: self.table.rowCount()]):
                    item = self.table.item(index, column)
                    if item is None:
                        continue
                    item.setFlags(item.flags() | Qt.ItemFlag.ItemIsUserCheckable)
                    item.setCheckState(
                        Qt.CheckState.Checked
                        if self._row_key(row) in self._checked
                        else Qt.CheckState.Unchecked
                    )
        finally:
            self._filling = False
        self._stamped_column = column
        self.check_header.set_column(column)

    def _checked_rows(self) -> list[Workload | PodInfo | ClusterResource]:
        """The rows with the box checked that the list shows, in the order they
        are shown."""
        if not self._checks_available():
            return []
        return [
            row
            for index, row in enumerate(self._current_rows())
            if self._row_key(row) in self._checked and not self.table.isRowHidden(index)
        ]

    def _item_changed(self, item: QTableWidgetItem) -> None:
        """The person checked or unchecked a box."""
        if (
            self._filling
            or item.column() != self._stamped_column
            or item.data(Qt.ItemDataRole.CheckStateRole) is None  # not a box
        ):
            return
        rows = self._current_rows()
        if not 0 <= item.row() < len(rows):
            return
        key = self._row_key(rows[item.row()])
        if item.checkState() == Qt.CheckState.Checked:
            self._checked.add(key)
        else:
            self._checked.discard(key)
        self._sync_checks()

    def _check_all_rows(self, checked: bool) -> None:
        """The box of the header: check or uncheck every row the list shows."""
        self._filling = True
        try:
            for index, row in enumerate(self._current_rows()):
                if self.table.isRowHidden(index):
                    continue
                key = self._row_key(row)
                (self._checked.add if checked else self._checked.discard)(key)
                item = self.table.item(index, self._stamped_column)
                if item is not None:
                    item.setCheckState(
                        Qt.CheckState.Checked if checked else Qt.CheckState.Unchecked
                    )
        finally:
            self._filling = False
        self._sync_checks()

    def _sync_checks(self) -> None:
        """The box of the header says whether none, some or all of the rows
        shown are checked, and the buttons follow."""
        shown = [
            row
            for index, row in enumerate(self._current_rows())
            if not self.table.isRowHidden(index)
        ]
        marked = sum(self._row_key(row) in self._checked for row in shown)
        if not self._checks_available() or not marked:
            state = Qt.CheckState.Unchecked
        elif marked == len(shown):
            state = Qt.CheckState.Checked
        else:
            state = Qt.CheckState.PartiallyChecked
        self.check_header.set_check_state(state)
        self._update_workload_actions()

    def _allowed_for(
        self, rows: Sequence[Workload | PodInfo | ClusterResource]
    ) -> frozenset[str] | None:
        """What the cluster lets the person do to all of these rows (the
        namespaces they are in), or None while it has not answered."""
        allowed: frozenset[str] | None = None
        for namespace in {row.namespace for row in rows}:
            one = self._allowed_shapes(namespace)
            if one is not None:
                allowed = one if allowed is None else allowed & one
        return allowed

    def _view_buttons(self) -> set[QPushButton]:
        """The buttons of a row that the list on screen has: the Pods only for
        the workloads, the logs for what is not a resource of the cluster."""
        buttons = {self.details_button}
        if self._view in WORKLOAD_VIEWS:
            buttons.add(self.pods_button)
        if self._view not in RESOURCE_VIEWS:
            buttons.add(self.logs_button)
        return buttons

    def _update_workload_actions(self) -> None:
        """Work out what can be done with the row picked (`_offered`, which the
        menus and the keys of the row use) and show the buttons only while rows
        are checked: for one row there are its menu, the right click and the
        keys, and the bar is there for what works on many."""
        checked = self._checked_rows()
        several = bool(checked)  # rows with the box checked: only what is for many
        bulk = self._bulk_shapes()
        enabled = self._selected_row() is not None or several
        offered: set[QPushButton] = set()
        for button in (self.pods_button, self.details_button, self.logs_button):
            button.setEnabled(enabled and not self._close_when_worker_stops)
            if button in self._view_buttons() and enabled and not several:
                offered.add(button)
        row = self._selected_row()
        allowed = (
            self._allowed_for(checked)
            if several
            else (self._allowed_shapes(row.namespace) if row is not None else None)
        )
        for shape, button in self.write_buttons.items():
            works_on_many = shape in bulk
            button.setEnabled(
                enabled
                and (works_on_many or not several)
                and not self._close_when_worker_stops
            )
            if (
                enabled
                and shape in self._shown_shapes
                and (works_on_many or not several)
                and (allowed is None or shape in allowed)
            ):
                offered.add(button)
        self._offered = offered
        for button in (
            self.pods_button,
            self.details_button,
            self.logs_button,
            *self.write_buttons.values(),
        ):
            button.setVisible(several and button in offered)

    def _allowed_shapes(self, namespace: str) -> frozenset[str] | None:
        """The write actions the cluster lets the person do in a namespace, or
        None while it has not answered (all of them are offered then).

        Asks in the background in the write mode, when it never did or
        the answer is old; the buttons and menus follow the answer when
        it comes.
        """
        if not self.settings.write_mode:
            return None
        key = (self._context(), namespace)
        cached = self._permissions.get(key)
        if (
            cached is None or time.monotonic() - cached[0] > PERMISSIONS_TTL_S
        ) and key not in self._permissions_loading:
            self._permissions_loading.add(key)
            self._run_action(
                allowed_actions,
                partial(self._permissions_read, key),
                *key,
                on_error=lambda _message: self._permissions_loading.discard(key),
                quiet=True,
            )
        return cached[1] if cached else None

    def _permissions_read(self, key: tuple[str, str], allowed: frozenset[str]) -> None:
        self._permissions_loading.discard(key)
        self._permissions[key] = (time.monotonic(), allowed)
        self._update_workload_actions()

    def _only_allowed(
        self,
        entries: list[tuple[str, str, Callable[[], None]]],
        namespace: str,
    ) -> list[tuple[str, str, Callable[[], None]]]:
        allowed = self._allowed_shapes(namespace)
        if allowed is None:
            return entries
        return [entry for entry in entries if entry[0] in allowed]

    def _start_action(
        self,
        operation: Callable[..., Any],
        on_success: Callable[[Any], None],
        *arguments: Any,
        on_error: Callable[[str], None] | None = None,
        quiet: bool = False,
    ) -> ActionWorker | None:
        if self._close_when_worker_stops:
            return None
        logger.debug("Action: %s", getattr(operation, "__name__", operation))
        worker = ActionWorker(operation, arguments)
        self._action_workers.append(worker)
        if not quiet:  # background refreshes must not flash a spinner
            sender = self.sender()
            end_loading = self._begin_loading(
                sender if isinstance(sender, QPushButton) else None,
                self.tr("Loading..."),
            )
            worker.completed.connect(end_loading)
            worker.failed.connect(end_loading)
            worker.finished.connect(end_loading)
        worker.completed.connect(on_success)
        worker.failed.connect(on_error or self._show_action_error)
        worker.finished.connect(lambda: self._action_worker_finished(worker))
        worker.start()
        return worker

    def _run_action(
        self,
        operation: Callable[..., Any],
        on_success: Callable[[Any], None],
        *arguments: Any,
        on_error: Callable[[str], None] | None = None,
        quiet: bool = False,
    ) -> None:
        self._start_action(
            operation, on_success, *arguments, on_error=on_error, quiet=quiet
        )

    def _run_extension_action(
        self,
        operation: Callable[..., Any],
        on_success: Callable[[Any], None],
        *arguments: Any,
        on_error: Callable[[str], None] | None = None,
        quiet: bool = False,
    ) -> None:
        """An action of an extension: the refresh button of its page spins for
        as long as any one of them runs, whether the person pressed it or the
        page looks again by itself (`quiet` only keeps the status line
        still)."""
        worker = self._start_action(
            operation, on_success, *arguments, on_error=on_error, quiet=True
        )
        if worker is None:
            return
        button = self.extension_refresh_button
        self._extension_busy += 1
        if self._extension_busy == 1:
            self._extension_spin_end = self._begin_loading(
                button, self.tr("Loading...")
            )
            page = self.pages.currentWidget()
            self._extension_tables = page.findChildren(QTableWidget) if page else []
            for table in self._extension_tables:
                self._table_loading(table, True)
        worker.finished.connect(self._extension_action_finished)

    def _extension_action_finished(self) -> None:
        self._extension_busy = max(self._extension_busy - 1, 0)
        if self._extension_busy == 0 and self._extension_spin_end is not None:
            end, self._extension_spin_end = self._extension_spin_end, None
            end()
            for table in self._extension_tables:
                self._table_loading(table, False)
            self._extension_tables = []

    def _action_worker_finished(self, worker: ActionWorker) -> None:
        if worker in self._action_workers:
            self._action_workers.remove(worker)
        self._finish_deferred_close()

    def _finish_deferred_close(self) -> None:
        refresh_running = self._refresh_running()
        actions_running = any(worker.isRunning() for worker in self._action_workers)
        if (
            self._close_when_worker_stops
            and not refresh_running
            and not actions_running
        ):
            self.close()
            QApplication.quit()

    def _view_workload_pods(self) -> None:
        workload = self._selected_workload()
        if workload is None:
            return
        context = self._context()
        self._run_action(
            get_workload_pods,
            lambda result: self._show_pods_dialog(workload, result),
            context,
            workload,
        )

    def _enable_links(self, table: QTableWidget) -> None:
        """Let the cells of a table that link to another resource be
        clicked."""
        table.setMouseTracking(True)
        table.cellEntered.connect(
            lambda row, column: self._hover_cell(table, row, column)
        )
        table.cellClicked.connect(
            lambda row, column: self._open_link(table, row, column)
        )

    @staticmethod
    def _hover_cell(table: QTableWidget, row: int, column: int) -> None:
        """A cell that links to another resource shows the hand."""
        item = table.item(row, column)
        linked = item is not None and item.data(LINK_ROLE) is not None
        table.viewport().setCursor(
            Qt.CursorShape.PointingHandCursor if linked else Qt.CursorShape.ArrowCursor
        )

    def _open_link(self, table: QTableWidget, row: int, column: int) -> None:
        """Open the details of the resource a cell points to."""
        item = table.item(row, column)
        link = item.data(LINK_ROLE) if item is not None else None
        if link is None:
            return
        self._open_resource(*link)

    def _open_resource(self, kind: str, namespace: str, name: str) -> None:
        self._run_action(
            get_resource_details,
            lambda result: self._show_json_dialog(f"{kind}: {name}", result),
            self._context(),
            kind,
            namespace,
            name,
        )

    def _link_item(self, item: QTableWidgetItem, link: tuple[str, str, str]) -> None:
        """Style a cell as a link to the resource `link` names."""
        font = item.font()
        font.setUnderline(True)
        item.setFont(font)
        item.setForeground(QColor(themed("#3220a0")))
        item.setData(LINK_ROLE, link)
        item.setToolTip(
            self.tr("Open {kind} {name}").format(kind=link[0], name=link[2])
        )

    def _press(self, button: QPushButton) -> None:
        """A key of the list does what the button does, only while the action
        is offered for the row picked (not in the write mode, not for the one
        the cluster does not allow)."""
        if button in self._offered and button.isEnabled():
            button.click()

    def _view_details(self) -> None:
        pod = self._selected_pod() if self._view == "pods" else None
        if pod is None:
            self._view_workload_details()
            return
        self._run_action(
            get_resource_details,
            lambda result: self._show_json_dialog(
                self.tr("Pod: {name}").format(name=pod.name), result, pod
            ),
            self._context(),
            "Pod",
            pod.namespace,
            pod.name,
        )

    def _view_logs(self) -> None:
        pod = self._selected_pod() if self._view == "pods" else None
        if pod is None:
            self._view_workload_logs()
        else:
            self._choose_container_for_logs(self._context(), pod)

    def _view_workload_details(self) -> None:
        workload = self._selected_row()
        if workload is None or isinstance(workload, PodInfo):
            return
        self._run_action(
            get_resource_details,
            lambda result: self._show_json_dialog(
                f"{workload.kind}: {workload.name}", result
            ),
            self._context(),
            workload.kind,
            workload.namespace,
            workload.name,
        )

    def _view_workload_logs(self) -> None:
        workload = self._selected_workload()
        if workload is None:
            return
        context = self._context()
        self._run_action(
            get_workload_pods,
            lambda result: self._choose_pod_for_logs(context, result),
            context,
            workload,
        )

    def _show_pods_dialog(self, workload: Workload, pods: list[PodInfo]) -> None:
        dialog = QDialog(self)
        form = Ui_PodsDialog()
        form.setupUi(dialog)
        dialog.setWindowTitle(self.tr("Pods of {name}").format(name=workload.name))
        form.summaryLabel.setText(
            self.tr("{count} Pods in {namespace} / {name}").format(
                count=len(pods), namespace=workload.namespace, name=workload.name
            )
        )
        table = form.podsTable
        details_button = form.detailsButton
        logs_button = form.logsButton
        table.horizontalHeader().setStretchLastSection(True)
        for column, width in ((0, 320), (1, 90), (2, 120), (3, 110)):
            table.setColumnWidth(column, width)

        def pod_values(pod: PodInfo) -> tuple[str, ...]:
            return (
                pod.name,
                f"{pod.ready}/{pod.total}",
                self._phase_label(pod.phase),
                str(len(pod.containers)),
                pod.age,
            )

        def fill_pods(
            column: int = -1, order: Qt.SortOrder = Qt.SortOrder.AscendingOrder
        ) -> None:
            if column >= 0:  # a header was clicked: the Pods in that order
                pods.sort(
                    key=lambda pod: natural_key(pod_values(pod)[column]),
                    reverse=order == Qt.SortOrder.DescendingOrder,
                )
            table.setRowCount(0)
            table.setRowCount(len(pods))
            for row, pod in enumerate(pods):
                values = pod_values(pod)
                for column_, value in enumerate(values):
                    item = QTableWidgetItem(value)
                    item.setForeground(QColor(themed("#242a33")))
                    if column_ == len(values) - 1:
                        stamp_age(item, value)
                    table.setItem(row, column_, item)

        fill_pods(0)  # the first column, as every table starts
        HeaderSorter(table, fill_pods)

        def selected_pod() -> PodInfo | None:
            row = table.currentRow()
            if 0 <= row < len(pods):
                return pods[row]
            return None

        def update_pod_actions() -> None:
            has_selection = selected_pod() is not None
            details_button.setEnabled(has_selection)
            logs_button.setEnabled(has_selection)

        def show_pod_details() -> None:
            pod = selected_pod()
            if pod is None:
                return
            dialog.accept()  # the result opens as a tab behind this dialog
            self._run_action(
                get_resource_details,
                lambda result: self._show_json_dialog(
                    self.tr("Pod: {name}").format(name=pod.name), result, pod
                ),
                self._context(),
                "Pod",
                pod.namespace,
                pod.name,
            )

        def show_pod_logs() -> None:
            pod = selected_pod()
            if pod is not None:
                dialog.accept()
                self._choose_container_for_logs(self._context(), pod)

        def show_pod_menu(position: QPoint) -> None:
            row = table.rowAt(position.y())
            if not self.settings.write_mode or row < 0:
                return
            table.selectRow(row)
            menu = QMenu(dialog)
            self._add_entries(
                menu,
                [
                    (shape, text, partial(self._after_closing, dialog, callback))
                    for shape, text, callback in self._only_allowed(
                        self._pod_entries(pods[row]), pods[row].namespace
                    )
                ],
            )
            menu.exec(table.viewport().mapToGlobal(position))

        table.setContextMenuPolicy(Qt.ContextMenuPolicy.CustomContextMenu)
        table.customContextMenuRequested.connect(show_pod_menu)
        table.itemSelectionChanged.connect(update_pod_actions)
        table.cellDoubleClicked.connect(lambda _row, _column: show_pod_details())
        details_button.clicked.connect(show_pod_details)
        logs_button.clicked.connect(show_pod_logs)
        form.closeButton.clicked.connect(dialog.accept)
        if not pods:
            form.summaryLabel.setText(
                self.tr("No Pods are associated with this workload")
            )
        dialog.exec()

    def _pick_item(self, title: str, label: str, items: list[str]) -> tuple[str, bool]:
        """Ask the person to pick one of `items` in a select styled like the
        window's own filters, which a plain input dialog would not be."""
        dialog = QDialog(self)
        dialog.setWindowTitle(title)
        dialog.setMinimumWidth(420)
        layout = QVBoxLayout(dialog)
        layout.setContentsMargins(16, 16, 16, 16)
        layout.setSpacing(10)
        layout.addWidget(QLabel(label))
        combo = QComboBox()
        combo.setProperty("variant", "filter")
        combo.addItems(items)
        if len(items) > PICK_SEARCH_FROM:
            # a long list is narrowed as the person types
            search = QLineEdit()
            search.setPlaceholderText(self.tr("Filter the list"))
            search.setClearButtonEnabled(True)

            def narrow(text: str) -> None:
                kept = [one for one in items if text.casefold() in one.casefold()]
                combo.clear()
                combo.addItems(kept)
                ok_button.setEnabled(bool(kept))  # nothing to pick, nothing to ask

            search.textChanged.connect(narrow)
            layout.addWidget(search)
            search.setFocus()
        layout.addWidget(combo)
        actions = QHBoxLayout()
        actions.addStretch()
        cancel_button = QPushButton(self.tr("Cancel"))
        cancel_button.setProperty("variant", "secondary")
        ok_button = QPushButton(self.tr("OK"))
        ok_button.setProperty("variant", "primary")
        ok_button.setDefault(True)
        cancel_button.clicked.connect(dialog.reject)
        ok_button.clicked.connect(dialog.accept)
        actions.addWidget(cancel_button)
        actions.addWidget(ok_button)
        layout.addLayout(actions)
        accepted = dialog.exec() == QDialog.DialogCode.Accepted
        return combo.currentText(), accepted

    def _pick_row(
        self,
        title: str,
        label: str,
        headers: list[str],
        rows: list[list[str]],
        moments: list[datetime.datetime] | None = None,
    ) -> tuple[int, bool]:
        """Ask the person to pick one row of a table that narrows as they type
        and by a range of dates; the index of the row and whether they
        accepted."""
        dialog = PickRowDialog(
            self,
            UiComponents(
                _badge_colors,
                lambda color: themed(color, text=False),
                self._style_box_buttons,
                lambda color, text: themed(color, text=text),
            ),
            title,
            label,
            headers,
            rows,
            moments,
            {
                "search": self.tr("Filter the list"),
                "from": self.tr("From"),
                "to": self.tr("To"),
                "cancel": self.tr("Cancel"),
                "ok": self.tr("OK"),
            },
        )
        accepted = dialog.exec() == QDialog.DialogCode.Accepted
        return dialog.picked, accepted

    def _choose_pod_for_logs(self, context: str, pods: list[PodInfo]) -> None:
        if not pods:
            self._show_message(
                QMessageBox.Icon.Information,
                self.tr("Logs"),
                self.tr("This workload has no Pods."),
            )
            return
        if len(pods) == 1:
            self._choose_container_for_logs(context, pods[0])
            return
        pod_names = [pod.name for pod in pods]
        pod_name, accepted = self._pick_item(
            self.tr("View logs"), self.tr("Select the Pod:"), pod_names
        )
        if accepted:
            pod = next(pod for pod in pods if pod.name == pod_name)
            self._choose_container_for_logs(context, pod)

    def _choose_container_for_logs(self, context: str, pod: PodInfo) -> None:
        # Init containers (migrations, setup) run and stop but keep their logs.
        choices = [*pod.init_containers, *pod.containers]
        if not choices:
            self._show_message(
                QMessageBox.Icon.Information,
                self.tr("Logs"),
                self.tr("Pod {name} has no containers.").format(name=pod.name),
            )
            return
        if len(choices) == 1:
            container, accepted = choices[0], True
        else:
            container, accepted = self._pick_item(
                self.tr("View logs"),
                self.tr("Select the container of {name}:").format(name=pod.name),
                choices,
            )
        if accepted:
            self._run_action(
                get_pod_logs_to_open,
                lambda result: self._show_logs_dialog(pod, container, *result),
                context,
                pod.namespace,
                pod.name,
                container,
            )

    def _write_entries(self) -> list[tuple[str, str, Callable[[], None]]]:
        """The actions that change the cluster for the selected row; only
        offered in the write mode."""
        row = self._selected_row()
        entries = self._row_entries(row)
        return self._only_allowed(entries, row.namespace) if row is not None else []

    def _row_entries(
        self, row: Workload | PodInfo | ClusterResource | None
    ) -> list[tuple[str, str, Callable[[], None]]]:
        if self._view == "pods" and isinstance(row, PodInfo):
            return self._pod_entries(row)
        entries: list[tuple[str, str, Callable[[], None]]] = []
        if self._view == "deployments" and isinstance(row, Workload):
            entries = [
                ("scale", self.tr("Scale"), partial(self._scale_deployment, row)),
                ("reload", self.tr("Restart"), partial(self._restart_deployment, row)),
            ]
        elif self._view == "services" and isinstance(row, ClusterResource):
            entries = [
                ("forward", self.tr("Forward"), partial(self._forward_service, row))
            ]
        elif self._view == "statefulsets" and isinstance(row, Workload):
            entries = [
                (
                    "forward",
                    self.tr("Forward"),
                    partial(self._forward, "StatefulSet", row),
                )
            ]
        if self._view == "events" and isinstance(row, ClusterResource):
            entries.append(("edit", self.tr("Edit"), partial(self._edit_resource, row)))
        if isinstance(row, Workload | ClusterResource):
            entries.append(
                ("delete", self.tr("Delete"), partial(self._delete_resource, row))
            )
        return entries

    def _pod_entries(self, pod: PodInfo) -> list[tuple[str, str, Callable[[], None]]]:
        return [
            ("shell", self.tr("Shell command"), partial(self._show_shell_command, pod)),
            ("evict", self.tr("Evict"), partial(self._evict_pod, pod)),
            ("delete", self.tr("Delete"), partial(self._delete_pod, pod)),
            ("forward", self.tr("Forward"), partial(self._forward, "Pod", pod)),
        ]

    def _bulk_entries(
        self, rows: Sequence[Workload | PodInfo | ClusterResource]
    ) -> list[tuple[str, str, Callable[[], None]]]:
        """What can be done to many rows at once in this list, as far as the
        cluster lets the person do it in every namespace they are in."""
        bulk = self._bulk_shapes()
        entries: list[tuple[str, str, Callable[[], None]]] = []
        if "evict" in bulk:
            entries.append(("evict", self.tr("Evict"), partial(self._evict_pods, rows)))
        if "reload" in bulk:
            entries.append(
                ("reload", self.tr("Restart"), partial(self._restart_deployments, rows))
            )
        if "delete" in bulk:
            entries.append(
                ("delete", self.tr("Delete"), partial(self._delete_many, rows))
            )
        allowed = self._allowed_for(rows)
        return [e for e in entries if allowed is None or e[0] in allowed]

    @staticmethod
    def _add_entries(
        menu: QMenu, entries: list[tuple[str, str, Callable[[], None]]]
    ) -> None:
        """Add the entries to a menu like the buttons above the table: an icon
        in the accent color and the plain name."""
        accent = _pair(themed("#3220a0"))
        for shape, text, callback in entries:
            menu.addAction(_nav_icon(shape, accent), text, callback)

    @staticmethod
    def _after_closing(dialog: QDialog, callback: Callable[[], None]) -> None:
        dialog.accept()
        callback()

    def _style_box_buttons(self, box: QMessageBox, outlined: bool = False) -> None:
        """Give a message box the window's own buttons: the accepting one
        filled, the others outlined (all outlined when `outlined`), and none of
        the style's stock icons."""
        accepting = (QMessageBox.ButtonRole.AcceptRole, QMessageBox.ButtonRole.YesRole)
        for button in box.buttons():
            button.setIcon(QIcon())
            filled = box.buttonRole(button) in accepting and not outlined
            button.setProperty("variant", "primary" if filled else "secondary")
            # the box polished its buttons already, before the variant
            style = button.style()
            style.unpolish(button)
            style.polish(button)

    def _show_message(
        self,
        icon: QMessageBox.Icon,
        title: str,
        text: str,
    ) -> None:
        """Tell the person something, in a box styled like the window."""
        level = {
            QMessageBox.Icon.Warning: "warning",
            QMessageBox.Icon.Critical: "error",
        }.get(icon)
        if level is not None and not is_auth_error(text):
            self._tell_extensions(
                level, title, text, f"message:{self._context()}:{title}:{text}", True
            )
        box = QMessageBox(self)
        box.setIcon(icon)
        box.setWindowTitle(title)
        headline, _, rest = text.strip().partition("\n")
        if rest.strip() or len(headline) > 160:
            # a short line says what went wrong; the whole text is one click
            # away (and can be selected and copied)
            box.setText(headline if rest.strip() else headline[:157] + "...")
            box.setDetailedText(text.strip())
        else:
            box.setText(text)
        ok = box.addButton(self.tr("OK"), QMessageBox.ButtonRole.AcceptRole)
        box.setDefaultButton(ok)
        self._style_box_buttons(box)
        box.exec()

    def _confirm(self, title: str, text: str, action: str) -> bool:
        """Ask before an action that changes the cluster; Cancel is the
        default."""
        box = QMessageBox(self)
        box.setIcon(QMessageBox.Icon.Warning)
        box.setWindowTitle(title)
        box.setText(text)
        confirm = box.addButton(action, QMessageBox.ButtonRole.AcceptRole)
        cancel = box.addButton(self.tr("Cancel"), QMessageBox.ButtonRole.RejectRole)
        box.setDefaultButton(cancel)
        self._style_box_buttons(box)
        box.exec()
        return box.clickedButton() is confirm

    def _run_write(
        self,
        operation: Callable[..., Any],
        done: str,
        *arguments: Any,
        after: Callable[[], None] | None = None,
    ) -> None:
        """Run an action that changes the cluster off the UI thread, then say
        so (in the status line and with a notice of the system), refresh the
        list and do what comes `after`."""
        self._run_action(
            operation,
            lambda _result: self._write_done(done, after),
            *arguments,
            on_error=self._show_write_error,
        )

    def _write_done(
        self, message: str, after: Callable[[], None] | None = None
    ) -> None:
        logger.info(message)
        self._set_status(lambda: message)
        self._notify(message)
        self.refresh()
        if after is not None:
            after()

    def _notify(self, message: str, category: str = "action") -> None:
        """Tell the person that what they asked was done, as a notice that the
        notifications keep and the system shows; a desktop that cannot show one
        has the status line."""
        self._tell("KubeScope", message, None, category)

    def _watch_replacement(self, pod: PodInfo) -> None:
        """After a Pod is deleted or evicted, look until another takes its
        place and is ready, and tell the person; or tell that it is not yet."""
        context, started = self._context(), time.monotonic()

        def poll() -> None:
            self._run_action(
                get_pods,
                arrived,
                context,
                pod.namespace,
                on_error=lambda _message: again(),
                quiet=True,
            )

        def arrived(answer: tuple[list[str], list[PodInfo]]) -> None:
            waited = time.monotonic() - started
            found = replacement_for(pod, answer[1], waited)
            if found is not None:
                self._notify(
                    self.tr("{name} was replaced by {new}, which is ready").format(
                        name=pod.name, new=found.name
                    ),
                    "pod",
                )
            elif waited < WATCH_SECONDS:
                again()
            else:
                self._notify(
                    self.tr("No new Pod for {name} is ready yet").format(name=pod.name),
                    "pod",
                )

        def again() -> None:
            if time.monotonic() - started < WATCH_SECONDS:
                QTimer.singleShot(round(POLL_SECONDS * 1000), poll)
            else:
                arrived(([], []))  # time is up: say that nothing came

        poll()

    def _show_write_error(self, message: str) -> None:
        if self._close_when_worker_stops:
            return
        self._show_error_banner(message)

    def _delete_pod(self, pod: PodInfo) -> None:
        question = self.tr("Delete the Pod {name} in {namespace}?").format(
            name=pod.name, namespace=pod.namespace
        )
        if self._confirm(self.tr("Delete Pod"), question, self.tr("Delete")):
            self._run_write(
                delete_pod,
                self.tr("Deleted the Pod {name}").format(name=pod.name),
                self._context(),
                pod.namespace,
                pod.name,
                after=lambda: self._watch_replacement(pod),
            )

    def _confirm_many(
        self,
        title: str,
        question: str,
        action: str,
        rows: Sequence[Workload | PodInfo | ClusterResource],
    ) -> bool:
        """Ask before an action on many rows, naming them (the first ones)."""
        shown = [
            f"{row.namespace}/{row.name}" if row.namespace else row.name
            for row in rows[:POD_NAMES_SHOWN]
        ]
        if len(rows) > POD_NAMES_SHOWN:
            shown.append("…")
        return self._confirm(title, question + "\n\n" + "\n".join(shown), action)

    def _delete_many(
        self, rows: Sequence[Workload | PodInfo | ClusterResource]
    ) -> None:
        if len(rows) == 1:
            row = rows[0]
            if isinstance(row, PodInfo):
                self._delete_pod(row)
            else:
                self._delete_resource(row)
            return
        if all(isinstance(row, PodInfo) for row in rows):
            question = self.tr("Delete the {count} selected Pods?").format(
                count=len(rows)
            )
            if self._confirm_many(
                self.tr("Delete Pods"), question, self.tr("Delete"), rows
            ):
                self._run_many(
                    delete_pod, [(row.namespace, row.name) for row in rows], "deleted"
                )
            return
        question = self.tr("Delete the {count} selected resources?").format(
            count=len(rows)
        )
        if self._confirm_many(
            self.tr("Delete resources"), question, self.tr("Delete"), rows
        ):
            self._run_many(
                delete_resource,
                [(getattr(row, "kind", ""), row.namespace, row.name) for row in rows],
                "removed",
            )

    def _evict_pods(self, pods: Sequence[Workload | PodInfo | ClusterResource]) -> None:
        if len(pods) == 1 and isinstance(pods[0], PodInfo):
            self._evict_pod(pods[0])
            return
        question = self.tr("Evict the {count} selected Pods?").format(count=len(pods))
        if self._confirm_many(self.tr("Evict Pods"), question, self.tr("Evict"), pods):
            self._run_many(
                evict_pod, [(pod.namespace, pod.name) for pod in pods], "evicted"
            )

    def _restart_deployments(
        self, rows: Sequence[Workload | PodInfo | ClusterResource]
    ) -> None:
        if len(rows) == 1 and isinstance(rows[0], Workload):
            self._restart_deployment(rows[0])
            return
        question = self.tr("Restart the {count} selected Deployments?").format(
            count=len(rows)
        )
        if self._confirm_many(
            self.tr("Restart Deployments"), question, self.tr("Restart"), rows
        ):
            self._run_many(
                restart_deployment,
                [(row.namespace, row.name) for row in rows],
                "restarted",
            )

    def _run_many(
        self,
        action: Callable[..., None],
        items: list[tuple[str, ...]],
        verb: str,
    ) -> None:
        """Do `action` to each item, off the UI thread, then say how many went
        and refresh the list."""
        self._run_action(
            for_each,
            lambda failed: self._many_done(verb, len(items), failed),
            action,
            self._context(),
            items,
            on_error=self._show_write_error,
        )

    def _many_done(
        self, verb: str, total: int, failed: list[tuple[tuple[str, ...], str]]
    ) -> None:
        done = total - len(failed)
        if verb == "evicted":
            message = self.tr("Evicted {done} of {total} Pods")
            error = self.tr("{count} Pods could not be evicted: {name}: {message}")
        elif verb == "deleted":
            message = self.tr("Deleted {done} of {total} Pods")
            error = self.tr("{count} Pods could not be deleted: {name}: {message}")
        elif verb == "restarted":
            message = self.tr("Restarted {done} of {total} Deployments")
            error = self.tr(
                "{count} Deployments could not be restarted: {name}: {message}"
            )
        else:
            message = self.tr("Deleted {done} of {total} resources")
            error = self.tr("{count} resources could not be deleted: {name}: {message}")
        if failed:
            item, reason = failed[0]
            self._show_write_error(
                error.format(
                    count=len(failed),
                    name="/".join(part for part in item[-2:] if part),
                    message=first_line(reason),
                )
            )
        self._write_done(message.format(done=done, total=total))

    def _delete_resource(self, row: Workload | ClusterResource) -> None:
        question = self.tr("Delete the {kind} {name}?").format(
            kind=row.kind, name=row.name
        )
        if row.namespace:
            question = self.tr("Delete the {kind} {name} in {namespace}?").format(
                kind=row.kind, name=row.name, namespace=row.namespace
            )
        if self._confirm(
            self.tr("Delete {kind}").format(kind=row.kind), question, self.tr("Delete")
        ):
            self._run_write(
                delete_resource,
                self.tr("Deleted the {kind} {name}").format(
                    kind=row.kind, name=row.name
                ),
                self._context(),
                row.kind,
                row.namespace,
                row.name,
            )

    def _edit_resource(self, row: ClusterResource) -> None:
        """Read the object, let the person change its JSON, and replace it."""
        self._run_action(
            get_resource_details,
            lambda document: self._edit_dialog(row, document),
            self._context(),
            row.kind,
            row.namespace,
            row.name,
        )

    def _edit_dialog(self, row: ClusterResource, document: dict[str, Any]) -> None:
        dialog = QDialog(self)
        dialog.setWindowTitle(self.tr("Edit {kind}").format(kind=row.kind))
        dialog.resize(720, 520)
        layout = QVBoxLayout(dialog)
        layout.setContentsMargins(16, 16, 16, 16)
        layout.setSpacing(10)
        layout.addWidget(
            QLabel(
                self.tr("{kind} {name} in {namespace}").format(
                    kind=row.kind, name=row.name, namespace=row.namespace
                )
            )
        )
        editor = QPlainTextEdit(json.dumps(document, indent=2))
        layout.addWidget(editor)
        buttons = QHBoxLayout()
        buttons.addStretch()
        cancel = QPushButton()
        icon_only(cancel, self.tr("Cancel"), close_icon(themed("#3220a0")))
        cancel.setProperty("variant", "secondary")
        save = QPushButton()
        icon_only(save, self.tr("Save"), save_icon(themed("#ffffff", text=True)))
        save.setProperty("variant", "primary")
        buttons.addWidget(cancel)
        buttons.addWidget(save)
        layout.addLayout(buttons)
        cancel.clicked.connect(dialog.reject)
        save.clicked.connect(dialog.accept)
        if dialog.exec() != QDialog.DialogCode.Accepted:
            return
        try:
            edited = json.loads(editor.toPlainText())
        except ValueError as error:
            self._show_message(
                QMessageBox.Icon.Warning, self.tr("Invalid JSON"), str(error)
            )
            return
        if not isinstance(edited, dict):
            self._show_message(
                QMessageBox.Icon.Warning,
                self.tr("Invalid JSON"),
                self.tr("The object must be a JSON object."),
            )
            return
        self._run_write(
            replace_resource,
            self.tr("Saved the {kind} {name}").format(kind=row.kind, name=row.name),
            self._context(),
            row.kind,
            row.namespace,
            row.name,
            edited,
        )

    def _evict_pod(self, pod: PodInfo) -> None:
        question = self.tr("Evict the Pod {name} in {namespace}?").format(
            name=pod.name, namespace=pod.namespace
        )
        if self._confirm(self.tr("Evict Pod"), question, self.tr("Evict")):
            self._run_write(
                evict_pod,
                self.tr("Evicted the Pod {name}").format(name=pod.name),
                self._context(),
                pod.namespace,
                pod.name,
                after=lambda: self._watch_replacement(pod),
            )

    def _show_shell_command(self, pod: PodInfo) -> None:
        """Show the kubectl command that opens a shell in the Pod, ready to
        paste in a terminal, for the container the person picks; the app runs
        nothing itself."""
        if not pod.containers:
            self._show_message(
                QMessageBox.Icon.Information,
                self.tr("Shell command"),
                self.tr("Pod {name} has no containers.").format(name=pod.name),
            )
            return
        context = self._context()
        dialog = QDialog(self)
        dialog.setWindowTitle(self.tr("Shell command"))
        dialog.setMinimumWidth(560)
        layout = QVBoxLayout(dialog)
        layout.setContentsMargins(16, 16, 16, 16)
        layout.setSpacing(10)
        layout.addWidget(QLabel(self.tr("Container of {name}:").format(name=pod.name)))
        combo = QComboBox()
        combo.setProperty("variant", "filter")
        combo.addItems(pod.containers)
        layout.addWidget(combo)
        text = QLabel(self.tr("Open a terminal with this shell, or run it in one:"))
        text.setWordWrap(True)
        layout.addWidget(text)

        def open_here() -> None:
            command, env = shell_run(
                context, pod.namespace, pod.name, combo.currentText()
            )
            self._open_terminal(dialog, command, env)

        refresh = self._add_command_views(
            dialog,
            layout,
            lambda: shell_commands(
                context, pod.namespace, pod.name, combo.currentText()
            ),
            open_here,
            self.tr("Open in terminal"),
        )
        combo.currentIndexChanged.connect(refresh)
        dialog.exec()

    def _open_terminal(
        self, dialog: QDialog, command: list[str], env: dict[str, str]
    ) -> None:
        """Open the terminal of the system with a command; the program is the
        person's and the app sees nothing of what is typed."""
        try:
            open_in_terminal(command, env)
        except ClusterError as error:
            self._show_error_banner(str(error))
            return
        dialog.accept()

    def _show_node_menu(self, position: QPoint) -> None:
        """Right-click on a node: with the write mode on, a shell on it through
        AWS Systems Manager."""
        table = self.nodes_table
        row = table.rowAt(position.y())
        item = table.item(row, 0) if row >= 0 else None
        if item is None or not self.settings.write_mode:
            return
        table.selectRow(row)
        menu = QMenu(self)
        self._add_entries(
            menu,
            [
                (
                    "shell",
                    self.tr("Shell (SSM)"),
                    partial(self._node_shell, item.text()),
                )
            ],
        )
        menu.exec(table.viewport().mapToGlobal(position))

    def _node_shell(self, name: str) -> None:
        """Find the EC2 instance of a node, then show the command that opens a
        shell on it."""
        self._run_action(
            get_node_instance,
            partial(self._show_node_shell, name),
            self._context(),
            name,
        )

    def _show_node_shell(self, name: str, found: tuple[str, str, str]) -> None:
        instance, region, profile = found
        context = self._context()
        dialog = QDialog(self)
        dialog.setWindowTitle(self.tr("Shell (SSM)"))
        dialog.setMinimumWidth(560)
        layout = QVBoxLayout(dialog)
        layout.setContentsMargins(16, 16, 16, 16)
        layout.setSpacing(10)
        intro = self.tr("Node {name} is the EC2 instance {instance}.")
        layout.addWidget(QLabel(intro.format(name=name, instance=instance)))
        text = QLabel(
            self.tr(
                "Open a terminal with this shell, or run it in one. It needs the "
                "Session Manager plugin of the AWS CLI, and the node has to be "
                "managed by Systems Manager."
            )
        )
        text.setWordWrap(True)
        layout.addWidget(text)

        def open_here() -> None:
            command = node_shell_arguments(instance, region, profile)
            self._open_terminal(dialog, command, context_environment(context))

        self._add_command_views(
            dialog,
            layout,
            lambda: node_shell_commands(instance, region, profile),
            open_here,
            self.tr("Open in terminal"),
        )
        dialog.exec()

    def _add_command_views(
        self,
        dialog: QDialog,
        layout: QVBoxLayout,
        build: Callable[[], list[tuple[str, str]]],
        run: Callable[[], None] | None = None,
        run_label: str | None = None,
    ) -> Callable[[], None]:
        """Show the commands that `build` returns as (shell, command) pairs: a
        box for each, named by its shell when there is more than one
        (PowerShell and cmd on Windows), with a Copy button, and at the foot
        the buttons of the dialog, all alike: Copy (when there is one command),
        Run in KubeScope (when `run` is given) and Close.

        Returns the function that shows them again after a choice
        changed.
        """
        boxes = []
        copies = []
        for shell, _command in build():
            if shell:
                layout.addWidget(QLabel(shell))
            box = QPlainTextEdit()
            box.setReadOnly(True)
            box.setFont(code_font())
            box.setFixedHeight(96 if not shell else 64)
            layout.addWidget(box)
            copy_button = self._dialog_button(self.tr("Copy"))
            copy_button.clicked.connect(
                lambda _checked=False, box=box: QApplication.clipboard().setText(
                    box.toPlainText()
                )
            )
            copies.append(copy_button)
            boxes.append(box)

        def refresh() -> None:
            for box, (_shell, command) in zip(boxes, build(), strict=True):
                box.setPlainText(command)

        footer = QHBoxLayout()
        footer.addStretch()
        if len(copies) == 1:  # one command: its Copy joins the other buttons
            footer.addWidget(copies[0])
        else:  # a box for each shell: each has its Copy under it
            for box, copy_button in zip(boxes, copies, strict=True):
                row = QHBoxLayout()
                row.addStretch()
                row.addWidget(copy_button)
                layout.insertLayout(layout.indexOf(box) + 1, row)
        if run is not None:
            run_button = self._dialog_button(run_label or self.tr("Run in KubeScope"))
            run_button.clicked.connect(run)
            footer.addWidget(run_button)
        close_button = self._dialog_button(self.tr("Close"))
        close_button.clicked.connect(dialog.accept)
        footer.addWidget(close_button)
        layout.addLayout(footer)
        refresh()
        return refresh

    def _dialog_button(self, text: str) -> QPushButton:
        """A button of a dialog: every one looks alike and is as wide as the
        others."""
        button = QPushButton(text)
        button.setProperty("variant", "secondary")
        button.setMinimumWidth(120)
        return button

    def _forward_service(self, service: ClusterResource) -> None:
        self._forward("Service", service)

    def _forward(
        self, kind: str, resource: ClusterResource | PodInfo | Workload
    ) -> None:
        """Read the ports of the Service, Pod or StatefulSet, then show the
        kubectl command that forwards one of them."""
        if kind == "Service":
            self._run_action(
                get_resource_details,
                lambda document: self._show_forward_command(resource, document),
                self._context(),
                kind,
                resource.namespace,
                resource.name,
            )
            return
        self._run_action(
            get_forward_sources,
            lambda sources: self._show_forward_command(
                resource, sources[0], kind, sources[1]
            ),
            self._context(),
            kind,
            resource.namespace,
            resource.name,
        )

    def _show_forward_command(
        self,
        service: ClusterResource | PodInfo | Workload,
        document: dict[str, Any],
        kind: str = "Service",
        services: list[dict[str, Any]] | None = None,
    ) -> None:
        """The kubectl port-forward command for a port of the Service, Pod or
        StatefulSet and a local port the person picks, ready to paste in a
        terminal; the app runs nothing itself."""
        ports = (
            service_ports(document)
            if kind == "Service"
            else container_ports(document, services or ())
        )
        if not ports and kind == "Service":
            self._show_message(
                QMessageBox.Icon.Information,
                self.tr("Forward"),
                self.tr("Service {name} has no TCP ports to forward.").format(
                    name=service.name
                ),
            )
            return
        context = self._context()
        dialog = QDialog(self)
        dialog.setWindowTitle(self.tr("Forward"))
        dialog.setMinimumWidth(560)
        layout = QVBoxLayout(dialog)
        layout.setContentsMargins(16, 16, 16, 16)
        layout.setSpacing(10)
        layout.addWidget(QLabel(self.tr("Port of {name}:").format(name=service.name)))
        remote: QComboBox | QSpinBox
        if ports:
            remote = QComboBox()
            for number, label in ports:
                remote.addItem(label, number)
            remote_changed = remote.currentIndexChanged
        else:  # nothing declares one: the person says which port the Pod listens on
            remote = QSpinBox()
            remote.setRange(1, 65535)
            remote.setValue(8080)
            remote_changed = remote.valueChanged
        remote.setProperty("variant", "filter")
        layout.addWidget(remote)

        def remote_port() -> int:
            return (
                remote.currentData()
                if isinstance(remote, QComboBox)
                else remote.value()
            )

        layout.addWidget(QLabel(self.tr("Local port:")))
        local = QSpinBox()
        local.setProperty("variant", "filter")
        local.setRange(1, 65535)
        layout.addWidget(local)
        text = QLabel(
            self.tr("Run this in a terminal and keep it open while you use the port:")
        )
        text.setWordWrap(True)
        layout.addWidget(text)

        def run_here() -> None:
            command, env = forward_run(
                context,
                service.namespace,
                service.name,
                remote_port(),
                local.value(),
                kind.lower(),
            )
            self._start_forward(
                dialog,
                f"{kind} {service.name}",
                "kubectl",
                command,
                env,
                local.value(),
                f"{service.name}:{remote_port()}",
            )

        refresh = self._add_command_views(
            dialog,
            layout,
            lambda: forward_commands(
                context,
                service.namespace,
                service.name,
                remote_port(),
                local.value(),
                kind.lower(),
            ),
            run_here,
        )

        def suggest_local_port() -> None:
            # a port below 1024 needs privileges: offer it shifted up instead
            port = remote_port()
            local.setValue(port if port >= 1024 else port + 8000)

        remote_changed.connect(suggest_local_port)
        remote_changed.connect(refresh)
        local.valueChanged.connect(refresh)
        suggest_local_port()
        dialog.exec()

    def _ask_replicas(self, title: str, label: str, current: int) -> tuple[int, bool]:
        dialog = QDialog(self)
        dialog.setWindowTitle(title)
        dialog.setMinimumWidth(360)
        layout = QVBoxLayout(dialog)
        layout.setContentsMargins(16, 16, 16, 16)
        layout.setSpacing(10)
        layout.addWidget(QLabel(label))
        spin = QSpinBox()
        spin.setRange(0, MAX_REPLICAS)
        spin.setValue(current)
        layout.addWidget(spin)
        actions = QHBoxLayout()
        actions.addStretch()
        cancel_button = QPushButton(self.tr("Cancel"))
        cancel_button.setProperty("variant", "secondary")
        ok_button = QPushButton(self.tr("Scale"))
        ok_button.setProperty("variant", "primary")
        ok_button.setDefault(True)
        cancel_button.clicked.connect(dialog.reject)
        ok_button.clicked.connect(dialog.accept)
        actions.addWidget(cancel_button)
        actions.addWidget(ok_button)
        layout.addLayout(actions)
        accepted = dialog.exec() == QDialog.DialogCode.Accepted
        return spin.value(), accepted

    def _scale_deployment(self, workload: Workload) -> None:
        replicas, accepted = self._ask_replicas(
            self.tr("Scale Deployment"),
            self.tr("Replicas of {name} in {namespace}:").format(
                name=workload.name, namespace=workload.namespace
            ),
            workload.desired,
        )
        if accepted and replicas != workload.desired:
            self._run_write(
                scale_deployment,
                self.tr("Scaled {name} to {count} replicas").format(
                    name=workload.name, count=replicas
                ),
                self._context(),
                workload.namespace,
                workload.name,
                replicas,
            )

    def _restart_deployment(self, workload: Workload) -> None:
        question = self.tr(
            "Restart the Deployment {name} in {namespace}? Its Pods are replaced "
            "one after the other."
        ).format(name=workload.name, namespace=workload.namespace)
        if self._confirm(self.tr("Restart Deployment"), question, self.tr("Restart")):
            self._run_write(
                restart_deployment,
                self.tr("Restarting {name}").format(name=workload.name),
                self._context(),
                workload.namespace,
                workload.name,
            )

    def _save_viewer_tab(self) -> None:
        """Write the shown details or logs to a file the person picks.

        Nothing is written until they choose where.
        """
        tab = self.viewer_tabs.currentWidget()
        if tab is None:
            return
        if isinstance(tab, LogTab):
            text = tab.ui.logText.toPlainText()
        else:
            assert isinstance(tab, DetailTab)
            text = tab.raw_text  # the editor is filled when a raw tab is shown
        path, _filter = QFileDialog.getSaveFileName(
            self,
            self.tr("Save to a file"),
            str(Path.home() / tab.save_name),
        )
        if not path:
            return
        try:
            Path(path).write_text(text, encoding="utf-8")
        except OSError as error:
            logger.warning("Could not save the tab to a file: %s", error.strerror)
            self._show_message(
                QMessageBox.Icon.Warning,
                self.tr("Could not save"),
                self.tr("The file could not be written: {reason}").format(
                    reason=error.strerror or str(error)
                ),
            )
            return
        logger.info("Saved a tab to a file")

    def _screen_snapshot(self) -> str:
        """What the window shows, in words, for the assistant."""
        page = self.pages.currentIndex()
        table = self.table
        headers: tuple[str, ...] = ()
        rows: tuple[tuple[str, ...], ...] = ()
        selected: tuple[str, ...] = ()
        title = text = ""
        if page == 1:
            columns = [
                column
                for column in range(table.columnCount())
                if not table.isColumnHidden(column)
            ]

            def cells(row: int) -> tuple[str, ...]:
                return tuple(self._cell_text(table.item(row, c)) for c in columns)

            headers = tuple(
                self._cell_text(table.horizontalHeaderItem(column))
                for column in columns
            )
            rows = tuple(
                cells(row)
                for row in range(table.rowCount())
                if not table.isRowHidden(row)
            )
            chosen = table.selectedItems()
            selected = cells(chosen[0].row()) if chosen else ()
        elif page == 3:
            tab = self.viewer_tabs.currentWidget()
            title = self.viewer_tabs.tabText(self.viewer_tabs.currentIndex())
            if isinstance(tab, LogTab):
                text = tab.ui.logText.toPlainText()
            elif isinstance(tab, DetailTab):
                text = tab.raw_text
        extra: tuple[str, ...] = ()
        open_tabs = self._open_tabs()
        if open_tabs:
            current = self.viewer_tabs.currentIndex() if page == 3 else -1
            names = [
                f"{text}{' (shown)' if index == current else ''}"
                for index, text in open_tabs
            ]
            extra = (f"Open tabs: {' | '.join(names)}",)
        if page == 0:
            extra += describe_cluster_overview(self._overview)
        elif page == 4:
            extra += describe_workloads_overview(self._workloads_overview)
        return describe_screen(
            Screen(
                context=self._context(),
                page=page,
                view=self._view,
                namespace=self.namespace_combo.currentData() or "",
                search=self.search_input.text(),
                regex=self.search_regex_button.isChecked(),
                case=self.search_case_button.isChecked(),
                headers=headers,
                rows=rows,
                selected=selected,
                viewer_title=title,
                viewer_text=text,
                extra=extra,
            )
        )

    @property
    def extension_loader(self) -> ExtensionLoader:
        """The loader of the extensions; it exists once the window is built."""
        assert self._extension_loader is not None
        return self._extension_loader

    def _add_top_bar_button(self, owner: str, button: QWidget) -> None:
        """Put a button of an extension in the top bar, before the Settings."""
        layout = self.ui.topLayout
        layout.insertWidget(layout.indexOf(self.ui.settingsButton), button)
        self._top_bar_buttons.setdefault(owner, []).append(button)

    def _remove_top_bar_buttons(self, owner: str) -> None:
        for button in self._top_bar_buttons.pop(owner, []):
            if not isValid(button):  # the extension took it out itself
                continue
            self.ui.topLayout.removeWidget(button)
            button.deleteLater()

    def _content_area(self) -> tuple[int, int, int, int]:
        """Where the pages are in the central widget: between the top bar and
        the footer, the side menu included."""
        area = self.ui.shell.geometry()
        return area.x(), area.y(), area.width(), area.height()

    def _hide_side_menu_for(self, owner: str, hidden: bool) -> None:
        """Hide the side menu while any extension asks it; what the person
        chose is not written over, and comes back when the last one lets go."""
        if hidden:
            self._menu_hiders.add(owner)
        else:
            self._menu_hiders.discard(owner)
        hiding = bool(self._menu_hiders)
        self.ui.sidebarToggleButton.setEnabled(not hiding)
        self._hiding_menu = True
        try:
            if hiding:
                self.sidebar_toggle.collapse()
            elif not self.settings.sidebar_collapsed:
                self.sidebar_toggle.expand()
        finally:
            self._hiding_menu = False

    def _reserve_corner_for(self, owner: str, pixels: int) -> None:
        """Keep `pixels` of the corner clear for `owner`; the corner is as wide
        as what everyone asked for together."""
        if pixels:
            self._corner_owners[owner] = pixels
        else:
            self._corner_owners.pop(owner, None)
        self._reserve_corner(sum(self._corner_owners.values()))

    @staticmethod
    def _extension_signature(one: Installed) -> tuple[object, ...]:
        """What tells that an installed extension is not the one that runs."""
        manifest = one.manifest
        return (
            one.folder,
            one.source,
            one.sha256,
            manifest.version,
            manifest.entry,
            manifest.permissions,
        )

    def _extension_errors(self) -> dict[str, str]:
        """Why each extension that did not load did not."""
        loader = self._extension_loader
        return (
            {name: one.error for name, one in loader.loaded.items() if one.error}
            if loader is not None
            else {}
        )

    def _sync_extensions(self) -> None:
        """Run the installed extensions, and stop the ones that are not, or
        that are not the version that runs (the app's own, Gabi, is not run
        here yet)."""
        loader = self._extension_loader
        if loader is None:
            return
        wanted = {
            one.manifest.id: one
            for one in self.extension_store.installed()
            if not one.bundled
        }
        translations_changed = False
        for extension, loaded in list(loader.loaded.items()):
            now = wanted.get(extension)
            if now is None or self._extension_signature(
                now
            ) != self._extension_signature(loaded.installed):
                loader.unload(extension)
                self._remove_top_bar_buttons(extension)
                self._hide_side_menu_for(extension, False)
                translations_changed |= set_extension_languages(extension, None)
        for extension, one in wanted.items():
            if extension not in loader.loaded:  # its texts first: it builds with them
                translations_changed |= set_extension_languages(
                    extension, one.folder / "languages"
                )
        if translations_changed:
            apply_language(self.settings.language)
        for extension, one in wanted.items():
            if extension not in loader.loaded:
                loader.load(one)
        self._watch_extensions()
        self._apply_extension_contributions()
        self.extensions_panel.refresh()
        self.extensions_panel.offer_defaults(self.settings)
        self._warn_incompatible_extensions()

    def _warn_incompatible_extensions(self) -> None:
        """Say once which installed extensions do not run on this app, and
        why."""
        fresh = {
            extension: reason
            for extension, reason in self.extension_store.incompatible.items()
            if extension not in self._warned_incompatible
        }
        if not fresh:
            return
        self._warned_incompatible.update(fresh)
        lines = "\n".join(f"• {name}: {reason}" for name, reason in fresh.items())
        self._show_message(
            QMessageBox.Icon.Warning,
            self.tr("Extensions that do not run"),
            self.tr(
                "These extensions are not made for this version of KubeScope, "
                "so they were not started:"
            )
            + f"\n\n{lines}",
        )

    def _watch_extensions(self) -> None:
        """Watch the folder of each extension that runs from where its author
        keeps it, and only those."""
        running = {
            name: loaded.installed.folder
            for name, loaded in self.extension_loader.loaded.items()
            if loaded.installed.dev
        }
        for name in list(self._extension_watchers):
            if name not in running:
                del self._extension_watchers[name]
        for name, folder in running.items():
            if name not in self._extension_watchers:
                self._extension_watchers[name] = FolderWatcher(folder)

    def _reload_changed_extensions(self) -> None:
        """Reload the extensions whose files changed since the last look."""
        changed = [
            name
            for name, watcher in self._extension_watchers.items()
            if watcher.changed()
        ]
        if not changed:
            return
        current = {one.manifest.id: one for one in self.extension_store.installed()}
        for name in changed:
            one = current.get(name)
            if one is not None:
                logger.info("Reloading the extension %s: its files changed", name)
                self._remove_top_bar_buttons(name)  # it adds its own again
                self._hide_side_menu_for(name, False)
                self.extension_loader.reload(one)
        self._watch_extensions()
        self._apply_extension_contributions()
        self.extensions_panel.refresh()

    def _refresh_extension_page(self) -> None:
        """The refresh button of the header, on the page of an extension."""
        self._call_extension(
            "", lambda: self._extension_refresh and self._extension_refresh()
        )

    def _call_extension(self, extension: str, function: Callable[[], Any]) -> None:
        """Call what an extension gave the window, so that its failing is its
        own and not the window's."""
        try:
            function()
        except Exception:
            logger.exception("The extension %s failed", extension)

    def _shortcut_defaults(self) -> dict[str, str]:
        return {
            **shortcuts.DEFAULTS,
            **{
                one.action: one.default
                for one in self.extension_host.contributions.shortcuts
            },
        }

    def _shortcut_values(self) -> dict[str, str]:
        """The keys as they are saved; an action of an extension that was never
        changed has its default."""
        return {**self._shortcut_defaults(), **self.settings.shortcuts}

    def _apply_extension_contributions(self) -> None:
        """Show what the extensions that run now added: their shortcuts and
        their sections of the Settings."""
        self._apply_extension_shortcuts()
        self._apply_extension_sections()
        self._apply_extension_themes()
        self._fit_sidebar()  # an extension may bring entries with long names
        self.extension_pages.apply(self.extension_host.contributions.pages)
        self._open_pending_screen()  # the page the app was left on, if it is one
        self._fill_shortcuts(self._shortcut_values())

    def _apply_extension_themes(self) -> None:
        """Take the themes the running extensions offer, list them, and put the
        one chosen in the settings on as soon as it exists (it did not when the
        window opened, before the extension ran) or the default when the
        extension that offered the one in use is gone."""
        set_contributed_themes(
            (one.id, one.document) for one in self.extension_host.contributions.themes
        )
        self._fill_theme_combo(self.settings.theme)
        known = {theme.id for theme in available_themes()}
        wanted = self.settings.theme if self.settings.theme in known else DEFAULT_THEME
        if wanted != active_theme():
            self._apply_theme()

    def _apply_extension_shortcuts(self) -> None:
        for action, shortcut in self._extension_shortcuts.items():
            self._shortcuts.pop(action, None)
            shortcut.setEnabled(False)
            shortcut.deleteLater()
        self._extension_shortcuts = {}
        for one in self.extension_host.contributions.shortcuts:
            shortcut = QShortcut(self)
            if one.application:
                shortcut.setContext(Qt.ShortcutContext.ApplicationShortcut)
            shortcut.activated.connect(
                partial(self._call_extension, one.extension, one.handler)
            )
            shortcut.setKey(
                QKeySequence(self.settings.shortcuts.get(one.action, one.default))
            )
            self._shortcuts[one.action] = shortcut
            self._extension_shortcuts[one.action] = shortcut

    def _apply_extension_sections(self) -> None:
        """One button and one card in the Settings for each section that the
        extensions that run now added."""
        form = self.settings_ui
        for entry in self._extension_sections:
            self._settings_sections.removeButton(entry.button)
            entry.button.deleteLater()
            entry.card.deleteLater()
        self._extension_sections = []
        row = form.settingsSections.indexOf(form.extensionsSectionButton) + 1
        end = form.settingsContentLayout.count() - 1  # the spacer that ends the page
        for position, one in enumerate(
            self.extension_host.contributions.settings_sections
        ):
            try:
                panel = one.factory()
            except Exception:
                logger.exception(
                    "The extension %s could not build %s", one.extension, one.title
                )
                continue
            number = EXTENSION_SECTION_FIRST + position
            button = QPushButton(one.title)
            button.setCheckable(True)
            button.setProperty("variant", "secondary")
            self._settings_sections.addButton(button, number)
            form.settingsSections.insertWidget(row, button)
            row += 1
            card = QFrame()
            card.setProperty("card", "true")
            layout = QVBoxLayout(card)
            heading = QLabel(one.title.upper())
            heading.setProperty("variant", "cardTitle")
            layout.addWidget(heading)
            layout.addWidget(panel)
            card.setVisible(False)
            form.settingsContentLayout.insertWidget(end, card)
            end += 1
            self._extension_sections.append(
                _ExtensionSection(one.extension, one.title, number, button, card, panel)
            )
            self._call_extension(one.extension, panel.load)
        self._join_section_tabs()

    def _join_section_tabs(self) -> None:
        """The buttons of the sections of the Settings are one bar, joined side
        by side: only the first has rounded corners on the left and the last
        on the right."""
        layout = self.settings_ui.settingsSections
        layout.setSpacing(0)
        sections = self._settings_sections.buttons()
        tabs = [
            widget
            for index in range(layout.count())
            if (item := layout.itemAt(index)) is not None
            and (widget := item.widget()) in sections  # not the button that saves
        ]
        for position, tab in enumerate(tabs):
            segment = (
                "first"
                if position == 0
                else "last"
                if position == len(tabs) - 1
                else "middle"
            )
            if len(tabs) == 1:
                segment = ""
            tab.setProperty("segment", segment)
            tab.style().unpolish(tab)
            tab.style().polish(tab)

    def _save_extension_sections(self) -> bool:
        """Ask each section of an extension to keep what was typed; False as
        soon as one says no."""
        for entry in self._extension_sections:
            try:
                if not entry.panel.save():
                    return False
            except Exception:
                logger.exception("The extension %s failed to save", entry.extension)
                return False
        return True

    def _show_extension_settings(self, section: str) -> None:
        """Go to the Settings, to the section of an extension if it has one
        with that title."""
        self.raise_()
        self.activateWindow()
        self._show_page(2)
        wanted = section.strip().lower()
        entry = next(
            (one for one in self._extension_sections if one.title.lower() == wanted),
            None,
        )
        if entry is not None:
            self._show_settings_section(entry.id)

    def _reserve_corner(self, pixels: int) -> None:
        """Keep what is at the right of the footer and of the note under the
        lists clear of what sits in that corner."""
        for layout, margins in self._corner_margins.items():
            layout.setContentsMargins(
                margins.left(),
                margins.top(),
                margins.right() + pixels,
                margins.bottom(),
            )

    def _keep_sidebar_collapsed(self, collapsed: bool) -> None:
        """Write down whether the side menu is hidden, and say what the button
        does now."""
        if not self._hiding_menu:  # an extension moved it: not the person's choice
            self.settings.sidebar_collapsed = collapsed
            self._save_settings()
        self._style_sidebar_toggle()

    def _style_sidebar_toggle(self) -> None:
        collapsed = self.sidebar_toggle.collapsed
        button = self.ui.sidebarToggleButton
        button.setIcon(_sidebar_icon(collapsed))
        button.setToolTip(
            self.tr("Show the side menu")
            if collapsed
            else self.tr("Hide the side menu")
        )

    def _keep_sidebar_width(self, width: int) -> None:
        """Write down the width the person gave the side menu; the usual width
        is kept as none."""
        self.settings.sidebar_width = (
            0 if width == self.sidebar_resizer.default else width
        )
        self._save_settings()

    def _menu_width(self) -> int:
        """The width that shows the longest entry of the side menu whole: the
        usual width, or more when a name needs it."""
        nav = self.ui.sidebarNav
        widest = 0
        for button in nav.findChildren(QPushButton):
            if button.property("nav") not in ("true", True):
                continue
            font = QFont(button.font())
            font.setPixelSize(12)
            indent = 0
            bold = True  # the main entries are bold, those in a submenu are not
            parent = button.parentWidget()
            while parent is not None and parent is not nav:
                if parent in self._submenus or parent.property("submenu") in (
                    "true",
                    True,
                ):
                    bold = False
                layout = parent.layout()
                indent += layout.contentsMargins().left() if layout is not None else 0
                parent = parent.parentWidget()
            font.setBold(bold)
            icon = 26 if not button.icon().isNull() else 0
            widest = max(
                widest,
                QFontMetrics(font).horizontalAdvance(button.text()) + icon + indent,
            )
        margins = 24 + 18  # the sides of the side menu
        room = 24 + 3 + 16  # the padding of an entry, its mark and a scroll bar
        return min(max(widest + margins + room, SIDEBAR_WIDTH), SIDEBAR_MAX)

    def _fit_sidebar(self) -> None:
        """Give the side menu the width its names need, unless the person gave
        it one by dragging."""
        if self.settings.sidebar_width:
            return
        width = self._menu_width()
        self.sidebar_resizer.default = width
        self.sidebar_resizer.set_width(width)

    def _focus_context(self) -> None:
        """Open the list of clusters, to switch to another."""
        self.context_combo.setFocus()
        self.context_combo.showPopup()

    def _show_shortcuts(self) -> None:
        """Go to the shortcuts of the Settings, the cheat sheet of the app."""
        self._show_page(2)
        self._show_settings_section(3)

    def _focus_filter(self) -> None:
        """Go to the list and type in its filter."""
        if self.pages.currentIndex() != 1:
            self._open_list_view(self._view)
        self.search_input.setFocus()
        self.search_input.selectAll()

    def _apply_shortcuts(self) -> None:
        for action, key in self.settings.shortcuts.items():
            shortcut = self._shortcuts.get(action)  # not an extension that is gone
            if shortcut is not None:
                shortcut.setKey(QKeySequence(key))
        self._apply_row_keys()

    def _shortcut_labels(self) -> dict[str, str]:
        return {
            "refresh": self.tr("Refresh"),
            "refresh_alt": self.tr("Refresh (second shortcut)"),
            "overview": self.tr("Go to the cluster overview"),
            "pods": self.tr("Go to Pods"),
            "deployments": self.tr("Go to Deployments"),
            "services": self.tr("Go to Services"),
            "settings": self.tr("Go to Settings"),
            "filter": self.tr("Filter the list"),
            "context": self.tr("Switch cluster"),
            "help": self.tr("Show the shortcuts"),
            "row_details": self.tr("Open the details of the row"),
            "row_details_alt": self.tr("Open the details of the row (second shortcut)"),
            "row_edit": self.tr("Edit the row"),
            "row_delete": self.tr("Delete the row"),
            **{
                one.action: one.label
                for one in self.extension_host.contributions.shortcuts
            },
        }

    def _fill_shortcuts(self, keys: dict[str, str]) -> None:
        table = self.settings_ui.shortcutsTable
        table.setRowCount(0)
        for row, (action, label) in enumerate(self._shortcut_labels().items()):
            table.insertRow(row)
            item = QTableWidgetItem(label)
            item.setData(Qt.ItemDataRole.UserRole, action)
            item.setFlags(Qt.ItemFlag.ItemIsEnabled)
            table.setItem(row, 0, item)
            edit = ShortcutEdit()
            edit.setKeySequence(QKeySequence(keys.get(action, "")))
            edit.setMaximumSequenceLength(2)  # a chord, like G then P
            table.setCellWidget(row, 1, edit)
        fixed = {
            "find_in_text": self.tr("Find in a text, like the details or the logs"),
            "close": self.tr("Close the panel or the search of a text"),
            "send_message": self.tr(
                "Send a message to the assistant (Shift+Enter: new line)"
            ),
        }
        for action, label in fixed.items():  # the keys that cannot be changed
            row = table.rowCount()
            table.insertRow(row)
            name = QTableWidgetItem(label)
            name.setData(Qt.ItemDataRole.UserRole, f"fixed:{action}")
            name.setFlags(Qt.ItemFlag.ItemIsEnabled)
            table.setItem(row, 0, name)
            key = QTableWidgetItem(shortcuts.FIXED[action])
            key.setFlags(Qt.ItemFlag.ItemIsEnabled)  # shown, not edited
            table.setItem(row, 1, key)
        header = table.horizontalHeader()  # every name whole, the keys take the rest
        header.setSectionResizeMode(0, QHeaderView.ResizeMode.ResizeToContents)
        header.setSectionResizeMode(1, QHeaderView.ResizeMode.Stretch)

    def _shortcuts_from_form(self) -> dict[str, str] | None:
        """The shortcuts in the table; None (with a notice) when two actions
        share a key."""
        table = self.settings_ui.shortcutsTable
        chosen = {}
        for row in range(table.rowCount()):
            item = table.item(row, 0)
            edit = table.cellWidget(row, 1)
            if item is not None and isinstance(edit, QKeySequenceEdit):
                action = item.data(Qt.ItemDataRole.UserRole)
                chosen[action] = edit.keySequence().toString()
        key = shortcuts.duplicate(chosen)
        if key is not None:
            self.settings_ui.noticeLabel.setText(
                self.tr("{key} is used by two shortcuts.").format(key=key)
            )
            return None
        return chosen

    def _render_integrations(self) -> None:
        """The Integrations section: a part for each cloud, with its accounts,
        and the local kubeconfig files."""
        layout = self.settings_ui.integrationsLayout
        while (item := layout.takeAt(0)) is not None:
            if (widget := item.widget()) is not None:
                widget.deleteLater()
        heading = QLabel(self.tr("Kubernetes Environments"))
        heading.setProperty("variant", "cardTitle")
        layout.addWidget(heading)
        for provider in integrations.PROVIDERS.values():
            layout.addWidget(self._provider_section(provider))
        layout.addWidget(self._local_section())
        layout.addStretch(1)
        self._aws_accounts = self._aws_account_ids()

    def _status_label(self, text: str, connected: bool) -> QLabel:
        label = QLabel(("● " if connected else "○ ") + text)
        color = themed("#176b58", text=True) if connected else themed("#6b7380")
        label.setStyleSheet(f"color: {color};")
        return label

    def _section_head(self, title: str, description: str) -> QVBoxLayout:
        box = QVBoxLayout()
        box.setSpacing(8)
        name = QLabel(title)
        name.setProperty("variant", "cardTitle")
        text = QLabel(description)
        text.setWordWrap(True)
        text.setProperty("variant", "muted")
        box.addWidget(name)
        box.addWidget(text)
        return box

    def _provider_section(self, provider: integrations.Provider) -> QWidget:
        texts = {
            "aws": (
                self.tr("AMAZON EKS"),
                self.tr(
                    "Automatically discover and connect to Kubernetes clusters "
                    "across your AWS accounts."
                ),
                self.tr("Add AWS account"),
            ),
            "azure": (
                self.tr("AZURE AKS"),
                self.tr(
                    "Automatically discover and connect to Kubernetes clusters "
                    "across your Azure accounts."
                ),
                self.tr("Add Azure account"),
            ),
            "gcp": (
                self.tr("GOOGLE GKE"),
                self.tr(
                    "Automatically discover and connect to Kubernetes clusters "
                    "across your Google Cloud projects."
                ),
                self.tr("Add Google Cloud project"),
            ),
        }
        title, description, add = texts[provider.id]
        accounts = integrations.accounts(provider.id)
        if provider.id == "aws":  # the SSO profiles signed in count as plugged in
            accounts = [*accounts, *integrations.sso_accounts()]
        section = QWidget()
        box = self._section_head(title, description)
        section.setLayout(box)
        row = QHBoxLayout()
        button = QPushButton(add)
        button.setProperty("variant", "secondary")
        button.clicked.connect(partial(self._open_account_dialog, provider.id, None))
        row.addWidget(button)
        row.addStretch(1)
        row.addWidget(
            self._status_label(
                self.tr("{count} accounts").format(count=len(accounts))
                if accounts
                else self.tr("Not connected"),
                bool(accounts),
            )
        )
        box.addLayout(row)
        if accounts:
            box.addWidget(self._accounts_table(accounts))
        return section

    def _account_detail(self, account: integrations.Account) -> str:
        fields = account.fields
        if account.provider == "aws":
            profile = fields.get("profile", "")
            number = dict(integrations.aws_profiles()).get(profile, "")
            detail = (
                f"{profile}  {number}".strip()
                if profile
                else fields.get("access_key_id", "")
            )
            if account.id.startswith("sso-"):
                detail += "  " + self.tr("(SSO)")
        elif account.provider == "azure":
            detail = fields.get("subscription_id", "")
        else:
            detail = fields.get("project_id", "")
        if not integrations.has_keys(account):
            detail += "  " + self.tr("(type the keys again)")
        return detail.strip()

    def _accounts_table(self, accounts: list[integrations.Account]) -> QTableWidget:
        table = QTableWidget(len(accounts), 3)
        table.setHorizontalHeaderLabels([self.tr("NAME"), self.tr("ACCOUNT"), ""])
        table.setProperty("variant", "data")
        table.verticalHeader().setVisible(False)
        table.setSelectionMode(QTableWidget.SelectionMode.NoSelection)
        table.setEditTriggers(QTableWidget.EditTrigger.NoEditTriggers)
        header = table.horizontalHeader()
        header.setSectionResizeMode(0, QHeaderView.ResizeMode.Stretch)
        header.setSectionResizeMode(1, QHeaderView.ResizeMode.Stretch)
        header.setSectionResizeMode(2, QHeaderView.ResizeMode.ResizeToContents)
        header.setSectionResizeMode(3, QHeaderView.ResizeMode.ResizeToContents)
        for row, account in enumerate(accounts):
            table.setItem(row, 0, QTableWidgetItem(account.name))
            table.setItem(row, 1, QTableWidgetItem(self._account_detail(account)))
            table.setCellWidget(row, 2, self._account_menu(account))
        height = table.horizontalHeader().height() + 36 * len(accounts) + 4
        table.setFixedHeight(height)
        table.setVerticalScrollBarPolicy(Qt.ScrollBarPolicy.ScrollBarAlwaysOff)
        return table

    def _account_menu(self, account: integrations.Account) -> QToolButton:
        button = QToolButton()
        button.setText("⋮")
        button.setPopupMode(QToolButton.ToolButtonPopupMode.InstantPopup)
        menu = QMenu(button)
        if account.id.startswith("sso-"):  # found on this computer, not added
            menu.addAction(self.tr("Find and add clusters")).triggered.connect(
                partial(self._open_account_dialog, "aws", None, account.name)
            )
            menu.addAction(self.tr("Sign in")).triggered.connect(
                partial(self._sign_in_account, account)
            )
            button.setMenu(menu)
            return button
        menu.addAction(self.tr("Find and add clusters")).triggered.connect(
            partial(self._open_account_dialog, account.provider, account)
        )
        if account.provider == "aws" and account.fields.get("profile"):
            menu.addAction(self.tr("Sign in")).triggered.connect(
                partial(self._sign_in_account, account)
            )
        menu.addAction(self.tr("Remove")).triggered.connect(
            partial(self._remove_account, account)
        )
        button.setMenu(menu)
        return button

    def _local_section(self) -> QWidget:
        section = QWidget()
        box = self._section_head(
            self.tr("LOCAL KUBECONFIGS"),
            self.tr(
                "Discover and manage Kubernetes clusters from kubeconfig files "
                "on your local filesystem."
            ),
        )
        section.setLayout(box)
        row = QHBoxLayout()
        manage = QPushButton(self.tr("Manage kubeconfig files"))
        manage.setProperty("variant", "secondary")
        manage.clicked.connect(partial(self._show_settings_section, 2))
        row.addWidget(manage)
        row.addStretch(1)
        count = max(len(self.settings.kubeconfig_files), 1)
        row.addWidget(
            self._status_label(self.tr("{count} sources").format(count=count), True)
        )
        box.addLayout(row)
        return section

    def _integration_failed(self, message: str) -> None:
        self.settings_ui.noticeLabel.setText(message)

    def _open_account_dialog(
        self,
        provider: str,
        account: integrations.Account | None,
        profile: str = "",
    ) -> None:
        """Add a cloud account, or type the keys of one again, and plug the
        clusters chosen."""
        dialog = AccountDialog(provider, account, self, profile)
        if dialog.exec() != QDialog.DialogCode.Accepted:
            return
        values = dialog.values()
        if account is None:
            account = integrations.add_account(
                provider, dialog.name(), values, dialog.account.id
            )
        else:
            account = integrations.update_account(account, values)
        self._save_accounts()
        chosen = dialog.chosen()
        if not chosen:
            self._render_integrations()
            return
        self._run_action(
            integrations.plug,
            self._clusters_added,
            chosen,
            account,
            integrations.values_of(account),
            on_error=self._integration_failed,
            quiet=True,
        )

    def _save_accounts(self) -> None:
        self.settings.integration_accounts = [
            account.saved() for account in integrations.accounts()
        ]
        self._save_settings()
        self._sync_aws_menu()

    @staticmethod
    def _aws_account_ids() -> tuple[str, ...]:
        """The AWS accounts the Integrations list, the SSO profiles that are
        signed in included."""
        return tuple(
            account.id
            for account in (*integrations.accounts("aws"), *integrations.sso_accounts())
        )

    def _sync_aws_menu(self) -> None:
        """The pages that follow AWS (the ones of an extension) are asked
        again, and the Integrations show a sign-in that came or went."""
        self.extension_pages.sync()
        if self._aws_account_ids() != self._aws_accounts:
            self._render_integrations()  # a sign-in came or went: the page follows

    def _forward_cells(self, item: Any) -> tuple[str, ...]:
        return (
            item.title,
            "kubectl" if item.kind == "kubectl" else "SSM",
            f"127.0.0.1:{item.local}",
            item.target,
            self._forward_status_text(item.status),
            item.detail,
        )

    def _forwards_in_view(self) -> list[Any]:
        """The forwards in the order of the header that was clicked."""
        items = list(self.forward_runner.items)
        if self.forwards_sorter.state is not None:
            column, order = self.forwards_sorter.state
            items.sort(
                key=lambda item: natural_key(self._forward_cells(item)[column]),
                reverse=order == Qt.SortOrder.DescendingOrder,
            )
        return items

    def _render_forwards(self) -> None:
        """The table of the forwards, their status, and the count in the
        menu."""
        table = self.forwards_ui.forwardsTable
        selected = table.currentRow()
        items = self._forwards_in_view()
        table.setRowCount(len(items))
        for row, item in enumerate(items):
            for column, text in enumerate(self._forward_cells(item)):
                cell = QTableWidgetItem(text)
                if column == 4:
                    cell.setData(BADGE_ROLE, _badge_colors(item.status))
                table.setItem(row, column, cell)
        if 0 <= selected < len(items):
            table.selectRow(selected)
        active = self.forward_runner.active_count()
        self.nav_forwards.setText(
            self.tr("Forwards ({count})").format(count=active)
            if active
            else self.tr("Forwards")
        )
        self._render_forwards_buttons()

    def _forward_failed(self, forward: Forward) -> None:
        """A forward ended in an error: what its program said, in the
        banner."""
        self._show_error_banner(f"{forward.title}: {forward.detail}")

    def _forward_status_text(self, status: str) -> str:
        return {
            forwards.STARTING: self.tr("Starting"),
            forwards.RUNNING: self.tr("Running"),
            forwards.FAILED: self.tr("Failed"),
            forwards.STOPPED: self.tr("Stopped"),
        }.get(status, status)

    def _render_forwards_buttons(self) -> None:
        ui = self.forwards_ui
        row = ui.forwardsTable.currentRow()
        items = self._forwards_in_view()
        ui.stopButton.setEnabled(0 <= row < len(items) and items[row].active)
        ui.stopAllButton.setEnabled(self.forward_runner.active_count() > 0)
        ui.clearButton.setEnabled(any(not item.active for item in items))

    def _stop_selected_forward(self) -> None:
        row = self.forwards_ui.forwardsTable.currentRow()
        items = self._forwards_in_view()
        if 0 <= row < len(items):
            self.forward_runner.stop(items[row])

    def _start_forward(
        self,
        dialog: QDialog,
        title: str,
        kind: str,
        command: list[str],
        env: dict[str, str],
        local: int,
        target: str,
    ) -> None:
        """Run a forward from its dialog and show it on the Forwards page."""
        if self._begin_forward(title, kind, command, env, local, target):
            dialog.accept()

    def _begin_forward(
        self,
        title: str,
        kind: str,
        command: list[str],
        env: dict[str, str],
        local: int,
        target: str,
    ) -> bool:
        """Start a forward and show the Forwards page; False when the local
        port is in use, which is said."""
        if forwards.port_in_use(local):
            self._show_message(
                QMessageBox.Icon.Warning,
                self.tr("Forward"),
                self.tr("The local port {port} is already in use.").format(port=local),
            )
            return False
        self.forward_runner.start(title, kind, command, env, local, target)
        self._show_page(5)
        return True

    def _open_text_log(self, title: str, name: str, read: Callable[[], str]) -> None:
        """Show a text an extension reads in a Logs tab; the refresh button
        reads it again, off the UI thread."""
        stub = PodInfo("", title, "", 0, 0, "", ())  # a log has no Pod
        tab = LogTab(self._context(), stub, name, self.settings.wrap_log_lines)
        tab.ui.wrapCheck.toggled.connect(self._wrap_logs)
        tab.ui.refreshButton.setIcon(_nav_icon("reload", _pair(themed("#3220a0"))))

        def load(_checked: bool = False) -> None:
            if tab.closed or tab.busy:
                return
            tab.busy = True

            def done(text: str) -> None:
                tab.busy = False
                if not tab.closed:
                    tab.set_logs(text)

            def failed(message: str) -> None:
                tab.busy = False
                if not tab.closed:
                    tab.set_error(message)

            self._run_action(read, done, on_error=failed, quiet=True)

        tab.ui.refreshButton.clicked.connect(load)
        self._add_viewer_tab(
            tab, self.tr("Logs: {pod} / {container}").format(pod=title, container=name)
        )
        load()

    def _clusters_added(self, plugged: list[integrations.Found]) -> None:
        self._apply_cluster_settings()
        self._load_contexts()
        self._render_integrations()
        self.settings_ui.noticeLabel.setText(
            self.tr("{count} clusters added to the contexts.").format(
                count=len(plugged)
            )
        )

    def _sign_in_account(self, account: integrations.Account) -> None:
        profile = account.fields.get("profile", "")
        action = LoginAction(
            ["aws", "sso", "login", "--profile", profile], profile, False
        )
        self._run_action(
            run_login,
            self._integration_signed_in,
            action,
            on_error=self._integration_failed,
        )

    def _integration_signed_in(self, _result: object) -> None:
        self.settings_ui.noticeLabel.setText(self.tr("Signed in."))

    def _remove_account(self, account: integrations.Account) -> None:
        integrations.remove(account)
        self._save_accounts()
        self._apply_cluster_settings()
        self._load_contexts()
        self._render_integrations()

    def _show_settings_section(self, section: int) -> None:
        """Show the cards of one section of the Settings: 0 is General, 2 Kube,
        the files and the contexts of the clusters, 3 the keyboard shortcuts, 4
        the integrations, 5 the extensions, and the ones from 100 are the
        sections that the extensions add."""
        form = self.settings_ui
        sections = {
            form.kubeconfigCard: 2,
            form.loginCard: 2,
            form.contextsCard: 2,
            form.shortcutsCard: 3,
            form.integrationsCard: 4,
            form.extensionsCard: 5,
            **{entry.card: entry.id for entry in self._extension_sections},
        }
        for card in form.settingsContent.findChildren(
            QFrame, options=Qt.FindChildOption.FindDirectChildrenOnly
        ):
            card.setVisible(sections.get(card, 0) == section)
        form.generalSectionButton.setChecked(section == 0)
        form.kubeSectionButton.setChecked(section == 2)
        form.shortcutsSectionButton.setChecked(section == 3)
        form.integrationsSectionButton.setChecked(section == 4)
        form.extensionsSectionButton.setChecked(section == 5)
        for entry in self._extension_sections:
            entry.button.setChecked(section == entry.id)
        if section == 5:
            self.extensions_panel.refresh()  # it may have changed on disk
            self.extensions_panel.check_updates(self.settings)
        form.settingsScroll.verticalScrollBar().setValue(0)
        self._fill_settings_height()

    def _fill_settings_height(self) -> None:
        """Let the last card of the section go down to the bottom of the page,
        with what is in it kept at the top (the table of the extensions takes
        the room instead)."""
        form = self.settings_ui
        layout = form.settingsContentLayout
        shown = []
        for index in range(layout.count()):
            item = layout.itemAt(index)
            card = item.widget() if item is not None else None
            if card is None:
                continue
            layout.setStretchFactor(card, 0)
            if not card.isHidden():
                shown.append(card)
        if not shown:
            return
        last = shown[-1]
        layout.setStretchFactor(last, 1)
        inner = cast(QVBoxLayout, last.layout())
        if last is form.extensionsCard:
            inner.setStretchFactor(form.extensionsCardsHost, 1)
        elif last is form.shortcutsCard:
            inner.setStretchFactor(form.shortcutsTable, 1)
        if last not in self._filled_cards:  # a spacer under what is in the card
            self._filled_cards.add(last)
            inner.addStretch()  # no stretch of its own: the table takes the room

    def _palette_actions(self) -> list[SearchEntry]:
        """What the app itself can do, for the search window to offer beside the
        screens and the resources an extension lists: the actions that need no
        row, the themes, and the clusters and namespaces to change to."""
        action = self.tr("Action")
        found = self._screens_at_hand()
        found += [
            SearchEntry(self.tr("Refresh"), action, self._press_refresh),
            SearchEntry(
                self.tr("Check for updates"), action, self.check_updates_by_hand
            ),
            SearchEntry(self.tr("Show the shortcuts"), action, self._show_shortcuts),
        ]
        names = {"light": self.tr("Light"), "dark": self.tr("Dark")}
        for theme in available_themes():
            if theme.id != self.settings.theme:
                label = self.tr("Use the {theme} theme").format(
                    theme=names.get(theme.id, theme.name)
                )
                found.append(
                    SearchEntry(
                        label, self.tr("Theme"), partial(self._use_theme, theme.id)
                    )
                )
        for combo, template, detail in (
            (
                self.context_combo,
                self.tr("Switch to the cluster {name}"),
                self.tr("Cluster"),
            ),
            (
                self.namespace_combo,
                self.tr("Show the namespace {name}"),
                self.tr("Namespace"),
            ),
        ):
            for index in range(combo.count()):
                if index != combo.currentIndex():
                    found.append(
                        SearchEntry(
                            template.format(name=combo.itemText(index)),
                            detail,
                            partial(combo.setCurrentIndex, index),
                        )
                    )
        return found

    def _row_keys(self) -> dict[str, str]:
        """The keys of a row that the pages of the extensions use too."""
        keys = self._shortcut_values()
        return {
            action: keys[action]
            for action in ("row_details", "row_details_alt", "row_delete")
            if action in keys
        }

    def _apply_row_keys(self) -> None:
        """Give the tables of the extensions the keys of the Settings."""
        for actions in self.findChildren(RowActions):
            actions.apply_keys(self._row_keys())

    def _menu_icons(self) -> dict[str, QIcon]:
        """The icons of the actions of a row, by their name, for the menus of
        the extensions to wear the same."""
        buttons = (
            self.pods_button,
            self.details_button,
            self.logs_button,
            *self.write_buttons.values(),
        )
        return {
            button.text(): button.icon()
            for button in buttons
            if button.text() and not button.icon().isNull()
        }

    def _screen_entry(self, key: str, detail: str) -> SearchEntry | None:
        """The entry that goes to a list or to the page of an extension, by the
        key the settings keep it under; none when it is not there (an extension
        that is gone, or one not run yet)."""
        if key in self._nav_views:
            button = self._nav_views[key]
            return SearchEntry(
                button.text(), detail, partial(self._open_list_view, key), first=True
            )
        button = self.extension_pages.button_for(key)
        if button is None:
            return None
        return SearchEntry(
            button.text(), detail, partial(self.extension_pages.open_key, key), True
        )

    def _screens_at_hand(self) -> list[SearchEntry]:
        """The pinned screens, then the ones opened last: first in the search
        window, so the next visit is a key press away."""
        pinned = self.settings.pinned_views()
        found = [(key, self.tr("Pinned")) for key in pinned]
        found += [
            (key, self.tr("Recent"))
            for key in self.settings.recent_screens()
            if key not in pinned
        ]
        entries = (self._screen_entry(key, detail) for key, detail in found)
        return [entry for entry in entries if entry is not None]

    def _use_theme(self, theme_id: str) -> None:
        """Change the theme from the search window, as the Settings do."""
        self.settings.theme = theme_id
        self._save_settings()
        self._fill_theme_combo(theme_id)
        self._apply_theme()

    def _register_commands(self) -> None:
        """Offer what a person does by hand under a name, for the extensions.

        Each command takes `report`, the function that tells the person
        why it could not do what was asked.
        """
        commands = {
            "open_view": self._command_open_view,
            "set_namespace": self._command_set_namespace,
            "search": self._command_search,
            "switch_context": self._command_switch_context,
            "open_page": self._command_open_page,
            "switch_tab": self._command_switch_tab,
            "show_logs": self._command_show_logs,
            "refresh": self._command_refresh,
            "show_details": self._command_show_details,
            "views": self._command_views,
        }
        for name, command in commands.items():
            self.commands.register(name, command)

    def _choose(
        self, combo: QComboBox, value: str, what: str, report: Callable[[str], None]
    ) -> bool:
        """Pick an entry of a combo by its data, and say so when it is not
        there."""
        index = combo.findData(value)
        if index < 0:
            report(
                self.tr("There is no {what} {value}.").format(what=what, value=value)
            )
            return False
        combo.setCurrentIndex(index)
        return True

    def _command_open_view(self, view: str, report: Callable[[str], None]) -> None:
        if view in EKS_VIEWS and not self.ui.navNodeGroups.isVisible():
            report(self.tr("{view} is only in EKS contexts.").format(view=view))
            return
        self._open_list_view(view)

    def _command_set_namespace(
        self, namespace: str, report: Callable[[str], None]
    ) -> None:
        self._choose(self.namespace_combo, namespace, "namespace", report)

    def _command_search(
        self,
        text: str,
        report: Callable[[str], None],
        regex: bool = False,
        case: bool = False,
    ) -> None:
        self.search_regex_button.setChecked(regex)
        self.search_case_button.setChecked(case)
        self.search_input.setText(text)

    def _command_switch_context(
        self, context: str, report: Callable[[str], None]
    ) -> bool:
        """True when the window is on the context now."""
        return self._choose(self.context_combo, context, "context", report)

    def _command_open_page(self, page: str, report: Callable[[str], None]) -> None:
        if page == "settings":
            self._show_page(2)  # go there; the gear itself would come back
            return
        {
            "overview": self.nav_overview,
            "workloads_overview": self.nav_workloads_overview,
        }[page].click()  # as the person would

    def _command_refresh(self, report: Callable[[str], None]) -> None:
        self._press_refresh()

    def _command_views(self, report: Callable[[str], None]) -> list[tuple[str, str]]:
        """The lists of the side menu, as (view, name), for an extension that
        offers to go to one."""
        return [
            (view, button.text().strip())
            for view, button in self._nav_views.items()
            if button.text().strip()
        ]

    def _command_show_details(
        self, kind: str, namespace: str, name: str, report: Callable[[str], None]
    ) -> None:
        self._open_resource(kind, namespace, name)

    def _open_tabs(self) -> list[tuple[int, str]]:
        """The Details and Logs tabs of this context, with their index."""
        return [
            (index, self.viewer_tabs.tabText(index))
            for index in range(self.viewer_tabs.count())
            if self._viewer_contexts.get(self.viewer_tabs.widget(index))
            == self._context()
        ]

    def _command_switch_tab(self, title: str, report: Callable[[str], None]) -> None:
        """Show the open tab whose title has the words, or say there is
        none."""
        wanted = title.strip().lower()
        found = next(
            (i for i, text in self._open_tabs() if wanted in text.lower()), None
        )
        if found is None:
            report(self.tr("There is no open tab {title}.").format(title=title))
            return
        self.viewer_tabs.setCurrentIndex(found)
        self._show_page(3)

    def _command_show_logs(
        self,
        namespace: str,
        pod: str,
        report: Callable[[str], None],
        container: str = "",
    ) -> None:
        """Open the logs of a Pod, looking the Pod up as the lists do."""
        context = self._context()

        def found(result: tuple[list[str], list[PodInfo]]) -> None:
            info = next((p for p in result[1] if p.name == pod), None)
            if info is None:
                report(self.tr("There is no Pod {name}.").format(name=pod))
                return
            choices = [*info.containers, *info.init_containers]
            chosen = container
            if not chosen and len(info.containers) == 1:
                chosen = info.containers[0]  # the main one, never an init one
            elif not chosen and not info.containers and len(choices) == 1:
                chosen = choices[0]  # only a setup container: nothing to choose
            elif not chosen:
                # never the first of the list: the init containers (a migration, a
                # setup) come first in it, and they are rarely what is wanted
                report(
                    self.tr(
                        "The Pod {name} has more than one container ({names}), and "
                        "none was said. Tell Gabi which one you want."
                    ).format(name=pod, names=", ".join(choices))
                )
                return
            if chosen not in choices:
                report(
                    self.tr("The Pod {name} has no container {container}.").format(
                        name=pod, container=chosen
                    )
                )
                return
            self._run_action(
                get_pod_logs,
                lambda text: self._show_logs_dialog(info, chosen, text),
                context,
                info.namespace,
                info.name,
                chosen,
            )

        self._run_action(get_pods, found, context, namespace, on_error=report)

    def _add_viewer_tab(self, widget: QWidget, title: str) -> None:
        self._viewer_contexts[widget] = self._context()
        index = self.viewer_tabs.addTab(widget, title)
        self.viewer_tabs.setTabToolTip(index, title)
        self.viewer_tabs.setCurrentIndex(index)
        self._show_page(3)

    def _close_viewer_tab(self, index: int) -> None:
        editor = self.viewer_tabs.widget(index)
        self.viewer_tabs.removeTab(index)
        assert editor is not None
        self._viewer_contexts.pop(editor, None)
        if isinstance(editor, LogTab | DetailTab):
            editor.closed = True
        editor.deleteLater()
        if self.viewer_tabs.count() == 0 and self.pages.currentIndex() == 3:
            self._show_page(1)
        self._render_pinned()

    def _show_json_dialog(
        self, title: str, document: dict[str, Any], pod: PodInfo | None = None
    ) -> None:
        """Open the details of a resource in a tab; a Pod's also follow its
        live CPU and memory."""
        tab = DetailTab(title, document, live_usage=pod is not None)
        tab.link_clicked.connect(self._open_resource)
        tab.reveal_requested.connect(lambda: self._reveal_secret(tab))
        if self.settings.write_mode and document.get("kind") == "Secret":
            self._offer_reveal(tab)
        if pod is not None:
            timer = QTimer(tab)
            timer.setInterval(USAGE_REFRESH_MS)
            timer.timeout.connect(lambda: self._refresh_usage(tab, pod))
            timer.start()
        self._add_viewer_tab(tab, title)
        if pod is not None:
            self._refresh_usage(tab, pod, True)

    def _offer_reveal(self, tab: DetailTab) -> None:
        """Show the button of the values only when the write mode is on and the
        cluster lets the person read this Secret."""
        metadata = tab.document.get("metadata") or {}
        context = self._viewer_contexts.get(tab) or self._context()
        name = str(metadata.get("name") or "")
        if not context or not name:
            return
        self._run_action(
            may_reveal_secret,
            lambda allowed: tab.allow_reveal(
                bool(allowed) and self.settings.write_mode and not tab.closed
            ),
            context,
            str(metadata.get("namespace") or ""),
            name,
            on_error=lambda _message: None,  # no answer: the button stays out
            quiet=True,
        )

    def _reveal_secret(self, tab: DetailTab) -> None:
        """Read the values of the Secret in a tab and show them there, after
        the person confirms; only in the write mode."""
        metadata = tab.document.get("metadata") or {}
        name = str(metadata.get("name") or "")
        namespace = str(metadata.get("namespace") or "")
        context = self._viewer_contexts.get(tab) or self._context()
        if not self.settings.write_mode or not name or not context:
            return
        if not self._confirm(
            self.tr("Show values"),
            self.tr(
                "Show the values of the Secret {name}? They are read from the "
                "cluster and stay on this tab only."
            ).format(name=name),
            self.tr("Show"),
        ):
            return
        self._run_action(
            reveal_secret,
            lambda values: None if tab.closed else tab.set_secret_values(values),
            context,
            namespace,
            name,
        )

    def _refresh_usage(self, tab: DetailTab, pod: PodInfo, force: bool = False) -> None:
        """Take a usage sample quietly; skipped while the tab is not on
        screen."""
        if tab.closed or tab.busy:
            return
        if not force:
            on_screen = (
                self.pages.currentIndex() == 3
                and self.viewer_tabs.currentWidget() is tab
                and self.isVisible()
            )
            if not on_screen:
                return
        tab.busy = True

        def done(result: tuple[float, float] | None) -> None:
            tab.busy = False
            if not tab.closed:
                tab.add_usage(result)

        def failed(_message: str) -> None:
            tab.busy = False

        self._run_action(
            get_pod_usage,
            done,
            self._context(),
            pod.namespace,
            pod.name,
            on_error=failed,
            quiet=True,
        )

    def _show_logs_dialog(
        self, pod: PodInfo, container: str, logs: str, source: str = "current"
    ) -> None:
        tab = LogTab(
            self._context(), pod, container, self.settings.wrap_log_lines, source
        )
        tab.source_combo.currentIndexChanged.connect(
            lambda _index: self._refresh_log(tab, True)
        )
        tab.ui.wrapCheck.toggled.connect(self._wrap_logs)
        tab.set_logs(logs)
        timer = QTimer(tab)
        timer.setInterval(LOG_REFRESH_MS)
        timer.timeout.connect(lambda: self._refresh_log(tab))
        timer.start()
        tab.ui.refreshButton.setIcon(_nav_icon("reload", _pair(themed("#3220a0"))))
        tab.ui.refreshButton.clicked.connect(lambda: self._refresh_log(tab, True))
        title = self.tr("Logs: {pod} / {container}").format(
            pod=pod.name, container=container
        )
        self._add_viewer_tab(tab, title)

    def _wrap_logs(self, wrap: bool) -> None:
        """Remember the choice and apply it to every open log."""
        self.settings.wrap_log_lines = wrap
        self._save_settings()
        for index in range(self.viewer_tabs.count()):
            widget = self.viewer_tabs.widget(index)
            if isinstance(widget, LogTab):
                widget.set_wrap(wrap)

    def _refresh_log(self, tab: LogTab, force: bool = False) -> None:
        """Fetch newer lines quietly; skipped while paused or not on screen."""
        if tab.closed or tab.busy:
            return
        if not force:
            on_screen = (
                self.pages.currentIndex() == 3
                and self.viewer_tabs.currentWidget() is tab
                and self.isVisible()
            )
            if not (tab.auto_refresh and on_screen):
                return
        tab.busy = True
        # a button press reads it all again, and so does the log of another run
        since = None if force or tab.source != "current" else tab.last_time

        def done(result: str) -> None:
            tab.busy = False
            if tab.closed:
                return
            if since:
                tab.add_logs(result)
            else:
                tab.set_logs(result)

        def failed(message: str) -> None:
            tab.busy = False
            if not tab.closed:
                tab.set_error(message)

        self._run_action(
            get_pod_logs_of,
            done,
            tab.context,
            tab.pod.namespace,
            tab.pod.name,
            tab.container,
            tab.source,
            500,
            since,
            on_error=failed,
            quiet=True,
        )

    def _save_settings(self) -> None:
        try:
            self.settings.save()
        except OSError as error:
            logger.warning("Could not save settings: %s", error)

    def _fill_timezone_combo(self, chosen: str) -> None:
        """The zones, the common ones first.

        The combo is typed into and shows only the zones that match,
        five at a time, so it never fills the screen.
        """
        combo = self.settings_ui.timezoneCombo
        combo.clear()
        combo.addItem(self.tr("Local time"), "auto")
        for name in timezone_choices():
            combo.addItem(name, name)
        combo.setMaxVisibleItems(5)
        combo.setEditable(True)
        combo.setInsertPolicy(QComboBox.InsertPolicy.NoInsert)
        completer = QCompleter(combo.model(), combo)
        completer.setFilterMode(Qt.MatchFlag.MatchContains)
        completer.setCaseSensitivity(Qt.CaseSensitivity.CaseInsensitive)
        completer.setMaxVisibleItems(5)
        combo.setCompleter(completer)
        combo.setCurrentIndex(max(combo.findData(chosen), 0))
        line = cast(QLineEdit, combo.lineEdit())  # it is editable just above

        def settle() -> None:
            # Text that is not a zone goes back to the one chosen.
            found = combo.findText(line.text(), Qt.MatchFlag.MatchFixedString)
            combo.setCurrentIndex(found if found >= 0 else combo.currentIndex())
            line.setText(combo.currentText())

        line.editingFinished.connect(settle)

    def _load_settings_form(self) -> None:
        """Fill the settings page from the saved preferences."""
        form = self.settings_ui
        form.languageCombo.clear()
        form.languageCombo.addItem(self.tr("Automatic"), "auto")
        for code, label in language_choices():
            form.languageCombo.addItem(label, code)
        chosen = self.settings.language
        if chosen != "auto":  # a code from an older version is shown as its language
            chosen = resolve_language(chosen)
        form.languageCombo.setCurrentIndex(max(form.languageCombo.findData(chosen), 0))
        self._fill_timezone_combo(self.settings.timezone)
        self._fill_shortcuts(self._shortcut_values())
        self._render_integrations()
        for entry in self._extension_sections:
            self._call_extension(entry.extension, entry.panel.load)
        self._fill_theme_combo(self.settings.theme)
        self._fill_terminal_combo(self.settings.terminal)
        form.rememberCheck.setChecked(self.settings.remember_last_context)
        form.debugCheck.setChecked(self.settings.debug_logging)
        form.updatesCheck.setChecked(self.settings.check_updates)
        form.writeModeCheck.setChecked(self.settings.write_mode)
        form.backgroundCheck.setChecked(self.settings.run_in_background)
        self._fill_tray_icon_combo(self.settings.tray_icon)
        form.titleBarCheck.setChecked(self.settings.system_title_bar)
        self._fill_text_size_combo(self.settings.text_size)
        form.animationsCheck.setChecked(self.settings.animations)
        form.welcomeCheck.setChecked(not self.settings.welcome_dismissed)
        form.debugHint.setText(
            self.tr(
                "Off by default. When on, KubeScope writes what it does, "
                "never Pod logs or resource contents, to {path}. Read it before "
                "sharing: it includes context names."
            ).format(path=log_file())
        )

        aliases = self.settings.context_aliases
        table = form.contextsTable
        table.setRowCount(len(self._contexts))
        # Real context names (often long ARNs) must stay readable: size the first
        # column to its content and let the editable name take the rest.
        header = table.horizontalHeader()
        header.setSectionResizeMode(0, QHeaderView.ResizeMode.Interactive)
        header.setSectionResizeMode(1, QHeaderView.ResizeMode.Stretch)
        header.setSectionResizeMode(2, QHeaderView.ResizeMode.ResizeToContents)
        header.setSectionResizeMode(3, QHeaderView.ResizeMode.ResizeToContents)
        header.setStretchLastSection(False)
        table.setTextElideMode(Qt.TextElideMode.ElideMiddle)
        disabled = self.settings.disabled_contexts
        for row, context in enumerate(self._contexts):
            name_item = QTableWidgetItem(context)
            name_item.setToolTip(context)
            name_item.setFlags(name_item.flags() & ~Qt.ItemFlag.ItemIsEditable)
            table.setItem(row, 0, name_item)
            alias = aliases.get(context, default_context_name(context))
            table.setItem(row, 1, QTableWidgetItem(alias))
            table.setItem(
                row, 2, QTableWidgetItem(self.settings.default_namespace(context))
            )
            box = QCheckBox()  # the app's own checkbox, not the one of the table
            box.setChecked(context not in disabled)
            holder = QWidget()
            holder_layout = QHBoxLayout(holder)
            holder_layout.setContentsMargins(0, 0, 0, 0)
            holder_layout.setAlignment(Qt.AlignmentFlag.AlignCenter)
            holder_layout.addWidget(box)
            table.setCellWidget(row, 3, holder)
        table.resizeColumnToContents(0)  # a starting width; the user can drag it
        if self._contexts:
            form.contextsHint.setText(
                QCoreApplication.translate(
                    "SettingsPage",
                    "Give your contexts friendlier names and choose which ones are "
                    "connected: one that is not connected is left out of the list at "
                    "the top. Leave a name empty to use the end of the context name.",
                )
            )
        else:
            form.contextsHint.setText(self.tr("No contexts were found in kubeconfig."))
        form.kubeconfigList.clear()
        form.kubeconfigList.addItems(self.settings.kubeconfig_files)
        form.loginTable.setRowCount(0)
        for program, command in self.settings.sign_in_commands.items():
            self._add_login_row(program, command)
        self._show_config_tables()
        form.noticeLabel.setText("")

    def _show_config_tables(self) -> None:
        """The kubeconfig list and the sign-in table (and their Remove buttons)
        only show while they have rows; the Add buttons are always there."""
        form = self.settings_ui
        has_files = form.kubeconfigList.count() > 0
        form.kubeconfigList.setVisible(has_files)
        form.kubeconfigRemoveButton.setVisible(has_files)
        has_commands = form.loginTable.rowCount() > 0
        form.loginTable.setVisible(has_commands)
        form.loginRemoveButton.setVisible(has_commands)

    def _fill_terminal_combo(self, chosen: str) -> None:
        """List the terminals the computer has, Automatic and a command line of
        the person's own; what was saved is selected, and a saved terminal that
        is not installed any more is kept in the list so it is not lost."""
        form = self.settings_ui
        combo = form.terminalCombo
        combo.blockSignals(True)
        combo.clear()
        combo.addItem(self.tr("Automatic"), "")
        names = available_terminals()
        if chosen and " " not in chosen and chosen not in names:
            names.append(chosen)  # one that is not here: shown, not dropped
        for name in names:
            combo.addItem(name, name)
        combo.addItem(self.tr("Other..."), CUSTOM_TERMINAL)
        index = combo.findData(chosen)
        if index < 0:  # a command line of their own
            index = combo.findData(CUSTOM_TERMINAL)
            form.terminalCommandEdit.setText(chosen)
        else:
            form.terminalCommandEdit.clear()
        combo.setCurrentIndex(index)
        combo.blockSignals(False)
        self._sync_terminal_edit()

    def _sync_terminal_edit(self) -> None:
        """The line for a command of their own shows only for Other."""
        form = self.settings_ui
        form.terminalCommandEdit.setVisible(
            form.terminalCombo.currentData() == CUSTOM_TERMINAL
        )

    def _chosen_terminal(self) -> str:
        """The terminal the Settings show: empty for Automatic, a name, or the
        command line typed."""
        form = self.settings_ui
        data = form.terminalCombo.currentData()
        if data == CUSTOM_TERMINAL:
            return form.terminalCommandEdit.text().strip()
        return str(data or "")

    def _apply_cluster_settings(self) -> None:
        """Tell the cluster layer which kubeconfig files to read and which
        commands sign in for programs the app does not know."""
        configure_cluster(
            self.settings.kubeconfig_files,
            self.settings.sign_in_commands,
            integrations.kubeconfig_files(),
            self.settings.terminal,
        )

    def _add_kubeconfig_file(self) -> None:
        path, _filter = QFileDialog.getOpenFileName(
            self, self.tr("Choose a kubeconfig file"), str(Path.home() / ".kube")
        )
        files = self.settings_ui.kubeconfigList
        if path and not files.findItems(path, Qt.MatchFlag.MatchExactly):
            files.addItem(path)
        self._show_config_tables()

    def _remove_kubeconfig_file(self) -> None:
        files = self.settings_ui.kubeconfigList
        for item in files.selectedItems():
            files.takeItem(files.row(item))
        self._show_config_tables()

    def _add_login_row(self, program: str = "", command: str = "") -> None:
        table = self.settings_ui.loginTable
        row = table.rowCount()
        table.insertRow(row)
        table.setItem(row, 0, QTableWidgetItem(program))
        table.setItem(row, 1, QTableWidgetItem(command))
        self._show_config_tables()

    def _remove_login_row(self) -> None:
        table = self.settings_ui.loginTable
        if table.currentRow() >= 0:
            table.removeRow(table.currentRow())
        self._show_config_tables()

    def _login_commands_from_form(self) -> dict[str, str] | None:
        """The sign-in commands in the table; None (with a notice) when one of
        them cannot be read.

        Empty rows are skipped.
        """
        table = self.settings_ui.loginTable
        commands: dict[str, str] = {}
        for row in range(table.rowCount()):
            program = self._cell_text(table.item(row, 0)).strip()
            command = self._cell_text(table.item(row, 1)).strip()
            if not program and not command:
                continue
            try:
                if not program:
                    raise ValueError("no program")
                parse_command(command)
            except ValueError:
                self.settings_ui.noticeLabel.setText(
                    self.tr("The sign-in command in row {row} is not valid.").format(
                        row=row + 1
                    )
                )
                return None
            commands[program] = command
        return commands

    def _fill_tray_icon_combo(self, chosen: str) -> None:
        """List the tray icons, choosing `chosen`."""
        combo = self.settings_ui.trayIconCombo
        combo.blockSignals(True)
        combo.clear()
        combo.addItem(self.tr("Automatic"), "auto")
        combo.addItem(self.tr("Original"), "original")
        combo.addItem(self.tr("Light"), "light")
        combo.addItem(self.tr("Dark"), "dark")
        combo.setCurrentIndex(max(combo.findData(chosen), 0))
        combo.blockSignals(False)

    def _fill_text_size_combo(self, chosen: int) -> None:
        """List the sizes of the text, choosing `chosen`."""
        combo = self.settings_ui.textSizeCombo
        combo.blockSignals(True)
        combo.clear()
        for percent in TEXT_SIZES:
            combo.addItem(f"{percent}%", percent)
        combo.setCurrentIndex(max(combo.findData(chosen), 0))
        combo.blockSignals(False)

    def _fill_theme_combo(self, selected: str) -> None:
        """List the built-in and custom themes, choosing `selected`."""
        combo = self.settings_ui.themeCombo
        combo.blockSignals(True)
        combo.clear()
        names = {"light": self.tr("Light"), "dark": self.tr("Dark")}
        for theme in available_themes():
            combo.addItem(names.get(theme.id, theme.name), theme.id)
        index = combo.findData(selected)
        combo.setCurrentIndex(index if index >= 0 else combo.findData(DEFAULT_THEME))
        combo.blockSignals(False)
        self._update_theme_buttons()

    def _selected_theme(self) -> Theme:
        theme_id = self.settings_ui.themeCombo.currentData()
        return next(t for t in available_themes() if t.id == theme_id)

    def _update_theme_buttons(self) -> None:
        # the built-in themes are fixed; copy one with New theme to change it
        theme = self._selected_theme()
        self.theme_preview.set_theme(theme)
        self.settings_ui.editThemeButton.setEnabled(not theme.builtin)
        # the themes that come with the app can be edited, but they stay
        self.settings_ui.deleteThemeButton.setEnabled(can_delete_theme(theme.id))

    def _edit_theme_dialog(self, theme: Theme, *, new: bool) -> Theme | None:
        editor = ThemeEditor(
            self,
            name=self.tr("My theme") if new else theme.name,
            base=theme.base,
            tokens=theme_tokens(theme),
            new=new,
            opacity=theme_opacity(theme),
        )
        if editor.exec() != QDialog.DialogCode.Accepted:
            return None
        name, base, tokens = editor.values()
        return save_custom_theme(
            name,
            base,
            tokens,
            None if new else theme.id,
            opacity=editor.opacity_values(),
        )

    def _new_theme(self) -> None:
        """Start a new theme from the selected one."""
        saved = self._edit_theme_dialog(self._selected_theme(), new=True)
        if saved is not None:
            logger.info("Created theme %s", saved.id)
            self._fill_theme_combo(saved.id)

    def _edit_theme(self) -> None:
        theme = self._selected_theme()
        saved = self._edit_theme_dialog(theme, new=False)
        if saved is not None:
            logger.info("Edited theme %s", saved.id)
            self._fill_theme_combo(saved.id)
            if self.settings.theme == saved.id:
                self._apply_theme()  # the theme in use changed: show it now

    def _delete_theme(self) -> None:
        """Delete the selected custom theme after asking; if it was the one in
        use, go back to the default theme."""
        theme = self._selected_theme()
        if not can_delete_theme(theme.id):
            return
        question = self.tr("Delete the theme {name}?").format(name=theme.name)
        if not self._confirm(self.tr("Delete theme"), question, self.tr("Delete")):
            return
        try:
            delete_custom_theme(theme.id)
        except OSError as error:
            self._show_write_error(str(error))
            return
        logger.info("Deleted theme %s", theme.id)
        in_use = self.settings.theme == theme.id
        if in_use:
            self.settings.theme = DEFAULT_THEME
            self._save_settings()
        self._fill_theme_combo(self.settings.theme)
        if in_use:
            self._apply_theme()

    def _open_themes_folder(self) -> None:
        themes_directory().mkdir(parents=True, exist_ok=True)
        QDesktopServices.openUrl(QUrl.fromLocalFile(str(themes_directory())))

    def _clear_cache(self) -> None:
        """Forget what was loaded and the sign-in of every cluster; pages load
        again, and the sign-in runs again, the next time they are needed."""
        logger.info("Clearing the cache")
        forget_clients()
        self._answers.clear()
        self._permissions.clear()
        self._overviews.clear()
        self._workloads_overviews.clear()
        self._overview = None
        self._workloads_overview = None
        self._shown_key = None
        self._overview_context = None
        self._workloads_overview_context = None
        self.settings_ui.noticeLabel.setText(
            self.tr("Cache cleared. Everything loads again the next time it is needed.")
        )

    def _open_log_folder(self) -> None:
        directory = log_directory()
        directory.mkdir(parents=True, exist_ok=True)
        QDesktopServices.openUrl(QUrl.fromLocalFile(str(directory)))

    def _show_saved(self) -> None:
        """Tell the save button worked: it shows a tick for a moment."""
        button = self.settings_ui.saveButton
        color = themed("#ffffff", text=True)
        button.setIcon(check_icon(color))
        button.setToolTip(self.tr("Saved"))
        button.setStyleSheet(DONE_STYLE)
        QTimer.singleShot(1500, self._show_save_again)

    def _show_save_again(self) -> None:
        button = self.settings_ui.saveButton
        button.setStyleSheet("")
        button.setIcon(save_icon(themed("#ffffff", text=True)))
        button.setToolTip(QCoreApplication.translate("SettingsPage", "Save changes"))

    def _save_preferences(self) -> None:
        form = self.settings_ui
        commands = self._login_commands_from_form()
        if commands is None:
            return  # nothing is saved until every command is valid
        if not self._save_extension_sections():
            return  # nor until every section of an extension agrees
        keys = self._shortcuts_from_form()
        if keys is None:
            return  # nor while two shortcuts share a key
        files = [
            form.kubeconfigList.item(row).text()
            for row in range(form.kubeconfigList.count())
        ]
        files_changed = files != self.settings.kubeconfig_files
        self.settings.kubeconfig_files = files
        self.settings.sign_in_commands = commands
        self.settings.terminal = self._chosen_terminal()
        self.settings.shortcuts = keys
        self._apply_shortcuts()
        self._apply_cluster_settings()
        table = form.contextsTable
        aliases = self.settings.context_aliases
        if self._contexts:
            edited = {
                context: self._cell_text(table.item(row, 1))
                for row, context in enumerate(self._contexts)
            }
            kept = {c: a for c, a in aliases.items() if c not in edited}
            given = {  # the name it has anyway is not an alias
                c: a for c, a in edited.items() if a != default_context_name(c)
            }
            self.settings.set_context_aliases({**kept, **given})
            namespaces = {
                context: self._cell_text(table.item(row, 2)).strip()
                for row, context in enumerate(self._contexts)
            }
            self.settings.set_default_namespaces(
                {
                    **{
                        c: n
                        for c, n in self.settings.context_namespaces.items()
                        if c not in namespaces
                    },
                    **namespaces,
                }
            )
            off = {
                context
                for row, context in enumerate(self._contexts)
                if not self._connected_box(row).isChecked()
            }
            self.settings.set_disabled_contexts(
                off | {c for c in self.settings.disabled_contexts if c not in edited}
            )
        previous_language = self.settings.language
        previous_theme = self.settings.theme
        self.settings.language = form.languageCombo.currentData()
        self.settings.theme = form.themeCombo.currentData()
        self.settings.timezone = form.timezoneCombo.currentData()
        set_timezone(self.settings.timezone)
        self.settings.remember_last_context = form.rememberCheck.isChecked()
        if self.settings.remember_last_context:
            self.settings.last_context = self._context()
        was_checking = self.settings.check_updates
        self.settings.check_updates = form.updatesCheck.isChecked()
        if self.settings.check_updates and not was_checking:
            self.check_updates()
        self.settings.run_in_background = form.backgroundCheck.isChecked()
        self.settings.tray_icon = form.trayIconCombo.currentData()
        was_size = self.settings.text_size
        self.settings.text_size = form.textSizeCombo.currentData()
        if self.settings.text_size != was_size:
            apply_text_size(
                cast(QApplication, QApplication.instance()), self.settings.text_size
            )
            self._apply_style()  # the sizes written in the style sheet follow
            self._render_cluster_info()  # its cells took their height with the old size
        self.settings.animations = form.animationsCheck.isChecked()
        self.settings.welcome_dismissed = not form.welcomeCheck.isChecked()
        motion.ENABLED = self.settings.animations
        self._sync_tray()
        self.settings.system_title_bar = form.titleBarCheck.isChecked()
        self._frame.set_custom(not self.settings.system_title_bar)
        frames(
            cast(QObject, QApplication.instance())
        ).custom = not self.settings.system_title_bar
        was_writing = self.settings.write_mode
        self.settings.write_mode = form.writeModeCheck.isChecked()
        if self.settings.write_mode != was_writing:
            logger.info("Write mode %s", "on" if self.settings.write_mode else "off")
            self._show_access_note()
            self._apply_view_buttons()
            self._apply_checks()
            self.extension_host.events.emit(
                WRITE_MODE_CHANGED, write_mode=self.settings.write_mode
            )
        was_debugging = self.settings.debug_logging
        self.settings.debug_logging = form.debugCheck.isChecked()
        self._save_settings()
        if self.settings.debug_logging != was_debugging:
            configure_logging(to_file=self.settings.debug_logging)
            logger.info("Debug mode %s", "on" if self.settings.debug_logging else "off")
        logger.info("Settings saved")
        before = self._context()
        self._fill_contexts(before)
        if self._context() != before:  # the one in use was disconnected
            self._context_changed()
            self.refresh()
        self._apply_connections()
        if self.settings.language != previous_language:
            apply_language(self.settings.language)
            self.extension_host.events.emit(
                LANGUAGE_CHANGED, language=self.settings.language
            )
        if self.settings.theme != previous_theme:
            logger.info("Theme changed to %s", self.settings.theme)
            self._apply_theme()
        form.noticeLabel.setText("")
        self._show_saved()
        if files_changed:
            self._load_contexts()  # the contexts come from other files now

    def showEvent(self, event: QShowEvent) -> None:
        super().showEvent(event)
        if not self._shown_once:  # the window rises into place the first time
            self._shown_once = True
            central = self.centralWidget()
            assert central is not None
            motion.slide_up(central)
        name_icon_buttons(self)
        self._sync_presence()

    def hideEvent(self, event: QHideEvent) -> None:
        super().hideEvent(event)
        self._sync_presence()

    def changeEvent(self, event: QEvent) -> None:
        if event.type() == QEvent.Type.LanguageChange and hasattr(self, "ui"):
            self._retranslate()
        elif event.type() == QEvent.Type.WindowStateChange and hasattr(self, "_frame"):
            self._frame.refresh()
            super().changeEvent(event)
            self._sync_presence()
            return
        elif (
            event.type() == QEvent.Type.ActivationChange
            and self.isActiveWindow()
            and hasattr(self, "extension_pages")
        ):
            self._sync_aws_menu()  # an SSO sign-in may have been made meanwhile
        super().changeEvent(event)

    def _show_access_note(self) -> None:
        """The note at the foot of the side menu: read-only, or the write
        mode."""
        if self.settings.write_mode:
            note = self.tr("WRITE MODE\nActions that change the cluster are on")
        else:
            note = QCoreApplication.translate(
                "MainWindow", "SECURE ACCESS\nResources in read-only mode"
            )
        self.ui.sidebarNote.setText(note)  # the badge in the footer says it now
        self.ui.sidebarNote.hide()
        self.ui.sidebarRule.hide()
        self._show_access_badge(note)

    def _choose_access(self) -> None:
        """The badge was clicked: go to the Settings, to the choice between
        read-only and the write mode, and show which it is."""
        self._show_page(2)
        self._show_settings_section(0)  # General, where the write mode is
        form = self.settings_ui
        check = form.writeModeCheck
        form.settingsScroll.ensureWidgetVisible(check)
        check.setFocus()
        QTimer.singleShot(0, lambda: pulse(check, ACCESS_PULSE, 4))

    def _show_access_badge(self, note: str) -> None:
        """The badge in the footer: the access the app has to the clusters, so
        it is seen on every page and not only at the foot of the side menu."""
        writing = self.settings.write_mode
        if writing:
            text = self.tr("Write mode")
            tone = QColor(themed("#985415"))
        else:
            text = self.tr("Read-only")
            tone = QColor("#2f9e5b")
        self.access_badge.show_access(text, tone, writing, note.replace("\n", ": "))

    def _restore_designed_headers(self) -> None:
        """Give the table the columns and headers its layout has, which the
        generated retranslation sets one by one; a list with fewer columns, or
        none of its own headers, would make it fail.

        The columns of the list on screen are drawn again right after.
        """
        if self.table.columnCount() < DESIGNED_COLUMNS:
            self.table.setColumnCount(DESIGNED_COLUMNS)
        for column in range(DESIGNED_COLUMNS):
            if self.table.horizontalHeaderItem(column) is None:
                self.table.setHorizontalHeaderItem(column, QTableWidgetItem())

    def _name_the_menu_entries(self) -> None:
        """Give each entry of the side menu its whole name as a tip, since a
        long one does not fit when the menu is narrow."""
        for button in self._nav_views.values():
            button.setToolTip(button.text())

    def _retranslate(self) -> None:
        """Re-apply every visible text after the translator changed."""
        self._restore_designed_headers()
        self.ui.retranslateUi(self)
        self._name_the_menu_entries()
        self._fit_sidebar()  # the names changed with the language
        self._show_access_note()
        self.search_case_button.setToolTip(self.tr("Match case"))
        self.search_regex_button.setToolTip(self.tr("Regular expression"))
        self.viewer_ui.retranslateUi(self.ui.viewerHost)
        self._show_version()
        self.overview_ui.retranslateUi(self.ui.overviewHost)
        self._render_cluster_info()
        self.settings_ui.retranslateUi(self.ui.settingsHost)
        self.workloads_ui.retranslateUi(self.ui.workloadsOverviewHost)
        self.forwards_ui.retranslateUi(self.ui.forwardsHost)
        self._render_forwards()
        if self._workloads_overview is not None:
            self._render_workloads_overview(self._workloads_overview)
        if self.pages.currentIndex() == 2:
            self._load_settings_form()
        self._apply_page_titles()
        self._render_pinned()
        if self.namespace_combo.count():
            self.namespace_combo.setItemText(0, self.tr("All namespaces"))
        self._apply_view_columns()
        self._render_rows()
        if self._overview is not None:
            self._render_overview(self._overview)
        else:
            self._reset_overview()
        if self._status_message is not None:
            self.status_label.setText(self._status_message())

    def _banner_words(self) -> tuple[str, str]:
        return self.tr("Details"), self.tr("Hide")

    def _banner_text(self, message: str) -> str:
        """The line of a banner for an error of the cluster, the AWS CLI or
        kubectl: what the user may not do when it is a permission, else the
        title and the hint of the error."""
        if is_forbidden(message):
            action = forbidden_action(message)
            if action:
                return self.tr(
                    "Your user is not allowed to {action}. "
                    "Ask your cluster admin for access."
                ).format(action=action)
            return self.tr(
                "Your user is not allowed to do this. "
                "Ask your cluster admin for access."
            )
        info = describe_error(message)
        return f"{info.title}. {info.hint}" if info.hint else info.title

    def _tell_extensions(
        self,
        level: str,
        title: str,
        message: str,
        key: str,
        repeat: bool,
        about_context: bool = True,
    ) -> None:
        """Tell the extensions about an error, a warning or an update, for the
        ones that list them; `repeat` says whether the same `key` happening
        again counts, and the notice is about the context in use unless
        `about_context` is off (a new version is about none)."""
        context = self._context() if about_context else ""
        self.extension_host.events.emit(
            NOTIFICATION,
            level=level,
            title=title,
            message=message,
            key=key,
            repeat=repeat,
            context=context,
        )

    def _show_error_banner(self, message: str, retry: bool = False) -> None:
        """Show an error of the cluster, the AWS CLI or kubectl in the banner
        at the top of the window, with the original text one click away, and a
        button to try again when `retry` (a list that failed to load)."""
        self._check_shown = ""  # an error took the banner: it is not a check
        text = self._banner_text(message)
        self.error_banner.show_error(text, message.strip(), self._banner_words(), retry)
        if is_auth_error(message):
            return  # not signed in: the banner says it, and that is enough
        self._tell_extensions(
            "error", text, message.strip(), f"error:{self._context()}:{text}", True
        )

    def _hide_permission_banner(self) -> None:
        self.error_banner.dismiss()

    def show_welcome(self) -> None:
        """Greet the person on opening the app with a page over the middle of
        the window, unless they asked never to see it again; after an update it
        comes whatever they asked, and says what is new."""
        previous = self.settings.last_seen_version
        updated = bool(previous) and previous != __version__
        self.settings.last_seen_version = __version__
        self._save_settings()
        if self.settings.welcome_dismissed and not updated:
            return
        if not updated:
            previous = ""
        text = read_changelog()
        released = [
            one for one in parse_changelog(text or "") if one.name != "Unreleased"
        ]
        # what changed since the version they had, or else the latest release
        news = news_since(released, previous, __version__) or released[:1]
        central = self.centralWidget()
        assert central is not None
        page = WelcomePage(central, str(LOGO_PATH), __version__, news, previous)
        page.closed.connect(self._close_welcome)
        page.changelog_requested.connect(self._show_changelog)
        self._welcome = page
        self._welcome_overlay = Overlay(central, page, self._shell_rect)
        page.show()

    def _shell_rect(self) -> QRect:
        """Where the side menu and the pages are: between the top bar and the
        footer."""
        return self.ui.shell.geometry()

    def _close_welcome(self, never: bool) -> None:
        """The person is done with the welcome page; never again if they said
        so."""
        if never:
            self.settings.welcome_dismissed = True
            self._save_settings()
        page, self._welcome = self._welcome, None
        if page is not None:
            page.hide()
            page.deleteLater()

    def _show_action_error(self, message: str) -> None:
        self._load_ok = False
        if self._close_when_worker_stops:
            return  # the window is closing; the cancelled request is no news
        self._show_error_banner(message)

    def _show_error(self, message: str) -> None:
        self._load_ok = False
        logger.info("Refresh failed: %s", first_line(message))
        if is_auth_error(message):
            self._check_login()
        self._show_health_error(message)
        self._show_error_banner(message, retry=True)
        self._workloads = []
        self._pods = []
        self._resources = []
        self._shown_key = None
        self._set_status(lambda: self._error_line(message))
        self.status_label.setToolTip(describe_error(message).details)
        self.table.setRowCount(0)
        self._filter_rows()

    def _refresh_finished(self, worker: RefreshWorker | None = None) -> None:
        if worker in self._retired:
            self._retired.remove(worker)
        self._sync_loading()
        self._finish_deferred_close()

    def _restore_geometry(self) -> None:
        """Open at the size and place the window had when it was last
        closed."""
        saved = self.settings.window_geometry
        if saved and not self.restoreGeometry(QByteArray.fromBase64(saved.encode())):
            logger.debug("The saved window geometry was not usable")

    def _remember_geometry(self) -> None:
        self.settings.window_geometry = bytes(
            self.saveGeometry().toBase64().data()
        ).decode()
        self._save_settings()

    def _sync_tray(self) -> None:
        """Show the tray icon while the setting is on and the desktop has a
        system tray; without one the window must still close for real."""
        wanted = (
            self.settings.run_in_background and QSystemTrayIcon.isSystemTrayAvailable()
        )
        if wanted and self._tray is None:
            tray = QSystemTrayIcon(_tray_icon(self.settings.tray_icon), self)
            tray.setToolTip("KubeScope")
            menu = QMenu(self)
            menu.addAction(self.tr("Show KubeScope"), self.bring_to_front)
            menu.addSeparator()
            menu.addAction(self.tr("About KubeScope"), self._show_about)
            menu.addAction(self.tr("Preferences"), self._show_preferences)
            menu.addAction(self.tr("Check for updates"), self._check_updates_from_tray)
            menu.addSeparator()
            menu.addAction(self.tr("Quit"), self._quit)
            tray.setContextMenu(menu)
            tray.activated.connect(self._tray_activated)
            QApplication.styleHints().colorSchemeChanged.connect(
                lambda _scheme: tray.setIcon(_tray_icon(self.settings.tray_icon))
            )
            tray.messageClicked.connect(self._message_clicked)
            tray.show()
            self._tray = tray
            if self._notice_tray is not None:  # this one carries the notices now
                self._notice_tray.hide()
                self._notice_tray.deleteLater()
                self._notice_tray = None
        elif not wanted and self._tray is not None:
            self._tray.hide()
            self._tray.deleteLater()
            self._tray = None
        for shown in (self._tray, self._notice_tray):
            if shown is not None:
                shown.setIcon(_tray_icon(self.settings.tray_icon))
        QApplication.setQuitOnLastWindowClosed(self._tray is None)

    def _tray_activated(self, reason: QSystemTrayIcon.ActivationReason) -> None:
        if reason == QSystemTrayIcon.ActivationReason.Trigger:
            if self.isVisible():
                self.hide()
            else:
                self.bring_to_front()

    def bring_to_front(self) -> None:
        self.showNormal()
        self.raise_()
        self.activateWindow()

    def _show_about(self) -> None:
        box = QMessageBox(self)
        box.setIconPixmap(QPixmap(str(LOGO_PATH)).scaledToWidth(56))
        box.setWindowTitle(self.tr("About KubeScope"))
        box.setText(f"KubeScope {__version__}")
        box.setInformativeText(
            "Copyright © 2026 DCO Tecnologia\n\n"
            + self.tr(
                "KubeScope is free and open source software, released under the "
                'MIT License. It is provided "as is", without warranty of any '
                "kind."
            )
            + "\n\n"
            + self.tr(
                "It is built with Qt for Python (PySide6) and Qt, under the "
                "LGPL-3.0. The licenses of the other libraries it uses are in the "
                "third-party notices."
            )
            + "\n\n"
            + self.tr(
                "Kubernetes is a registered trademark of The Linux Foundation. "
                "KubeScope is an independent project, not affiliated with or "
                "endorsed by it."
            )
        )
        github = box.addButton(
            self.tr("Open on GitHub"), QMessageBox.ButtonRole.AcceptRole
        )
        license_button = box.addButton(
            self.tr("License"), QMessageBox.ButtonRole.AcceptRole
        )
        notices = box.addButton(
            self.tr("Third-party notices"), QMessageBox.ButtonRole.AcceptRole
        )
        box.addButton(self.tr("Close"), QMessageBox.ButtonRole.RejectRole)
        box.setDefaultButton(github)
        self._style_box_buttons(box)
        box.exec()
        if box.clickedButton() is github:
            QDesktopServices.openUrl(QUrl(PROJECT_URL))
        elif box.clickedButton() is license_button:
            self._open_license()
        elif box.clickedButton() is notices:
            self._show_notices()

    def _show_preferences(self) -> None:
        self.bring_to_front()
        self._show_page(2)

    def _check_updates_from_tray(self) -> None:
        self.bring_to_front()
        self.check_updates_by_hand()

    def _quit(self) -> None:
        """Quit for real, which closing the window does not while it lives in
        the tray."""
        self._quitting = True
        QApplication.setQuitOnLastWindowClosed(True)
        self.close()
        # closing a window that is already hidden in the tray does not end the
        # app on Windows, as hiding a visible one does; and with requests still
        # running it quits when the last one is done
        if not self._close_when_worker_stops:
            QApplication.quit()

    def closeEvent(self, event: QCloseEvent) -> None:
        self._remember_geometry()
        if self._tray is None or self._quitting:
            self.extension_host.events.emit(SHUTDOWN)
            if self._extension_loader is not None:
                self._extension_loader.unload_all()
        if self._tray is not None and not self._quitting:
            logger.info("Closing to the system tray")
            self.hide()
            event.ignore()
            return
        self.forward_runner.stop_all()  # the forwards end with the app
        self.forward_runner.wait()
        refresh_running = self._refresh_running()
        actions_running = any(worker.isRunning() for worker in self._action_workers)
        if refresh_running or actions_running:
            logger.info("Closing while requests are running; stopping them")
            # Stop the cluster requests and the cloud CLIs so the workers return at
            # once, hide the window so closing feels instant, and quit when the
            # last one is done.
            self._close_when_worker_stops = True
            QApplication.setQuitOnLastWindowClosed(False)
            cancel_running()
            self.hide()
            event.ignore()
            return
        super().closeEvent(event)
