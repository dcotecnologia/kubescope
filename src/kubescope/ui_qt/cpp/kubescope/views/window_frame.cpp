#include "kubescope/views/window_frame.h"

#include <QEvent>
#include <QGuiApplication>
#include <QLayout>
#include <QLibrary>
#include <QMouseEvent>
#include <QPainter>
#include <QPainterPath>
#include <QRegion>
#include <QWindow>

#include "kubescope/icons.h"

/// Cuts the four corners of the content of the window, smoothly: it is painted last, over
/// everything, and clears what lies outside the rounded outline (the strip that resizes the
/// window included), so the desktop shows through there.
class Corners : public QWidget {
public:
    explicit Corners(QWidget *window) : QWidget(window) {
        setAttribute(Qt::WA_TransparentForMouseEvents);
        setAttribute(Qt::WA_NoSystemBackground);
        hide();
    }

protected:
    void paintEvent(QPaintEvent *) override {
        const QRect body = parentWidget() != nullptr ? parentWidget()->contentsRect() : rect();
        QPainter painter(this);
        painter.setRenderHint(QPainter::Antialiasing);
        painter.setCompositionMode(QPainter::CompositionMode_Clear);
        QPainterPath outside;
        outside.addRect(QRectF(rect()));
        QPainterPath inside;
        inside.addRoundedRect(QRectF(body), WindowFrame::CORNER_RADIUS, WindowFrame::CORNER_RADIUS);
        painter.fillPath(outside.subtracted(inside), Qt::black);
    }
};

namespace {
Qt::CursorShape cursor_for(Qt::Edges edges, bool *known) {
    *known = true;
    if (edges == Qt::LeftEdge || edges == Qt::RightEdge) return Qt::SizeHorCursor;
    if (edges == Qt::TopEdge || edges == Qt::BottomEdge) return Qt::SizeVerCursor;
    if (edges == (Qt::LeftEdge | Qt::TopEdge) || edges == (Qt::RightEdge | Qt::BottomEdge)) return Qt::SizeFDiagCursor;
    if (edges == (Qt::RightEdge | Qt::TopEdge) || edges == (Qt::LeftEdge | Qt::BottomEdge)) return Qt::SizeBDiagCursor;
    *known = false;
    return Qt::ArrowCursor;
}
}  // namespace

WindowFrame::WindowFrame(QMainWindow *window, QWidget *bar, QWidget *controls, QPushButton *minimize,
                         QPushButton *maximize, QPushButton *close)
    : QObject(window), window_(window), bar_(bar), controls_(controls), maximize_(maximize),
      corners_(new Corners(window)) {
    for (QPushButton *button : {minimize, maximize, close}) {
        button->setIconSize(QSize(14, 14));
    }
    minimize->setIcon(chrome_icon("minimize", icon_color_));
    close->setIcon(chrome_icon("close", icon_color_));
    connect(minimize, &QPushButton::clicked, window, &QWidget::showMinimized);
    connect(maximize, &QPushButton::clicked, this, &WindowFrame::toggle_maximized);
    connect(close, &QPushButton::clicked, window, &QWidget::close);
    margins_ = bar->layout()->contentsMargins();
    window->setMouseTracking(true);
    window->installEventFilter(this);
    bar->installEventFilter(this);
    window->centralWidget()->installEventFilter(this);
    set_custom(false);
}

void WindowFrame::set_icon_color(const QColor &color) {
    icon_color_ = color;
    refresh();
}

/// Whether the desktop lets a window show what is behind it, which smooth corners need:
/// Wayland always does; on X11 a compositing manager says so.
bool WindowFrame::has_compositor() {
    const QString platform = QGuiApplication::platformName();
    if (platform == "wayland") {
        return true;
    }
    if (platform != "xcb") {
        return false;
    }
    QLibrary x11("X11");
    if (!x11.load() || qEnvironmentVariableIsEmpty("DISPLAY")) {
        return false;
    }
    using Open = void *(*)(const char *);
    using Intern = unsigned long (*)(void *, const char *, int);
    using Owner = unsigned long (*)(void *, unsigned long);
    using Default = int (*)(void *);
    using Close = int (*)(void *);
    auto open = reinterpret_cast<Open>(x11.resolve("XOpenDisplay"));
    auto intern = reinterpret_cast<Intern>(x11.resolve("XInternAtom"));
    auto owner = reinterpret_cast<Owner>(x11.resolve("XGetSelectionOwner"));
    auto screen_of = reinterpret_cast<Default>(x11.resolve("XDefaultScreen"));
    auto close = reinterpret_cast<Close>(x11.resolve("XCloseDisplay"));
    if (!open || !intern || !owner || !screen_of || !close) {
        return false;
    }
    void *display = open(nullptr);
    if (display == nullptr) {
        return false;
    }
    const QByteArray name = "_NET_WM_CM_S" + QByteArray::number(screen_of(display));
    const bool managed = owner(display, intern(display, name.constData(), 0)) != 0;
    close(display);
    return managed;
}

bool WindowFrame::rounds() const { return custom_; }

bool WindowFrame::alpha() {
    if (compositor_ < 0) {
        compositor_ = has_compositor() ? 1 : 0;
    }
    return rounds() && compositor_ == 1;
}

void WindowFrame::set_custom(bool custom) {
    const bool shown = window_->isVisible();
    custom_ = custom;
    window_->setWindowFlag(Qt::FramelessWindowHint, custom);
    window_->setAttribute(Qt::WA_TranslucentBackground, alpha());
    if (shown) {
        window_->show();  // changing a window's flags hides it
    }
    controls_->setVisible(custom);
    // the controls go to the edge of the bar
    bar_->layout()->setContentsMargins(margins_.left(), margins_.top(), custom ? 6 : margins_.right(), margins_.bottom());
    refresh();
}

void WindowFrame::refresh() {
    const bool filled = window_->isMaximized() || window_->isFullScreen();
    const bool strip = custom_ && !filled;
    const int margin = strip ? RESIZE_MARGIN : 0;
    window_->setContentsMargins(margin, margin, margin, margin);
    maximize_->setIcon(chrome_icon(filled ? "restore" : "maximize", icon_color_));
    const QString label = filled ? "Restore" : "Maximize";
    maximize_->setToolTip(label);
    maximize_->setAccessibleName(label);
    round(filled);
}

/// Round the corners of a window that draws its own frame, as the windows of the desktop
/// have, except while it fills the screen: smooth where the desktop has a compositor, cut
/// with a mask where it has not.
void WindowFrame::round(bool filled) {
    const bool rounded = rounds() && !filled;
    const bool smooth = rounded && alpha();
    corners_->setGeometry(window_->rect());
    corners_->setVisible(smooth);
    if (smooth) {
        corners_->raise();
    }
    if (rounded && !alpha() && QGuiApplication::platformName() == "xcb") {
        QPainterPath outline;
        const int radius = CORNER_RADIUS + RESIZE_MARGIN;  // the content is inset by the strip
        outline.addRoundedRect(0, 0, window_->width(), window_->height(), radius, radius);
        window_->setMask(QRegion(outline.toFillPolygon().toPolygon()));
    } else {
        window_->clearMask();
    }
}

void WindowFrame::toggle_maximized() {
    if (window_->isMaximized()) {
        window_->showNormal();
    } else {
        window_->showMaximized();
    }
    refresh();
}

Qt::Edges WindowFrame::edges_at(const QPointF &position) const {
    Qt::Edges edges;
    if (position.x() < RESIZE_MARGIN) {
        edges |= Qt::LeftEdge;
    } else if (position.x() >= window_->width() - RESIZE_MARGIN) {
        edges |= Qt::RightEdge;
    }
    if (position.y() < RESIZE_MARGIN) {
        edges |= Qt::TopEdge;
    } else if (position.y() >= window_->height() - RESIZE_MARGIN) {
        edges |= Qt::BottomEdge;
    }
    return edges;
}

bool WindowFrame::eventFilter(QObject *watched, QEvent *event) {
    if (!custom_) {
        return false;
    }
    const QEvent::Type kind = event->type();
    if (watched == window_ && (kind == QEvent::Resize || kind == QEvent::WindowStateChange)) {
        refresh();  // the outline and the icon follow the size and the state
        return false;
    }
    if (kind != QEvent::Enter && kind != QEvent::MouseButtonPress && kind != QEvent::MouseButtonDblClick &&
        kind != QEvent::MouseMove) {
        return false;
    }
    if (watched == window_->centralWidget()) {
        if (kind == QEvent::Enter) {
            window_->unsetCursor();  // the resize cursor is for the strip
        }
        return false;
    }
    auto *mouse = static_cast<QMouseEvent *>(event);
    if (watched == bar_) {
        if (kind == QEvent::MouseButtonPress && mouse->button() == Qt::LeftButton) {
            if (QWindow *handle = window_->windowHandle()) {
                handle->startSystemMove();
                return true;
            }
        } else if (kind == QEvent::MouseButtonDblClick && mouse->button() == Qt::LeftButton) {
            toggle_maximized();
            return true;
        }
        return false;
    }
    if (window_->isMaximized() || window_->isFullScreen()) {
        return false;
    }
    if (kind == QEvent::MouseMove) {
        bool known = false;
        const Qt::CursorShape shape = cursor_for(edges_at(mouse->position()), &known);
        if (known) {
            window_->setCursor(shape);
        } else {
            window_->unsetCursor();
        }
    } else if (kind == QEvent::MouseButtonPress) {
        const Qt::Edges edges = edges_at(mouse->position());
        if (edges != Qt::Edges() && window_->windowHandle() != nullptr) {
            window_->windowHandle()->startSystemResize(edges);
            return true;
        }
    }
    return false;
}
