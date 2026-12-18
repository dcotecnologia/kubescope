#include "kubescope/icons.h"

#include <QPainter>
#include <QPen>
#include <QPixmap>
#include <QPolygonF>

namespace {
using P = QPointF;

void draw(QPainter &p, const QString &shape, const QColor &color) {
    const auto rounded = [&p](double x, double y, double w, double h, double r) {
        p.drawRoundedRect(QRectF(x, y, w, h), r, r);
    };
    const auto line = [&p](P a, P b) { p.drawLine(a, b); };
    const auto poly = [&p](std::initializer_list<P> points) { p.drawPolyline(QPolygonF(points)); };
    if (shape == "overview") {  // a screen on its stand
        rounded(2.5, 3, 13, 9, 1.5);
        line(P(9, 12), P(9, 15));
        line(P(6, 15), P(12, 15));
    } else if (shape == "workloads") {  // four tiles
        for (auto [x, y] : {std::pair{3, 3}, {10, 3}, {3, 10}, {10, 10}}) rounded(x, y, 5, 5, 1.2);
    } else if (shape == "plugins") {  // a plug: two prongs, its body and the cable
        line(P(6.5, 2.5), P(6.5, 6.5));
        line(P(11.5, 2.5), P(11.5, 6.5));
        rounded(4.5, 6.5, 9, 5, 1.5);
        line(P(9, 11.5), P(9, 15.5));
    } else if (shape == "details") {  // an "i" in a circle
        p.drawEllipse(P(9, 9), 6.5, 6.5);
        line(P(9, 8.3), P(9, 12.3));
        p.drawPoint(P(9, 5.6));
    } else if (shape == "document") {  // a page with lines of text
        rounded(3.8, 2.5, 10.4, 13, 1.5);
        for (double y : {6.3, 9.0, 11.7}) line(P(6.4, y), P(11.6, y));
    } else if (shape == "pods") {  // stacked layers
        p.drawPolygon(QPolygonF({P(2.5, 6.5), P(9, 3), P(15.5, 6.5), P(9, 10)}));
        poly({P(2.5, 9.7), P(9, 13.2), P(15.5, 9.7)});
        poly({P(2.5, 12.9), P(9, 16.4), P(15.5, 12.9)});
    } else if (shape == "reload") {  // an arrow going round
        p.drawArc(QRectF(3.5, 3.5, 11, 11), 40 * 16, 280 * 16);
        poly({P(11.8, 3.1), P(14.6, 5.2), P(11.6, 7.2)});
    } else if (shape == "save") {  // an arrow down into a tray
        poly({P(3, 11.5), P(3, 15), P(15, 15), P(15, 11.5)});
        line(P(9, 2.5), P(9, 11));
        poly({P(5.5, 7.5), P(9, 11), P(12.5, 7.5)});
    } else if (shape == "nodegroups") {  // two stacked servers
        rounded(3, 3, 12, 5, 1.2);
        rounded(3, 10, 12, 5, 1.2);
        p.drawPoint(P(5.8, 5.5));
        p.drawPoint(P(5.8, 12.5));
    } else if (shape == "config") {  // two sliders
        line(P(3, 6), P(15, 6));
        line(P(3, 12), P(15, 12));
        p.setBrush(color);
        p.drawEllipse(P(6.5, 6), 1.8, 1.8);
        p.drawEllipse(P(11.5, 12), 1.8, 1.8);
    } else if (shape == "shell") {  // a terminal window with a prompt
        rounded(2.5, 3.5, 13, 11, 1.5);
        poly({P(5.5, 7), P(8, 9), P(5.5, 11)});
        line(P(9.5, 11.2), P(12.5, 11.2));
    } else if (shape == "evict") {  // an arrow leaving a box
        poly({P(8, 3.5), P(3, 3.5), P(3, 14.5)});
        poly({P(3, 14.5), P(8, 14.5)});
        line(P(7, 9), P(15, 9));
        poly({P(12, 6), P(15, 9), P(12, 12)});
    } else if (shape == "events") {  // a bell
        poly({P(4.5, 12.5), P(5.5, 11), P(5.5, 8)});
        p.drawArc(QRectF(5.5, 3, 7, 8), 0, 180 * 16);
        poly({P(12.5, 8), P(12.5, 11), P(13.5, 12.5)});
        line(P(4.5, 12.5), P(13.5, 12.5));
        p.drawArc(QRectF(7.5, 12.5, 3, 3), 180 * 16, 180 * 16);
    } else if (shape == "edit") {  // a pencil
        poly({P(3.5, 14.5), P(4, 11.5), P(11.5, 4), P(14, 6.5), P(6.5, 14), P(3.5, 14.5)});
        line(P(10, 5.5), P(12.5, 8));
    } else if (shape == "delete") {  // a trash can
        line(P(3, 5), P(15, 5));
        poly({P(7, 5), P(7, 3), P(11, 3), P(11, 5)});
        poly({P(4.5, 5), P(5.3, 15), P(12.7, 15), P(13.5, 5)});
    } else if (shape == "forward") {  // an arrow into a wall
        line(P(3, 9), P(12, 9));
        poly({P(9, 6), P(12, 9), P(9, 12)});
        line(P(15, 4), P(15, 14));
    } else if (shape == "scale") {  // arrows growing apart
        line(P(9, 3), P(9, 15));
        poly({P(6, 6), P(9, 3), P(12, 6)});
        poly({P(6, 12), P(9, 15), P(12, 12)});
    } else {  // network: three linked nodes
        const P top(9, 3.5), left(3.5, 14), right(14.5, 14);
        line(top, left);
        line(top, right);
        line(left, right);
        p.setBrush(color);
        for (const P &node : {top, left, right}) p.drawEllipse(node, 2, 2);
    }
}
}  // namespace

QIcon nav_icon(const QString &shape, const QColor &off, const QColor &on) {
    constexpr int scale = 3;  // drawn three times larger so the edges stay smooth
    QIcon icon;
    for (const auto &[state, color] : {std::pair{QIcon::Off, off}, {QIcon::On, on}}) {
        QPixmap pixmap(18 * scale, 18 * scale);
        pixmap.fill(Qt::transparent);
        QPainter painter(&pixmap);
        painter.setRenderHint(QPainter::Antialiasing);
        painter.scale(scale, scale);
        QPen pen(color, 1.6);
        pen.setCapStyle(Qt::RoundCap);
        pen.setJoinStyle(Qt::RoundJoin);
        painter.setPen(pen);
        painter.setBrush(Qt::NoBrush);
        draw(painter, shape, color);
        painter.end();
        pixmap.setDevicePixelRatio(scale);
        icon.addPixmap(pixmap, QIcon::Normal, state);
        icon.addPixmap(pixmap, QIcon::Active, state);
    }
    return icon;
}
