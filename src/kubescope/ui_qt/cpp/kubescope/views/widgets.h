// The widgets the .ui files promote. The header path is the one the files name
// (`kubescope/views/widgets`), as the Python module was.
#pragma once

#include <QColor>
#include <QString>
#include <QFrame>
#include <QLabel>
#include <QWidget>

/// A thin bar split into healthy, warning and failing parts of a total; what is left over
/// (idle resources) stays as the empty track.
class StatusBar : public QWidget {
public:
    static constexpr int HEIGHT = 8;

    explicit StatusBar(QWidget *parent = nullptr);

    QSize sizeHint() const override;
    void set_summary(int ok, int warning, int bad, int total);
    /// The colors of the active theme: the track, then healthy, warning and failing.
    void set_palette(const QColor &track, const QColor &ok, const QColor &warning, const QColor &bad);

protected:
    void paintEvent(QPaintEvent *event) override;

private:
    int parts_[3] = {0, 0, 0};
    int total_ = 0;
    QColor track_{0xe8, 0xea, 0xee};
    QColor colors_[3] = {QColor(0x3d, 0x9a, 0x6d), QColor(0xe0, 0xa0, 0x30), QColor(0xd0, 0x55, 0x60)};
};

/// The dot beside the cluster selector that says whether the cluster answers.
class HealthDot : public QWidget {
public:
    explicit HealthDot(QWidget *parent = nullptr);
    /// `state` is unknown, ok, error or auth.
    void set_state(const QString &state, const QString &tooltip);

protected:
    void paintEvent(QPaintEvent *event) override;

private:
    QString state_ = "unknown";
};

/// The arrow at the right of a side menu entry that has entries under it: pointing down
/// while they show, to the right while they are folded.
class NavChevron : public QWidget {
public:
    explicit NavChevron(QWidget *button);
    void set_open(bool opened);
    void set_color(const QColor &color);
    bool is_open() const { return open_; }

protected:
    void paintEvent(QPaintEvent *event) override;
    bool eventFilter(QObject *watched, QEvent *event) override;

private:
    void place();
    QWidget *button_;
    bool open_ = true;
    QColor color_{0x6b, 0x73, 0x80};
};

/// The badge in the footer that says what access the app has to the clusters: a padlock,
/// closed for read-only and open for the write mode, and the name of the access. It stays
/// in the middle of what holds it.
class AccessBadge : public QFrame {
public:
    explicit AccessBadge(QWidget *parent);
    void show_access(const QString &text, const QColor &tone, bool unlocked, const QString &tip);

protected:
    bool eventFilter(QObject *watched, QEvent *event) override;

private:
    void place();
    QLabel *icon_;
    QLabel *label_;
};

/// A small padlock of `size` pixels in a color, closed or open.
QPixmap lock_pixmap(const QColor &color, bool unlocked, int size = 11, double ratio = 2.0);
