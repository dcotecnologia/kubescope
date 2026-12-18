#include "kubescope/theme.h"

#include <QAbstractButton>
#include <QApplication>
#include <QColor>
#include <QEvent>
#include <QMetaEnum>
#include <QObject>
#include <QPalette>
#include <QStyle>

namespace {
/// Shows a pointing hand over every enabled button, in every window and dialog; style
/// sheets cannot set a cursor.
class ButtonCursor : public QObject {
public:
    using QObject::QObject;

    bool eventFilter(QObject *watched, QEvent *event) override {
        if (event->type() == QEvent::Polish || event->type() == QEvent::EnabledChange) {
            if (auto *button = qobject_cast<QAbstractButton *>(watched)) {
                button->setCursor(button->isEnabled() ? Qt::PointingHandCursor : Qt::ArrowCursor);
            }
        }
        return false;
    }
};

QString text(rust::Str value) { return QString::fromUtf8(value.data(), static_cast<int>(value.size())); }

int role_of(const QString &name) {
    const QMetaEnum roles = QMetaEnum::fromType<QPalette::ColorRole>();
    return roles.keyToValue(name.toUtf8().constData());
}
}  // namespace

void kubescope_ui_apply_palette(const rust::Vec<rust::String> &roles, rust::Str disabled) {
    QApplication *application = qApp ? static_cast<QApplication *>(QCoreApplication::instance()) : nullptr;
    if (application == nullptr) {
        return;
    }
    if (application->findChild<ButtonCursor *>() == nullptr) {
        application->installEventFilter(new ButtonCursor(application));
    }
    if (application->style()->objectName().toLower() != "fusion") {
        application->setStyle("Fusion");  // restyling every widget again is slow
    }
    QPalette palette;
    for (std::size_t index = 0; index + 1 < roles.size(); index += 2) {
        const int role = role_of(text(rust::Str(roles[index])));
        if (role >= 0) {
            palette.setColor(static_cast<QPalette::ColorRole>(role), QColor(text(rust::Str(roles[index + 1]))));
        }
    }
    const QColor off(text(disabled));
    for (const auto role : {QPalette::WindowText, QPalette::Text, QPalette::ButtonText}) {
        palette.setColor(QPalette::Disabled, role, off);
    }
    application->setPalette(palette);
}

void kubescope_ui_set_stylesheet(rust::Str stylesheet) {
    if (auto *application = qobject_cast<QApplication *>(QCoreApplication::instance())) {
        application->setStyleSheet(text(stylesheet));
    }
}

rust::String kubescope_ui_palette_color(rust::Str role, bool disabled) {
    const int value = role_of(text(role));
    const QPalette palette = QApplication::palette();
    const QColor color = palette.color(disabled ? QPalette::Disabled : QPalette::Active,
                                       static_cast<QPalette::ColorRole>(value));
    return rust::String(color.name().toStdString());
}
