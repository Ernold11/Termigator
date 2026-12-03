// See input_native.h.

#include "termigator/src/input_native.h"

#include <QtGui/QGuiApplication>
#include <QtGui/QKeyEvent>
#include <QtGui/QKeySequence>
#include <QtGui/QMouseEvent>
#include <QtGui/QWheelEvent>
#include <QtGui/QWindow>

namespace termigator {

namespace {

constexpr Qt::KeyboardModifiers MODS =
    Qt::ControlModifier | Qt::ShiftModifier | Qt::AltModifier | Qt::MetaModifier;

// The order of core's mods_text.
QString modsText(Qt::KeyboardModifiers m)
{
    QString s;
    if (m & Qt::ControlModifier)
        s += QStringLiteral("Ctrl+");
    if (m & Qt::ShiftModifier)
        s += QStringLiteral("Shift+");
    if (m & Qt::AltModifier)
        s += QStringLiteral("Alt+");
    if (m & Qt::MetaModifier)
        s += QStringLiteral("Meta+");
    return s;
}

QString buttonName(Qt::MouseButton b)
{
    switch (b) {
    case Qt::MiddleButton:
        return QStringLiteral("MiddleButton");
    case Qt::BackButton:
        return QStringLiteral("BackButton");
    case Qt::ForwardButton:
        return QStringLiteral("ForwardButton");
    default:
        return {};
    }
}

// A key press as the action table writes keys; "" for a modifier on its own.
QString keyText(const QKeyEvent *e)
{
    int key = e->key();
    Qt::KeyboardModifiers mods = e->modifiers() & MODS;
    switch (key) {
    case 0:
    case Qt::Key_unknown:
    case Qt::Key_Shift:
    case Qt::Key_Control:
    case Qt::Key_Alt:
    case Qt::Key_AltGr:
    case Qt::Key_Meta:
    case Qt::Key_Super_L:
    case Qt::Key_Super_R:
    case Qt::Key_Hyper_L:
    case Qt::Key_Hyper_R:
    case Qt::Key_CapsLock:
    case Qt::Key_NumLock:
        return {};
    case Qt::Key_Backtab:
        key = Qt::Key_Tab;
        mods |= Qt::ShiftModifier;
        break;
    default:
        break;
    }
    // A symbol typed with Shift names itself ("Ctrl+(" as in the table): its Shift depends on
    // the layout, and Qt matches the symbol.
    if ((mods & Qt::ShiftModifier) && key > 0x20 && key <= 0xff
        && !QChar(key).isLetterOrNumber())
        mods &= ~Qt::ShiftModifier;
    return QKeySequence(QKeyCombination(mods, Qt::Key(key))).toString(QKeySequence::PortableText);
}

} // namespace

InputBindings::InputBindings(QObject *parent)
    : QObject(parent)
{
}

InputBindings::~InputBindings()
{
    setRecording(false);
    setWindow(nullptr);
}

QObject *InputBindings::window() const
{
    return m_window;
}

void InputBindings::setWindow(QObject *window)
{
    QWindow *w = qobject_cast<QWindow *>(window);
    if (w == m_window)
        return;
    if (m_window)
        m_window->removeEventFilter(this);
    m_window = w;
    if (m_window)
        m_window->installEventFilter(this);
    Q_EMIT windowChanged();
}

void InputBindings::setRecording(bool on)
{
    if (on == m_recording)
        return;
    m_recording = on;
    // The application: keys go through the shortcut map (ShortcutOverride to the focus item)
    // before any window sees them.
    if (auto *app = QCoreApplication::instance()) {
        if (on)
            app->installEventFilter(this);
        else
            app->removeEventFilter(this);
    }
    Q_EMIT recordingChanged();
}

bool InputBindings::eventFilter(QObject *watched, QEvent *event)
{
    switch (event->type()) {
    case QEvent::ShortcutOverride:
        if (m_recording) {
            event->accept();
            return true;
        }
        break;
    case QEvent::KeyPress:
        if (m_recording) {
            const auto *k = static_cast<QKeyEvent *>(event);
            const QString text = k->isAutoRepeat() ? QString() : keyText(k);
            if (!text.isEmpty())
                Q_EMIT recorded(text);
            return true;
        }
        break;
    case QEvent::KeyRelease:
        if (m_recording)
            return true;
        break;
    case QEvent::Wheel: {
        if (watched != m_window)
            break;
        const auto *w = static_cast<QWheelEvent *>(event);
        const Qt::KeyboardModifiers mods = w->modifiers() & MODS;
        // Qt turns Alt+wheel (and Shift+wheel on macOS) into a horizontal turn.
        const int d = w->angleDelta().y() != 0 ? w->angleDelta().y()
                                               : (mods ? w->angleDelta().x() : 0);
        if (d == 0)
            break;
        const QString name =
            modsText(mods) + (d > 0 ? QStringLiteral("WheelUp") : QStringLiteral("WheelDown"));
        if (m_recording) {
            Q_EMIT recorded(name);
            return true;
        }
        const QString id = m_bindings.value(name).toString();
        if (id.isEmpty())
            break;
        // The first turn after a pause is one step whatever its size: some mice (or a lowered
        // scrolling speed) send a notch as 24 instead of 120. A continued turn (a touchpad, a
        // fast spin) steps every 120, so it does not race.
        const bool fresh = !m_wheelClock.isValid() || m_wheelClock.restart() > 200
            || (m_wheel != 0 && (d > 0) != (m_wheel > 0));
        int steps;
        if (fresh) {
            m_wheel = d > 0 ? 1 : -1; // only the direction, for a reversal
            steps = m_wheel;
        } else {
            m_wheel += d;
            steps = m_wheel / 120;
            m_wheel -= steps * 120;
        }
        if (!m_wheelClock.isValid())
            m_wheelClock.start();
        const QPointer<InputBindings> self(this);
        for (int i = 0; i < qAbs(steps) && self; ++i)
            Q_EMIT triggered(id); // may close the window and this object with it
        return true;
    }
    case QEvent::MouseButtonPress:
    case QEvent::MouseButtonDblClick: {
        if (watched != m_window)
            break;
        const auto *m = static_cast<QMouseEvent *>(event);
        const QString button = buttonName(m->button());
        if (button.isEmpty())
            break;
        const QString name = modsText(m->modifiers() & MODS) + button;
        if (m_recording) {
            if (event->type() == QEvent::MouseButtonPress)
                Q_EMIT recorded(name);
            return true;
        }
        if (m_swallowed & m->button())
            return true;
        const QString id = m_bindings.value(name).toString();
        if (id.isEmpty())
            break;
        m_swallowed |= m->button();
        Q_EMIT triggered(id);
        return true;
    }
    case QEvent::MouseButtonRelease: {
        if (watched != m_window)
            break;
        const auto *m = static_cast<QMouseEvent *>(event);
        if (m_swallowed & m->button()) {
            m_swallowed &= ~m->button();
            return true;
        }
        if (m_recording && !buttonName(m->button()).isEmpty())
            return true;
        break;
    }
    default:
        break;
    }
    return QObject::eventFilter(watched, event);
}

} // namespace termigator
