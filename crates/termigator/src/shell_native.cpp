// See shell_native.h.

#include "termigator/src/shell_native.h"

#include <QtCore/QFile>
#include <QtCore/QFileInfo>
#include <QtCore/QHash>
#include <QtCore/QTemporaryDir>
#include <QtGui/QPalette>
#include <QtCore/QSize>
#include <QtCore/QStringList>
#include <QtCore/QPointer>
#include <QtGui/QGuiApplication>
#include <QtGui/QKeyEvent>
#include <QtGui/QWindow>
#include <QtGui/QIcon>
#include <QtCore/QCoreApplication>
#include <QtCore/QDir>
#include <QtCore/QResource>
#include <QtCore/QTranslator>
#include <QtQuickControls2/QQuickStyle>
#include <QtQuick/QQuickWindow>
#include <QtCore/QStandardPaths>
#include <QtGui/QFont>
#include <QtGui/QFontDatabase>
#include <QtGui/QStyleHints>
#include <QtWidgets/QApplication>
#include <QtGui/QDesktopServices>
#include <QtCore/QUrl>
#include <QtWidgets/QMessageBox>
#include <QtWidgets/QPushButton>
#include <QtWidgets/QStyle>
#include <QtWidgets/QStyleFactory>
#ifdef Q_OS_WIN
#include <QtWidgets/QProxyStyle>
#include <QtWidgets/QStyleOption>
#endif

#if __has_include(<BreezeIcons/BreezeIcons>)
#include <BreezeIcons/BreezeIcons>
#define TERMIGATOR_HAVE_BREEZE_ICONS 1
#elif defined(TERMIGATOR_BREEZE_ICONS_RUNTIME)
// Only the runtime library is installed (no -dev headers). The icons are compiled into it and
// build.rs links that library, so declaring its one exported entry point registers the theme in
// this build too: icons do not depend on a system icon theme being installed.
namespace BreezeIcons
{
void initIcons();
}
#define TERMIGATOR_HAVE_BREEZE_ICONS 1
#else
#define TERMIGATOR_HAVE_BREEZE_ICONS 0
#endif
#if __has_include(<KColorScheme/KColorScheme>) && __has_include(<KConfigCore/KSharedConfig>)
#include <KColorScheme/KColorScheme>
#include <KConfigCore/KSharedConfig>
#define TERMIGATOR_HAVE_KCOLORSCHEME 1
#else
#define TERMIGATOR_HAVE_KCOLORSCHEME 0
#endif
#if __has_include(<KIconThemes/KIconTheme>)
#include <KIconThemes/KIconTheme>
#define TERMIGATOR_HAVE_KICONTHEMES 1
#else
#define TERMIGATOR_HAVE_KICONTHEMES 0
#endif

#ifdef Q_OS_WIN
#include <QtGui/QPlatformSurfaceEvent>
// Last: their macros stay out of the Qt and KDE headers.
#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>
#include <dwmapi.h>
#endif

namespace termigator::shell {

void aboutQt()
{
    QMessageBox::aboutQt(nullptr);
}

void startupError(const QString &text, const QString &folder)
{
    QMessageBox box(QMessageBox::Critical, QStringLiteral("Termigator"),
                    QStringLiteral("Termigator cannot start: the configuration could not be read."),
                    QMessageBox::Close, nullptr);
    box.setInformativeText(text + QStringLiteral("\n\nFix or move the file, then start Termigator again. "
                                                 "Nothing was changed."));
    QPushButton *open = box.addButton(QStringLiteral("Open folder"), QMessageBox::ActionRole);
    box.exec();
    if (box.clickedButton() == open)
        QDesktopServices::openUrl(QUrl::fromLocalFile(folder));
}

void instanceNotResponding()
{
    QMessageBox box(QMessageBox::Warning, QStringLiteral("Termigator"),
                    QStringLiteral("Termigator is already running but does not respond."),
                    QMessageBox::Close, nullptr);
    box.setInformativeText(QStringLiteral(
        "No second instance was started. Wait a moment and start Termigator again, or end the "
        "running one (its sessions end with it). Settings → Application turns off "
        "“Allow only one application instance”."));
    box.exec();
}

namespace {

// See installAltTapMenu. Key events reach the QWindow first and its items after; only the window's
// copy counts, so the terminal (which takes every key) does not hide the tap.
class AltTapFilter : public QObject
{
public:
    using QObject::QObject;

protected:
    bool eventFilter(QObject *watched, QEvent *event) override
    {
        switch (event->type()) {
        case QEvent::KeyPress: {
            auto *window = qobject_cast<QWindow *>(watched);
            const auto *key = static_cast<QKeyEvent *>(event);
            if (window == nullptr || key->isAutoRepeat())
                break;
            const auto others = key->modifiers() & ~(Qt::AltModifier | Qt::KeypadModifier);
            m_armed = key->key() == Qt::Key_Alt && others == Qt::NoModifier ? window : nullptr;
            break;
        }
        case QEvent::KeyRelease: {
            const auto *key = static_cast<QKeyEvent *>(event);
            if (key->key() != Qt::Key_Alt || key->isAutoRepeat() || m_armed.isNull() || watched != m_armed)
                break;
            QWindow *window = m_armed;
            m_armed = nullptr;
            if (window->metaObject()->indexOfMethod("altTapped()") >= 0)
                QMetaObject::invokeMethod(window, "altTapped", Qt::QueuedConnection);
            break;
        }
        case QEvent::MouseButtonPress:
        case QEvent::MouseButtonDblClick:
        case QEvent::Wheel:
        case QEvent::FocusOut:
        case QEvent::WindowDeactivate:
            m_armed = nullptr;
            break;
        default:
            break;
        }
        return false;
    }

private:
    QPointer<QWindow> m_armed;
};

} // namespace

namespace {

// See useEnglishTexts. The newest translator is asked first, and a library loaded later (a QML
// module) brings its own: installing one sends LanguageChange, which puts this one back on top.
class EnglishTexts : public QTranslator
{
public:
    using QTranslator::QTranslator;

    bool isEmpty() const override { return false; }

    QString translate(const char *, const char *sourceText, const char *, int) const override
    {
        return QString::fromUtf8(sourceText);
    }

    void toFront()
    {
        m_moving = true;
        QCoreApplication::removeTranslator(this);
        QCoreApplication::installTranslator(this);
        m_moving = false;
    }

protected:
    bool eventFilter(QObject *watched, QEvent *event) override
    {
        if (event->type() == QEvent::LanguageChange && watched == qApp && !m_moving)
            toFront();
        return QTranslator::eventFilter(watched, event);
    }

private:
    bool m_moving = false;
};

} // namespace

void useEnglishTexts()
{
    auto *texts = new EnglishTexts(qApp);
    qApp->installEventFilter(texts);
    texts->toFront();
}

void installAltTapMenu()
{
    qApp->installEventFilter(new AltTapFilter(qApp));
}

void aboutTermigator(const QString &title, const QString &html)
{
    QMessageBox box(QMessageBox::NoIcon, title, QString(), QMessageBox::Ok, nullptr);
    box.setTextFormat(Qt::RichText);
    box.setText(html);
    const QIcon icon = QGuiApplication::windowIcon();
    if (!icon.isNull()) {
        const int px = box.style()->pixelMetric(QStyle::PM_LargeIconSize, nullptr, &box);
        box.setIconPixmap(icon.pixmap(px, px));
    }
    box.exec();
}

QString qtVersion()
{
    return QString::fromLatin1(qVersion());
}

static QString bundledShare();

// "breeze-dark" when `dark` and that theme exists, else "breeze": KDE Craft (Windows) compiles only
// the light Breeze into KF6BreezeIcons, and a missing theme leaves every themed icon blank (tool
// buttons then fall back to their text). Monochrome Breeze icons are recoloured to the palette,
// but only by org.kde.desktop: other styles (Fusion, FluentWinUI3) drew them dark on dark, so the
// Windows installer carries the dark set as share/icons/breeze-dark.rcc (scripts/windows-share.sh).
static QString breezeThemeFor(bool dark)
{
    static const bool registered = [] {
        const QString share = bundledShare();
        return !share.isEmpty()
            && QResource::registerResource(share + QStringLiteral("/icons/breeze-dark.rcc")); // :/icons/breeze-dark
    }();
    Q_UNUSED(registered);
    if (dark) {
        for (const QString &dir : QIcon::themeSearchPaths()) {
            if (QFileInfo::exists(dir + QStringLiteral("/breeze-dark/index.theme")))
                return QStringLiteral("breeze-dark");
        }
    }
    return QStringLiteral("breeze");
}

// Another desktop's icon theme (Adwaita, Mint-Y) lacks icons like view-split-left-right: Breeze,
// which the AppImage carries and many desktops have, fills the gaps. Before the first icon lookup
// (the action list is built before the window icon is set).
static void ensureIconTheme()
{
    static bool done = false;
    if (done)
        return;
    done = true;
    QIcon::setFallbackThemeName(QStringLiteral("breeze"));
#if (defined(Q_OS_WIN) || defined(Q_OS_MACOS)) && TERMIGATOR_HAVE_BREEZE_ICONS
    // Windows and macOS have no icon theme of their own: Breeze, compiled into KF6BreezeIcons, is
    // the theme.
    BreezeIcons::initIcons();
    QIcon::setThemeName(breezeThemeFor(QGuiApplication::styleHints()->colorScheme() == Qt::ColorScheme::Dark));
#endif
}

QString themeIcon(const QString &names)
{
    ensureIconTheme();
    // Styles other than org.kde.desktop (FluentWinUI3) tint every icon one colour, which
    // turns Breeze's coloured app / place icons into filled squares: their monochrome -symbolic
    // variants first.
    static const bool symbolic = QQuickStyle::name() != QLatin1String("org.kde.desktop");
    const QStringList parts = names.split(QLatin1Char('|'), Qt::SkipEmptyParts);
    for (const QString &name : parts) {
        if (symbolic && QIcon::hasThemeIcon(name + QStringLiteral("-symbolic")))
            return name + QStringLiteral("-symbolic");
        if (QIcon::hasThemeIcon(name))
            return name;
    }
    return parts.isEmpty() ? QString() : parts.last();
}

bool hasThemeIcon(const QString &name)
{
    ensureIconTheme();
    return QIcon::hasThemeIcon(name);
}

void setAppIcon(const QString &assetsDir)
{
    ensureIconTheme();
    // Installed build: the hicolor theme icon "termigator" (install.sh); the build tree's assets
    // directory is only the development fallback.
    if (QIcon::hasThemeIcon(QStringLiteral("termigator"))) {
        QGuiApplication::setWindowIcon(QIcon::fromTheme(QStringLiteral("termigator")));
        return;
    }
    static const int sizes[] = {16, 24, 32, 48, 64, 128, 256, 512};
    QIcon icon;
    for (int s : sizes) {
        const QString path = assetsDir + QStringLiteral("/icons/termigator-%1.png").arg(s);
        if (QFileInfo(path).isFile())
            icon.addFile(path, QSize(s, s));
    }
    const QString single = assetsDir + QStringLiteral("/termigator-icon.png");
    if (icon.isNull() && QFileInfo(single).isFile())
        icon = QIcon(single);
    if (icon.isNull())
        icon = QIcon::fromTheme(QStringLiteral("utilities-terminal"));
    if (!icon.isNull())
        QGuiApplication::setWindowIcon(icon);
}

// The AppImage keeps its data next to the loader: <app dir>/../share (qt.conf sits there too);
// a macOS bundle in Contents/Resources/share (scripts/make-macos.sh).
static QString bundledShare()
{
    for (const QString &rel : {QStringLiteral("/../share"), QStringLiteral("/../Resources/share")}) {
        const QDir share(QCoreApplication::applicationDirPath() + rel);
        if (share.exists(QStringLiteral("color-schemes")))
            return share.absolutePath();
    }
    return QString();
}

// "r,g,b" of a colour scheme / kdeglobals entry; invalid for anything else.
static QColor rgbEntry(const QString &value)
{
    const QStringList parts = value.split(QLatin1Char(','));
    if (parts.size() != 3)
        return QColor();
    int rgb[3];
    for (int i = 0; i < 3; ++i) {
        bool ok = false;
        rgb[i] = parts[i].trimmed().toInt(&ok);
        if (!ok || rgb[i] < 0 || rgb[i] > 255)
            return QColor();
    }
    return QColor(rgb[0], rgb[1], rgb[2]);
}

static QString rgbText(const QColor &c)
{
    return QStringLiteral("%1,%2,%3").arg(c.red()).arg(c.green()).arg(c.blue());
}

// Plasma's accent background: the accent at 70 % over `bg`, in integers as Plasma rounds.
static QColor accentOver(const QColor &accent, const QColor &bg)
{
    return QColor((7 * accent.red() + 3 * bg.red()) / 10, (7 * accent.green() + 3 * bg.green()) / 10,
                  (7 * accent.blue() + 3 * bg.blue()) / 10);
}

// `key=value` lines of an INI-style file by `[section]`, for the few entries read here.
static QHash<QString, QString> iniEntries(const QString &text)
{
    QHash<QString, QString> entries;
    QString section;
    for (const QString &raw : text.split(QLatin1Char('\n'))) {
        const QString line = raw.trimmed();
        if (line.startsWith(QLatin1Char('[')) && line.endsWith(QLatin1Char(']')))
            section = line.mid(1, line.size() - 2);
        else if (const qsizetype eq = line.indexOf(QLatin1Char('=')); eq > 0)
            entries.insert(section + QLatin1Char('/') + line.left(eq).trimmed(), line.mid(eq + 1).trimmed());
    }
    return entries;
}

static QString fileText(const QString &path)
{
    QFile f(path);
    return f.open(QIODevice::ReadOnly | QIODevice::Text) ? QString::fromUtf8(f.readAll()) : QString();
}

// The desktop's accent: KDE's [General] AccentColor (kdeglobals); on macOS and Windows the
// platform palette's. Invalid when there is none: the scheme then keeps its own.
// shortcut: other Linux desktops (GNOME's accent through the settings portal) are not read.
static QColor systemAccent(const QColor &platformAccent)
{
    const QString kdeglobals = QStandardPaths::locate(QStandardPaths::GenericConfigLocation, QStringLiteral("kdeglobals"));
    if (const QColor kde = rgbEntry(iniEntries(fileText(kdeglobals)).value(QStringLiteral("General/AccentColor"))); kde.isValid())
        return kde;
#if defined(Q_OS_MACOS) || defined(Q_OS_WIN)
    return platformAccent;
#else
    Q_UNUSED(platformAccent);
    return QColor();
#endif
}

// `scheme` (a .colors file or kdeglobals) with Plasma's accent rules: focus, hover, active and
// link decorations take the accent in every colour group, the selection background is the accent
// over the view background (the button's alternate background over the button's), and text on the
// selection stays light unless the selection is light.
static QString withAccent(const QString &scheme, const QColor &accent)
{
    const QHash<QString, QString> entries = iniEntries(scheme);
    const auto background = [&](const QString &group, const QColor &fallback) {
        const QColor c = rgbEntry(entries.value(group + QStringLiteral("/BackgroundNormal")));
        return c.isValid() ? c : fallback;
    };
    const QColor selection = accentOver(accent, background(QStringLiteral("Colors:View"), Qt::white));
    const QColor buttonAlternate = accentOver(accent, background(QStringLiteral("Colors:Button"), Qt::white));
    const QColor selectionText = qGray(selection.rgb()) > 160 ? QColor(35, 38, 41) : QColor(255, 255, 255);

    QStringList lines = scheme.split(QLatin1Char('\n'));
    QString section;
    for (QString &line : lines) {
        const QString t = line.trimmed();
        if (t.startsWith(QLatin1Char('[')) && t.endsWith(QLatin1Char(']'))) {
            section = t.mid(1, t.size() - 2);
            continue;
        }
        const qsizetype eq = t.indexOf(QLatin1Char('='));
        if (eq <= 0 || !section.startsWith(QLatin1String("Colors:")))
            continue;
        const QString key = t.left(eq).trimmed();
        const bool isSelection = section == QLatin1String("Colors:Selection");
        QColor value;
        if (key == QLatin1String("DecorationFocus") || key == QLatin1String("DecorationHover")
            || key == QLatin1String("ForegroundActive") || (key == QLatin1String("ForegroundLink") && !isSelection))
            value = accent;
        else if (isSelection && (key == QLatin1String("BackgroundNormal") || key == QLatin1String("BackgroundAlternate")))
            value = selection;
        else if (isSelection && (key == QLatin1String("ForegroundNormal") || key == QLatin1String("ForegroundInactive")))
            value = selectionText;
        else if (section == QLatin1String("Colors:Button") && key == QLatin1String("BackgroundAlternate"))
            value = buttonAlternate;
        if (value.isValid())
            line = key + QLatin1Char('=') + rgbText(value);
    }
    return lines.join(QLatin1Char('\n'));
}

// A copy of `path` with `accent` (withAccent), in a folder removed when the app quits; `path` itself
// when that fails. One file per scheme and accent: KSharedConfig caches a file by its path.
static QString accentedScheme(const QString &path, const QColor &accent)
{
    static QTemporaryDir dir;
    const QString text = fileText(path);
    if (!dir.isValid() || text.isEmpty())
        return path;
    const QString out = dir.filePath(accent.name().mid(1) + QLatin1Char('-') + QFileInfo(path).fileName());
    QFile f(out);
    if (!f.open(QIODevice::WriteOnly | QIODevice::Truncate | QIODevice::Text))
        return path;
    f.write(withAccent(text, accent).toUtf8());
    return out;
}

// Kirigami.Theme and the Qt palette read the same file; kdeglobals is ignored.
static void useScheme(const QString &scheme)
{
    qApp->setProperty("KDE_COLOR_SCHEME_PATH", scheme);
#if TERMIGATOR_HAVE_KCOLORSCHEME
    qApp->setPalette(KColorScheme::createApplicationPalette(KSharedConfig::openConfig(scheme)));
#endif
}

#ifdef Q_OS_WIN
// Qt's Windows 11 style fills an indicator with the palette's Button colour when one is set, as a
// KColorScheme palette always does, and draws no frame around a chosen one: a chosen radio button
// was the window's colour on the window. Give it the selection colours instead.
class VisibleChoiceStyle : public QProxyStyle
{
public:
    using QProxyStyle::QProxyStyle;

    void drawPrimitive(PrimitiveElement element, const QStyleOption *option, QPainter *painter,
                       const QWidget *widget) const override
    {
        const auto *button = qstyleoption_cast<const QStyleOptionButton *>(option);
        if (button && button->state.testFlag(State_On)
            && (element == PE_IndicatorCheckBox || element == PE_IndicatorRadioButton)) {
            QStyleOptionButton chosen(*button);
            chosen.palette.setBrush(QPalette::Button, button->palette.highlight());
            chosen.palette.setBrush(QPalette::ButtonText, button->palette.highlightedText());
            QProxyStyle::drawPrimitive(element, &chosen, painter, widget);
            return;
        }
        QProxyStyle::drawPrimitive(element, option, painter, widget);
    }

    // windows11 starts a spin box's text at its very edge: a QSpinBox's line edit brings its own
    // margin, the QML spin box has none.
    QRect subControlRect(ComplexControl control, const QStyleOptionComplex *option, SubControl part,
                         const QWidget *widget) const override
    {
        const QRect rect = QProxyStyle::subControlRect(control, option, part, widget);
        if (control != CC_SpinBox || part != SC_SpinBoxEditField || widget)
            return rect;
        return option->direction == Qt::RightToLeft ? rect.adjusted(0, 0, -SpinTextMargin, 0)
                                                    : rect.adjusted(SpinTextMargin, 0, 0, 0);
    }

    QSize sizeFromContents(ContentsType type, const QStyleOption *option, const QSize &size,
                           const QWidget *widget) const override
    {
        const QSize whole = QProxyStyle::sizeFromContents(type, option, size, widget);
        return type == CT_SpinBox && !widget ? whole + QSize(SpinTextMargin, 0) : whole;
    }

private:
    static constexpr int SpinTextMargin = 6;
};
#endif

// Whether Plasma's Qt platform theme runs in this process: it supplies the desktop's colours and
// icons whatever the widget style is. The session's name is not enough: the AppImage lacks the plugin.
static bool plasmaThemeLoaded()
{
#ifdef Q_OS_LINUX
    static const bool loaded = fileText(QStringLiteral("/proc/self/maps")).contains(QLatin1String("KDEPlasmaPlatformTheme"));
    return loaded;
#else
    return false;
#endif
}

// The Breeze icons for a dark or a light window, and the bundled fonts; `systemFont` keeps the text
// of the Windows 11 theme in Windows' own.
static void useIconsAndFonts(bool dark, bool systemFont = false)
{
#if TERMIGATOR_HAVE_BREEZE_ICONS
    BreezeIcons::initIcons(); // the theme compiled into libKF6BreezeIcons
#endif
    const QString icons = breezeThemeFor(dark);
    QIcon::setThemeName(icons);
#if TERMIGATOR_HAVE_KICONTHEMES
    KIconTheme::forceThemeForTests(icons); // KIconLoader would read [Icons] from kdeglobals
#endif

#ifdef Q_OS_WIN
    if (systemFont) {
        QApplication::setFont(QFont(QStringLiteral("Segoe UI"), 10));
        return;
    }
#else
    Q_UNUSED(systemFont);
#endif
    if (const QString share = bundledShare(); !share.isEmpty()) {
        for (const QString &f : {QStringLiteral("NotoSans-Regular.ttf"), QStringLiteral("NotoSans-Bold.ttf"),
                                 QStringLiteral("Hack-Regular.ttf"), QStringLiteral("Hack-Bold.ttf")})
            QFontDatabase::addApplicationFont(share + QStringLiteral("/fonts/") + f);
        // macOS counts 72 points per inch, not 96: 13 pt there is Linux's 10 pt (and the system size).
#ifdef Q_OS_MACOS
        constexpr int uiPoints = 13;
#else
        constexpr int uiPoints = 10;
#endif
        if (QFontDatabase::families().contains(QStringLiteral("Noto Sans")))
            QApplication::setFont(QFont(QStringLiteral("Noto Sans"), uiPoints));
    }
}

void applyFixedLook(const QString &mode, const QString &accentName)
{
    // The platform's own accent (macOS, Windows), read before any palette of ours replaces it.
    static const QColor platformAccent = QGuiApplication::palette().color(QPalette::Accent);
    const QColor chosen = accentName.isEmpty() ? QColor() : QColor(accentName);
    // FluentWinUI3 (and Fusion on Windows) take light or dark from the colour scheme, not from the
    // palette; Plasma's platform theme ignores the request, AppPalette covers the palette there.
    QGuiApplication::styleHints()->setColorScheme(mode == QLatin1String("dark") ? Qt::ColorScheme::Dark
                                                  : mode == QLatin1String("light") ? Qt::ColorScheme::Light
                                                                                   : Qt::ColorScheme::Unknown);
    const bool breeze = QApplication::style()->name().compare(QStringLiteral("breeze"), Qt::CaseInsensitive) == 0;
    if (mode == QLatin1String("auto") && (breeze || plasmaThemeLoaded())) {
        // The layouts are fitted to Breeze's metrics: other widget styles give only their colours.
        if (!breeze && QStyleFactory::keys().contains(QStringLiteral("Breeze"), Qt::CaseInsensitive))
            QApplication::setStyle(QStringLiteral("Breeze"));
        // Plasma's own colours, its accent included; only an accent chosen here changes them.
        const QString kdeglobals = QStandardPaths::locate(QStandardPaths::GenericConfigLocation, QStringLiteral("kdeglobals"));
        if (chosen.isValid() && !kdeglobals.isEmpty())
            useScheme(accentedScheme(kdeglobals, chosen));
        return;
    }
    const bool dark = mode == QLatin1String("dark")
        || (mode != QLatin1String("light") && QGuiApplication::styleHints()->colorScheme() == Qt::ColorScheme::Dark);

    if (QStyleFactory::keys().contains(QStringLiteral("Breeze"), Qt::CaseInsensitive))
        QApplication::setStyle(QStringLiteral("Breeze"));
#ifdef Q_OS_WIN
    // Once: the proxy has no name of its own, so a later change of the look leaves it in place.
    else if (QApplication::style()->name().compare(QStringLiteral("windows11"), Qt::CaseInsensitive) == 0)
        QApplication::setStyle(new VisibleChoiceStyle(QStringLiteral("windows11")));
#endif

    const QString file = QStringLiteral("color-schemes/%1.colors").arg(dark ? QStringLiteral("BreezeDark") : QStringLiteral("BreezeLight"));
    QString scheme;
    if (const QString share = bundledShare(); !share.isEmpty())
        scheme = share + QLatin1Char('/') + file;
    else
        scheme = QStandardPaths::locate(QStandardPaths::GenericDataLocation, file);
    if (!scheme.isEmpty()) {
        // The accent chosen in Preferences, else the desktop's (Breeze's own blue without either).
        const QColor accent = chosen.isValid() ? chosen : systemAccent(platformAccent);
        useScheme(accent.isValid() ? accentedScheme(scheme, accent) : scheme);
    }

    useIconsAndFonts(dark);
}

// How long an animation lasts on this desktop: 1 = as designed, 0 = the user turned animations off.
// KDE's [KDE] AnimationDurationFactor; on Windows "Animation effects".
// shortcut: GNOME's enable-animations and macOS's "Reduce motion" are not read.
double desktopMotion()
{
#ifdef Q_OS_WIN
    BOOL on = TRUE;
    SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, &on, 0);
    return on ? 1 : 0;
#else
    const QString kdeglobals = QStandardPaths::locate(QStandardPaths::GenericConfigLocation, QStringLiteral("kdeglobals"));
    bool ok = false;
    const double factor = iniEntries(fileText(kdeglobals)).value(QStringLiteral("KDE/AnimationDurationFactor")).toDouble(&ok);
    // Ours are short already: a fast desktop shortens them a little, not to nothing.
    return !ok ? 1 : factor <= 0 ? 0 : qBound(0.7, factor, 2.0);
#endif
}

QString desktopAccent()
{
    // The platform's own accent (macOS, Windows), read before any palette of ours replaces it.
    static const QColor platformAccent = QGuiApplication::palette().color(QPalette::Accent);
    const QColor accent = systemAccent(platformAccent);
    return accent.isValid() ? accent.name() : QString();
}

bool wantsDark(const QString &mode)
{
    if (mode == QLatin1String("dark") || mode == QLatin1String("light"))
        return mode == QLatin1String("dark");
    QGuiApplication::styleHints()->setColorScheme(Qt::ColorScheme::Unknown);
    return QGuiApplication::styleHints()->colorScheme() == Qt::ColorScheme::Dark;
}

#ifdef Q_OS_WIN
namespace {

// The native title bar in the scheme's Header colours, on every framed window, later ones too.
class CaptionColours : public QObject
{
public:
    using QObject::QObject;
    COLORREF bar = 0;
    COLORREF ink = 0;

    void paint(QWindow *window) const
    {
        // handle(), not winId(): that one would create the platform window.
        if (!window->isTopLevel() || !window->handle() || window->type() == Qt::Popup
            || window->type() == Qt::ToolTip || window->type() == Qt::SplashScreen
            || window->flags().testFlag(Qt::FramelessWindowHint))
            return;
        const auto hwnd = reinterpret_cast<HWND>(window->winId());
        // DWMWA_CAPTION_COLOR and DWMWA_TEXT_COLOR; Windows 10 lacks them and returns an error.
        constexpr DWORD captionColour = 35;
        constexpr DWORD textColour = 36;
        DwmSetWindowAttribute(hwnd, captionColour, &bar, sizeof(bar));
        DwmSetWindowAttribute(hwnd, textColour, &ink, sizeof(ink));
    }

    bool eventFilter(QObject *watched, QEvent *event) override
    {
        const auto type = event->type();
        if (type == QEvent::Show
            || (type == QEvent::PlatformSurface
                && static_cast<QPlatformSurfaceEvent *>(event)->surfaceEventType()
                    == QPlatformSurfaceEvent::SurfaceCreated)) {
            if (auto *window = qobject_cast<QWindow *>(watched))
                paint(window);
        }
        return false;
    }
};

} // namespace

static void colourCaptions(const QString &scheme)
{
    const auto entries = iniEntries(scheme);
    const QColor bar = rgbEntry(entries.value(QStringLiteral("Colors:Header/BackgroundNormal")));
    const QColor ink = rgbEntry(entries.value(QStringLiteral("Colors:Header/ForegroundNormal")));
    if (!bar.isValid() || !ink.isValid())
        return;
    static CaptionColours *captions = nullptr;
    if (!captions) {
        captions = new CaptionColours(qApp);
        qApp->installEventFilter(captions);
    }
    captions->bar = RGB(bar.red(), bar.green(), bar.blue());
    captions->ink = RGB(ink.red(), ink.green(), ink.blue());
    for (QWindow *window : QGuiApplication::topLevelWindows())
        captions->paint(window);
}
#endif

void applyTheme(const QString &scheme, bool dark, bool automatic, bool systemFont)
{
    // Sharp text, as Qt Widgets draw it. org.kde.desktop asks for it itself (and not at all while
    // any screen has a fractional scale); Qt Quick's own rendering is blurred at small sizes.
    QQuickWindow::setTextRenderType(QQuickWindow::NativeTextRendering);
    // Native dialogs and title bars; Automatic keeps following the desktop.
    if (!automatic)
        QGuiApplication::styleHints()->setColorScheme(dark ? Qt::ColorScheme::Dark : Qt::ColorScheme::Light);
    // One file per content: KSharedConfig caches a file by its path.
    static QTemporaryDir dir;
    const QByteArray text = scheme.toUtf8();
    const QString path = dir.filePath(QString::number(qHash(text), 16) + QStringLiteral(".colors"));
    QFile f(path);
    if (dir.isValid() && f.open(QIODevice::WriteOnly | QIODevice::Truncate | QIODevice::Text)) {
        f.write(text);
        f.close();
        useScheme(path);
    } else {
        qWarning("termigator: cannot write the theme's colours to %s", qPrintable(path));
    }
    useIconsAndFonts(dark, systemFont);
#ifdef Q_OS_WIN
    colourCaptions(scheme);
#endif
}

} // namespace termigator::shell
