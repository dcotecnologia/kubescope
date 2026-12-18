import os
import time

os.environ.setdefault("QT_QPA_PLATFORM", "offscreen")

from kubescope.sdk.models import ClusterOverview, NodeInfo, PodInfo, Workload
from PySide6.QtCore import Qt
from PySide6.QtGui import QAction
from PySide6.QtWidgets import QApplication, QTableWidgetItem, QWidget

from kubescope import theme
from kubescope import window as window_module
from kubescope.utils import log_view
from kubescope.views import motion
from kubescope.views.container_states import LINK_ROLE
from kubescope.views.detail_tab import CollapsibleSection, DetailTab, linked_secrets
from kubescope.views.log_tab import LogTab
from kubescope.views.theme_preview import ThemePreview
from tests.qt import cell, present, tab_at

application = QApplication.instance() or QApplication([])


def _inline_actions(_self, operation, on_success, *arguments, **_kwargs) -> None:
    """Stand-in for _run_action: only the kubeconfig read runs, and at once, so
    a test sees the contexts right after building the window."""
    if operation is window_module.list_contexts:
        on_success(operation(*arguments))


def test_workload_actions_dispatch_and_follow_visible_selection(monkeypatch) -> None:
    monkeypatch.setattr(window_module, "list_contexts", lambda: ([], None))
    window = window_module.WorkloadWindow()
    workload = Workload("arquitteh", "Deployment", "api", 1, 1, "1h")
    window._workloads = [workload]
    window.table.setRowCount(1)
    window.table.setItem(0, 0, QTableWidgetItem(workload.name))
    window.table.selectRow(0)

    dispatched = []

    def capture_action(operation, _callback, *arguments) -> None:
        dispatched.append((operation.__name__, arguments))

    monkeypatch.setattr(window, "_run_action", capture_action)
    window.pods_button.click()
    window.details_button.click()
    window.logs_button.click()

    assert [operation for operation, _arguments in dispatched] == [
        "get_workload_pods",
        "get_resource_details",
        "get_workload_pods",
    ]
    assert dispatched[1][1] == ("", "Deployment", "arquitteh", "api")

    window.search_input.setText("no-match")

    assert window.table.isRowHidden(0)
    assert all(
        not button.isEnabled()
        for button in (window.pods_button, window.details_button, window.logs_button)
    )
    window.close()


def _overview() -> ClusterOverview:
    node = NodeInfo(
        name="node-a",
        ready=True,
        roles="worker",
        version="v1.30.0",
        age="3d",
        cpu_allocatable=4.0,
        memory_allocatable=8 * 2**30,
        pods_allocatable=50,
        pods_running=10,
        cpu_requests=3.0,
        memory_requests=2 * 2**30,
    )
    return ClusterOverview(
        nodes=(node,),
        namespaces=4,
        deployments=7,
        statefulsets=1,
        daemonsets=2,
        pods_total=12,
        pods_running=10,
        pods_pending=1,
        pods_failed=1,
    )


def test_overview_page_shows_cluster_totals(monkeypatch) -> None:
    monkeypatch.setattr(window_module, "list_contexts", lambda: ([], None))
    requested: list = []
    monkeypatch.setattr(window_module.WorkloadWindow, "refresh", lambda *_a: None)
    monkeypatch.setattr(
        window_module.WorkloadWindow,
        "_run_action",
        lambda _self, _operation, _ok, *args, **_kw: requested.append(args),
    )
    window = window_module.WorkloadWindow()
    window.context_combo.addItem("prod")
    page = window.overview_ui

    monkeypatch.setattr(motion, "COUNT_MS", 40)
    window._show_overview("prod", _overview())

    assert window.pages.currentIndex() == 0
    deadline = time.monotonic() + 3
    while page.cpuBar.value() != 75 and time.monotonic() < deadline:
        application.processEvents()  # the bar and the numbers grow to their values
        time.sleep(0.005)
    for _ in range(20):
        application.processEvents()
        time.sleep(0.005)
    assert page.nodesValue.text() == "1 / 1"
    assert page.podsValue.text() == "10 / 50"
    assert page.cpuValue.text() == "3.0 / 4.0"
    assert page.memValue.text() == "2.0 GiB / 8.0 GiB"
    assert page.cpuBar.value() == 75
    assert page.cpuBar.property("level") == "warn"
    assert page.deploymentsValue.text() == "7"
    assert window.nodes_table.rowCount() == 0  # the nodes live under Node Groups
    assert "metrics-server" in page.noticeLabel.text()
    window.close()


def test_node_groups_view_shows_the_nodes_too(monkeypatch) -> None:
    monkeypatch.setattr(window_module, "list_contexts", lambda: ([], None))
    monkeypatch.setattr(window_module.WorkloadWindow, "refresh", lambda *_a: None)
    ran: list = []
    monkeypatch.setattr(
        window_module.WorkloadWindow,
        "_run_action",
        lambda _self, operation, ok, *args, **kw: ran.append((operation, ok, kw)),
    )
    window = window_module.WorkloadWindow()
    window.context_combo.addItem("prod")
    window._open_list_view("nodegroups")
    assert not window.nodes_table.isHidden() and not window.nodes_heading.isHidden()

    window._show_resources([], [])
    operation, show, options = ran[-1]
    assert operation.__name__ == "get_cluster_overview"
    show(_overview())
    assert window.nodes_table.rowCount() == 1
    assert cell(window.nodes_table, 0, 0).text() == "node-a"
    assert cell(window.nodes_table, 0, 1).text() == "Ready"
    assert cell(window.nodes_table, 0, 0).data(LINK_ROLE) == ("Node", "", "node-a")

    window._show_nodes("other", ClusterOverview())  # a stale answer is ignored
    assert window.nodes_table.rowCount() == 1
    options["on_error"]("denied")  # unreadable: the table stays as it was
    assert window.nodes_table.rowCount() == 1

    window._open_list_view("services")
    assert window.nodes_table.isHidden() and window.nodes_heading.isHidden()
    window._show_nodes("prod", ClusterOverview())  # the list was closed meanwhile
    assert window.nodes_table.rowCount() == 1
    window.close()


def test_navigation_switches_pages_and_loads_overview(monkeypatch) -> None:
    monkeypatch.setattr(window_module, "list_contexts", lambda: ([], None))
    requested: list = []
    monkeypatch.setattr(window_module.WorkloadWindow, "refresh", lambda *_a: None)
    monkeypatch.setattr(
        window_module.WorkloadWindow,
        "_run_action",
        lambda _self, operation, _ok, *args, **_kw: (
            requested.append(args)
            if operation.__name__ == "get_cluster_overview"
            else None  # the login check runs too; it has its own tests
        ),
    )
    window = window_module.WorkloadWindow()
    window.context_combo.addItem("prod")
    assert requested == [("prod",)]  # selecting a context loads the overview
    window._overview_context = "prod"
    window._overview_busy = False
    requested.clear()

    window.nav_deployments.click()
    assert window.pages.currentIndex() == 1
    assert window.ui.pageTitle.text() == "Workloads: Deployments"
    assert requested == []

    window.nav_overview.click()
    assert window.pages.currentIndex() == 0
    assert window.ui.pageTitle.text() == "Monitoring: Overview"
    assert requested == []  # already loaded for this context

    window.context_combo.addItem("staging")
    window.context_combo.setCurrentText("staging")
    assert requested[-1] == ("staging",)
    window.close()


def test_context_aliases_show_in_combo_but_actions_use_real_name(
    monkeypatch, tmp_path
) -> None:
    from kubescope.settings import Settings

    settings = Settings(tmp_path / "settings.json")
    settings.set_context_aliases({"arn:aws:eks:prod": "Production"})
    monkeypatch.setattr(
        window_module,
        "list_contexts",
        lambda: (["arn:aws:eks:prod", "dev"], "dev"),
    )
    monkeypatch.setattr(window_module.WorkloadWindow, "refresh", lambda *_a: None)
    monkeypatch.setattr(window_module.WorkloadWindow, "_run_action", _inline_actions)

    window = window_module.WorkloadWindow(settings)
    window.context_combo.setCurrentIndex(1)  # listed by the name on screen

    assert window.context_combo.itemText(0) == "dev"
    assert window.context_combo.itemText(1) == "Production"
    assert window._context() == "arn:aws:eks:prod"
    window.close()


def test_last_context_is_remembered_and_restored(monkeypatch, tmp_path) -> None:
    from kubescope.settings import Settings

    path = tmp_path / "settings.json"
    monkeypatch.setattr(window_module, "list_contexts", lambda: (["a", "b"], "a"))
    monkeypatch.setattr(window_module.WorkloadWindow, "refresh", lambda *_a: None)
    monkeypatch.setattr(window_module.WorkloadWindow, "_run_action", _inline_actions)
    first = window_module.WorkloadWindow(Settings(path))
    first.context_combo.setCurrentIndex(1)
    first.close()

    second = window_module.WorkloadWindow(Settings(path))

    assert second._context() == "b"
    second.close()


def test_settings_page_saves_preferences_and_switches_language(
    monkeypatch, tmp_path
) -> None:
    from kubescope import i18n
    from kubescope.settings import Settings

    path = tmp_path / "settings.json"
    monkeypatch.setattr(window_module, "list_contexts", lambda: (["prod"], "prod"))
    monkeypatch.setattr(window_module.WorkloadWindow, "refresh", lambda *_a: None)
    monkeypatch.setattr(window_module.WorkloadWindow, "_run_action", _inline_actions)
    window = window_module.WorkloadWindow(Settings(path))
    try:
        window.ui.settingsButton.click()
        form = window.settings_ui
        assert window.pages.currentIndex() == 2
        assert window.ui.pageTitle.text() == "Settings"
        assert form.contextsTable.rowCount() == 1

        cell(form.contextsTable, 0, 1).setText("Prod ✓")
        form.languageCombo.setCurrentIndex(form.languageCombo.findData("pt_BR"))
        form.saveButton.click()
        application.processEvents()  # Qt delivers LanguageChange via the event loop

        assert window.context_combo.itemText(0) == "Prod ✓"
        assert window.ui.pageTitle.text() == "Configurações"
        assert window.nav_overview.text() == "Cluster"
        saved = Settings(path)
        assert saved.language == "pt_BR"
        assert saved.context_aliases == {"prod": "Prod ✓"}
    finally:
        i18n.apply_language("en")
        window.close()


def test_portuguese_translation_is_bundled() -> None:
    from PySide6.QtCore import QCoreApplication

    from kubescope import i18n

    assert i18n.resolve_language("pt_BR") == "pt_BR"
    assert i18n.resolve_language("pt") == "pt_BR"  # a choice of an older version
    assert i18n.resolve_language("xx") in i18n.available_languages()
    try:
        assert i18n.apply_language("pt_BR") == "pt_BR"
        assert QCoreApplication.translate("MainWindow", "Refresh") == "Atualizar"
    finally:
        i18n.apply_language("en")
    assert QCoreApplication.translate("MainWindow", "Refresh") == "Refresh"


def test_every_new_language_is_bundled_and_arabic_mirrors_the_layout() -> None:
    from PySide6.QtCore import QCoreApplication, Qt
    from PySide6.QtWidgets import QApplication

    from kubescope import i18n

    expected = {
        "es": "Actualizar",
        "it": "Aggiorna",
        "fr": "Actualiser",
        "zh": "刷新",
        "ja": "更新",
        "ar": "تحديث",
        "ko": "새로 고침",
        "de": "Aktualisieren",
        "tr": "Yenile",
        "id": "Segarkan",
        "pl": "Odśwież",
        "vi": "Làm mới",
        "nl": "Verversen",
        "zh_TW": "重新整理",
        "uk": "Оновити",
        "he": "רענן",
        "fa": "تازه‌سازی",
        "th": "รีเฟรช",
    }
    try:
        for code, text in expected.items():
            assert i18n.apply_language(code) == code
            assert QCoreApplication.translate("MainWindow", "Refresh") == text
            direction = QApplication.layoutDirection()
            assert (direction == Qt.LayoutDirection.RightToLeft) == (
                code in ("ar", "he", "fa")
            )
    finally:
        i18n.apply_language("en")
    assert QApplication.layoutDirection() == Qt.LayoutDirection.LeftToRight


def test_log_tab_drops_ansi_color_codes() -> None:
    tab = LogTab(
        "ctx", PodInfo("default", "api-1", "Running", 1, 1, "1d", ("app",)), "app"
    )
    tab.set_logs("\x1b[37m13/10/2026\x1b[0m - \x1b[1;37mINFO\x1b[0m - up")
    assert tab.ui.logText.toPlainText() == "13/10/2026 - INFO - up"
    tab.set_logs("\x1b[0m")  # nothing but codes counts as no lines
    assert tab.ui.logText.toPlainText() == "No log lines returned."


def test_details_and_logs_open_as_closable_tabs(monkeypatch) -> None:
    monkeypatch.setattr(window_module, "list_contexts", lambda: ([], None))
    window = window_module.WorkloadWindow()
    assert not window.ui.pinnedBar.isVisibleTo(window)
    assert window.viewer_tabs.count() == 0

    window._show_json_dialog("Deployment: api", {"kind": "Deployment"})
    pod = PodInfo("default", "api-1", "Running", 1, 1, "1d", ("app",))
    window._show_logs_dialog(pod, "app", "line 1\nline 2")

    assert window.pages.currentIndex() == 3
    assert window.ui.pinnedBar.isVisibleTo(window)
    assert len(window._pinned_buttons) == 2
    assert window._pinned_buttons[1].text() == "Logs: api-1 / app"
    assert window._pinned_buttons[1].isChecked()
    window._pinned_buttons[0].click()  # a tab of the top bar shows its page
    assert window.viewer_tabs.currentIndex() == 0
    assert window.viewer_tabs.count() == 2
    assert window.ui.pageTitle.text() == "Details: Deployment / api"
    window._pinned_buttons[1].click()
    assert window.ui.pageTitle.text() == "Logs: api-1 / app"
    window._pinned_buttons[0].click()
    assert window.viewer_tabs.tabText(0) == "Deployment: api"
    assert window.viewer_tabs.tabText(1) == "Logs: api-1 / app"
    assert (
        tab_at(window.viewer_tabs, 1, LogTab).ui.logText.toPlainText()
        == "line 1\nline 2"
    )
    detail = window.viewer_tabs.widget(0)
    assert isinstance(detail, DetailTab)
    assert detail.editor.isReadOnly()

    window.viewer_tabs.tabCloseRequested.emit(0)
    assert window.viewer_tabs.count() == 1
    assert window.pages.currentIndex() == 3
    window.viewer_tabs.tabCloseRequested.emit(0)
    assert window.viewer_tabs.count() == 0
    assert not window.ui.pinnedBar.isVisibleTo(window)
    assert window.pages.currentIndex() == 1  # back to the workloads list
    window.close()


def test_single_pod_and_container_skip_the_choice_prompts(monkeypatch) -> None:
    monkeypatch.setattr(window_module, "list_contexts", lambda: ([], None))
    window = window_module.WorkloadWindow()
    dispatched = []
    monkeypatch.setattr(
        window,
        "_run_action",
        lambda operation, _ok, *args, **_kw: dispatched.append((operation, args)),
    )

    def fail(*_args: object, **_kwargs: object) -> None:
        raise AssertionError("no prompt expected")

    monkeypatch.setattr(window, "_pick_item", fail)
    pod = PodInfo("default", "api-1", "Running", 1, 1, "1d", ("app",))

    window._choose_pod_for_logs("ctx", [pod])

    assert dispatched[0][0].__name__ == "get_pod_logs_to_open"
    assert dispatched[0][1] == ("ctx", "default", "api-1", "app")
    window.close()


def _open_log_tab(monkeypatch):
    monkeypatch.setattr(window_module, "list_contexts", lambda: ([], None))
    # selecting a context must not start real kubectl workers in tests
    monkeypatch.setattr(window_module.WorkloadWindow, "refresh", lambda *_a: None)
    monkeypatch.setattr(window_module.WorkloadWindow, "_run_action", _inline_actions)
    window = window_module.WorkloadWindow()
    window.context_combo.addItem("prod")
    window.context_combo.setCurrentIndex(0)
    pod = PodInfo("default", "api-1", "Running", 1, 1, "1d", ("app",))
    window._show_logs_dialog(pod, "app", "line 1")
    return window, tab_at(window.viewer_tabs, 0, LogTab)


def test_log_tab_refreshes_quietly_with_the_pods_context(monkeypatch) -> None:
    window, tab = _open_log_tab(monkeypatch)
    calls = []
    monkeypatch.setattr(
        window,
        "_run_action",
        lambda operation, ok, *args, **kw: calls.append((operation, ok, args, kw)),
    )

    window._refresh_log(tab, force=True)

    operation, ok, args, kwargs = calls[0]
    assert operation.__name__ == "get_pod_logs_of"
    assert args == ("prod", "default", "api-1", "app", "current", 500, None)
    assert kwargs["quiet"] is True  # no spinner every few seconds
    assert tab.busy
    window._refresh_log(tab, force=True)  # one request in flight at a time
    assert len(calls) == 1

    ok("line 1\nline 2")
    assert not tab.busy
    assert tab.ui.logText.toPlainText() == "line 1\nline 2"
    assert "Updated at" in tab.ui.logStatus.text()
    window.close()


def test_log_tab_does_not_poll_when_paused_or_hidden(monkeypatch) -> None:
    window, tab = _open_log_tab(monkeypatch)
    calls = []
    monkeypatch.setattr(window, "_run_action", lambda *a, **k: calls.append(a))

    window._refresh_log(tab)  # window is not shown: nothing on screen
    assert calls == []

    window.show()
    tab.ui.autoCheck.setChecked(False)
    window._refresh_log(tab)  # paused by the user
    assert calls == []

    tab.ui.autoCheck.setChecked(True)
    window._refresh_log(tab)
    assert len(calls) == 1

    window.nav_deployments.click()  # another page is visible now
    tab.busy = False
    window._refresh_log(tab)
    assert len(calls) == 1
    window.close()


def test_log_tab_keeps_scroll_position_unless_following_the_end(monkeypatch) -> None:
    window, tab = _open_log_tab(monkeypatch)
    window.resize(900, 500)
    window.show()
    lines = "\n".join(f"line {number}" for number in range(400))
    tab.set_logs(lines)
    scrollbar = tab.ui.logText.verticalScrollBar()
    application.processEvents()
    scrollbar.setValue(scrollbar.maximum())

    tab.set_logs(lines + "\nnew line")
    assert scrollbar.value() == scrollbar.maximum()  # was following the end

    scrollbar.setValue(10)
    tab.set_logs(lines + "\nnew line\nanother")
    assert scrollbar.value() == 10  # user scrolled up: do not jump

    tab.set_error("boom")
    assert "boom" in tab.ui.logStatus.text()
    window.close()


def test_log_tab_asks_only_for_the_lines_after_the_last_one(monkeypatch) -> None:
    window, tab = _open_log_tab(monkeypatch)
    calls = []
    monkeypatch.setattr(
        window,
        "_run_action",
        lambda operation, ok, *args, **kw: calls.append((ok, args)),
    )
    first = "2026-10-08T00:00:01Z one\n2026-10-08T00:00:02Z two"
    tab.set_logs(first)
    assert tab.last_time == "2026-10-08T00:00:02Z"

    window._refresh_log(tab, force=True)  # a button press reads it all again
    assert calls[-1][1] == ("prod", "default", "api-1", "app", "current", 500, None)
    calls[-1][0](first)
    assert tab.ui.logText.toPlainText() == first

    window._refresh_log(tab, force=True)
    calls[-1][0](first)
    tab.busy = False
    window.show()
    window._show_page(3)
    window.viewer_tabs.setCurrentWidget(tab)
    window._refresh_log(tab)
    ok, args = calls[-1]
    assert args == (
        "prod",
        "default",
        "api-1",
        "app",
        "current",
        500,
        "2026-10-08T00:00:02Z",
    )

    # the cluster repeats the last line it was given, then the new ones
    ok("2026-10-08T00:00:02Z two\n2026-10-08T00:00:03Z \x1b[0mthree\n\n")
    assert tab.ui.logText.toPlainText() == first + "\n2026-10-08T00:00:03Z three"
    assert tab.last_time == "2026-10-08T00:00:03Z"

    window._refresh_log(tab)
    calls[-1][0]("")  # nothing new: the view stays as it is
    assert tab.ui.logText.toPlainText().endswith("three")
    assert "Updated at" in tab.ui.logStatus.text()
    window.close()


def test_log_tab_replaces_the_empty_notice_with_the_first_lines(monkeypatch) -> None:
    window, tab = _open_log_tab(monkeypatch)
    tab.set_logs("")
    assert tab.last_time is None
    assert tab.ui.logText.toPlainText() == "No log lines returned."

    tab.add_logs("2026-10-08T00:00:01Z first")
    assert tab.ui.logText.toPlainText() == "2026-10-08T00:00:01Z first"

    tab.set_logs("a line without a time")
    assert tab.last_time is None  # nothing to ask from: the next read is a full one
    window.close()


def test_closed_log_tab_ignores_late_results(monkeypatch) -> None:
    window, tab = _open_log_tab(monkeypatch)
    calls = []
    monkeypatch.setattr(window, "_run_action", lambda op, ok, *a, **k: calls.append(ok))
    window._refresh_log(tab, force=True)

    window.viewer_tabs.tabCloseRequested.emit(0)

    assert tab.closed
    calls[0]("late")  # must not touch the deleted tab
    window._refresh_log(tab, force=True)
    assert len(calls) == 1
    window.close()


def test_app_icon_is_published_in_several_sizes() -> None:
    from kubescope.app import ICON_PATH, ICON_SIZES, load_app_icon

    icon = load_app_icon()

    assert ICON_PATH.is_file()
    assert not icon.isNull()
    assert {size.width() for size in icon.availableSizes()} == set(ICON_SIZES)


def test_footer_names_the_company_and_the_license(monkeypatch) -> None:
    from kubescope import i18n

    monkeypatch.setattr(window_module, "list_contexts", lambda: ([], None))
    window = window_module.WorkloadWindow()
    try:
        assert window.ui.companyLink.text() == "DCO Tecnologia"
        assert window.ui.thirdPartyLink.text() == "Licenses"

        i18n.apply_language("pt")
        application.processEvents()
        assert window.ui.companyLink.text() == "DCO Tecnologia"
        assert window.ui.thirdPartyLink.text() == "Licenças"
    finally:
        i18n.apply_language("en")
        window.close()


def _sortable_window(monkeypatch):
    monkeypatch.setattr(window_module, "list_contexts", lambda: ([], None))
    window = window_module.WorkloadWindow()
    workloads = [
        Workload("b", "Deployment", "api", 3, 3, "1d"),
        Workload("a", "Deployment", "web", 1, 4, "2d"),
        Workload("c", "StatefulSet", "db", 0, 1, "9d"),
    ]
    window._show_workloads(["a", "b", "c"], list(workloads))
    return window


def _column_names(window) -> list[str]:
    return [window.table.item(row, 2).text() for row in range(window.table.rowCount())]


def test_clicking_a_header_sorts_and_clicking_again_reverses(monkeypatch) -> None:
    window = _sortable_window(monkeypatch)
    header = window.table.horizontalHeader()
    assert _column_names(window) == ["api", "web", "db"]  # as returned

    header.sectionClicked.emit(2)  # NAME ascending
    assert _column_names(window) == ["api", "db", "web"]
    assert header.sortIndicatorSection() == 2
    assert header.sortIndicatorOrder() == Qt.SortOrder.AscendingOrder

    header.sectionClicked.emit(2)  # again: descending
    assert _column_names(window) == ["web", "db", "api"]
    assert header.sortIndicatorOrder() == Qt.SortOrder.DescendingOrder

    header.sectionClicked.emit(4)  # STATUS: another column starts ascending
    assert _column_names(window) == ["db", "web", "api"]  # worst first
    assert header.sortIndicatorOrder() == Qt.SortOrder.AscendingOrder
    window.close()


def test_sorting_keeps_the_selection_and_survives_a_refresh(monkeypatch) -> None:
    window = _sortable_window(monkeypatch)
    window.table.selectRow(0)  # "api"
    assert present(window._selected_workload()).name == "api"

    window.table.horizontalHeader().sectionClicked.emit(2)
    window.table.horizontalHeader().sectionClicked.emit(2)  # descending

    assert _column_names(window) == ["web", "db", "api"]
    assert present(window._selected_workload()).name == "api"  # still the same workload
    assert window.table.currentRow() == 2

    fresh = [
        Workload("a", "Deployment", "zeta", 1, 1, "1h"),
        Workload("a", "Deployment", "alpha", 1, 1, "1h"),
    ]
    window._show_workloads(["a"], fresh)
    assert _column_names(window) == ["zeta", "alpha"]  # refresh keeps the order
    window.close()


def test_settings_page_shows_long_context_names_in_full(monkeypatch) -> None:
    arn = "arn:aws:eks:us-east-1:123456789012:cluster/prd-api"
    monkeypatch.setattr(window_module, "list_contexts", lambda: ([arn], arn))
    monkeypatch.setattr(window_module.WorkloadWindow, "refresh", lambda *_a: None)
    monkeypatch.setattr(window_module.WorkloadWindow, "_run_action", _inline_actions)
    window = window_module.WorkloadWindow()

    window.ui.settingsButton.click()
    table = window.settings_ui.contextsTable

    assert cell(table, 0, 0).text() == arn
    assert cell(table, 0, 0).toolTip() == arn  # hover shows the whole name
    assert table.textElideMode() == Qt.TextElideMode.ElideMiddle
    header = table.horizontalHeader()
    assert header.sectionResizeMode(0) == header.ResizeMode.Interactive
    window.close()


def test_pods_menu_lists_pods_and_deployments_menu_lists_deployments(
    monkeypatch,
) -> None:
    monkeypatch.setattr(window_module, "list_contexts", lambda: ([], None))
    monkeypatch.setattr(window_module.WorkloadWindow, "refresh", lambda *_a: None)
    window = window_module.WorkloadWindow()

    window.nav_pods.click()
    assert window.pages.currentIndex() == 1
    assert window.ui.pageTitle.text() == "Workloads: Pods"
    assert present(window.table.horizontalHeaderItem(1)).text() == "CONTAINERS"
    assert not window.pods_button.isVisibleTo(window)

    pods = [
        PodInfo("default", "web-1", "Running", 1, 1, "2d", ("app",)),
        PodInfo("default", "job-1", "Failed", 0, 2, "1h", ("a", "b")),
    ]
    window._show_pods(["default"], pods)
    assert window.table.rowCount() == 2
    assert cell(window.table, 0, 2).text() == "web-1"
    assert cell(window.table, 1, 4).text() == "Failed"

    window.table.selectRow(1)
    assert present(window._selected_pod()).name == "job-1"
    window.table.horizontalHeader().sectionClicked.emit(4)  # worst phase first
    assert cell(window.table, 0, 2).text() == "job-1"

    window.nav_deployments.click()
    assert window.ui.pageTitle.text() == "Workloads: Deployments"
    assert present(window.table.horizontalHeaderItem(1)).text() == "KIND"
    assert not window.pods_button.isVisibleTo(window)  # until a row is picked
    window.close()


def test_workloads_menu_starts_open_and_slides_shut_and_open_again(
    monkeypatch,
) -> None:
    monkeypatch.setattr(window_module, "list_contexts", lambda: ([], None))
    window = window_module.WorkloadWindow()
    assert window.submenu.maximumHeight() > 0  # every section starts open

    window.nav_workloads.click()
    animation = window._submenus[window.submenu]
    assert animation.endValue() == 0
    animation.setCurrentTime(animation.duration())
    assert window.submenu.maximumHeight() == 0

    window.nav_workloads.click()
    assert animation.endValue() > 0
    animation.setCurrentTime(animation.duration())
    assert window.submenu.maximumHeight() == animation.endValue()
    window.close()


def test_hidden_columns_are_applied_and_saved(monkeypatch, tmp_path) -> None:
    from kubescope.settings import Settings

    monkeypatch.setattr(window_module, "list_contexts", lambda: ([], None))
    monkeypatch.setattr(window_module.WorkloadWindow, "refresh", lambda *_a: None)
    path = tmp_path / "settings.json"
    window = window_module.WorkloadWindow(Settings(path))
    assert window.table.columnCount() == 10

    window._set_column_visible(6, False)
    assert window.table.isColumnHidden(6)
    window.close()

    reopened = window_module.WorkloadWindow(Settings(path))
    assert reopened.table.isColumnHidden(6)
    assert not reopened.table.isColumnHidden(5)
    reopened.close()


def test_every_language_ships_a_complete_translation() -> None:
    """A language that ships must have every text translated: `make i18n` adds
    the new texts of the code with an empty translation."""
    import json

    from kubescope import i18n

    codes = [code for code in i18n.available_languages() if code != "en_US"]
    assert len(codes) >= 21
    for code in codes:
        document = json.loads(
            (i18n.BUNDLED_DIRECTORY / f"{code}.json").read_text(encoding="utf-8")
        )
        untranslated = [
            text
            for texts in document["strings"].values()
            for text, translation in texts.items()
            if not translation.strip()
        ]
        assert untranslated == [], f"{code} has untranslated texts: {untranslated[:3]}"


def test_log_tab_colors_the_logs_with_the_monokai_view(monkeypatch) -> None:
    theme.set_theme("dark")
    window, tab = _open_log_tab(monkeypatch)

    assert isinstance(tab.highlighter, log_view.LogHighlighter)
    assert "#1e1e1e" in tab.ui.logText.styleSheet()
    window.close()


def test_the_app_reopens_on_the_page_and_list_it_was_left_on(monkeypatch) -> None:
    monkeypatch.setattr(window_module, "list_contexts", lambda: (["a", "b"], "a"))
    for name in ("refresh", "_ensure_overview", "_check_login", "_update_eks_entries"):
        monkeypatch.setattr(window_module.WorkloadWindow, name, lambda *_a: None)

    def reopen():
        window = window_module.WorkloadWindow()
        window._contexts_loaded((["a", "b"], "a"))
        return window

    window = reopen()
    window.context_combo.setCurrentIndex(1)
    window._open_list_view("services")
    window._show_page(3)  # a viewer tab does not replace the list
    window.close()

    again = reopen()
    assert (again._context(), again._view, again.pages.currentIndex()) == (
        "b",
        "services",
        1,
    )
    again._show_page(2)
    again.close()
    third = reopen()
    assert third.pages.currentIndex() == 2
    third.settings.remember_last_context = False
    third._show_page(4)
    third.close()
    fourth = reopen()
    assert fourth.settings.last_screen == (2, "services")  # not kept when off
    fourth.settings.remember_last_context = False
    fourth._show_page(0)
    fourth._restore_screen()
    assert fourth.pages.currentIndex() == 0
    for each in (window, again, third, fourth):
        each.close()


def test_a_linked_detail_value_asks_to_open_its_resource(monkeypatch) -> None:
    from PySide6.QtWidgets import QLabel

    tab = DetailTab(
        "Pod: p",
        {
            "kind": "Pod",
            "metadata": {"name": "p", "namespace": "ns"},
            "spec": {"nodeName": "n1", "hostname": "h"},
        },
    )
    opened = []
    tab.link_clicked.connect(lambda *link: opened.append(link))

    linked = [
        label
        for label in tab.content.findChildren(QLabel)
        if "Open Node n1" in label.toolTip()
    ]
    assert len(linked) == 1 and "n1" in linked[0].text()
    flags = linked[0].textInteractionFlags()
    assert flags & Qt.TextInteractionFlag.LinksAccessibleByMouse  # it can be clicked
    linked[0].linkActivated.emit("open")
    assert opened == [("Node", "", "n1")]


def test_a_list_of_secrets_in_the_details_opens_each_one(monkeypatch) -> None:
    from PySide6.QtWidgets import QTableWidget

    tab = DetailTab(
        "Pod: p",
        {
            "kind": "Pod",
            "metadata": {"name": "p", "namespace": "ns"},
            "spec": {"imagePullSecrets": [{"name": "regcred"}, {"name": "other"}]},
        },
    )
    opened = []
    tab.link_clicked.connect(lambda *link: opened.append(link))
    table = present(tab.content.findChild(QTableWidget))

    assert "Open Secret regcred" in cell(table, 0, 0).toolTip()
    table.cellClicked.emit(1, 0)
    table.cellClicked.emit(0, 1)  # not the name
    table.cellClicked.emit(5, 0)  # no such row
    assert opened == [("Secret", "ns", "other")]


def test_the_tabs_of_the_top_bar_scroll_with_the_wheel(monkeypatch) -> None:
    from PySide6.QtCore import QPoint, QPointF
    from PySide6.QtGui import QWheelEvent

    from kubescope.views.widgets import TabScrollArea

    area = TabScrollArea()
    content = QWidget()
    content.setMinimumWidth(1000)
    area.setWidget(content)
    area.resize(300, 40)
    area.show()
    assert area.minimumSizeHint().width() == 120

    def wheel(x: int, y: int) -> None:
        event = QWheelEvent(
            QPointF(5, 5),
            QPointF(5, 5),
            QPoint(0, 0),
            QPoint(x, y),
            Qt.MouseButton.NoButton,
            Qt.KeyboardModifier.NoModifier,
            Qt.ScrollPhase.NoScrollPhase,
            False,
        )
        area.wheelEvent(event)

    bar = area.horizontalScrollBar()
    bar.setValue(300)
    wheel(0, -120)  # the wheel down goes right
    assert bar.value() == 420
    wheel(60, 0)  # a sideways wheel too
    assert bar.value() == 360
    area.close()
    TabScrollArea().sizeHint()  # nothing inside yet: the default hint


def test_right_click_on_a_top_tab_closes_it_or_closes_them_all(monkeypatch) -> None:
    from PySide6.QtCore import QPoint
    from PySide6.QtWidgets import QMenu

    monkeypatch.setattr(window_module, "list_contexts", lambda: ([], None))
    window = window_module.WorkloadWindow()
    window.context_combo.addItem("prod")
    window.settings.set_pinned_views(["pods", "jobs"])
    for title in ("Deployment: a", "Deployment: b"):
        window._show_json_dialog(title, {"kind": "Deployment"})
        window._viewer_contexts[
            window.viewer_tabs.widget(window.viewer_tabs.count() - 1)
        ] = "prod"
    window._render_pinned()
    chosen = []

    class FakeMenu(QMenu):
        def exec(self, *_args, **_kwargs) -> QAction:
            chosen.append([action.text() for action in self.actions()])
            self.actions()[chosen_action[0]].trigger()
            return QAction(self)  # the choice is not read

    monkeypatch.setattr(window_module, "QMenu", FakeMenu)

    chosen_action = [0]  # Close, on a viewer tab
    viewer = next(b for b in window._pinned_buttons if b.text() == "Deployment: a")
    viewer.customContextMenuRequested.emit(QPoint(1, 1))
    assert chosen[-1] == ["Close", "Close all"]
    assert window.viewer_tabs.count() == 1

    chosen_action[0] = 0  # Close, on a pinned list, unpins it
    pinned = next(b for b in window._pinned_buttons if b.text() == "Pods")
    pinned.customContextMenuRequested.emit(QPoint(1, 1))
    assert window.settings.pinned_views() == ["jobs"]

    chosen_action[0] = 1  # Close all
    window._viewer_contexts[window.viewer_tabs.widget(0)] = (
        "other"  # not this context's
    )
    window._show_json_dialog("Deployment: c", {"kind": "Deployment"})
    window._viewer_contexts[window.viewer_tabs.widget(1)] = "prod"
    window._render_pinned()
    window._pinned_buttons[0].customContextMenuRequested.emit(QPoint(1, 1))
    assert window.settings.pinned_views() == []
    assert window.viewer_tabs.count() == 1  # the other context's tab stays
    window.close()


def test_wrapping_the_logs_is_remembered_and_applies_to_every_open_log(
    monkeypatch,
) -> None:
    from PySide6.QtWidgets import QPlainTextEdit

    monkeypatch.setattr(window_module, "list_contexts", lambda: ([], None))
    window = window_module.WorkloadWindow()
    monkeypatch.setattr(window, "_save_settings", lambda: None)
    pod = PodInfo("default", "api-1", "Running", 1, 1, "1d", ("app",))
    window._show_logs_dialog(pod, "app", "one")
    window._show_logs_dialog(pod, "side", "two")
    first = tab_at(window.viewer_tabs, 0, LogTab)
    second = tab_at(window.viewer_tabs, 1, LogTab)
    no_wrap, wrap = (
        QPlainTextEdit.LineWrapMode.NoWrap,
        QPlainTextEdit.LineWrapMode.WidgetWidth,
    )
    assert first.ui.logText.lineWrapMode() == no_wrap  # off unless asked for

    first.ui.wrapCheck.setChecked(True)
    assert window.settings.wrap_log_lines is True
    assert first.ui.logText.lineWrapMode() == wrap
    assert second.ui.logText.lineWrapMode() == wrap and second.ui.wrapCheck.isChecked()

    window._show_json_dialog("Deployment: a", {"kind": "Deployment"})  # not a log
    second.ui.wrapCheck.setChecked(False)
    assert first.ui.logText.lineWrapMode() == no_wrap

    first.ui.wrapCheck.setChecked(True)
    window._show_logs_dialog(pod, "third", "three")  # a new log starts as chosen
    assert tab_at(window.viewer_tabs, 3, LogTab).ui.logText.lineWrapMode() == wrap
    window.close()


def test_the_contexts_table_starts_with_the_end_of_each_name_and_keeps_no_alias_for_it(
    monkeypatch, tmp_path
) -> None:
    arn = "arn:aws:eks:us-east-1:123456789012:cluster/shop-hml"
    other = "arn:aws:eks:us-east-1:123456789012:cluster/shop-prd"
    from kubescope.settings import Settings

    path = tmp_path / "settings.json"
    monkeypatch.setattr(window_module, "list_contexts", lambda: ([arn, other], arn))
    monkeypatch.setattr(window_module.WorkloadWindow, "refresh", lambda *_a: None)
    monkeypatch.setattr(window_module.WorkloadWindow, "_run_action", _inline_actions)
    window = window_module.WorkloadWindow(Settings(path))

    window.ui.settingsButton.click()
    table = window.settings_ui.contextsTable
    assert cell(table, 0, 1).text() == "shop-hml"
    assert window.context_combo.itemText(0) == "shop-hml"

    cell(table, 1, 1).setText("Production")
    window.settings_ui.saveButton.click()

    assert Settings(path).context_aliases == {other: "Production"}  # only the edit
    window.close()


def _connections_window(monkeypatch, tmp_path, disabled: set[str] | None = None):
    """A window over three contexts: `a` is the one in use."""
    from kubescope.settings import Settings

    path = tmp_path / "settings.json"
    settings = Settings(path)
    if disabled:
        settings.set_disabled_contexts(disabled)
        settings.save()
    refreshed: list[str] = []
    monkeypatch.setattr(window_module, "list_contexts", lambda: (["a", "b", "c"], "a"))
    monkeypatch.setattr(
        window_module.WorkloadWindow, "refresh", lambda self: refreshed.append("x")
    )
    monkeypatch.setattr(window_module.WorkloadWindow, "_run_action", _inline_actions)
    window = window_module.WorkloadWindow(Settings(path))
    window.ui.settingsButton.click()
    return window, path, refreshed


def _listed(window) -> list[str]:
    combo = window.context_combo
    return [combo.itemData(index) for index in range(combo.count())]


def test_a_context_that_is_not_connected_is_left_out_of_the_list_at_the_top(
    monkeypatch, tmp_path
) -> None:
    from kubescope.settings import Settings

    window, path, _ = _connections_window(monkeypatch, tmp_path, {"gone"})
    table = window.settings_ui.contextsTable
    assert table.columnCount() == 4
    assert [window._connected_box(row).isChecked() for row in range(3)] == [True] * 3
    assert _listed(window) == ["a", "b", "c"]

    window._connected_box(1).setChecked(False)
    window.settings_ui.saveButton.click()

    assert _listed(window) == ["a", "c"]
    assert window._context() == "a"  # the one in use stays
    assert Settings(path).disabled_contexts == {"b", "gone"}  # a gone one is kept

    window._connected_box(1).setChecked(True)
    window.settings_ui.saveButton.click()
    assert _listed(window) == ["a", "b", "c"]
    window.close()


def test_the_table_shows_what_was_disconnected_before(monkeypatch, tmp_path) -> None:
    window, _, _ = _connections_window(monkeypatch, tmp_path, {"c"})

    assert not window._connected_box(2).isChecked()
    assert _listed(window) == ["a", "b"]
    window.close()


def test_disconnecting_the_context_in_use_moves_to_another(
    monkeypatch, tmp_path
) -> None:
    window, _, refreshed = _connections_window(monkeypatch, tmp_path)
    before = len(refreshed)

    window._connected_box(0).setChecked(False)
    window.settings_ui.saveButton.click()

    assert _listed(window) == ["b", "c"]
    assert window._context() == "b"
    assert len(refreshed) > before  # the new one is read
    window.close()


def test_with_every_context_disconnected_the_list_is_empty_and_the_kube_settings_open(
    monkeypatch, tmp_path
) -> None:
    window, _, _ = _connections_window(monkeypatch, tmp_path)
    assert window.ui.sidebarToggleButton.isVisibleTo(window)

    for row in range(3):
        window._connected_box(row).setChecked(False)
    window.settings_ui.saveButton.click()

    assert _listed(window) == []
    assert window.ui.sidebar.isHidden()
    assert not window.ui.sidebarToggleButton.isVisibleTo(window)
    assert not window.context_combo.isVisibleTo(window)  # an empty box has no use
    assert window.pages.currentIndex() == 2

    window.ui.settingsButton.click()  # there is nowhere else to go
    assert window.pages.currentIndex() == 2

    window._connected_box(1).setChecked(True)
    window.settings_ui.saveButton.click()
    assert _listed(window) == ["b"]
    assert not window.ui.sidebar.isHidden()
    assert window.ui.sidebarToggleButton.isVisibleTo(window)
    assert window.context_combo.isVisibleTo(window)
    assert window._context() == "b"
    window.close()


def test_a_window_that_starts_with_no_context_connected_opens_the_kube_settings(
    monkeypatch, tmp_path
) -> None:
    window, _, _ = _connections_window(monkeypatch, tmp_path, {"a", "b", "c"})
    form = window.settings_ui

    assert _listed(window) == []
    assert window.ui.sidebar.isHidden()
    assert window.pages.currentIndex() == 2
    assert form.contextsCard.isVisibleTo(window)
    assert form.kubeconfigCard.isVisibleTo(window)
    assert not form.integrationsCard.isVisibleTo(window)
    assert window.status_label.text() == "No context is connected"
    assert not window.refresh_button.isEnabled()
    window.close()


def test_a_window_with_no_context_in_the_kubeconfig_opens_the_kube_settings(
    monkeypatch,
) -> None:
    monkeypatch.setattr(window_module, "list_contexts", lambda: ([], None))
    monkeypatch.setattr(window_module.WorkloadWindow, "refresh", lambda *_a: None)
    monkeypatch.setattr(window_module.WorkloadWindow, "_run_action", _inline_actions)
    window = window_module.WorkloadWindow()

    assert window.ui.sidebar.isHidden()
    assert window.pages.currentIndex() == 2
    assert window.status_label.text() == "No contexts found in kubeconfig"
    window.close()


def test_the_refresh_of_a_page_of_an_extension_also_turns_green(monkeypatch) -> None:
    monkeypatch.setattr(window_module, "list_contexts", lambda: ([], None))
    monkeypatch.setattr(window_module.WorkloadWindow, "refresh", lambda *_a: None)
    window = window_module.WorkloadWindow()
    button = window.extension_refresh_button
    monkeypatch.setattr(window_module.QTimer, "singleShot", lambda _ms, _call: None)

    window._begin_loading(button, "Loading...")
    window._end_loading(button)

    assert button.styleSheet() == window_module.DONE_STYLE
    window.close()


def test_a_reload_that_ends_well_turns_its_button_green_for_a_moment(
    monkeypatch,
) -> None:
    monkeypatch.setattr(window_module, "list_contexts", lambda: ([], None))
    monkeypatch.setattr(window_module.WorkloadWindow, "refresh", lambda *_a: None)
    window = window_module.WorkloadWindow()
    button = window.overview_refresh_button
    moments: list = []
    monkeypatch.setattr(
        window_module.QTimer, "singleShot", lambda _ms, call: moments.append(call)
    )

    window._begin_loading(button, "Loading...")
    window._end_loading(button)
    assert button.styleSheet() == window_module.DONE_STYLE
    moments.pop()()  # the moment passes
    assert button.styleSheet() == ""

    window._begin_loading(button, "Loading...")  # it failed: no green
    window._failed("boom", True)
    window._end_loading(button)
    assert button.styleSheet() == "" and not moments

    resting = button.icon().cacheKey()
    window._begin_loading(button, "Loading...")
    window._end_loading(button)
    assert button.icon().cacheKey() != resting  # the tick
    window._begin_loading(button, "Loading...")  # loading again before it passes
    moments.pop()()  # the old moment ends late: nothing left to undo
    window._end_loading(button)
    moments.pop()()
    assert button.styleSheet() == "" and button.icon().cacheKey() == resting
    window.close()


def test_the_columns_of_the_events_of_the_workloads_overview_can_be_dragged(
    monkeypatch,
) -> None:
    monkeypatch.setattr(window_module, "list_contexts", lambda: ([], None))
    monkeypatch.setattr(window_module.WorkloadWindow, "refresh", lambda *_a: None)
    window = window_module.WorkloadWindow()
    table = window.workloads_table
    header = table.horizontalHeader()

    for column in range(table.columnCount()):
        # stretched or sized by the contents, a column cannot be dragged
        assert header.sectionResizeMode(column) == header.ResizeMode.Interactive
    assert header.stretchLastSection()  # the message takes the room that is left
    widths = window_module.EVENTS_COLUMN_WIDTHS
    assert [table.columnWidth(column) for column in range(len(widths))] == list(widths)
    window.close()


def test_log_tab_offers_the_logs_of_both_runs_of_a_restarted_pod(monkeypatch) -> None:
    window, tab = _open_log_tab(monkeypatch)
    assert tab.source_combo.isHidden()  # a pod that never restarted has one log
    window.close()

    restarted = PodInfo("default", "api-2", "Running", 1, 1, "1d", ("app",), 3)
    tab = LogTab("prod", restarted, "app")
    assert not tab.source_combo.isHidden()
    assert [tab.source_combo.itemData(i) for i in range(3)] == [
        "current",
        "previous",
        "both",
    ]
    tab.last_time = "2026-01-01T00:00:00Z"
    tab.source_combo.setCurrentIndex(2)
    assert tab.source == "both" and tab.last_time is None  # read from the start
    assert tab.auto_refresh  # the current run grows
    tab.source_combo.setCurrentIndex(1)
    assert not tab.auto_refresh  # a run that ended does not


def test_the_log_can_be_selected_by_mouse_and_keyboard(monkeypatch) -> None:
    window, tab = _open_log_tab(monkeypatch)
    editor = tab.ui.logText
    flags = editor.textInteractionFlags()
    assert flags & Qt.TextInteractionFlag.TextSelectableByMouse
    assert flags & Qt.TextInteractionFlag.TextSelectableByKeyboard
    tab.set_logs("2026-01-01T00:00:00Z one\n2026-01-01T00:00:01Z two\n")
    editor.selectAll()
    start, end = (
        editor.textCursor().selectionStart(),
        editor.textCursor().selectionEnd(),
    )
    tab.set_logs("2026-01-01T00:00:00Z one\n2026-01-01T00:00:01Z two\nthree\n")
    cursor = editor.textCursor()
    assert (cursor.selectionStart(), cursor.selectionEnd()) == (start, end)  # kept
    window.close()


def test_the_log_source_select_is_the_select_of_the_app() -> None:
    pod = PodInfo("default", "api-2", "Running", 1, 1, "1d", ("app",), 3)
    assert LogTab("prod", pod, "app").source_combo.property("variant") == "filter"


def test_detail_sections_start_closed_except_the_first_and_slide_open():
    tab = DetailTab(
        "Pod / web",
        {
            "kind": "Pod",
            "metadata": {"name": "web", "namespace": "default"},
            "spec": {"nodeName": "n1"},
            "status": {"phase": "Running"},
        },
    )
    sections = tab.findChildren(CollapsibleSection)
    assert len(sections) >= 2
    assert [s.is_open() for s in sections] == [True] + [False] * (len(sections) - 1)
    closed = sections[1]
    assert closed.body.isHidden()
    closed.toggle()
    assert closed.is_open() and not closed.body.isHidden()
    closed.toggle()
    assert not closed.is_open()


def test_secret_values_show_and_hide_in_the_tab_and_need_the_write_mode():
    secret = {
        "kind": "Secret",
        "metadata": {"name": "db", "namespace": "ops"},
        "data": {"user": "<redacted>"},
    }
    read_only = DetailTab("Secret: db", secret)
    assert read_only.reveal_button.isHidden()  # no write mode, no button

    waiting = DetailTab("Secret: db", secret)
    waiting.allow_reveal(True)  # the cluster said the person may read it
    assert waiting.reveal_button.isVisibleTo(waiting)
    waiting.allow_reveal(False)
    assert waiting.reveal_button.isHidden()
    other = DetailTab("Pod: p", {"kind": "Pod"})
    other.allow_reveal(True)
    assert other.reveal_button.isHidden()  # only a Secret has the button

    tab = DetailTab("Secret: db", secret, can_reveal=True)
    assert not tab.reveal_button.isHidden() or tab.reveal_button.isVisibleTo(tab)
    requested = []
    tab.reveal_requested.connect(lambda: requested.append(1))
    tab.reveal_button.click()
    assert requested == [1] and not tab.values_shown
    data = next(s for s in tab.findChildren(CollapsibleSection) if "Data" in s.title)
    assert not data.is_open()
    tab.set_secret_values({"user": "admin"})
    assert tab.values_shown
    shown = next(s for s in tab.findChildren(CollapsibleSection) if "Data" in s.title)
    assert shown.is_open()  # asking for the values opens the section that has them
    assert "admin" in tab.json_text
    tab.reveal_button.click()  # hides again, no new read
    assert not tab.values_shown
    assert "admin" not in tab.json_text
    assert requested == [1]


def test_detail_tab_lists_the_secrets_a_workload_uses_as_links():
    deployment = {
        "kind": "Deployment",
        "metadata": {"name": "api", "namespace": "ops"},
        "spec": {
            "template": {
                "spec": {
                    "imagePullSecrets": [{"name": "registry"}],
                    "volumes": [{"name": "v", "secret": {"secretName": "tls"}}],
                    "containers": [
                        {
                            "name": "app",
                            "env": [
                                {
                                    "name": "A",
                                    "valueFrom": {"secretKeyRef": {"name": "db"}},
                                }
                            ],
                            "envFrom": [{"secretRef": {"name": "db"}}],
                        }
                    ],
                }
            }
        },
    }
    assert linked_secrets(deployment) == ["db", "registry", "tls"]
    assert linked_secrets({"kind": "Secret", "spec": deployment["spec"]}) == []
    assert linked_secrets({"kind": "Pod", "spec": {"containers": []}}) == []
    tab = DetailTab("Deployment: api", deployment)
    sections = tab.findChildren(CollapsibleSection)
    assert any("Secrets" in section.header.text() for section in sections)
    plain = DetailTab("Pod: p", {"kind": "Pod", "spec": {"containers": []}})
    assert not any(
        "Secrets" in s.header.text() for s in plain.findChildren(CollapsibleSection)
    )


def test_a_section_slides_open_and_closed(monkeypatch):
    monkeypatch.setattr(motion, "ENABLED", True)
    holder = QWidget()
    section = CollapsibleSection("Spec", holder, expanded=False)
    section.toggle()  # opens with a slide
    assert section.is_open() and section._slide.endValue() >= 1
    section._slid()
    assert holder.maximumHeight() > 0 and not holder.isHidden()
    section.toggle()  # closes with a slide
    assert not section.is_open() and section._slide.endValue() == 0
    section._slid()
    assert holder.isHidden()


def test_secret_values_follow_the_raw_view_and_an_empty_document_has_no_secrets():
    secret = {"kind": "Secret", "metadata": {"name": "db"}, "data": {"a": "<redacted>"}}
    tab = DetailTab("Secret: db", secret, can_reveal=True)
    tab.show_page(1)
    tab.set_secret_values({"a": "x"})
    assert '"a": "x"' in tab.editor.toPlainText()  # the raw view is filled again
    assert not DetailTab("Nothing", {}).findChildren(CollapsibleSection)


def test_theme_preview_paints_nothing_before_it_has_a_theme():
    ThemePreview().grab()
