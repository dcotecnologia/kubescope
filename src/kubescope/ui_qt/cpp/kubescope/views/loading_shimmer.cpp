#include "kubescope/views/loading_shimmer.h"

#include <QEvent>
#include <QHeaderView>
#include <QLinearGradient>
#include <QPainter>
#include <QPainterPath>

namespace {
constexpr int kInterval = 33;
constexpr int kCycle = 1400;
constexpr double kBand = 0.30;
constexpr int kBarHeight = 12;
constexpr int kBarAlpha = 46;
constexpr int kBandAlpha = 120;
constexpr int kMaxRows = 10;
constexpr int kPadding = 10;
constexpr double kShare[] = {0.78, 0.55, 0.86, 0.46, 0.68};
} // namespace

LoadingShimmer::LoadingShimmer(QTableWidget *table, QColor accent, QColor bars, QColor text, bool animated)
    : QWidget(table->viewport()), table_(table), accent_(accent), bars_(bars), text_(text), animated_(animated) {
    setAttribute(Qt::WA_TransparentForMouseEvents);
    setAttribute(Qt::WA_NoSystemBackground);
    timer_.setInterval(kInterval);
    connect(&timer_, &QTimer::timeout, this, [this]() {
        elapsed_ = (elapsed_ + kInterval) % kCycle;
        update();
    });
    table->viewport()->installEventFilter(this);
    setGeometry(table->viewport()->rect());
    hide();
}

bool LoadingShimmer::eventFilter(QObject *watched, QEvent *event) {
    if (event->type() == QEvent::Resize && watched == table_->viewport()) {
        setGeometry(table_->viewport()->rect());
    }
    return false;
}

void LoadingShimmer::set_active(bool active) {
    if (active == active_) {
        return;
    }
    active_ = active;
    if (active) {
        message_.clear();
        elapsed_ = 0;
        if (animated_) {
            timer_.start();
        }
    } else {
        timer_.stop();
    }
    sync();
}

void LoadingShimmer::set_message(const QString &message) {
    if (active_) {
        return; // it is loading: the bars say it
    }
    message_ = message;
    sync();
}

void LoadingShimmer::sync() {
    if (active_ || !message_.isEmpty()) {
        setGeometry(parentWidget()->rect());
        raise();
        show();
        update();
    } else {
        hide();
    }
}

int LoadingShimmer::shown_rows() const {
    int shown = 0;
    for (int row = 0; row < table_->rowCount(); ++row) {
        shown += table_->isRowHidden(row) ? 0 : 1;
    }
    return shown;
}

QPainterPath LoadingShimmer::bar_paths() const {
    auto *header = table_->horizontalHeader();
    const int height = qMax(table_->verticalHeader()->defaultSectionSize(), kBarHeight + 8);
    const int rows = qMin(kMaxRows, qMax(this->height() / height, 1));
    QPainterPath path;
    for (int row = 0; row < rows; ++row) {
        const double top = row * height + (height - kBarHeight) / 2.0;
        for (int column = 0; column < table_->columnCount(); ++column) {
            if (table_->isColumnHidden(column)) {
                continue;
            }
            const int left = header->sectionViewportPosition(column) + kPadding;
            const int room = header->sectionSize(column) - 2 * kPadding;
            if (room <= 0 || left > width()) {
                continue;
            }
            const double bar = room * kShare[(row * 3 + column) % 5];
            path.addRoundedRect(QRectF(left, top, bar, kBarHeight), 6, 6);
        }
    }
    return path;
}

void LoadingShimmer::paintEvent(QPaintEvent *) {
    QPainter painter(this);
    if (!active_) {
        if (!message_.isEmpty() && shown_rows() == 0) {
            painter.setRenderHint(QPainter::TextAntialiasing);
            QFont font(painter.font());
            font.setPointSizeF(font.pointSizeF() + 1);
            painter.setFont(font);
            painter.setPen(text_);
            const int margin = 24;
            painter.drawText(QRectF(margin, 0, qMax(width() - 2 * margin, 1), height()),
                             Qt::AlignCenter | Qt::TextWordWrap, message_);
        }
        return;
    }
    if (table_->rowCount() > 0) {
        return; // the rows are here: nothing to wait for
    }
    painter.setRenderHint(QPainter::Antialiasing);
    const QPainterPath bars = bar_paths();
    QColor grey = bars_;
    grey.setAlpha(kBarAlpha);
    painter.fillPath(bars, grey);
    if (!animated_) {
        return;
    }
    const double full = width();
    const double band = full * kBand;
    const double head = -band + (full + band) * elapsed_ / kCycle;
    QColor clear = accent_;
    QColor strong = accent_;
    clear.setAlpha(0);
    strong.setAlpha(kBandAlpha);
    QLinearGradient gradient(head, 0, head + band, 0);
    gradient.setColorAt(0.0, clear);
    gradient.setColorAt(0.5, strong);
    gradient.setColorAt(1.0, clear);
    painter.setClipPath(bars); // the light only shows on the bars
    painter.fillRect(QRectF(head, 0, band, height()), gradient);
}
