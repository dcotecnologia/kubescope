// The widgets the .ui files promote. The header path is the one the files name
// (`kubescope/views/widgets`), as the Python module was.
#pragma once

#include <QColor>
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
