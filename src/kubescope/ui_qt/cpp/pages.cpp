// Builds every page from its generated header. For now this is what proves the forms
// and the promoted widgets compile and open; the pages get their behavior one by one.
#include <QApplication>
#include <QTextDocument>
#include <QRegularExpression>
#include <QGridLayout>
#include <QAbstractSpinBox>
#include <QComboBox>
#include <QMenu>
#include <QDockWidget>
#include <QTextBrowser>
#include <QPlainTextEdit>
#include <QTabWidget>
#include <QCheckBox>
#include <QEasingCurve>
#include <QFileDialog>
#include <QFrame>
#include <QHBoxLayout>
#include <QHeaderView>
#include <QItemSelectionModel>
#include <QLineEdit>
#include <QListWidget>
#include <QMouseEvent>
#include <QPushButton>
#include <QScrollBar>
#include <QTableWidget>
#include <QTimer>
#include <QVariantAnimation>
#include <QPen>
#include <QRectF>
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
#include <QMap>
#include <QPropertyAnimation>
#include <QPixmap>
#include <QAbstractButton>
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

namespace {
/// Keeps the wheel from changing a select just because the cursor rests on it while the page
/// scrolls: a select changes by a click on its list or by the keys. The wheel goes to the widget
/// around it instead (a port of `wheel_guard.py`). The event may reach the line edit inside a spin
/// box or an editable select, so the select is looked for upwards.
class WheelGuard : public QObject {
protected:
    bool eventFilter(QObject *watched, QEvent *event) override {
        if (event->type() != QEvent::Wheel || !watched->isWidgetType()) {
            return false;
        }
        QWidget *select = static_cast<QWidget *>(watched);
        while (select != nullptr && qobject_cast<QComboBox *>(select) == nullptr &&
               qobject_cast<QAbstractSpinBox *>(select) == nullptr) {
            select = select->parentWidget();
        }
        if (select == nullptr) {
            return false;
        }
        if (QWidget *parent = select->parentWidget()) {
            QApplication::sendEvent(parent, event);
        }
        return true;
    }
};
}  // namespace

/// Starts the Qt application the tests and the window share.
void kubescope_ui_application() {
    static int argc = 1;
    static char name[] = "kubescope-next";
    static char *argv[] = {name, nullptr};
    // Never deleted: tearing it down at process exit, from whichever thread exits, crashes Qt.
    static QApplication *application = new QApplication(argc, argv);
    static WheelGuard *guard = new WheelGuard();  // kept for as long as the application
    application->installEventFilter(guard);
}

namespace {
QString text(rust::Str value) { return QString::fromUtf8(value.data(), static_cast<int>(value.size())); }
}  // namespace

namespace {
constexpr int kMenuMin = 180;
constexpr int kMenuMax = 560;
constexpr int kMenuUsual = 240;
constexpr int kGrip = 6;

/// The strip at the right edge of the side menu that is dragged to make it wider or narrower;
/// a double click goes back to the usual width.
class SidebarGrip : public QWidget {
public:
    explicit SidebarGrip(QWidget *sidebar) : QWidget(sidebar), sidebar_(sidebar) {
        setCursor(Qt::SizeHorCursor);
        sidebar->installEventFilter(this);
        place();
    }

protected:
    void mousePressEvent(QMouseEvent *event) override {
        origin_ = event->globalPosition().toPoint();
        start_ = sidebar_->width();
        dragging_ = true;
    }
    void mouseMoveEvent(QMouseEvent *event) override {
        if (dragging_) {
            const int moved = event->globalPosition().toPoint().x() - origin_.x();
            sidebar_->setFixedWidth(qBound(kMenuMin, start_ + moved, kMenuMax));
        }
    }
    void mouseReleaseEvent(QMouseEvent *) override {
        if (dragging_) {
            dragging_ = false;
            report("sidebar_width", std::to_string(sidebar_->width()));
        }
    }
    void mouseDoubleClickEvent(QMouseEvent *) override {
        sidebar_->setFixedWidth(kMenuUsual);
        report("sidebar_width", "0");
    }
    bool eventFilter(QObject *watched, QEvent *event) override {
        if (watched == sidebar_ && event->type() == QEvent::Resize) {
            place();
        }
        return false;
    }

private:
    void place() {
        setGeometry(sidebar_->width() - kGrip, 0, kGrip, sidebar_->height());
        raise();
    }
    QWidget *sidebar_;
    QPoint origin_;
    int start_ = 0;
    bool dragging_ = false;
};
} // namespace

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
    /// A button that shows the spinner while the work it starts runs.
    struct Busy {
        QPushButton *button = nullptr;
        QTimer *timer = nullptr;
        QIcon icon;
        int angle = 0;
    };
    QMap<QString, Busy> busy;
    SidebarGrip *grip = nullptr;
    QStringList next_keys;  // the keys the next table fill gives its rows
    QVariantAnimation *slide = nullptr;
    bool menu_collapsed = false;
    int menu_width = kMenuUsual;  // what the menu is wide when it is shown
    QColor menu_icon{"#4f5966"};
    bool animated = true;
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
        wire_sidebar();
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
    void style_toggle() {
        auto *button = form.sidebarToggleButton;
        button->setIcon(chrome_icon(menu_collapsed ? "sidebar-hidden" : "sidebar-shown", menu_icon));
        button->setToolTip(menu_collapsed ? "Show the side menu" : "Hide the side menu");
    }

    /// Slides the side menu away or back, by its width: the page grows into the room it leaves.
    void slide_menu(bool collapse) {
        if (collapse == menu_collapsed) {
            return;
        }
        menu_collapsed = collapse;
        auto *bar = form.sidebar;
        slide->stop();
        const int from = collapse ? bar->width() : 0;
        const int to = collapse ? 0 : menu_width;
        if (!collapse) {
            bar->setFixedWidth(0);
            bar->show();
        }
        style_toggle();
        report("sidebar_collapsed", collapse ? "1" : "0");
        if (!animated) {
            bar->setFixedWidth(to);
            if (collapse) {
                bar->hide();
            }
            return;
        }
        slide->setStartValue(from);
        slide->setEndValue(to);
        slide->start();
    }

    void wire_sidebar() {
        grip = new SidebarGrip(form.sidebar);
        slide = new QVariantAnimation(&window);
        slide->setDuration(220);
        slide->setEasingCurve(QEasingCurve::InOutCubic);
        QObject::connect(slide, &QVariantAnimation::valueChanged, &window,
                         [this](const QVariant &width) { form.sidebar->setFixedWidth(width.toInt()); });
        QObject::connect(slide, &QVariantAnimation::finished, &window, [this]() {
            if (menu_collapsed) {
                form.sidebar->hide();
            } else {
                form.sidebar->setFixedWidth(menu_width);
            }
        });
        QObject::connect(form.sidebarToggleButton, &QPushButton::clicked, &window,
                         [this]() { slide_menu(!menu_collapsed); });
        form.sidebar->setFixedWidth(menu_width);
        style_toggle();
    }

    /// The lists of the Settings page that grow and shrink with their buttons.
    void wire_settings() {
        // the cards of each section of the page: General has the ones that are not named here
        auto show_section = [this](int section) {
            const QMap<QString, int> sections{
                {"kubeconfigCard", 2}, {"loginCard", 2}, {"contextsCard", 2},
                {"shortcutsCard", 3},  {"integrationsCard", 4}, {"extensionsCard", 5},
            };
            for (auto *card : settings.settingsContent->findChildren<QFrame *>(
                     QString(), Qt::FindDirectChildrenOnly)) {
                card->setVisible(sections.value(card->objectName(), 0) == section);
            }
            settings.generalSectionButton->setChecked(section == 0);
            settings.kubeSectionButton->setChecked(section == 2);
            settings.shortcutsSectionButton->setChecked(section == 3);
            settings.integrationsSectionButton->setChecked(section == 4);
            settings.extensionsSectionButton->setChecked(section == 5);
            settings.settingsScroll->verticalScrollBar()->setValue(0);
        };
        const QList<std::pair<QPushButton *, int>> tabs{
            {settings.generalSectionButton, 0},      {settings.kubeSectionButton, 2},
            {settings.shortcutsSectionButton, 3},    {settings.integrationsSectionButton, 4},
            {settings.extensionsSectionButton, 5},
        };
        for (const auto &[button, section] : tabs) {
            QObject::connect(button, &QPushButton::clicked, &window,
                             [show_section, section = section]() { show_section(section); });
        }
        show_section(0);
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
    if (text(button) == "sidebarToggleButton") {
        impl_->menu_icon = QColor(text(off));
        impl_->style_toggle();
        return true;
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
            for (auto *extra : impl_->window.findChildren<QAbstractButton *>(QString(), Qt::FindChildrenRecursively)) {
                if (extra->property("extension").toBool()) {
                    extra->setChecked(false);
                }
            }
        });
    }
    return found;
}

bool MainWindow::add_extension_entry(rust::Str section, rust::Str group, rust::Str title, rust::Str id) const {
    auto *nav = impl_->window.findChild<QWidget *>("sidebarNav");
    auto *layout = nav == nullptr ? nullptr : qobject_cast<QVBoxLayout *>(nav->layout());
    if (layout == nullptr) {
        return false;
    }
    const QString section_name = text(section);
    const QString label_name = "extSection_" + section_name;
    int at = layout->count();
    if (at > 0 && layout->itemAt(at - 1)->spacerItem() != nullptr) {
        --at;  // keep the spring at the foot of the menu
    }
    auto *label = nav->findChild<QLabel *>(label_name);
    if (label == nullptr) {
        label = new QLabel(section_name.toUpper(), nav);
        label->setVisible(false);
        layout->insertWidget(at++, label);
        label->setObjectName(label_name);
        if (auto *model = nav->findChild<QLabel *>("navSection")) {
            label->setFont(model->font());
            label->setContentsMargins(model->contentsMargins());
            label->setStyleSheet(model->styleSheet());
        }
    }
    QVBoxLayout *body = nullptr;
    QWidget *holder = nullptr;
    QWidget *header = nullptr;
    const QString group_name = text(group);
    if (group_name.isEmpty()) {
        body = layout;
    } else {
        const QString key = "extGroup_" + section_name + "_" + group_name;
        header = nav->findChild<QWidget *>(key);
        if (header == nullptr) {
            auto *button = new QPushButton(group_name, nav);
            button->setObjectName(key);
            button->setProperty("nav", "true");
            button->setMinimumHeight(24);
            button->setVisible(false);
            QSizePolicy policy = button->sizePolicy();
            policy.setHorizontalPolicy(QSizePolicy::Ignored);
            button->setSizePolicy(policy);
            auto *frame = new QFrame(nav);
            frame->setObjectName(key + "_body");
            auto *frame_layout = new QVBoxLayout(frame);
            frame_layout->setContentsMargins(4, 0, 0, 0);
            frame_layout->setSpacing(0);
            frame->setVisible(false);
            layout->insertWidget(at++, button);
            layout->insertWidget(at++, frame);
            auto *chevron = new NavChevron(button);
            chevron->set_open(true);
            QObject::connect(button, &QAbstractButton::clicked, frame, [frame, chevron]() {
                const bool opening = !frame->property("shown").toBool();
                chevron->set_open(opening);
                frame->setProperty("shown", opening);
                frame->setVisible(opening && frame->property("any").toBool());
            });
            frame->setProperty("shown", true);
            header = button;
        }
        holder = header->parentWidget()->findChild<QWidget *>(header->objectName() + "_body");
        body = qobject_cast<QVBoxLayout *>(holder->layout());
    }
    auto *entry = new QPushButton(text(title), nav);
    entry->setObjectName("extNav_" + text(id));
    entry->setProperty("nav", "true");
    entry->setProperty("extension", true);
    entry->setProperty("ext_section", section_name);
    entry->setProperty("ext_group", group_name);
    entry->setCheckable(true);
    entry->setMinimumHeight(20);
    entry->setVisible(false);
    QSizePolicy policy = entry->sizePolicy();
    policy.setHorizontalPolicy(QSizePolicy::Ignored);
    entry->setSizePolicy(policy);
    if (body == layout) {
        layout->insertWidget(at, entry);
    } else {
        body->addWidget(entry);
    }
    const std::string key = text(id).toStdString();
    QObject::connect(entry, &QAbstractButton::clicked, &impl_->window, [this, entry, key]() {
        impl_->form.pages->setCurrentIndex(1);
        impl_->show_refresh_button(1);
        for (auto *other : impl_->window.findChildren<QAbstractButton *>(QString(), Qt::FindChildrenRecursively)) {
            if (other->property("nav").isValid() && other->isCheckable()) {
                other->setChecked(other == entry);
            }
        }
        report("extension_page", key);
    });
    return true;
}

bool MainWindow::set_info_grid(rust::Str name, const rust::Vec<rust::String> &titles,
                               const rust::Vec<rust::String> &values, const rust::Vec<int> &spans) const {
    auto *grid_owner = impl_->window.findChild<QWidget *>(text(name));
    auto *grid = impl_->window.findChild<QGridLayout *>(text(name));
    (void)grid_owner;
    if (grid == nullptr) {
        return false;
    }
    while (auto *item = grid->takeAt(0)) {
        if (item->widget() != nullptr) {
            item->widget()->hide();
            item->widget()->deleteLater();
        }
        delete item;
    }
    constexpr int columns = 4;
    int row = 0;
    int column = 0;
    for (std::size_t index = 0; index < titles.size() && index < values.size() && index < spans.size(); ++index) {
        const int span = qBound(1, spans[index], columns);
        if (column + span > columns) {
            ++row;
            column = 0;
        }
        const QString body = text(rust::Str(values[index])).toHtmlEscaped().replace("\n", "<br>");
        auto *cell = new QLabel(QString("<b>%1</b><br>%2").arg(text(rust::Str(titles[index])).toHtmlEscaped(), body));
        cell->setTextFormat(Qt::RichText);
        cell->setTextInteractionFlags(Qt::TextSelectableByMouse);
        cell->setMinimumHeight(cell->sizeHint().height());
        grid->addWidget(cell, row, column, 1, span);
        column += span;
        if (column >= columns) {
            ++row;
            column = 0;
        }
    }
    return true;
}

bool MainWindow::set_row_actions(const rust::Vec<rust::String> &ids, const rust::Vec<rust::String> &labels) const {
    auto *table = impl_->window.findChild<QTableWidget *>("workloadTable");
    if (table == nullptr) {
        return false;
    }
    QStringList list;
    for (std::size_t index = 0; index < ids.size() && index < labels.size(); ++index) {
        list << text(rust::Str(ids[index])) + "\t" + text(rust::Str(labels[index]));
    }
    table->setProperty("row_actions", list);
    if (!table->property("row_menu").toBool()) {
        table->setProperty("row_menu", true);
        table->setContextMenuPolicy(Qt::CustomContextMenu);
        QObject::connect(table, &QWidget::customContextMenuRequested, table, [this, table](const QPoint &where) {
            const int row = table->rowAt(where.y());
            auto *item = row < 0 ? nullptr : table->item(row, 0);
            if (item == nullptr) {
                return;
            }
            table->selectRow(row);
            QMenu menu(&impl_->window);
            auto *details = menu.addAction("Details");
            QMap<QAction *, QString> chosen;
            for (const QString &entry : table->property("row_actions").toStringList()) {
                const auto parts = entry.split('\t');
                if (parts.size() == 2) {
                    chosen.insert(menu.addAction(parts[1]), parts[0]);
                }
            }
            auto *picked = menu.exec(table->viewport()->mapToGlobal(where));
            const std::string key = item->data(Qt::UserRole).toString().toStdString();
            if (picked == details) {
                report("details", key);
            } else if (picked != nullptr && chosen.contains(picked)) {
                report("row_action", chosen.value(picked).toStdString() + "|" + key);
            }
        });
    }
    return true;
}

int MainWindow::enable_pin_menus() const {
    int found = 0;
    for (auto *button : impl_->window.findChildren<QAbstractButton *>(QString(), Qt::FindChildrenRecursively)) {
        const QString name = button->objectName();
        const bool entry = name.startsWith("extNav_") || (name.startsWith("nav") && button->property("nav").isValid());
        // the entries that fold a group, and the overview pages, are not pinned
        if (!entry || button->property("pin_menu").toBool() || name == "navWorkloads" || name == "navNetwork" ||
            name == "navConfig" || name == "navOverview" || name == "navWorkloadsOverview" || name == "navForwards") {
            continue;
        }
        button->setProperty("pin_menu", true);
        button->setContextMenuPolicy(Qt::CustomContextMenu);
        QObject::connect(button, &QWidget::customContextMenuRequested, button, [this, button](const QPoint &where) {
            QMenu menu(&impl_->window);
            const bool pinned = button->property("pinned").toBool();
            auto *action = menu.addAction(pinned ? "Unpin from the top" : "Pin to the top");
            if (menu.exec(button->mapToGlobal(where)) == action) {
                report("pin_toggle", button->objectName().toStdString());
            }
        });
        ++found;
    }
    return found;
}

bool MainWindow::set_pins(const rust::Vec<rust::String> &keys, const rust::Vec<rust::String> &titles,
                          const rust::Vec<rust::String> &buttons) const {
    auto *bar = impl_->window.findChild<QWidget *>("pinnedBar");
    auto *layout = bar == nullptr ? nullptr : qobject_cast<QHBoxLayout *>(bar->layout());
    if (layout == nullptr) {
        return false;
    }
    while (auto *item = layout->takeAt(0)) {
        delete item->widget();
        delete item;
    }
    for (auto *button : impl_->window.findChildren<QAbstractButton *>(QString(), Qt::FindChildrenRecursively)) {
        button->setProperty("pinned", false);
    }
    for (std::size_t index = 0; index < keys.size() && index < titles.size() && index < buttons.size(); ++index) {
        auto *target = impl_->window.findChild<QAbstractButton *>(text(rust::Str(buttons[index])));
        if (target == nullptr) {
            continue;
        }
        target->setProperty("pinned", true);
        auto *tab = new QFrame(bar);
        tab->setObjectName("pinTab");
        auto *row = new QHBoxLayout(tab);
        row->setContentsMargins(8, 0, 2, 0);
        row->setSpacing(2);
        auto *open = new QPushButton(text(rust::Str(titles[index])), tab);
        open->setObjectName("pinOpen");
        open->setFlat(true);
        open->setCursor(Qt::PointingHandCursor);
        auto *close = new QPushButton(QString::fromUtf8("\u00d7"), tab);
        close->setObjectName("pinClose");
        close->setFlat(true);
        close->setFixedWidth(20);
        close->setToolTip("Unpin from the top");
        row->addWidget(open);
        row->addWidget(close);
        const std::string key = text(rust::Str(keys[index])).toStdString();
        QObject::connect(open, &QPushButton::clicked, tab, [target]() { target->click(); });
        QObject::connect(close, &QPushButton::clicked, tab, [this, key]() { report("pin_toggle_key", key); });
        tab->setContextMenuPolicy(Qt::CustomContextMenu);
        QObject::connect(tab, &QWidget::customContextMenuRequested, tab, [this, tab, key](const QPoint &where) {
            QMenu menu(&impl_->window);
            auto *one = menu.addAction("Close");
            auto *all = menu.addAction("Close all");
            auto *chosen = menu.exec(tab->mapToGlobal(where));
            if (chosen == one) {
                report("pin_toggle_key", key);
            } else if (chosen == all) {
                report("pin_clear", "");
            }
        });
        layout->addWidget(tab);
    }
    bar->setVisible(layout->count() > 0);
    return true;
}

namespace {
/// Keeps the chat button and its panel in the lower right corner of the window.
class CornerAnchor : public QObject {
public:
    CornerAnchor(QWidget *window, QWidget *button, QWidget *panel) : QObject(window), window_(window), button_(button), panel_(panel) {
        window->installEventFilter(this);
        place();
    }

    void place() const {
        const int margin = 18;
        const int foot = 44;  // the footer of the window stays free
        button_->move(window_->width() - button_->width() - margin, window_->height() - button_->height() - foot);
        panel_->setFixedSize(qMin(400, window_->width() - 2 * margin), qMin(560, window_->height() - 140));
        panel_->move(window_->width() - panel_->width() - margin, button_->y() - panel_->height() - 10);
        button_->raise();
        if (panel_->isVisible()) {
            panel_->raise();
        }
    }

protected:
    bool eventFilter(QObject *watched, QEvent *event) override {
        if (watched == window_ && (event->type() == QEvent::Resize || event->type() == QEvent::Show)) {
            place();
        }
        return QObject::eventFilter(watched, event);
    }

private:
    QWidget *window_;
    QWidget *button_;
    QWidget *panel_;
};

QIcon chat_bubble_icon() {
    QPixmap pixmap(48, 48);
    pixmap.fill(Qt::transparent);
    QPainter painter(&pixmap);
    painter.setRenderHint(QPainter::Antialiasing);
    painter.setPen(Qt::NoPen);
    painter.setBrush(Qt::white);
    painter.drawRoundedRect(QRectF(8, 10, 32, 22), 8, 8);
    QPolygonF tail;
    tail << QPointF(14, 30) << QPointF(14, 40) << QPointF(24, 31);
    painter.drawPolygon(tail);
    painter.setBrush(QColor("#5b4bd5"));
    for (const int x : {17, 24, 31}) {
        painter.drawEllipse(QPointF(x, 21), 2.2, 2.2);
    }
    return QIcon(pixmap);
}
}  // namespace

bool MainWindow::add_chat_panel(rust::Str title) const {
    if (impl_->window.findChild<QWidget *>("chatDock") != nullptr) {
        return true;
    }
    auto *panel = new QFrame(&impl_->window);
    panel->setObjectName("chatDock");
    panel->setFrameShape(QFrame::StyledPanel);
    panel->setAutoFillBackground(true);
    auto *layout = new QVBoxLayout(panel);
    layout->setContentsMargins(12, 10, 12, 12);
    layout->setSpacing(8);
    auto *heading = new QLabel(text(title), panel);
    heading->setStyleSheet("font-weight: 700; font-size: 14px;");
    auto *transcript = new QTextBrowser(panel);
    transcript->setObjectName("chatTranscript");
    transcript->setOpenExternalLinks(true);
    auto *row = new QHBoxLayout();
    auto *input = new QLineEdit(panel);
    input->setObjectName("chatInput");
    input->setPlaceholderText("Ask about this cluster...");
    auto *send = new QPushButton("Send", panel);
    send->setObjectName("chatSend");
    row->addWidget(input, 1);
    row->addWidget(send);
    layout->addWidget(heading);
    layout->addWidget(transcript, 1);
    layout->addLayout(row);
    panel->hide();
    auto ask = [this, transcript, input, send]() {
        const QString question = input->text().trimmed();
        if (question.isEmpty() || !send->isEnabled()) {
            return;
        }
        transcript->append("<p><b>You</b><br>" + question.toHtmlEscaped() + "</p>");
        transcript->append("<p><i>Gabi is thinking...</i></p>");
        input->clear();
        send->setEnabled(false);
        report("chat_ask", question.toStdString());
    };
    QObject::connect(send, &QPushButton::clicked, panel, ask);
    QObject::connect(input, &QLineEdit::returnPressed, panel, ask);
    // the round button of the corner that opens and closes the panel
    auto *button = new QPushButton(&impl_->window);
    button->setObjectName("chatButton");
    button->setFixedSize(48, 48);
    button->setIcon(chat_bubble_icon());
    button->setIconSize(QSize(30, 30));
    button->setCheckable(true);
    button->setCursor(Qt::PointingHandCursor);
    button->setToolTip(text(title));
    button->setStyleSheet("QPushButton { background: #5b4bd5; border: none; border-radius: 24px; }"
                          "QPushButton:hover { background: #6d5ee6; }");
    QObject::connect(button, &QPushButton::toggled, panel, [panel, input](bool on) {
        panel->setVisible(on);
        if (on) {
            panel->raise();
            input->setFocus();
        }
    });
    auto *anchor = new CornerAnchor(&impl_->window, button, panel);
    button->show();
    anchor->place();
    return true;
}

bool MainWindow::show_chat_answer(rust::Str text_in, bool failed) const {
    auto *transcript = impl_->window.findChild<QTextBrowser *>("chatTranscript");
    auto *send = impl_->window.findChild<QPushButton *>("chatSend");
    if (transcript == nullptr) {
        return false;
    }
    // the answer is markdown (lists, code, bold): drawn as such
    QTextDocument markdown;
    markdown.setMarkdown(text(text_in));
    transcript->append(QString("<p><b>%1</b></p>").arg(failed ? "Problem" : "Gabi"));
    transcript->append(failed ? text(text_in).toHtmlEscaped() : markdown.toHtml());
    if (send != nullptr) {
        send->setEnabled(true);
    }
    return true;
}

bool MainWindow::set_extension_visible(rust::Str id, bool shown) const {
    auto *entry = impl_->window.findChild<QWidget *>("extNav_" + text(id));
    if (entry == nullptr) {
        return false;
    }
    entry->setProperty("ext_on", shown);
    entry->setVisible(shown);
    const QString section = entry->property("ext_section").toString();
    const QString group = entry->property("ext_group").toString();
    bool section_any = false;
    bool group_any = false;
    for (auto *other : impl_->window.findChildren<QWidget *>(QString(), Qt::FindChildrenRecursively)) {
        if (!other->property("extension").toBool() || other->property("ext_section").toString() != section) {
            continue;
        }
        const bool on = other->property("ext_on").toBool();
        section_any = section_any || on;
        if (other->property("ext_group").toString() == group) {
            group_any = group_any || on;
        }
    }
    if (auto *label = impl_->window.findChild<QWidget *>("extSection_" + section)) {
        label->setVisible(section_any);
    }
    if (!group.isEmpty()) {
        const QString key = "extGroup_" + section + "_" + group;
        if (auto *header = impl_->window.findChild<QWidget *>(key)) {
            header->setVisible(group_any);
        }
        if (auto *frame = impl_->window.findChild<QWidget *>(key + "_body")) {
            frame->setProperty("any", group_any);
            frame->setVisible(group_any && frame->property("shown").toBool());
        }
    }
    return true;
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
        frame->setMaximumHeight(0);  // the menu starts with the groups folded, as the original
        frame->setProperty("open", false);
        auto *animation = new QPropertyAnimation(frame, "maximumHeight", frame);
        animation->setDuration(180);
        animation->setEasingCurve(QEasingCurve::InOutCubic);
        NavChevron *chevron = impl_->chevrons.value(text(buttons[index]), nullptr);
        if (chevron != nullptr) {
            chevron->set_open(false);
        }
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
    auto *target = find_in<QAbstractButton>(impl_->window, text(button));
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
    auto *target = find_in(impl_->window, text(name));
    return target == nullptr ? -1 : static_cast<int>(!target->isHidden());
}

namespace {
/// Shows `shown` in a label, counting its first number up from the one the label had (or from
/// zero), so a value that changed is seen changing. It is set at once when the label already
/// shows it or has no number.
void count_up(QLabel *label, const QString &shown) {
    static const QRegularExpression number(QStringLiteral("\\d+(?:([.,])(\\d+))?"));
    const QString previous = label->property("countedText").toString();
    if (auto *running = label->property("countAnimation").value<QObject *>()) {
        running->deleteLater();
    }
    label->setText(shown);
    label->setProperty("countedText", shown);
    const auto found = number.match(shown);
    if (!found.hasMatch() || shown == previous) {
        return;
    }
    const QString separator = found.captured(1).isEmpty() ? QStringLiteral(".") : found.captured(1);
    const int decimals = found.captured(2).size();
    const double target = found.captured(0).replace(',', '.').toDouble();
    const auto before = number.match(previous);
    const double start = before.hasMatch() ? before.captured(0).replace(',', '.').toDouble() : 0.0;
    if (start == target) {
        return;
    }
    auto *animation = new QVariantAnimation(label);
    animation->setStartValue(start);
    animation->setEndValue(target);
    animation->setDuration(750);
    animation->setEasingCurve(QEasingCurve::OutCubic);
    const qsizetype from = found.capturedStart(0);
    const qsizetype to = found.capturedEnd(0);
    auto show = [label, shown, from, to, decimals, separator](double value) {
        label->setText(shown.left(from) + QString::number(value, 'f', decimals).replace('.', separator) + shown.mid(to));
    };
    QObject::connect(animation, &QVariantAnimation::valueChanged, label, [show](const QVariant &value) { show(value.toDouble()); });
    QObject::connect(animation, &QVariantAnimation::finished, label, [label, shown]() { label->setText(shown); });
    label->setProperty("countAnimation", QVariant::fromValue<QObject *>(animation));
    show(start);  // from the first frame, not after a flash of the final text
    animation->start(QAbstractAnimation::DeleteWhenStopped);
}
}  // namespace

bool MainWindow::set_text(rust::Str name, rust::Str value) const {
    auto *target = find_in(impl_->window, text(name));
    if (target == nullptr) {
        return false;
    }
    if (auto *plain = qobject_cast<QPlainTextEdit *>(target)) {
        plain->setPlainText(text(value));
        return true;
    }
    // the numbers of the overview count up from the one they showed (`count_up` of the original)
    if (auto *label = qobject_cast<QLabel *>(target); label != nullptr && label->objectName().endsWith("Value")) {
        count_up(label, text(value));
        return true;
    }
    return target->setProperty("text", text(value));
}

bool MainWindow::show_page(int page, rust::Str title_of_tab_widget, int tab, rust::Str tab_title) const {
    impl_->form.pages->setCurrentIndex(page);
    impl_->show_refresh_button(page);
    if (auto *tabs = find_in<QTabWidget>(impl_->window, text(title_of_tab_widget))) {
        if (tab >= 0 && tab < tabs->count()) {
            tabs->setTabText(tab, text(tab_title));
        }
    }
    return true;
}

void MainWindow::set_row_keys(const rust::Vec<rust::String> &keys) const {
    impl_->next_keys.clear();
    for (const auto &key : keys) {
        impl_->next_keys.append(text(rust::Str(key)));
    }
}

bool MainWindow::set_bar(rust::Str name, int percent, rust::Str level) const {
    auto *bar = find_in<QProgressBar>(impl_->window, text(name));
    if (bar == nullptr) {
        return false;
    }
    // the bar grows (or shrinks) to its value instead of jumping (`fill_bar` of the original)
    if (auto *running = bar->property("fillAnimation").value<QObject *>()) {
        running->deleteLater();
    }
    if (bar->value() == percent || !bar->isVisibleTo(&impl_->window)) {
        bar->setValue(percent);
    } else {
        auto *animation = new QPropertyAnimation(bar, "value", bar);
        animation->setStartValue(bar->value());
        animation->setEndValue(percent);
        animation->setDuration(750);
        animation->setEasingCurve(QEasingCurve::OutCubic);
        QObject::connect(animation, &QPropertyAnimation::finished, bar, [bar, percent]() { bar->setValue(percent); });
        bar->setProperty("fillAnimation", QVariant::fromValue<QObject *>(animation));
        animation->start(QAbstractAnimation::DeleteWhenStopped);
    }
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
    // a list: Details opens the row that is selected, and so does a double click
    if (auto *table = impl_->window.findChild<QTableWidget *>("workloadTable")) {
        auto open = [table](int row) {
            if (auto *item = table->item(row, 0)) {
                report("details", item->data(Qt::UserRole).toString().toStdString());
            }
        };
        QObject::connect(table, &QTableWidget::cellDoubleClicked, &impl_->window,
                         [open](int row, int) { open(row); });
        if (auto *button = impl_->window.findChild<QAbstractButton *>("detailsButton")) {
            QObject::connect(button, &QAbstractButton::clicked, &impl_->window, [table, open]() {
                const auto rows = table->selectionModel()->selectedRows();
                if (!rows.isEmpty()) {
                    open(rows.first().row());
                }
            });
        }
    }
    if (auto *table = impl_->window.findChild<QTableWidget *>("workloadTable")) {
        if (auto *button = impl_->window.findChild<QAbstractButton *>("logsButton")) {
            QObject::connect(button, &QAbstractButton::clicked, &impl_->window, [table]() {
                const auto rows = table->selectionModel()->selectedRows();
                if (!rows.isEmpty()) {
                    if (auto *item = table->item(rows.first().row(), 0)) {
                        report("logs", item->data(Qt::UserRole).toString().toStdString());
                    }
                }
            });
        }
    }
    // the Forwards page: stop the one that is selected, stop all, take away those that ended
    if (auto *table = find_in<QTableWidget>(impl_->window, "forwardsHost/forwardsTable")) {
        if (auto *stop = find_in<QAbstractButton>(impl_->window, "forwardsHost/stopButton")) {
            QObject::connect(stop, &QAbstractButton::clicked, &impl_->window, [table]() {
                const auto rows = table->selectionModel()->selectedRows();
                if (!rows.isEmpty()) {
                    if (auto *item = table->item(rows.first().row(), 0)) {
                        report("forward_stop", item->text().toStdString());
                    }
                }
            });
        }
        if (auto *all = find_in<QAbstractButton>(impl_->window, "forwardsHost/stopAllButton")) {
            QObject::connect(all, &QAbstractButton::clicked, &impl_->window, []() { report("forward_stop_all", ""); });
        }
        if (auto *clear = find_in<QAbstractButton>(impl_->window, "forwardsHost/clearButton")) {
            QObject::connect(clear, &QAbstractButton::clicked, &impl_->window, []() { report("forward_clear", ""); });
        }
    }
    if (auto *login = impl_->window.findChild<QAbstractButton *>("loginButton")) {
        QObject::connect(login, &QAbstractButton::clicked, &impl_->window, []() { report("sign_in", ""); });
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
        // the box shows the friendly name; what it reports is the real name of the context
        QObject::connect(combo, &QComboBox::activated, &impl_->window, [combo](int index) {
            const QVariant data = combo->itemData(index);
            report("context", (data.isValid() ? data.toString() : combo->itemText(index)).toStdString());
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
    if (table->objectName() == QStringLiteral("workloadTable")) {
        table->setSelectionMode(QAbstractItemView::ExtendedSelection);  // Ctrl and Shift pick many rows
    }
    QStringList heads;
    for (const auto &label : labels) {
        heads << text(rust::Str(label));
    }
    table->setColumnCount(heads.size());
    table->setProperty("sortable", true);
    table->setSortingEnabled(false);
    table->setHorizontalHeaderLabels(heads);
    // every column can be dragged, the first one too; the last takes what is left
    table->horizontalHeader()->setSectionResizeMode(QHeaderView::Interactive);
    table->horizontalHeader()->setStretchLastSection(true);
    table->horizontalHeader()->setMinimumSectionSize(60);
    if (heads.size() > 0) {
        table->setColumnWidth(0, 320);
    }
    for (int column = 1; column + 1 < heads.size(); ++column) {
        table->setColumnWidth(column, 130);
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
            if (column == 0 && row < impl_->next_keys.size()) {
                item->setData(Qt::UserRole, impl_->next_keys.at(row));
            }
            if ((read_only >> column) & 1) {
                item->setFlags(item->flags() & ~Qt::ItemIsEditable);
            }
            table->setItem(row, column, item);
        }
    }
    impl_->next_keys.clear();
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

namespace {
QIcon spinner_icon(int angle, const QColor &color) {
    QPixmap pixmap(16, 16);
    pixmap.fill(Qt::transparent);
    QPainter painter(&pixmap);
    painter.setRenderHint(QPainter::Antialiasing);
    QPen pen(color, 2);
    pen.setCapStyle(Qt::RoundCap);
    painter.setPen(pen);
    painter.drawArc(QRectF(2, 2, 12, 12), -angle * 16, 270 * 16);
    painter.end();
    QIcon icon;
    icon.addPixmap(pixmap, QIcon::Normal);
    icon.addPixmap(pixmap, QIcon::Disabled);
    return icon;
}
} // namespace

void MainWindow::set_sidebar(int width, bool collapsed, bool animated) const {
    impl_->animated = animated;
    impl_->menu_width = width > 0 ? qBound(kMenuMin, width, kMenuMax) : kMenuUsual;
    impl_->form.sidebar->setFixedWidth(impl_->menu_width);
    if (collapsed) {
        impl_->animated = false;
        impl_->menu_collapsed = false;
        impl_->slide_menu(true);
        impl_->animated = animated;
    }
}

void MainWindow::set_busy(rust::Str name, bool busy, bool ok) const {
    const QString key = text(name);
    auto *button = find_in<QPushButton>(impl_->window, key);
    if (button == nullptr) {
        return;
    }
    auto &state = impl_->busy[key];
    if (busy) {
        if (state.timer != nullptr) {
            return; // it spins already
        }
        state.button = button;
        state.icon = button->icon();
        state.angle = 0;
        state.timer = new QTimer(button);
        state.timer->setInterval(70);
        QObject::connect(state.timer, &QTimer::timeout, button, [this, key]() {
            auto &spin = impl_->busy[key];
            spin.angle = (spin.angle + 30) % 360;
            spin.button->setIcon(spinner_icon(spin.angle, Qt::white));
        });
        state.timer->start();
        button->setIcon(spinner_icon(0, Qt::white));
        return;
    }
    if (state.timer == nullptr) {
        return;
    }
    state.timer->stop();
    state.timer->deleteLater();
    state.timer = nullptr;
    button->setIcon(state.icon);
    if (ok) {
        // the reload ended well: the button is green, with a tick, for a moment
        const QIcon before = state.icon;
        button->setIcon(chrome_icon("check", Qt::white));
        button->setStyleSheet("QPushButton { background: #1e8e4e; border-color: #1e8e4e; }"
                              "QPushButton:hover { background: #23a35a; border-color: #23a35a; }");
        QTimer::singleShot(1200, button, [this, key, before]() {
            auto &spin = impl_->busy[key];
            if (spin.timer == nullptr) {
                spin.button->setStyleSheet("");
                spin.button->setIcon(before);
            }
        });
    }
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
