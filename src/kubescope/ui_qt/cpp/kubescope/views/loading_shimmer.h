#pragma once

#include <QColor>
#include <QTableWidget>
#include <QTimer>
#include <QWidget>

/// What a table shows while it has no rows: grey bars where the rows will be, with a band of light
/// that crosses them while it loads; and a line of text in the middle when it tried and stayed empty.
/// A transparent widget over the viewport of the table.
class LoadingShimmer : public QWidget {
public:
    LoadingShimmer(QTableWidget *table, QColor accent, QColor bars, QColor text, bool animated);

    void set_active(bool active);
    void set_message(const QString &message);
    bool active() const { return active_; }

protected:
    void paintEvent(QPaintEvent *event) override;
    bool eventFilter(QObject *watched, QEvent *event) override;

private:
    void sync();
    int shown_rows() const;
    QPainterPath bar_paths() const;

    QTableWidget *table_;
    QColor accent_;
    QColor bars_;
    QColor text_;
    QString message_;
    bool animated_;
    bool active_ = false;
    int elapsed_ = 0;
    QTimer timer_;
};
