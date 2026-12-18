#pragma once

#include <QColor>
#include <QIcon>
#include <QString>

/// A line icon of the side menu and the buttons, drawn as a pixmap for the resting state
/// (`off`) and for the checked one (`on`); an unknown shape draws the network icon.
QIcon nav_icon(const QString &shape, const QColor &off, const QColor &on);

/// The icons of the top bar and the sidebar button, drawn in one color: `gear`,
/// `sidebar-shown`, `sidebar-hidden`, `minimize`, `maximize`, `restore` and `close`. A null
/// icon for any other name.
QIcon chrome_icon(const QString &shape, const QColor &color);
