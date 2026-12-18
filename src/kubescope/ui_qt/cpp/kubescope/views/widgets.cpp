#include "kubescope/views/widgets.h"

#include <QEvent>
#include <QPainter>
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
