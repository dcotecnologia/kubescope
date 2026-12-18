#include "kubescope/views/widgets.h"

#include <QPainter>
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
