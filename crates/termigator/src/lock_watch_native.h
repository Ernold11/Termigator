#pragma once

// When to lock the saved passwords on its own: right before the computer sleeps (Linux: logind,
// Windows: the suspend message) and after a time without a key press or a move of the mouse in
// this application. qml/vault/VaultHost.qml decides what to do about it. GUI thread only.

#include <QtCore/QObject>
#include <QtQml/qqmlregistration.h>

#include <memory>

class QTimer;

namespace termigator {

class LockWatch : public QObject
{
    Q_OBJECT
    QML_ELEMENT
    // While true, `aboutToSleep` is emitted before a sleep. On Linux this holds logind's delay
    // lock, so the computer waits (up to logind's limit, 5 s) for the handler.
    Q_PROPERTY(bool watchSleep READ watchSleep WRITE setWatchSleep NOTIFY watchSleepChanged)
    // Minutes without input until `idleNow`; 0 = never.
    Q_PROPERTY(int idleMinutes READ idleMinutes WRITE setIdleMinutes NOTIFY idleMinutesChanged)
    // False again at the first input.
    Q_PROPERTY(bool idleNow READ idleNow NOTIFY idleNowChanged)

public:
    explicit LockWatch(QObject *parent = nullptr);
    ~LockWatch() override;

    bool watchSleep() const { return m_watchSleep; }
    void setWatchSleep(bool on);
    int idleMinutes() const { return m_idleMinutes; }
    void setIdleMinutes(int minutes);
    bool idleNow() const { return m_idleNow; }

    // The user did something (also the native event filter on Windows).
    void activity();

    // Test hooks: what the system's message and the end of the idle time do.
    Q_INVOKABLE void simulateSleep();
    Q_INVOKABLE void simulateIdle();
    // The delay lock is held (Linux).
    Q_INVOKABLE bool delaysSleep() const;

    // The system's half (Linux: D-Bus, Windows: a hidden window), in lock_watch_native.cpp.
    struct System;

Q_SIGNALS:
    void watchSleepChanged();
    void idleMinutesChanged();
    void idleNowChanged();
    // The handler runs before the computer sleeps: it must be done when it returns.
    void aboutToSleep();

public Q_SLOTS:
    // logind's PrepareForSleep: true before, false after the sleep.
    void prepareForSleep(bool before);

protected:
    bool eventFilter(QObject *watched, QEvent *event) override;

private:
    void setIdleNow(bool idle);
    void updateDelay();

    bool m_watchSleep = false;
    bool m_sleeping = false;
    int m_idleMinutes = 0;
    bool m_idleNow = false;
    QTimer *m_idle;
    std::unique_ptr<System> m_system;
};

} // namespace termigator
