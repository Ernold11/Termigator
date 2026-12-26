// See lock_watch_native.h.

#include "termigator/src/lock_watch_native.h"

#include <QtCore/QCoreApplication>
#include <QtCore/QEvent>
#include <QtCore/QTimer>

#ifdef Q_OS_LINUX
#include <QtDBus/QDBusConnection>
#include <QtDBus/QDBusMessage>
#include <QtDBus/QDBusPendingCallWatcher>
#include <QtDBus/QDBusPendingReply>
#include <QtDBus/QDBusUnixFileDescriptor>
#endif

#ifdef Q_OS_WIN
#include <QtCore/QAbstractNativeEventFilter>
#include <windows.h>
#endif

namespace termigator {

#if defined(Q_OS_LINUX)

namespace {
const QString LOGIN1 = QStringLiteral("org.freedesktop.login1");
const QString LOGIN1_PATH = QStringLiteral("/org/freedesktop/login1");
const QString LOGIN1_MANAGER = QStringLiteral("org.freedesktop.login1.Manager");
} // namespace

struct LockWatch::System
{
    bool subscribed = false;
    bool asking = false;
    QDBusUnixFileDescriptor delay; // closing it lets the computer sleep
};

// Takes or releases logind's delay lock. Without logind nothing happens: no sleep is noticed.
void LockWatch::updateDelay()
{
    if (m_sleeping)
        return; // prepareForSleep releases it once its handler is done
    if (!m_watchSleep) {
        m_system->delay = QDBusUnixFileDescriptor();
        return;
    }
    QDBusConnection bus = QDBusConnection::systemBus();
    if (!bus.isConnected())
        return;
    if (!m_system->subscribed)
        m_system->subscribed = bus.connect(LOGIN1, LOGIN1_PATH, LOGIN1_MANAGER, QStringLiteral("PrepareForSleep"),
                                           this, SLOT(prepareForSleep(bool)));
    if (m_system->asking || m_system->delay.isValid())
        return;
    QDBusMessage call = QDBusMessage::createMethodCall(LOGIN1, LOGIN1_PATH, LOGIN1_MANAGER, QStringLiteral("Inhibit"));
    call << QStringLiteral("sleep") << QStringLiteral("Termigator") << QStringLiteral("Lock saved passwords")
         << QStringLiteral("delay");
    m_system->asking = true;
    auto *watcher = new QDBusPendingCallWatcher(bus.asyncCall(call), this);
    connect(watcher, &QDBusPendingCallWatcher::finished, this, [this](QDBusPendingCallWatcher *w) {
        w->deleteLater();
        m_system->asking = false;
        const QDBusPendingReply<QDBusUnixFileDescriptor> reply = *w;
        if (reply.isValid() && m_watchSleep && !m_sleeping)
            m_system->delay = reply.value();
    });
}

bool LockWatch::delaysSleep() const
{
    return m_system->delay.isValid();
}

void LockWatch::simulateSleep()
{
    prepareForSleep(true);
    prepareForSleep(false);
}

#elif defined(Q_OS_WIN)

// A window of its own that is never shown: Qt makes the main window's handle anew now and then,
// which would lose the registration. A Modern Standby sleep is told only to registered windows.
struct LockWatch::System final : QAbstractNativeEventFilter
{
    explicit System(LockWatch *watch)
        : watch(watch)
    {
        const HINSTANCE instance = GetModuleHandleW(nullptr);
        WNDCLASSW cls = {};
        cls.lpfnWndProc = &System::proc;
        cls.hInstance = instance;
        cls.lpszClassName = L"TermigatorLockWatch";
        RegisterClassW(&cls); // the second instance finds it registered
        window = CreateWindowExW(0, cls.lpszClassName, L"", WS_POPUP, 0, 0, 0, 0, nullptr, nullptr, instance, nullptr);
        if (window) {
            SetWindowLongPtrW(window, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(watch));
            registration = RegisterSuspendResumeNotification(window, DEVICE_NOTIFY_WINDOW_HANDLE);
        }
        QCoreApplication::instance()->installNativeEventFilter(this);
    }
    ~System() override
    {
        if (QCoreApplication::instance())
            QCoreApplication::instance()->removeNativeEventFilter(this);
        if (registration)
            UnregisterSuspendResumeNotification(registration);
        if (window)
            DestroyWindow(window);
    }

    static LRESULT CALLBACK proc(HWND hwnd, UINT message, WPARAM wparam, LPARAM lparam)
    {
        auto *watch = reinterpret_cast<LockWatch *>(GetWindowLongPtrW(hwnd, GWLP_USERDATA));
        if (message == WM_POWERBROADCAST && watch) {
            // Windows waits about two seconds for the return.
            if (wparam == PBT_APMSUSPEND)
                watch->prepareForSleep(true);
            else if (wparam == PBT_APMRESUMEAUTOMATIC)
                watch->prepareForSleep(false);
            return TRUE;
        }
        return DefWindowProcW(hwnd, message, wparam, lparam);
    }

    // Input to a window that is not Qt's (the Remote Desktop control) gives no Qt event.
    bool nativeEventFilter(const QByteArray &, void *message, qintptr *) override
    {
        const MSG *msg = static_cast<const MSG *>(message);
        if (!msg)
            return false;
        const UINT m = msg->message;
        if ((m >= WM_KEYFIRST && m <= WM_KEYLAST) || (m > WM_MOUSEMOVE && m <= WM_MOUSELAST)) {
            watch->activity();
        } else if (m == WM_MOUSEMOVE) {
            // Windows also sends one when only what is under the pointer changed.
            POINT at;
            if (GetCursorPos(&at) && (at.x != pointer.x || at.y != pointer.y)) {
                pointer = at;
                watch->activity();
            }
        }
        return false;
    }

    LockWatch *watch;
    HWND window = nullptr;
    HPOWERNOTIFY registration = nullptr;
    POINT pointer = {};
};

void LockWatch::updateDelay() {}

bool LockWatch::delaysSleep() const
{
    return false;
}

void LockWatch::simulateSleep()
{
    SendMessageW(m_system->window, WM_POWERBROADCAST, PBT_APMSUSPEND, 0);
    SendMessageW(m_system->window, WM_POWERBROADCAST, PBT_APMRESUMEAUTOMATIC, 0);
}

#else

// shortcut: no sleep notice on macOS, add IORegisterForSystemPower when the port is no experiment.
struct LockWatch::System
{
};

void LockWatch::updateDelay() {}

bool LockWatch::delaysSleep() const
{
    return false;
}

void LockWatch::simulateSleep()
{
    prepareForSleep(true);
    prepareForSleep(false);
}

#endif

LockWatch::LockWatch(QObject *parent)
    : QObject(parent)
    , m_idle(new QTimer(this))
#ifdef Q_OS_WIN
    , m_system(std::make_unique<System>(this))
#else
    , m_system(std::make_unique<System>())
#endif
{
    m_idle->setSingleShot(true);
    connect(m_idle, &QTimer::timeout, this, [this] { setIdleNow(true); });
    QCoreApplication::instance()->installEventFilter(this);
}

LockWatch::~LockWatch() = default;

void LockWatch::setWatchSleep(bool on)
{
    if (on == m_watchSleep)
        return;
    m_watchSleep = on;
    updateDelay();
    Q_EMIT watchSleepChanged();
}

void LockWatch::prepareForSleep(bool before)
{
    m_sleeping = before;
    if (before) {
        if (m_watchSleep)
            Q_EMIT aboutToSleep();
#ifdef Q_OS_LINUX
        m_system->delay = QDBusUnixFileDescriptor();
#endif
    } else {
        updateDelay();
    }
}

void LockWatch::setIdleMinutes(int minutes)
{
    if (minutes == m_idleMinutes)
        return;
    m_idleMinutes = minutes;
    m_idle->setInterval(minutes * 60 * 1000);
    m_idle->stop();
    setIdleNow(false);
    if (minutes > 0)
        m_idle->start();
    Q_EMIT idleMinutesChanged();
}

void LockWatch::setIdleNow(bool idle)
{
    if (idle == m_idleNow)
        return;
    m_idleNow = idle;
    Q_EMIT idleNowChanged();
}

void LockWatch::activity()
{
    if (m_idleMinutes <= 0)
        return;
    m_idle->start(); // from now again
    setIdleNow(false);
}

void LockWatch::simulateIdle()
{
    if (m_idleMinutes <= 0)
        return;
    m_idle->stop();
    setIdleNow(true);
}

bool LockWatch::eventFilter(QObject *watched, QEvent *event)
{
    switch (event->type()) {
    case QEvent::KeyPress:
    case QEvent::ShortcutOverride:
    case QEvent::InputMethod:
    case QEvent::MouseButtonPress:
    case QEvent::MouseMove:
    case QEvent::Wheel:
    case QEvent::TouchBegin:
    case QEvent::TouchUpdate:
        activity();
        break;
    default:
        break;
    }
    return QObject::eventFilter(watched, event);
}

} // namespace termigator
