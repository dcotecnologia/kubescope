#include "kubescope/views/widgets.h"

#include <QEvent>
#include <QHBoxLayout>
#include <QPainter>
#include <QPixmap>
#include <QPen>
#include <QPolygonF>
#include <QSizePolicy>

StatusBar::StatusBar(QWidget *parent) : QWidget(parent) {
    setSizePolicy(QSizePolicy::Expanding, QSizePolicy::Fixed);
    setFixedHeight(HEIGHT);
}

QSize StatusBar::sizeHint() const { return QSize(200, HEIGHT); }

void StatusBar::set_summary(int ok, int warning, int bad, int total) {
    parts_[0] = ok;
    parts_[1] = warning;
    parts_[2] = bad;
    total_ = total;
    update();
}

void StatusBar::set_palette(const QColor &track, const QColor &ok, const QColor &warning, const QColor &bad) {
    track_ = track;
    colors_[0] = ok;
    colors_[1] = warning;
    colors_[2] = bad;
    update();
}

void StatusBar::paintEvent(QPaintEvent *) {
    QPainter painter(this);
    painter.setRenderHint(QPainter::Antialiasing);
    painter.setPen(Qt::NoPen);
    const double radius = HEIGHT / 2.0;
    painter.setBrush(track_);
    painter.drawRoundedRect(QRectF(rect()), radius, radius);
    if (total_ <= 0) {
        return;
    }
    double x = 0.0;
    for (int index = 0; index < 3; ++index) {
        const double width = this->width() * static_cast<double>(parts_[index]) / total_;
        if (width > 0) {
            painter.setBrush(colors_[index]);
            painter.drawRoundedRect(QRectF(x, 0, width, height()), radius, radius);
        }
        x += width;
    }
}

HealthDot::HealthDot(QWidget *parent) : QWidget(parent) {
    setFixedSize(QSize(16, 16));
    setAttribute(Qt::WA_NoSystemBackground);
}

void HealthDot::set_state(const QString &state, const QString &tooltip) {
    state_ = (state == "ok" || state == "error" || state == "auth") ? state : QString("unknown");
    setToolTip(tooltip);
    setAccessibleName(tooltip);
    update();
}

void HealthDot::paintEvent(QPaintEvent *) {
    QColor color("#8a93a3");  // not asked yet, or asking
    if (state_ == "ok") color = QColor("#2fb67c");
    if (state_ == "error") color = QColor("#e5534b");
    if (state_ == "auth") color = QColor("#e8a23b");
    QPainter painter(this);
    painter.setRenderHint(QPainter::Antialiasing);
    painter.setPen(Qt::NoPen);
    painter.setBrush(color);
    const int margin = (width() - 10) / 2;
    painter.drawEllipse(margin, margin, 10, 10);
}

NavChevron::NavChevron(QWidget *button) : QWidget(button), button_(button) {
    setAttribute(Qt::WA_TransparentForMouseEvents);
    resize(14, 14);
    button->installEventFilter(this);
    place();
}

void NavChevron::set_open(bool opened) {
    open_ = opened;
    update();
}

void NavChevron::set_color(const QColor &color) {
    color_ = color;
    update();
}

void NavChevron::place() { move(button_->width() - 14 - 12, (button_->height() - 14) / 2); }

bool NavChevron::eventFilter(QObject *watched, QEvent *event) {
    if (watched == button_ && event->type() == QEvent::Resize) {
        place();
    }
    return false;
}

void NavChevron::paintEvent(QPaintEvent *) {
    QPainter painter(this);
    painter.setRenderHint(QPainter::Antialiasing);
    QPen pen(color_, 1.6);
    pen.setCapStyle(Qt::RoundCap);
    pen.setJoinStyle(Qt::RoundJoin);
    painter.setPen(pen);
    if (open_) {
        painter.drawPolyline(QPolygonF({QPointF(3.5, 5.5), QPointF(7, 9), QPointF(10.5, 5.5)}));
    } else {
        painter.drawPolyline(QPolygonF({QPointF(5.5, 3.5), QPointF(9, 7), QPointF(5.5, 10.5)}));
    }
}

QPixmap lock_pixmap(const QColor &color, bool unlocked, int size, double ratio) {
    QPixmap pixmap(qRound(size * ratio), qRound(size * ratio));
    pixmap.setDevicePixelRatio(ratio);
    pixmap.fill(Qt::transparent);
    QPainter painter(&pixmap);
    painter.setRenderHint(QPainter::Antialiasing);
    const QRectF body(size * 0.14, size * 0.46, size * 0.72, size * 0.46);
    painter.setPen(Qt::NoPen);
    painter.setBrush(color);
    painter.drawRoundedRect(body, size * 0.1, size * 0.1);
    QPen pen(color, qMax(size * 0.14, 1.2));
    pen.setCapStyle(Qt::RoundCap);
    painter.setPen(pen);
    painter.setBrush(Qt::NoBrush);
    const double left = size * 0.3, right = size * 0.7, top = size * 0.08;
    if (unlocked) {  // raised: the left end hangs free above the body
        const double height = size * 0.5;
        painter.drawArc(QRectF(left, size * 0.02, right - left, height), 0, 180 * 16);
        painter.drawLine(QLineF(right, size * 0.02 + height / 2, right, body.top()));
    } else {
        const double height = size * 0.7;
        painter.drawArc(QRectF(left, top, right - left, height), 0, 180 * 16);
        painter.drawLine(QLineF(left, top + height / 2, left, body.top()));
        painter.drawLine(QLineF(right, top + height / 2, right, body.top()));
    }
    return pixmap;
}

AccessBadge::AccessBadge(QWidget *parent) : QFrame(parent), icon_(new QLabel), label_(new QLabel) {
    setObjectName("accessBadge");
    setCursor(Qt::PointingHandCursor);
    auto *layout = new QHBoxLayout(this);
    layout->setContentsMargins(6, 0, 7, 0);
    layout->setSpacing(4);
    icon_->setStyleSheet("background: transparent; border: 0;");
    for (QLabel *label : {icon_, label_}) {  // the click is the badge's
        label->setAttribute(Qt::WA_TransparentForMouseEvents);
        layout->addWidget(label);
    }
    setFixedHeight(16);
    parent->installEventFilter(this);
}

void AccessBadge::show_access(const QString &text, const QColor &tone, bool unlocked, const QString &tip) {
    const int red = tone.red(), green = tone.green(), blue = tone.blue();
    setStyleSheet(QString("QFrame#accessBadge { background: rgba(%1, %2, %3, 38);"
                          " border: 1px solid rgba(%1, %2, %3, 130); border-radius: 8px; }"
                          "QFrame#accessBadge QLabel { color: %4; border: 0;"
                          " background: transparent; font-size: 8px; font-weight: 700; }")
                      .arg(red)
                      .arg(green)
                      .arg(blue)
                      .arg(tone.name()));
    label_->setText(text.toUpper());
    icon_->setPixmap(lock_pixmap(tone, unlocked));
    setToolTip(tip);
    adjustSize();
    place();
}

void AccessBadge::place() {
    QWidget *holder = parentWidget();
    move((holder->width() - width()) / 2, (holder->height() - height()) / 2);
    raise();
}

bool AccessBadge::eventFilter(QObject *watched, QEvent *event) {
    if (watched == parentWidget() && event->type() == QEvent::Resize) {
        place();
    }
    return false;
}
