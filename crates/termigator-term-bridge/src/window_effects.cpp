// See-through terminal backgrounds: alpha windows and blur. See window_effects.h.

#include "termigator-term-bridge/src/window_effects.h"

#include <QtCore/QtGlobal>
#include <QtGui/QWindow>
#include <QtQuick/QQuickWindow>

#ifdef Q_OS_LINUX
#include <KWindowEffects>
#endif

#ifdef Q_OS_WIN
#include <QtCore/QAbstractNativeEventFilter>
#include <QtCore/QCoreApplication>
#include <windows.h>
#endif

namespace termigator::term {

#ifdef Q_OS_WIN
namespace {

// Qt draws an alpha window with Direct Composition over the window's GDI surface, and Windows fills
// that surface when the window is shown: the fill showed through a see-through terminal (grey) until
// a resize left new, unfilled parts (patches). Erased to black, which GDI writes with alpha 0.
class ClearGdiBackground final : public QAbstractNativeEventFilter
{
public:
    bool nativeEventFilter(const QByteArray &eventType, void *message, qintptr *result) override
    {
        const MSG *msg = static_cast<const MSG *>(message);
        if (eventType != "windows_generic_MSG" || !msg || msg->message != WM_ERASEBKGND
            || (GetWindowLongPtrW(msg->hwnd, GWL_STYLE) & WS_CHILD))
            return false;
        RECT r;
        GetClientRect(msg->hwnd, &r);
        FillRect(reinterpret_cast<HDC>(msg->wParam), &r, static_cast<HBRUSH>(GetStockObject(BLACK_BRUSH)));
        *result = 1;
        return true;
    }
};

} // namespace
#endif

void enableAlphaWindows()
{
    QQuickWindow::setDefaultAlphaBuffer(true);
#ifdef Q_OS_WIN
    QCoreApplication::instance()->installNativeEventFilter(new ClearGdiBackground);
#endif
}

void setBlurBehindWindow(QWindow *window, bool enabled)
{
#ifdef Q_OS_LINUX
    if (window != nullptr)
        KWindowEffects::enableBlurBehind(window, enabled);
#else
    Q_UNUSED(window);
    Q_UNUSED(enabled);
#endif
}

} // namespace termigator::term
