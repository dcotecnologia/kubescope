// The window's own title bar: the top bar moves the window and holds its controls, and a
// strip around the window resizes it. With the system's title bar on, it steps aside.
#pragma once

#include <QMainWindow>
#include <QObject>
#include <QPushButton>

class Corners;

class WindowFrame : public QObject {
public:
    static constexpr int RESIZE_MARGIN = 5;  // the strip around the window that a drag resizes from
    static constexpr int CORNER_RADIUS = 10;  // px of the corners of a window that draws its own frame

    WindowFrame(QMainWindow *window, QWidget *bar, QWidget *controls, QPushButton *minimize,
                QPushButton *maximize, QPushButton *close);

    /// Draw the title bar here (true) or leave it to the system (false).
    void set_custom(bool custom);
    bool custom() const { return custom_; }
    void toggle_maximized();
    /// Follow the window's state: the right icon, and no resize strip while it fills the screen.
    void refresh();
    /// The color of the icons of the controls (white: the top bar is dark in every theme).
    void set_icon_color(const QColor &color);

protected:
    bool eventFilter(QObject *watched, QEvent *event) override;

private:
    bool has_compositor();
    bool rounds() const;
    bool alpha();
    void round(bool filled);
    Qt::Edges edges_at(const QPointF &position) const;

    QMainWindow *window_;
    QWidget *bar_;
    QWidget *controls_;
    QPushButton *maximize_;
    Corners *corners_;
    QMargins margins_;
    QColor icon_color_{Qt::white};
    int compositor_ = -1;  // asked of the desktop the first time
    bool custom_ = false;
};
