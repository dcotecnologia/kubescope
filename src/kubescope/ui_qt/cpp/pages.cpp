// Builds every page from its generated header. For now this is what proves the forms
// and the promoted widgets compile and open; the pages get their behavior one by one.
#include <QApplication>
#include <QDialog>
#include <QMainWindow>
#include <QWidget>
#include <memory>

#include "kubescope/pages.h"

#include "kubescope/pages.h"
#include "kubescope/views/widgets.h"
#include "ui_forwards_page.h"
#include "ui_log_tab.h"
#include "ui_main_window.h"
#include "ui_overview_page.h"
#include "ui_pods_dialog.h"
#include "ui_settings_page.h"
#include "ui_viewer_page.h"
#include "ui_workloads_overview_page.h"

namespace {
template <typename Form, typename Host>
bool opens() {
    Host host;
    Form form;
    form.setupUi(&host);
    return host.template findChildren<QWidget *>().size() > 0;
}
}  // namespace

/// How many of the eight forms open on a host widget; the caller expects all of them.
int kubescope_ui_forms_that_open() {
    int count = 0;
    count += opens<Ui_ForwardsPage, QWidget>();
    count += opens<Ui_LogTab, QWidget>();
    count += opens<Ui_MainWindow, QMainWindow>();
    count += opens<Ui_OverviewPage, QWidget>();
    count += opens<Ui_PodsDialog, QDialog>();
    count += opens<Ui_SettingsPage, QWidget>();
    count += opens<Ui_ViewerPage, QWidget>();
    count += opens<Ui_WorkloadsOverviewPage, QWidget>();
    return count;
}

/// Starts the Qt application the tests and the window share.
void kubescope_ui_application() {
    static int argc = 1;
    static char name[] = "kubescope-next";
    static char *argv[] = {name, nullptr};
    // Never deleted: tearing it down at process exit, from whichever thread exits, crashes Qt.
    static QApplication *application = new QApplication(argc, argv);
    (void)application;
}
