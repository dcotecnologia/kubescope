// Builds every page from its generated header. For now this is what proves the forms
// and the promoted widgets compile and open; the pages get their behavior one by one.
#include <QApplication>
#include <QFileDialog>
#include <QDialog>
#include <QMainWindow>
#include <QWidget>
#include <QColor>
#include <QPainter>
#include <QPen>
#include <QPixmap>
#include <QPolygonF>
#include <QString>
#include <memory>

#include "kubescope/pages.h"
extern "C" void kubescope_ui_drain();
extern "C" void kubescope_ui_event(const char *kind, std::size_t kind_length, const char *argument,
                                   std::size_t argument_length);

namespace {
void report(const std::string &kind, const std::string &argument) {
    kubescope_ui_event(kind.data(), kind.size(), argument.data(), argument.size());
}
}  // namespace
#include <QComboBox>
#include <QElapsedTimer>
#include <QEventLoop>
#include <QLabel>
#include <QMetaObject>
#include <QProgressBar>
#include <QStyle>
#include "kubescope/icons.h"
#include "kubescope/views/widgets.h"
#include "kubescope/views/window_frame.h"
#include <QEasingCurve>
#include <QMap>
#include <QPropertyAnimation>
#include <QPixmap>
#include <QAbstractButton>
#include <QFrame>
#include <QScrollArea>
#include <QVBoxLayout>

#include "kubescope/pages.h"
#include "kubescope/views/loading_shimmer.h"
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

namespace {
QString text(rust::Str value) { return QString::fromUtf8(value.data(), static_cast<int>(value.size())); }
}  // namespace

struct MainWindow::Impl {
    QMainWindow window;
    Ui_MainWindow form;
    Ui_OverviewPage overview;
    Ui_WorkloadsOverviewPage workloads;
    Ui_ForwardsPage forwards;
    Ui_ViewerPage viewer;
    Ui_SettingsPage settings;
    HealthDot *health = nullptr;
    AccessBadge *access = nullptr;
    WindowFrame *frame = nullptr;
    QMap<QString, LoadingShimmer *> shimmers;  // the bars of each table that loads
    QColor shimmer_accent{"#3220a0"};
    QColor shimmer_bars{"#8a919c"};
    QColor shimmer_text{"#7b8089"};
    bool shimmer_animated = true;
    QMap<QString, NavChevron *> chevrons;  // the arrow of each button that folds a section
    Impl() {
        form.setupUi(&window);
        // what is left of the side menu goes below the entries, not between them
        form.sidebarNavLayout->addStretch(1);
        fill_pages();
        wire_banner();
        wire_settings();
        // the entries take the width of the menu, and a long name is cut, as in the old window
        for (auto *entry : form.sidebarNav->findChildren<QAbstractButton *>()) {
            QSizePolicy policy = entry->sizePolicy();
            policy.setHorizontalPolicy(QSizePolicy::Ignored);
            entry->setSizePolicy(policy);
        }
        frame = new WindowFrame(&window, form.topBar, form.windowControls, form.minimizeButton,
                                form.maximizeButton, form.windowCloseButton);
        access = new AccessBadge(form.appFooter);
        health = new HealthDot(form.topBar);
        form.topLayout->insertWidget(form.topLayout->indexOf(form.contextCombo), health);
        health->setVisible(true);
        for (const char *name : {"navWorkloads", "navNetwork", "navConfig", "navSection"}) {
            if (auto *button = window.findChild<QWidget *>(name)) {
                auto *chevron = new NavChevron(button);
                chevron->setObjectName(QString("chevron_") + name);
                chevrons.insert(name, chevron);
            }
        }
        // the first screen is the overview, which has its own refresh button
        form.navNodeGroups->setVisible(false);  // only EKS contexts have Node Groups
        show_refresh_button(0);
    }

    /// The red banner: Details opens the original text, Dismiss closes it, Retry asks Rust.
    /// The lists of the Settings page that grow and shrink with their buttons.
    void wire_settings() {
        auto show_lists = [this]() {
            const bool files = settings.kubeconfigList->count() > 0;
            settings.kubeconfigList->setVisible(files);
            settings.kubeconfigRemoveButton->setVisible(files);
            const bool commands = settings.loginTable->rowCount() > 0;
            settings.loginTable->setVisible(commands);
            settings.loginRemoveButton->setVisible(commands);
        };
        QObject::connect(settings.kubeconfigAddButton, &QPushButton::clicked, &window, [this, show_lists]() {
            const QString path = QFileDialog::getOpenFileName(&window, "Kubeconfig");
            if (!path.isEmpty()) {
                settings.kubeconfigList->addItem(path);
                show_lists();
            }
        });
        QObject::connect(settings.kubeconfigRemoveButton, &QPushButton::clicked, &window, [this, show_lists]() {
            qDeleteAll(settings.kubeconfigList->selectedItems());
            show_lists();
        });
        QObject::connect(settings.loginAddButton, &QPushButton::clicked, &window, [this, show_lists]() {
            const int row = settings.loginTable->rowCount();
            settings.loginTable->insertRow(row);
            settings.loginTable->setItem(row, 0, new QTableWidgetItem());
            settings.loginTable->setItem(row, 1, new QTableWidgetItem());
            show_lists();
            settings.loginTable->editItem(settings.loginTable->item(row, 0));
        });
        QObject::connect(settings.loginRemoveButton, &QPushButton::clicked, &window, [this, show_lists]() {
            const auto selected = settings.loginTable->selectionModel()->selectedRows();
            QList<int> rows;
            for (const auto &index : selected) {
                rows.append(index.row());
            }
            std::sort(rows.begin(), rows.end(), std::greater<int>());
            for (int row : rows) {
                settings.loginTable->removeRow(row);
            }
            show_lists();
        });
    }

    void wire_banner() {
        QObject::connect(form.permissionDetails, &QPushButton::clicked, &window, [this]() {
            const bool open = form.permissionDetailsText->isHidden();
            form.permissionDetailsText->setVisible(open);
            form.permissionDetails->setText(open ? "Hide" : "Details");
        });
        QObject::connect(form.permissionDismiss, &QPushButton::clicked, &window, [this]() {
            form.permissionBanner->hide();
        });
        QObject::connect(form.permissionRetry, &QPushButton::clicked, &window, [this]() {
            form.permissionBanner->hide();
            report("retry", "");
        });
    }

    /// Puts each form in the page of the stack that holds it.
    void fill_pages() {
        auto *content = new QWidget;  // the cards can be taller than the window
        content->setObjectName("overviewContent");
        overview.setupUi(content);
        auto *scroll = new QScrollArea;
        scroll->setWidgetResizable(true);
        scroll->setFrameShape(QFrame::NoFrame);
        scroll->viewport()->setAutoFillBackground(false);
        content->setAutoFillBackground(false);
        scroll->setWidget(content);
        auto *layout = new QVBoxLayout(form.overviewHost);
        layout->setContentsMargins(0, 0, 0, 0);
        layout->addWidget(scroll);
        workloads.setupUi(form.workloadsOverviewHost);
        forwards.setupUi(form.forwardsHost);
        viewer.setupUi(form.viewerHost);
        settings.setupUi(form.settingsHost);
    }

    /// Each page shows its own refresh button next to its title.
    void show_refresh_button(int page) {
        form.overviewRefreshButton->setVisible(page == 0);
        form.refreshButton->setVisible(page == 1);
        form.workloadsRefreshButton->setVisible(page == 4);
    }
};

namespace {
QObject *wake_target = nullptr;  // the window that the posted work runs on
}

namespace {
/// A widget by object name; `host/name` looks for the name only inside the widget `host`,
/// because the forms of different pages reuse names such as `noticeLabel`.
template <typename T = QWidget>
T *find_in(QWidget &root, const QString &path) {
    const int slash = path.indexOf('/');
    if (slash < 0) {
        return root.findChild<T *>(path);
    }
    auto *host = root.findChild<QWidget *>(path.left(slash));
    return host == nullptr ? nullptr : host->findChild<T *>(path.mid(slash + 1));
}
}  // namespace

MainWindow::MainWindow() : impl_(std::make_unique<Impl>()) { wake_target = &impl_->window; }
MainWindow::~MainWindow() {
    if (wake_target == &impl_->window) {
        wake_target = nullptr;
    }
}

void kubescope_ui_wake() {
    QObject *target = wake_target;
    if (target != nullptr) {
        QMetaObject::invokeMethod(target, []() { kubescope_ui_drain(); }, Qt::QueuedConnection);
    }
}

rust::String MainWindow::style_template() const {
    return rust::String(impl_->window.styleSheet().toStdString());
}

void MainWindow::set_style(rust::Str stylesheet) const { impl_->window.setStyleSheet(text(stylesheet)); }

bool MainWindow::set_icon(rust::Str button, rust::Str shape, rust::Str off, rust::Str on) const {
    auto *target = impl_->window.findChild<QAbstractButton *>(text(button));
    if (target == nullptr) {
        return false;
    }
    QIcon chrome = chrome_icon(text(shape), QColor(text(off)));
    target->setIcon(chrome.isNull() ? nav_icon(text(shape), QColor(text(off)), QColor(text(on))) : chrome);
    if (text(shape) == "minimize" || text(shape) == "maximize" || text(shape) == "close" || text(shape) == "restore") {
        target->setIconSize(QSize(14, 14));
    }
    return true;
}

int MainWindow::set_navigation(const rust::Vec<rust::String> &buttons, const rust::Vec<int> &pages) const {
    QList<QAbstractButton *> all;
    for (const auto &name : buttons) {
        if (auto *button = impl_->window.findChild<QAbstractButton *>(text(rust::Str(name)))) {
            all.append(button);
        }
    }
    int found = 0;
    for (std::size_t index = 0; index < buttons.size() && index < pages.size(); ++index) {
        auto *button = impl_->window.findChild<QAbstractButton *>(text(rust::Str(buttons[index])));
        if (button == nullptr) {
            continue;
        }
        ++found;
        const int page = pages[index];
        button->setAutoExclusive(false);  // the window keeps the checked state itself
        button->setCheckable(true);
        QObject::connect(button, &QAbstractButton::clicked, &impl_->window, [this, all, button, page]() {
            impl_->form.pages->setCurrentIndex(page);
            impl_->show_refresh_button(page);
            report("page", std::to_string(page) + ":" + button->objectName().toStdString());
            for (auto *other : all) {
                other->setChecked(other == button);
            }
        });
    }
    return found;
}

int MainWindow::set_sections(const rust::Vec<rust::String> &buttons, const rust::Vec<rust::String> &frames) const {
    constexpr int open_height = QWIDGETSIZE_MAX;  // no limit: a section that shows all its entries
    int found = 0;
    for (std::size_t index = 0; index < buttons.size() && index < frames.size(); ++index) {
        auto *button = impl_->window.findChild<QAbstractButton *>(text(rust::Str(buttons[index])));
        auto *frame = impl_->window.findChild<QWidget *>(text(rust::Str(frames[index])));
        if (button == nullptr || frame == nullptr) {
            continue;
        }
        ++found;
        button->setCheckable(false);
        frame->setMaximumHeight(open_height);  // the form folds it; the menu starts open
        frame->setProperty("open", true);
        auto *animation = new QPropertyAnimation(frame, "maximumHeight", frame);
        animation->setDuration(180);
        animation->setEasingCurve(QEasingCurve::InOutCubic);
        NavChevron *chevron = impl_->chevrons.value(text(buttons[index]), nullptr);
        QObject::connect(button, &QAbstractButton::clicked, frame, [frame, chevron, animation]() {
            const bool opening = !frame->property("open").toBool();
            frame->setProperty("open", opening);
            animation->stop();
            animation->setStartValue(qMin(frame->maximumHeight(), frame->sizeHint().height()));
            animation->setEndValue(opening ? frame->sizeHint().height() : 0);
            animation->start();
            if (chevron != nullptr) {
                chevron->set_open(opening);
            }
        });
        // once open it has no height of its own again, so it follows its entries
        QObject::connect(animation, &QPropertyAnimation::finished, frame, [frame, open_height]() {
            if (frame->property("open").toBool()) {
                frame->setMaximumHeight(open_height);
            }
        });
    }
    return found;
}

bool MainWindow::click(rust::Str button) const {
    auto *target = impl_->window.findChild<QAbstractButton *>(text(button));
    if (target == nullptr) {
        return false;
    }
    target->click();
    return true;
}

rust::String MainWindow::geometry(rust::Str name) const {
    auto *target = impl_->window.findChild<QWidget *>(text(name));
    if (target == nullptr) {
        return rust::String();
    }
    const QRect rect(target->mapTo(&impl_->window, QPoint(0, 0)), target->size());
    return rust::String(QString("%1,%2,%3,%4").arg(rect.x()).arg(rect.y()).arg(rect.width()).arg(rect.height()).toStdString());
}

int MainWindow::visible(rust::Str name) const {
    auto *target = impl_->window.findChild<QWidget *>(text(name));
    return target == nullptr ? -1 : static_cast<int>(!target->isHidden());
}

bool MainWindow::set_text(rust::Str name, rust::Str value) const {
    auto *target = find_in(impl_->window, text(name));
    if (target == nullptr) {
        return false;
    }
    return target->setProperty("text", text(value));
}

bool MainWindow::set_bar(rust::Str name, int percent, rust::Str level) const {
    auto *bar = find_in<QProgressBar>(impl_->window, text(name));
    if (bar == nullptr) {
        return false;
    }
    bar->setValue(percent);
    bar->setProperty("level", text(level));
    bar->style()->unpolish(bar);
    bar->style()->polish(bar);
    return true;
}

bool MainWindow::set_choices(rust::Str name, const rust::Vec<rust::String> &choices, rust::Str selected) const {
    auto *combo = find_in<QComboBox>(impl_->window, text(name));
    if (combo == nullptr) {
        return false;
    }
    const QSignalBlocker blocker(combo);
    combo->clear();
    for (const auto &choice : choices) {
        combo->addItem(text(rust::Str(choice)));
    }
    const int index = combo->findText(text(selected));
    combo->setCurrentIndex(index);
    return true;
}

void MainWindow::watch_events() const {
    for (const char *name : {"overviewRefreshButton", "refreshButton", "workloadsRefreshButton"}) {
        if (auto *button = impl_->window.findChild<QAbstractButton *>(name)) {
            const std::string kind = name;
            QObject::connect(button, &QAbstractButton::clicked, &impl_->window, [kind]() {
                report("refresh", kind);
            });
        }
    }
    if (auto *save = find_in<QAbstractButton>(impl_->window, "settingsHost/saveButton")) {
        QObject::connect(save, &QAbstractButton::clicked, &impl_->window, []() { report("save", ""); });
    }
    if (auto *search = impl_->window.findChild<QLineEdit *>("searchInput")) {
        QObject::connect(search, &QLineEdit::textChanged, &impl_->window,
                         [](const QString &words) { report("filter", words.toStdString()); });
    }
    if (auto *space = impl_->window.findChild<QComboBox *>("namespaceCombo")) {
        QObject::connect(space, &QComboBox::activated, &impl_->window, [space](int index) {
            report("namespace", space->itemText(index).toStdString());
        });
    }
    if (auto *reset = find_in<QAbstractButton>(impl_->window, "settingsHost/shortcutsResetButton")) {
        QObject::connect(reset, &QAbstractButton::clicked, &impl_->window, []() { report("reset_shortcuts", ""); });
    }
    if (auto *combo = impl_->window.findChild<QComboBox *>("contextCombo")) {
        QObject::connect(combo, &QComboBox::textActivated, &impl_->window, [](const QString &choice) {
            report("context", choice.toStdString());
        });
    }
}

bool MainWindow::set_picture(rust::Str name, rust::Str path, int width) const {
    auto *label = find_in<QLabel>(impl_->window, text(name));
    if (label == nullptr) {
        return false;
    }
    QPixmap pixmap(text(path));
    if (pixmap.isNull()) {
        return false;
    }
    label->setPixmap(width > 0 ? pixmap.scaledToWidth(width, Qt::SmoothTransformation) : pixmap);
    return true;
}

bool MainWindow::set_visible(rust::Str name, bool visible) const {
    auto *target = find_in(impl_->window, text(name));
    if (target == nullptr) {
        return false;
    }
    target->setVisible(visible);
    return true;
}

void MainWindow::set_shimmer(rust::Str accent, rust::Str bars, rust::Str words, bool animated) const {
    impl_->shimmer_accent = QColor(text(accent));
    impl_->shimmer_bars = QColor(text(bars));
    impl_->shimmer_text = QColor(text(words));
    impl_->shimmer_animated = animated;
}

int MainWindow::filter_table(rust::Str name, rust::Str words) const {
    auto *table = find_in<QTableWidget>(impl_->window, text(name));
    if (table == nullptr) {
        return -1;
    }
    const QString needle = text(words).trimmed();
    int shown = 0;
    for (int row = 0; row < table->rowCount(); ++row) {
        bool match = needle.isEmpty();
        for (int column = 0; !match && column < table->columnCount(); ++column) {
            auto *item = table->item(row, column);
            match = item != nullptr && item->text().contains(needle, Qt::CaseInsensitive);
        }
        table->setRowHidden(row, !match);
        shown += match ? 1 : 0;
    }
    return shown;
}

bool MainWindow::set_headers(rust::Str name, const rust::Vec<rust::String> &labels) const {
    auto *table = find_in<QTableWidget>(impl_->window, text(name));
    if (table == nullptr) {
        return false;
    }
    QStringList heads;
    for (const auto &label : labels) {
        heads << text(rust::Str(label));
    }
    table->setColumnCount(heads.size());
    table->setProperty("sortable", true);
    table->setSortingEnabled(false);
    table->setHorizontalHeaderLabels(heads);
    table->horizontalHeader()->setStretchLastSection(false);
    table->horizontalHeader()->setSectionResizeMode(QHeaderView::Interactive);
    if (heads.size() > 0) {
        table->horizontalHeader()->setSectionResizeMode(0, QHeaderView::Stretch);
    }
    return true;
}

bool MainWindow::set_table(rust::Str name, const rust::Vec<rust::String> &cells, int columns, int check_column,
                           int read_only) const {
    auto *table = find_in<QTableWidget>(impl_->window, text(name));
    if (table == nullptr || columns <= 0) {
        return false;
    }
    const int rows = static_cast<int>(cells.size()) / columns;
    const bool sortable = table->property("sortable").toBool();
    table->setSortingEnabled(false);
    table->clearContents();
    table->setRowCount(rows);
    for (int row = 0; row < rows; ++row) {
        for (int column = 0; column < columns; ++column) {
            const QString value = text(rust::Str(cells[static_cast<std::size_t>(row * columns + column)]));
            if (column == check_column) {
                auto *holder = new QWidget();
                auto *layout = new QHBoxLayout(holder);
                layout->setContentsMargins(0, 0, 0, 0);
                layout->setAlignment(Qt::AlignCenter);
                auto *box = new QCheckBox();
                box->setChecked(value == QStringLiteral("1"));
                layout->addWidget(box);
                table->setCellWidget(row, column, holder);
                continue;
            }
            auto *item = new QTableWidgetItem(value);
            item->setToolTip(value);
            if ((read_only >> column) & 1) {
                item->setFlags(item->flags() & ~Qt::ItemIsEditable);
            }
            table->setItem(row, column, item);
        }
    }
    table->setTextElideMode(Qt::ElideMiddle);
    table->setSortingEnabled(sortable);
    return true;
}

rust::String MainWindow::table_cell(rust::Str name, int row, int column) const {
    auto *table = find_in<QTableWidget>(impl_->window, text(name));
    if (table == nullptr) {
        return rust::String();
    }
    if (auto *holder = table->cellWidget(row, column)) {
        auto *box = holder->findChild<QCheckBox *>();
        return rust::String(box != nullptr && box->isChecked() ? "1" : "0");
    }
    auto *item = table->item(row, column);
    return item == nullptr ? rust::String() : rust::String(item->text().toStdString());
}

int MainWindow::table_rows(rust::Str name) const {
    auto *table = find_in<QTableWidget>(impl_->window, text(name));
    return table == nullptr ? -1 : table->rowCount();
}

bool MainWindow::set_list(rust::Str name, const rust::Vec<rust::String> &items) const {
    auto *list = find_in<QListWidget>(impl_->window, text(name));
    if (list == nullptr) {
        return false;
    }
    list->clear();
    for (const auto &item : items) {
        list->addItem(text(rust::Str(item)));
    }
    return true;
}

rust::Vec<rust::String> MainWindow::list_items(rust::Str name) const {
    rust::Vec<rust::String> items;
    if (auto *list = find_in<QListWidget>(impl_->window, text(name))) {
        for (int row = 0; row < list->count(); ++row) {
            items.push_back(rust::String(list->item(row)->text().toStdString()));
        }
    }
    return items;
}

LoadingShimmer *MainWindow::shimmer_of(const QString &name) const {
    Impl &impl = *impl_;
    if (auto *known = impl.shimmers.value(name, nullptr)) {
        return known;
    }
    auto *table = find_in<QTableWidget>(impl.window, name);
    if (table == nullptr) {
        return nullptr;
    }
    auto *made = new LoadingShimmer(table, impl.shimmer_accent, impl.shimmer_bars, impl.shimmer_text,
                                    impl.shimmer_animated);
    impl.shimmers.insert(name, made);
    return made;
}

bool MainWindow::set_loading(rust::Str name, bool loading) const {
    auto *shimmer = shimmer_of(text(name));
    if (shimmer == nullptr) {
        return false;
    }
    shimmer->set_active(loading);
    return true;
}

bool MainWindow::set_empty_message(rust::Str name, rust::Str message) const {
    auto *shimmer = shimmer_of(text(name));
    if (shimmer == nullptr) {
        return false;
    }
    shimmer->set_message(text(message));
    return true;
}

bool MainWindow::is_loading(rust::Str name) const {
    auto *shimmer = impl_->shimmers.value(text(name), nullptr);
    return shimmer != nullptr && shimmer->active();
}

void MainWindow::set_access(rust::Str label, rust::Str tone, bool unlocked, rust::Str tip) const {
    impl_->access->show_access(text(label), QColor(text(tone)), unlocked, text(tip));
}

void MainWindow::set_custom_frame(bool custom) const { impl_->frame->set_custom(custom); }

bool MainWindow::custom_frame() const { return impl_->frame->custom(); }

void MainWindow::set_health(rust::Str state, rust::Str tooltip) const {
    impl_->health->set_state(text(state), text(tooltip));
}

void MainWindow::set_chevron_color(rust::Str color) const {
    for (auto *chevron : impl_->chevrons) {
        chevron->set_color(QColor(text(color)));
    }
}

int MainWindow::section_open(rust::Str frame) const {
    auto *target = find_in(impl_->window, text(frame));
    return target == nullptr ? -1 : static_cast<int>(target->property("open").toBool());
}

bool MainWindow::set_checked(rust::Str name, bool checked) const {
    auto *box = find_in<QAbstractButton>(impl_->window, text(name));
    if (box == nullptr) {
        return false;
    }
    box->setChecked(checked);
    return true;
}

int MainWindow::is_checked(rust::Str name) const {
    auto *box = find_in<QAbstractButton>(impl_->window, text(name));
    return box == nullptr ? -1 : static_cast<int>(box->isChecked());
}

bool MainWindow::set_combo(rust::Str name, const rust::Vec<rust::String> &labels, const rust::Vec<rust::String> &values,
                           rust::Str selected) const {
    auto *combo = find_in<QComboBox>(impl_->window, text(name));
    if (combo == nullptr) {
        return false;
    }
    const QSignalBlocker blocker(combo);
    combo->clear();
    for (std::size_t index = 0; index < labels.size() && index < values.size(); ++index) {
        combo->addItem(text(rust::Str(labels[index])), text(rust::Str(values[index])));
    }
    combo->setCurrentIndex(qMax(0, combo->findData(text(selected))));
    return true;
}

rust::String MainWindow::combo_value(rust::Str name) const {
    auto *combo = find_in<QComboBox>(impl_->window, text(name));
    return combo == nullptr ? rust::String() : rust::String(combo->currentData().toString().toStdString());
}

int MainWindow::current_page() const { return impl_->form.pages->currentIndex(); }

int MainWindow::run(rust::Str picture) const {
    impl_->window.show();
    if (picture.size() > 0) {
        // what other threads posted right now has a moment to arrive before the picture
        QElapsedTimer waited;
        waited.start();
        while (waited.elapsed() < 400) {
            QCoreApplication::processEvents(QEventLoop::AllEvents, 50);
        }
        return impl_->window.grab().save(text(picture)) ? 0 : 1;
    }
    return QApplication::exec();
}

std::unique_ptr<MainWindow> kubescope_ui_main_window() {
    kubescope_ui_application();
    return std::make_unique<MainWindow>();
}

bool kubescope_ui_write_icon(rust::Str kind, rust::Str color, rust::Str path) {
    const QString name = text(kind);
    const QColor paint(text(color));
    QSize size(10, 6);
    if (name == "sort-up" || name == "sort-down") size = QSize(9, 6);
    if (name == "close") size = QSize(10, 10);
    if (name == "check") size = QSize(14, 14);
    if (name == "divider") size = QSize(2, 16);
    QPixmap pixmap(size);
    pixmap.fill(Qt::transparent);
    QPainter painter(&pixmap);
    painter.setRenderHint(QPainter::Antialiasing);
    if (name == "chevron") {
        painter.setPen(Qt::NoPen);
        painter.setBrush(paint);
        painter.drawPolygon(QPolygonF({QPointF(0, 0), QPointF(10, 0), QPointF(5, 6)}));
    } else if (name == "sort-up" || name == "sort-down") {
        painter.setPen(Qt::NoPen);
        painter.setBrush(paint);
        if (name == "sort-up") {
            painter.drawPolygon(QPolygonF({QPointF(0, 6), QPointF(9, 6), QPointF(4.5, 0)}));
        } else {
            painter.drawPolygon(QPolygonF({QPointF(0, 0), QPointF(9, 0), QPointF(4.5, 6)}));
        }
    } else if (name == "close") {
        QPen pen(paint, 1.6);
        pen.setCapStyle(Qt::RoundCap);
        painter.setPen(pen);
        painter.drawLine(QPointF(1.5, 1.5), QPointF(8.5, 8.5));
        painter.drawLine(QPointF(8.5, 1.5), QPointF(1.5, 8.5));
    } else if (name == "check") {
        QPen pen(paint, 2.0);
        pen.setCapStyle(Qt::RoundCap);
        pen.setJoinStyle(Qt::RoundJoin);
        painter.setPen(pen);
        painter.drawPolyline(QPolygonF({QPointF(2.5, 7.0), QPointF(5.5, 10.0), QPointF(11.5, 3.5)}));
    } else if (name == "divider") {
        painter.setRenderHint(QPainter::Antialiasing, false);
        QColor line = paint;
        line.setAlpha(110);
        painter.fillRect(QRectF(1, 0, 1, 16), line);
    } else {
        return false;
    }
    painter.end();
    return pixmap.save(text(path), "PNG");
}

void kubescope_ui_process_events() { QCoreApplication::processEvents(); }
