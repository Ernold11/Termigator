#pragma once

// The few QtWidgets / QtGui calls QML has no API for. GUI thread only, after the
// QApplication exists.

#include <QtCore/QString>

namespace termigator::shell {

// Help → About Qt (QMessageBox::aboutQt, modal).
void aboutQt();

// Help → About Termigator: same layout as QMessageBox::about (app icon, rich text), no notification sound.
void aboutTermigator(const QString &title, const QString &html);

// qVersion() at run time, e.g. "6.12.0".
QString qtVersion();

// The first name of "a|b|c" that the icon theme has, else the last one.
QString themeIcon(const QString &names);

// Whether the icon theme has this icon (QIcon::hasThemeIcon).
bool hasThemeIcon(const QString &name);

// Window and taskbar icon: the theme icon "termigator" (installed build), else
// <dir>/icons/termigator-<size>.png, else <dir>/termigator-icon.png, else the theme's
// utilities-terminal.
void setAppIcon(const QString &assetsDir);

// The same look on every desktop (AppImage and other non-KDE sessions): Breeze widget style, Breeze
// colour scheme (light or dark), Breeze icons and, when bundled, Noto Sans / Hack. `mode` is
// "auto" (follows the desktop's light/dark preference; a KDE Plasma session is left alone),
// "light" or "dark". Everything is set in this process only, no environment variable, so the
// shells and ssh started from here inherit nothing. Call right after the QApplication exists.
// `accent`: "#rrggbb" chosen in Preferences, or "" for the desktop's accent (KDE's AccentColor,
// the macOS / Windows accent); applied to the colour scheme as Plasma does.
void applyFixedLook(const QString &mode, const QString &accent);

// The same for the Termigator style, whose colours come from termigator_core::theme: the desktop's
// accent ("#rrggbb" or ""), whether `mode` ("auto", "light", "dark") means a dark window now, and
// `scheme`, the text of a .colors file, put in place. `automatic`: light and dark keep following the
// desktop. `systemFont`: Windows' own font instead of the bundled one.
QString desktopAccent();
double desktopMotion();
bool wantsDark(const QString &mode);
void applyTheme(const QString &scheme, bool dark, bool automatic, bool systemFont);

// The config could not be loaded: a critical box with the error and a button that opens the
// config folder, before the app quits (the files are left as they are).
void startupError(const QString &text, const QString &folder);

// Single-instance start: another Termigator holds the place but did not answer in time (hung).
// A box saying so before this process quits, rather than a second instance.
void instanceNotResponding();

// The app has no translations, but Qt's and KDE's libraries load theirs for the system language:
// "Tak / Nie" under an English question. Their texts stay English too (dates and numbers keep the
// system's format). Not LANGUAGE=en: the shells in the tabs would inherit it. Call once after the
// QApplication exists.
void useEnglishTexts();

// Windows convention: Alt pressed and released alone (no Ctrl, so not AltGr; no key, click or
// focus change in between) calls `altTapped()` on the window that got it, if it has one (the main
// window shows its menu bar). Call once after the QApplication exists.
void installAltTapMenu();

} // namespace termigator::shell
