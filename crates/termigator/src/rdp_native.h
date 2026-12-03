#pragma once

// An RDP session inside a tab on Windows (qml/rdp/): the Remote Desktop ActiveX control
// (mstscax.dll — the engine of mstsc, part of every Windows 10/11) hosted in a child QWindow that
// RdpView.qml embeds with WindowContainer, so the remote desktop never leaves its tab. The
// control's members are called by name through mstscax.dll's own type library: no generated
// headers and no GUIDs compiled in, and a member an older Windows lacks is logged by its name.
// No decisions here: the settings come from termigator-core (proto::rdp::embedded_rdp, through
// PanesController.connectionPlan), the desktop size and scale from PanesController.rdpGeometry,
// and the view debounces resizes. GUI thread only. Elsewhere the type exists (the QML compiles
// everywhere) with `available` false and no window.

#include <QtCore/QObject>
#include <QtCore/QPointer>
#include <QtCore/QString>
#include <QtCore/QVariantMap>
#include <QtGui/QWindow>
#include <QtQml/qqmlregistration.h>

#include <memory>

namespace termigator {

class RdpSession : public QObject
{
    Q_OBJECT
    QML_ELEMENT
    Q_PROPERTY(bool available READ isAvailable CONSTANT)
    Q_PROPERTY(QWindow *window READ window CONSTANT)
    Q_PROPERTY(State state READ state NOTIFY stateChanged)
    // Why the session ended or could not start ("" while it runs).
    Q_PROPERTY(QString message READ message NOTIFY stateChanged)

public:
    enum State { Idle, Connecting, Connected, Disconnected };
    Q_ENUM(State)

    explicit RdpSession(QObject *parent = nullptr);
    ~RdpSession() override;

    bool isAvailable() const;
    QWindow *window() const { return m_window; }
    State state() const { return m_state; }
    QString message() const { return m_message; }

    // Connects (again, after a disconnect) with `settings` (the `rdp` object of the plan:
    // server, port, user, domain, fixedWidth/fixedHeight, clipboard, sound, microphone,
    // gateway…), `password` ("" = the control asks for it) and the tab's `geometry`
    // (rdpGeometry: width, height, physicalWidth, physicalHeight, desktopScale, deviceScale).
    Q_INVOKABLE void connectTo(const QVariantMap &settings, const QString &password, const QVariantMap &geometry);
    // The tab's new geometry: the remote desktop follows it once logged in (a fixed size is
    // scaled into the tab instead).
    Q_INVOKABLE void resize(const QVariantMap &geometry);
    // Keyboard focus into the remote desktop (true) or back to the Qt window (false).
    Q_INVOKABLE void setFocused(bool focused);
    // Shows or hides the control's window itself: hiding the WindowContainer leaves a native
    // window on screen, above any popup or dialog of the scene.
    Q_INVOKABLE void setShown(bool shown);
    // Windows: the window is opaque while the tab is on screen (menus over it included), see-through
    // again after. Not tied to setShown: switching DWM's blur flashes the whole window see-through.
    Q_INVOKABLE void setOpaque(bool opaque);
    // Disconnects; `closed` follows once the control is gone (at once when not connected).
    Q_INVOKABLE void close();

    struct Private;

Q_SIGNALS:
    void stateChanged();
    // A click inside the remote desktop: the view takes the QML focus (active pane).
    void activated();
    // Tab moved the keyboard out of the remote desktop.
    void focusReleased();
    void closed();

private:
    void setState(State state, const QString &message = QString());

    std::unique_ptr<Private> d;
    // Embedded in the main window, which may delete it first when the program ends.
    QPointer<QWindow> m_window;
    State m_state = Idle;
    QString m_message;
};

} // namespace termigator
