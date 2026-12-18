#include "kubescope/icons.h"

#include <QPainter>
#include <cmath>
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

QIcon chrome_icon(const QString &shape, const QColor &color) {
    constexpr int scale = 3;
    const bool control = shape == "minimize" || shape == "maximize" || shape == "restore" || shape == "close";
    const bool sidebar = shape.startsWith("sidebar-");
    if (shape.startsWith("update-")) {  // the footer icon of the update check
        const QString state = shape.mid(7);
        if (state == "idle") {
            return nav_icon("reload", color, color);
        }
        QPixmap pixmap(18 * 3, 18 * 3);
        pixmap.fill(Qt::transparent);
        QPainter u(&pixmap);
        u.setRenderHint(QPainter::Antialiasing);
        u.scale(3, 3);
        QPen pen(color, 1.6);
        pen.setCapStyle(Qt::RoundCap);
        pen.setJoinStyle(Qt::RoundJoin);
        u.setPen(pen);
        u.setBrush(Qt::NoBrush);
        u.drawEllipse(QPointF(9, 9), 6.5, 6.5);
        if (state == "current") {
            u.drawPolyline(QPolygonF({QPointF(5.9, 9.2), QPointF(8, 11.3), QPointF(12.1, 6.9)}));
        } else if (state == "failed") {
            u.drawLine(QPointF(9, 5.6), QPointF(9, 9.8));
            u.drawPoint(QPointF(9, 12.3));
        } else {  // available
            u.drawLine(QPointF(9, 12.2), QPointF(9, 6));
            u.drawPolyline(QPolygonF({QPointF(6.2, 8.6), QPointF(9, 5.8), QPointF(11.8, 8.6)}));
        }
        u.end();
        pixmap.setDevicePixelRatio(3);
        QIcon icon;
        icon.addPixmap(pixmap, QIcon::Normal);
        icon.addPixmap(pixmap, QIcon::Active);
        return icon;
    }
    if (shape == "check") {  // a tick, for what was done
        QPixmap pixmap(20 * 3, 20 * 3);
        pixmap.fill(Qt::transparent);
        QPainter t(&pixmap);
        t.setRenderHint(QPainter::Antialiasing);
        t.scale(3, 3);
        QPen pen(color, 2.4);
        pen.setCapStyle(Qt::RoundCap);
        t.setPen(pen);
        t.drawLine(QPointF(4.5, 11.5), QPointF(9, 16));
        t.drawLine(QPointF(9, 16), QPointF(17.5, 6));
        t.end();
        pixmap.setDevicePixelRatio(3);
        QIcon icon;
        icon.addPixmap(pixmap, QIcon::Normal);
        icon.addPixmap(pixmap, QIcon::Active);
        return icon;
    }
    if (shape != "gear" && !control && !sidebar) {
        return QIcon();
    }
    const int side = control ? 14 : 18;
    QPixmap pixmap(side * scale, side * scale);
    pixmap.fill(Qt::transparent);
    QPainter p(&pixmap);
    p.setRenderHint(QPainter::Antialiasing);
    if (shape == "gear") {  // a gear: a tooth is wide at its root and narrower at its tip
        p.translate(9 * scale, 9 * scale);
        p.scale(scale, scale);
        QPolygonF outline;
        const int teeth = 8;
        const double step = 360.0 / teeth;
        for (int tooth = 0; tooth < teeth; ++tooth) {
            for (auto [offset, radius] : {std::pair{-0.30, 6.6}, {-0.17, 8.6}, {0.17, 8.6}, {0.30, 6.6}, {0.5, 6.6}}) {
                const double angle = (((tooth + offset) * step) - 90) * M_PI / 180.0;
                outline.append(QPointF(radius * std::cos(angle), radius * std::sin(angle)));
            }
        }
        p.setPen(Qt::NoPen);
        p.setBrush(color);
        p.drawPolygon(outline);
        p.setCompositionMode(QPainter::CompositionMode_Clear);
        p.drawEllipse(QPointF(0, 0), 2.7, 2.7);
    } else if (sidebar) {  // a window with its side panel, solid while the menu is shown
        p.scale(scale, scale);
        QPen pen(color, 1.4);
        pen.setJoinStyle(Qt::RoundJoin);
        p.setPen(pen);
        p.setBrush(Qt::NoBrush);
        p.drawRoundedRect(QRectF(1.5, 2.5, 15, 13), 2.5, 2.5);
        p.drawLine(QPointF(7, 2.5), QPointF(7, 15.5));
        if (shape == "sidebar-shown") {
            p.setPen(Qt::NoPen);
            p.setBrush(color);
            p.drawRoundedRect(QRectF(2.2, 3.2, 4.1, 11.6), 1.4, 1.4);
        }
    } else {  // a window control
        p.scale(scale, scale);
        QPen pen(color, 1.2);
        pen.setCapStyle(Qt::RoundCap);
        p.setPen(pen);
        if (shape == "minimize") {
            p.drawLine(QPointF(3, 10), QPointF(11, 10));
        } else if (shape == "maximize") {
            p.drawRect(3, 3, 8, 8);
        } else if (shape == "restore") {
            p.drawRect(3, 5, 6, 6);
            p.drawPolyline(QPolygonF({QPointF(5, 5), QPointF(5, 3), QPointF(11, 3)}));
            p.drawPolyline(QPolygonF({QPointF(11, 3), QPointF(11, 9), QPointF(9, 9)}));
        } else {
            p.drawLine(QPointF(3, 3), QPointF(11, 11));
            p.drawLine(QPointF(11, 3), QPointF(3, 11));
        }
    }
    p.end();
    pixmap.setDevicePixelRatio(scale);
    QIcon icon;
    icon.addPixmap(pixmap, QIcon::Normal);
    icon.addPixmap(pixmap, QIcon::Disabled);
    return icon;
}
