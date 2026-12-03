#pragma once

// Mouse gestures bound to actions for one window (core actions::MOUSE_GESTURES: `Ctrl+WheelUp`,
// `MiddleButton`, `BackButton` = Mouse 4, `ForwardButton` = Mouse 5, with any modifiers), and
// recording a key or gesture for the shortcuts dialog. A gesture nobody bound passes through
// untouched, so terminals and remote sessions still get it. GUI thread only.

#include <QtCore/QElapsedTimer>
#include <QtCore/QObject>
#include <QtCore/QPointer>
#include <QtCore/QVariantMap>
#include <QtQml/qqmlregistration.h>

class QWindow;

namespace termigator {

class InputBindings : public QObject
{
    Q_OBJECT
    QML_ELEMENT
    // The window whose wheel and button events are watched.
    Q_PROPERTY(QObject *window READ window WRITE setWindow NOTIFY windowChanged)
    // {gesture: action id}, gestures in core's form (`Ctrl+Shift+Alt+Meta+` order).
    Q_PROPERTY(QVariantMap bindings MEMBER m_bindings NOTIFY bindingsChanged)
    // Every key press in the application, and every gesture in `window`, becomes `recorded`
    // instead of reaching anything (shortcuts included). Left and right clicks still work.
    Q_PROPERTY(bool recording READ recording WRITE setRecording NOTIFY recordingChanged)

public:
    explicit InputBindings(QObject *parent = nullptr);
    ~InputBindings() override;

    QObject *window() const;
    void setWindow(QObject *window);
    bool recording() const { return m_recording; }
    void setRecording(bool on);

Q_SIGNALS:
    void windowChanged();
    void bindingsChanged();
    void recordingChanged();
    // A bound gesture happened; one per wheel notch.
    void triggered(const QString &id);
    // While recording: a key in Qt's portable text (`Ctrl+Shift+T`) or a gesture.
    void recorded(const QString &sequence);

protected:
    bool eventFilter(QObject *watched, QEvent *event) override;

private:
    QPointer<QWindow> m_window;
    QVariantMap m_bindings;
    bool m_recording = false;
    int m_wheel = 0; // the part of a bound wheel turn short of a notch
    QElapsedTimer m_wheelClock; // since the last bound wheel event
    Qt::MouseButtons m_swallowed; // a fired press: its release and double click are ours too
};

} // namespace termigator
