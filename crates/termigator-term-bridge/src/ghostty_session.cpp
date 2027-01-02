#include "termigator-term-bridge/src/ghostty_session.h"
#include "termigator-term-bridge/src/probe.h"

#include <QtCore/QDeadlineTimer>
#include <QtCore/QDir>
#include <QtCore/QFile>
#include <QtCore/QFileInfo>
#include <QtCore/QHash>
#include <QtCore/QStringList>
#include <QtCore/QJsonArray>
#include <QtCore/QJsonDocument>
#include <QtCore/QJsonObject>
#include <QtCore/QCoreApplication>
#include <QtCore/QMetaObject>
#include <QtCore/QAtomicInteger>
#include <QtCore/QMutex>
#include <QtCore/QPair>
#include <QtCore/QPointer>
#include <QtCore/QSemaphore>
#include <QtCore/QThread>
#include <QtCore/QtDebug>
#include <QtGui/QClipboard>
#include <QtGui/QGuiApplication>

#include <memory>
#include <stdexcept>
#include <string>

#include "termigator-term-bridge/src/lib.rs.h"

namespace termigator::term {

namespace {

// Live sessions by id; GUI thread only.
QHash<quint64, GhosttySession *> &registry()
{
    static QHash<quint64, GhosttySession *> sessions;
    return sessions;
}

// The next immutable object token. Sessions are created on the GUI thread only, so a plain
// counter is fine: tokens are unique forever, so a recycled address can never look like a
// previous holder to the registry's decision table (plan §8, cases E/F).
std::uint64_t nextObjectToken()
{
    static std::uint64_t next = 0;
    return ++next;
}

// Feed-mode back-pressure: at most FEED_IN_FLIGHT chunks of one pty's output wait in the GUI
// thread's queue. A reader that is ahead waits in `postFeedPtyGhostty` (the pty fills and the
// program slows down) instead of growing the queue without end, which starved every other
// tab's echo for seconds under a flood (docs/BENCHMARKS.md §8).
constexpr int FEED_IN_FLIGHT = 8;
// How often a waiting reader looks at `cancelled`.
constexpr int FEED_WAIT_MS = 50;

struct FeedPool {
    QSemaphore free{FEED_IN_FLIGHT};
    // Set by `cancelPtyFeedGhostty` (the GUI thread closing the pty): a waiting reader gives up
    // instead of waiting for the GUI thread, which may be blocked closing that very pty
    // (ConPTY's ClosePseudoConsole waits for its output pipe to be drained).
    QAtomicInteger<bool> cancelled{false};
    QAtomicInteger<bool> readerWaiting{false};
};

// Gives a slot back when the posted delivery is destroyed: run, dropped as stale, or deleted
// unrun with the application — so a slot is never lost.
struct FeedSlotRelease {
    explicit FeedSlotRelease(std::shared_ptr<FeedPool> pool)
        : pool(std::move(pool))
    {
    }
    ~FeedSlotRelease() { pool->free.release(); }
    FeedSlotRelease(const FeedSlotRelease &) = delete;
    FeedSlotRelease &operator=(const FeedSlotRelease &) = delete;
    std::shared_ptr<FeedPool> pool;
};

using FeedKey = QPair<quint64, quint64>; // (session id, attach epoch)

// Never destroyed: the pty reader threads are detached and may still post an EOF while the
// process runs its static destructors at exit (a destroyed QHash there crashed the quit).
QMutex &feedPoolsMutex()
{
    static auto *mutex = new QMutex;
    return *mutex;
}

// One pool per feed attach: created by `attachPtyFeed` (GUI thread), removed by
// `cancelPtyFeedGhostty`; a reader keeps its own reference while it posts.
QHash<FeedKey, std::shared_ptr<FeedPool>> &feedPools()
{
    static auto *pools = new QHash<FeedKey, std::shared_ptr<FeedPool>>; // see feedPoolsMutex
    return *pools;
}

std::shared_ptr<FeedPool> feedPool(quint64 id, quint64 epoch)
{
    const QMutexLocker lock(&feedPoolsMutex());
    return feedPools().value(FeedKey(id, epoch));
}

} // namespace

bool Probe::closeWhileFeedFull(quint64 id, const QJSValue &close) const
{
    const auto *session = GhosttySession::find(id);
    if (!session)
        return false;
    const auto pool = feedPool(id, session->attachEpoch());
    if (!pool)
        return false;

    // Keep the GUI queue unprocessed so only cancellation can release the blocked reader.
    QDeadlineTimer deadline(1000);
    while (!pool->readerWaiting.loadAcquire() && !deadline.hasExpired())
        QThread::msleep(5);
    const bool waiting = pool->readerWaiting.loadAcquire();
    const auto closed = close.call();
    deadline.setRemainingTime(1000);
    while (pool->readerWaiting.loadAcquire() && !deadline.hasExpired())
        QThread::msleep(5);
    return waiting && !closed.isError() && !pool->readerWaiting.loadAcquire()
        && pool->cancelled.loadRelaxed();
}

GhosttySession::GhosttySession(QObject *parent)
    : QObject(parent)
    , m_objectToken(nextObjectToken())
    , m_engine(new_session_engine(80, 24, -1))
{
    // Konsole's profile decides the first palette (Breeze by default); QML may override it.
    m_schemeName =
        QString::fromStdString(std::string(m_engine->apply_konsole_default_scheme()));
}

GhosttySession::~GhosttySession()
{
    detach();
    if (m_id != 0 && registry().value(m_id) == this)
        registry().remove(m_id);
}

GhosttySession *GhosttySession::find(quint64 id)
{
    return registry().value(id);
}

void GhosttySession::setSessionId(quint64 id)
{
    if (id == m_id)
        return;
    if (m_id != 0) {
        qWarning("GhosttySession: sessionId is set once (%llu), ignoring %llu",
                 static_cast<unsigned long long>(m_id), static_cast<unsigned long long>(id));
        return;
    }
    if (id == 0 || registry().contains(id)) {
        qWarning("GhosttySession: sessionId %llu is zero or already in use",
                 static_cast<unsigned long long>(id));
        return;
    }
    m_id = id;
    registry().insert(id, this);
    emit sessionIdChanged();
}

void GhosttySession::setColorScheme(const QString &name)
{
    if (name == m_schemeName)
        return;
    if (name.isEmpty()) {
        m_schemeName = QString::fromStdString(
            std::string(m_engine->apply_konsole_default_scheme()));
        emit colorSchemeChanged();
        emit updated();
        return;
    }
    const QByteArray utf8 = name.toUtf8();
    std::string schemeName(utf8.constData(), static_cast<size_t>(utf8.size()));
    bool applied = m_engine->set_scheme(schemeName);
    if (!applied) {
        // The built-in schemes live in this crate's resource, not on disk.
        QFile file(QStringLiteral(":/termigator/color-schemes/%1.colorscheme").arg(name));
        if (file.open(QIODevice::ReadOnly)) {
            const QByteArray text = file.readAll();
            applied = m_engine->set_scheme_text(
                std::string(text.constData(), static_cast<size_t>(text.size())));
        }
    }
    if (!applied)
        return;
    m_schemeName = name;
    emit colorSchemeChanged();
    emit updated();
}

void GhosttySession::setHistorySize(int lines)
{
    if (lines == m_historySize)
        return;
    m_historySize = lines;
    const std::int64_t limit = lines < 0 ? -1 : lines;
    m_engine->set_history(limit);
    emit historySizeChanged();
}

void GhosttySession::setMonitorActivity(bool monitor)
{
    if (monitor == m_monitorActivity)
        return;
    m_monitorActivity = monitor;
    // Activity fires once per arming; writing true again re-arms it (same as Konsole).
    m_activitySent = false;
    emit monitorActivityChanged();
}

void GhosttySession::setClipboardWriteAllowed(bool allowed)
{
    if (allowed == m_clipboardWriteAllowed)
        return;
    m_clipboardWriteAllowed = allowed;
    emit clipboardWriteAllowedChanged();
}

void GhosttySession::setFinished(bool finished)
{
    if (finished == m_finished)
        return;
    m_finished = finished;
    emit finishedChanged();
}

void GhosttySession::attachFeed(quint64 epoch)
{
    detach();
    // Identity: the attach generation, set only here (D23).
    m_attachEpoch = epoch;
    m_feed = true;
    resizeTerminal(m_cols, m_rows, m_cellWidth, m_cellHeight);
    emit attachedChanged();
    emit updated();
}

void GhosttySession::detach()
{
    if (!attached())
        return;
    m_feed = false;
    m_pending.clear();
    emit attachedChanged();
    emit updated();
}

void GhosttySession::handleOutputGeneration(const char *data, qsizetype size, quint64 epoch)
{
    // G1/D34: a stale *or* inactive context is rejected before anything is touched.
    if (!isActiveGeneration(epoch)) {
        m_staleDrops++;
        return;
    }
    // Rust first: it may re-attach or tear down; the engine is still ours.
    if (m_id != 0) {
        const QPointer<GhosttySession> self(this);
        on_output(m_id, epoch,
                  rust::Slice<const std::uint8_t>(reinterpret_cast<const std::uint8_t *>(data),
                                                  static_cast<std::size_t>(size)));
        if (!self)
            return; // the handler destroyed this session
        // Cross-generation: a reentrant attach switched the generation during the call.
        if (!isCurrentGeneration(epoch)) {
            m_staleDrops++;
            return;
        }
        // D32: detached mid-context — activity loss aborts before the engine feed and
        // drainEvents; no further shared access by this continuation.
        if (!isActiveGeneration(epoch)) {
            m_staleDrops++;
            return;
        }
    }
    m_engine->feed(rust::Slice<const std::uint8_t>(
        reinterpret_cast<const std::uint8_t *>(data), static_cast<std::size_t>(size)));
    if (m_monitorActivity && !m_activitySent) {
        m_activitySent = true;
        emit activity();
    }
    drainEvents(epoch);
    emit updated();
}

void GhosttySession::handleEofGeneration(quint64 epoch)
{
    // EOF ordering (D38): E1 — retirement (close()) and this delivery are GUI-thread
    // serialized, so the route-time check in Rust is ordered against close(); E2 — the
    // delivery lambda pinned this EOF to *its own* object's attach generation, so a late
    // EOF can never finish a different incarnation; E3 — a same-incarnation EOF after
    // retirement reaches only this object, whose `setFinished` is benign, while its
    // `on_eof` is dropped at route-time.
    // Both the reader thread and the app's exit check may report it; the second one is a no-op.
    if (!attached() && m_finished)
        return;
    // Identity-only entry (D33/D38): `m_feed` is still true at delivery (invariant 10) —
    // activity is not the gate here.
    if (!isCurrentGeneration(epoch)) {
        m_staleDrops++;
        return;
    }
    detach(); // own teardown; no-op if already detached
    // Fires only on a reentrant attach during detach (the epoch would have changed).
    if (!isCurrentGeneration(epoch))
        return;
    if (m_id != 0)
        on_eof(m_id, epoch); // normal EOF handling
    setFinished(true);
}

void GhosttySession::drainEvents(quint64 epoch)
{
    const QByteArray json = QByteArray::fromStdString(std::string(m_engine->events_json()));
    const QJsonDocument document = QJsonDocument::fromJson(json);
    for (const QJsonValue &value : document.array()) {
        // G7: identity AND activity per iteration — `flushPending` below (and any emitted
        // signal QML acts on synchronously) may reenter; a lost generation or activity ends
        // this drain before the next event is attributed to it.
        if (!isActiveGeneration(epoch)) {
            m_staleDrops++;
            return;
        }
        const QJsonObject event = value.toObject();
        const QString type = event.value(QStringLiteral("t")).toString();
        if (type == QStringLiteral("pty")) {
            // The engine's replies (cursor position, device attributes…). A program that asks
            // without reading its input would grow the unwritten bytes without end: past 1 MiB
            // its replies are dropped (typed keys and pastes are kept).
            if (m_pending.size() < 1024 * 1024)
                m_pending.append(QByteArray::fromHex(
                    event.value(QStringLiteral("d")).toString().toLatin1()));
            flushPending(epoch); // self-guarded (D36); the handoff happens inside
        } else if (type == QStringLiteral("bell")) {
            emit bell(QStringLiteral("Bell in session '%1'").arg(m_title));
        } else if (type == QStringLiteral("title")) {
            const QString title = event.value(QStringLiteral("v")).toString();
            if (title != m_title) {
                m_title = title;
                emit titleChanged();
            }
        } else if (type == QStringLiteral("clip")) {
            const bool selection = event.value(QStringLiteral("sel")).toBool();
            const QString text = event.value(QStringLiteral("v")).toString();
            // OSC 52 "p"/"s" is the primary selection where there is one, else the clipboard.
            if (m_clipboardWriteAllowed) {
                QClipboard *clipboard = QGuiApplication::clipboard();
                clipboard->setText(text, selection && clipboard->supportsSelection()
                                             ? QClipboard::Selection
                                             : QClipboard::Clipboard);
            }
            emit clipboardWrite(selection, text);
        } else if (type == QStringLiteral("notify")) {
            const QString text = event.value(QStringLiteral("v")).toString();
            const qsizetype split = text.indexOf(QLatin1Char('\n'));
            emit notification(text.left(split), split >= 0 ? text.mid(split + 1) : QString());
        }
    }
}

void GhosttySession::flushPending(quint64 epoch)
{
    // D36, two-step entry, both before any access to m_pending:
    if (!isCurrentGeneration(epoch)) {
        m_staleDrops++; // 1. identity: a stale flush is a counted rejection
        return;
    }
    if (!attached())
        return; // 2. activity: a detached flush is a *defined* no-op — no pending
                //    handoff, no writer access (the epoch is still current, so this
                //    is not a stale drop; T19 proves both)
    // Rust owns the writer and must not block the GUI thread; it queues the bytes itself.
    if (!m_pending.isEmpty() && m_id != 0) {
        // G8/D27: handoff BEFORE the Rust call — the shared buffer is emptied while it
        // is still ours, so the old continuation owns only the local bytes afterwards
        // (W1: a reentrant detach clears an already-empty buffer).
        const QByteArray out = std::move(m_pending);
        m_pending.clear();
        on_write(m_id, epoch,
                 rust::Slice<const std::uint8_t>(
                     reinterpret_cast<const std::uint8_t *>(out.constData()),
                     static_cast<std::size_t>(out.size())));
        // D37: identity revalidation only — after the call there is no shared-resource
        // access left (W2), and the handed-off bytes ride the epoch-keyed writer lane,
        // out of reach of a reentrant attach's new writer (W3).
        if (!isCurrentGeneration(epoch)) {
            m_staleDrops++;
            return;
        }
    }
}

void GhosttySession::sendText(const QString &text)
{
    if (!attached())
        return;
    // Live entry: the caller is in the current generation, so the epoch captured at entry
    // *is* it; flushPending re-validates identity and activity itself (D36).
    const quint64 epoch = m_attachEpoch;
    m_pending.append(text.toUtf8());
    flushPending(epoch);
}

void GhosttySession::sendBytes(const QByteArray &data)
{
    if (!attached())
        return;
    const quint64 epoch = m_attachEpoch;
    m_pending.append(data);
    flushPending(epoch);
}

void GhosttySession::pasteText(const QString &text)
{
    if (!attached())
        return;
    const quint64 epoch = m_attachEpoch;
    const quint32 offset = m_engine->scrollbar_offset();
    const QByteArray utf8 = text.toUtf8();
    const rust::Vec<std::uint8_t> bytes = m_engine->paste(
        std::string(utf8.constData(), static_cast<size_t>(utf8.size())));
    m_pending.append(reinterpret_cast<const char *>(bytes.data()),
                     static_cast<qsizetype>(bytes.size()));
    flushPending(epoch);
    if (m_engine->scrollbar_offset() != offset)
        emit updated(); // back at the bottom
}

void GhosttySession::pasteTextMode(const QString &text, bool bracketed)
{
    if (!attached())
        return;
    const quint64 epoch = m_attachEpoch;
    const quint32 offset = m_engine->scrollbar_offset();
    const QByteArray utf8 = text.toUtf8();
    const rust::Vec<std::uint8_t> bytes = m_engine->paste_mode(
        std::string(utf8.constData(), static_cast<size_t>(utf8.size())), bracketed);
    m_pending.append(reinterpret_cast<const char *>(bytes.data()),
                     static_cast<qsizetype>(bytes.size()));
    flushPending(epoch);
    if (m_engine->scrollbar_offset() != offset)
        emit updated(); // back at the bottom
}

bool GhosttySession::pasteSafe(const QString &text)
{
    const QByteArray utf8 = text.toUtf8();
    return paste_is_safe(std::string(utf8.constData(), static_cast<size_t>(utf8.size())));
}

bool GhosttySession::bracketedPaste()
{
    return m_engine->bracketed_paste();
}

void GhosttySession::sendKey(int key, int modifiers, const QString &text)
{
    if (!attached())
        return;
    const quint64 epoch = m_attachEpoch;
    const quint32 offset = m_engine->scrollbar_offset();
    const QByteArray utf8 = text.toUtf8();
    const rust::Vec<std::uint8_t> bytes = m_engine->encode_qt_key(
        key, static_cast<std::uint32_t>(modifiers),
        std::string(utf8.constData(), static_cast<size_t>(utf8.size())));
    m_pending.append(reinterpret_cast<const char *>(bytes.data()),
                     static_cast<qsizetype>(bytes.size()));
    flushPending(epoch);
    if (m_engine->scrollbar_offset() != offset)
        emit updated(); // paged, or back at the bottom
}

void GhosttySession::runResizeGeneration(int cols, int rows, int cellWidth, int cellHeight,
                                         quint64 epoch)
{
    // G1/D32: a late resize after detach leaves the engine (and the stored sizes) untouched.
    if (!isActiveGeneration(epoch)) {
        m_staleDrops++;
        return;
    }
    cols = qMax(1, cols);
    rows = qMax(1, rows);
    m_cols = cols;
    m_rows = rows;
    m_cellWidth = qBound(1, cellWidth, 0xffff);
    m_cellHeight = qBound(1, cellHeight, 0xffff);
    m_engine->resize(static_cast<std::uint16_t>(cols), static_cast<std::uint16_t>(rows),
                     static_cast<std::uint16_t>(m_cellWidth),
                     static_cast<std::uint16_t>(m_cellHeight));
    // Revalidation after the engine call (invariant 8: it performs no C++ callbacks):
    // activity loss aborts before on_resize.
    if (!isActiveGeneration(epoch)) {
        m_staleDrops++;
        return;
    }
    // Rust resizes the pty (ResizePseudoConsole / TIOCSWINSZ) in its on_resize handler; the
    // pixels are what TIOCGWINSZ tells image tools (chafa, sixel, the kitty protocol).
    if (m_id != 0)
        on_resize(m_id, epoch, static_cast<std::uint16_t>(cols), static_cast<std::uint16_t>(rows),
                  static_cast<std::uint16_t>(qMin(0xffff, cols * m_cellWidth)),
                  static_cast<std::uint16_t>(qMin(0xffff, rows * m_cellHeight)));
}

void GhosttySession::resizeTerminal(int cols, int rows, int cellWidth, int cellHeight)
{
    // Live entry (the view's updateGrid, attach's stored-size re-apply): the caller is in
    // the current generation, so the epoch captured at entry *is* it — this is not a queued
    // delivery, so no old event's epoch is ever derived from the mutable field.
    if (m_attachEpoch == 0) {
        // Never attached yet (a tab parked at the ControlMaster gate lays its view out
        // first): keep the view's grid for the first attach to apply (invariant 3).
        m_cols = qMax(1, cols);
        m_rows = qMax(1, rows);
        m_cellWidth = qBound(1, cellWidth, 0xffff);
        m_cellHeight = qBound(1, cellHeight, 0xffff);
        return;
    }
    runResizeGeneration(cols, rows, cellWidth, cellHeight, m_attachEpoch);
}

void GhosttySession::clear()
{
    m_engine->clear();
    emit historyChanged();
    emit updated();
}

void GhosttySession::scrollBy(int rows)
{
    m_engine->scroll(rows);
    emit updated();
}

void GhosttySession::scrollToRow(int row)
{
    m_engine->scroll_to_row(row);
    emit updated();
}

void GhosttySession::select(int startCol, int startRow, int endCol, int endRow, bool rectangle)
{
    m_engine->select(static_cast<std::uint16_t>(qMax(0, startCol)),
                     static_cast<std::uint16_t>(qMax(0, startRow)),
                     static_cast<std::uint16_t>(qMax(0, endCol)),
                     static_cast<std::uint16_t>(qMax(0, endRow)), rectangle);
    emit updated();
}

void GhosttySession::selectScreen(int startCol, int startRow, int endCol, int endRow,
                                  bool rectangle)
{
    m_engine->select_screen(static_cast<std::uint16_t>(qMax(0, startCol)),
                            static_cast<std::uint32_t>(qMax(0, startRow)),
                            static_cast<std::uint16_t>(qMax(0, endCol)),
                            static_cast<std::uint32_t>(qMax(0, endRow)), rectangle);
    emit updated();
}

void GhosttySession::selectWord(int col, int row)
{
    m_engine->select_word(static_cast<std::uint16_t>(qMax(0, col)),
                          static_cast<std::uint16_t>(qMax(0, row)));
    emit updated();
}

void GhosttySession::selectLine(int col, int row)
{
    m_engine->select_line(static_cast<std::uint16_t>(qMax(0, col)),
                          static_cast<std::uint16_t>(qMax(0, row)));
    emit updated();
}

void GhosttySession::clearSelection()
{
    m_engine->clear_selection();
    emit updated();
}

QString GhosttySession::selectedText()
{
    return QString::fromStdString(std::string(m_engine->selected_text()));
}

int GhosttySession::scrollbarTotal()
{
    return static_cast<int>(m_engine->scrollbar_total());
}

int GhosttySession::scrollbarOffset()
{
    return static_cast<int>(m_engine->scrollbar_offset());
}

int GhosttySession::scrollbarLen()
{
    return static_cast<int>(m_engine->scrollbar_len());
}

QByteArray GhosttySession::encodeMouse(int x, int y, int button, int action, int modifiers,
                                       int cellWidth, int cellHeight)
{
    const rust::Vec<std::uint8_t> bytes = m_engine->encode_mouse(
        static_cast<std::uint16_t>(qMax(0, x)), static_cast<std::uint16_t>(qMax(0, y)), button,
        action, static_cast<std::uint32_t>(modifiers),
        (static_cast<std::uint32_t>(qMax(1, cellWidth)) << 16)
            | static_cast<std::uint32_t>(qMax(1, cellHeight)));
    return QByteArray(reinterpret_cast<const char *>(bytes.data()),
                      static_cast<qsizetype>(bytes.size()));
}

int GhosttySession::wheelTarget(int modifiers)
{
    return m_engine->wheel_target(static_cast<std::uint32_t>(modifiers));
}

QByteArray GhosttySession::encodeWheel(int x, int y, int steps, int modifiers, int cellWidth,
                                       int cellHeight)
{
    const rust::Vec<std::uint8_t> bytes = m_engine->encode_wheel(
        static_cast<std::uint16_t>(qMax(0, x)), static_cast<std::uint16_t>(qMax(0, y)), steps,
        static_cast<std::uint32_t>(modifiers),
        (static_cast<std::uint32_t>(qMax(1, cellWidth)) << 16)
            | static_cast<std::uint32_t>(qMax(1, cellHeight)));
    return QByteArray(reinterpret_cast<const char *>(bytes.data()),
                      static_cast<qsizetype>(bytes.size()));
}

QString GhosttySession::snapshotJson()
{
    return QString::fromStdString(std::string(m_engine->snapshot_json()));
}

QByteArray GhosttySession::snapshotBinary()
{
    const rust::Vec<std::uint8_t> bytes = m_engine->snapshot_binary();
    return QByteArray(reinterpret_cast<const char *>(bytes.data()),
                      static_cast<qsizetype>(bytes.size()));
}

bool GhosttySession::findNext(const QString &needle, bool caseSensitive, bool regex, bool forward,
                              bool current)
{
    const QByteArray utf8 = needle.toUtf8();
    return m_engine->find_next(
        std::string(utf8.constData(), static_cast<size_t>(utf8.size())), caseSensitive, regex,
        forward, current);
}

QString GhosttySession::urlAt(int col, int row)
{
    return QString::fromStdString(
        std::string(m_engine->url_at(static_cast<std::uint16_t>(qMax(0, col)),
                                     static_cast<std::uint16_t>(qMax(0, row)))));
}

QStringList GhosttySession::availableSchemes()
{
    QStringList names;
    for (const rust::String &name : available_schemes())
        names.append(QString::fromStdString(std::string(name)));
    // The schemes this build carries (our own definitions, MIT).
    const QDir resources(QStringLiteral(":/termigator/color-schemes"));
    for (const QString &file : resources.entryList({QStringLiteral("*.colorscheme")}, QDir::Files)) {
        const QString name = QFileInfo(file).completeBaseName();
        if (!names.contains(name))
            names.append(name);
    }
    names.sort(Qt::CaseInsensitive);
    return names;
}

QString GhosttySession::historyText()
{
    return QString::fromStdString(std::string(m_engine->history_text()));
}

QString GhosttySession::scrollbarJson()
{
    return QString::fromStdString(std::string(m_engine->scrollbar_json()));
}

void GhosttySession::feedBytes(const QByteArray &data)
{
    // Live entry (test drives from QML): the engine is fed only under an active
    // current-generation context (D32); the epoch is captured at entry.
    const quint64 epoch = m_attachEpoch;
    if (!isActiveGeneration(epoch)) {
        m_staleDrops++;
        return;
    }
    m_engine->feed(rust::Slice<const std::uint8_t>(
        reinterpret_cast<const std::uint8_t *>(data.constData()),
        static_cast<std::size_t>(data.size())));
    drainEvents(epoch);
    emit updated();
}

void attachPtyFeed(std::uint64_t id, std::uint64_t epoch, std::uint64_t holderToken)
{
    GhosttySession *session = registry().value(id);
    if (session == nullptr)
        throw std::runtime_error("no GhosttySession with sessionId " + std::to_string(id));
    if (session->objectToken() != holderToken)
        throw std::runtime_error("sessionId " + std::to_string(id)
                                 + " belongs to another terminal object");
    session->attachFeed(epoch);
    const QMutexLocker lock(&feedPoolsMutex());
    feedPools().insert(FeedKey(id, epoch), std::make_shared<FeedPool>());
}

void cancelPtyFeedGhostty(std::uint64_t id, std::uint64_t epoch)
{
    const QMutexLocker lock(&feedPoolsMutex());
    if (const std::shared_ptr<FeedPool> pool = feedPools().take(FeedKey(id, epoch)))
        pool->cancelled.storeRelaxed(true);
}

void postFeedPtyGhostty(std::uint64_t id, std::uint64_t epoch, rust::Slice<const std::uint8_t> data)
{
    QCoreApplication *app = QCoreApplication::instance();
    if (app == nullptr)
        return;
    const QByteArray bytes(reinterpret_cast<const char *>(data.data()),
                           static_cast<qsizetype>(data.size()));
    // Back-pressure (FEED_IN_FLIGHT): the reader waits here for a slot — never on the GUI
    // thread, which is the one that frees them. A pty without a pool (cancelled, or an epoch
    // that was never attached) is stale: its bytes would be dropped on delivery anyway.
    std::shared_ptr<FeedSlotRelease> slot;
    if (QThread::currentThread() != app->thread()) {
        std::shared_ptr<FeedPool> pool = feedPool(id, epoch);
        if (!pool)
            return;
        if (!pool->free.tryAcquire()) {
            pool->readerWaiting.storeRelease(true);
            bool acquired = false;
            while (!(acquired = pool->free.tryAcquire(1, FEED_WAIT_MS))) {
                if (pool->cancelled.loadRelaxed())
                    break;
            }
            pool->readerWaiting.storeRelease(false);
            if (!acquired)
                return;
        }
        slot = std::make_shared<FeedSlotRelease>(std::move(pool));
        // A slot also comes back when the application is destroyed with deliveries pending.
        app = QCoreApplication::instance();
        if (app == nullptr)
            return;
    }
    QMetaObject::invokeMethod(
        app,
        [id, epoch, bytes, slot] {
            // G6 + E2: the posted epoch (captured by the reader at spawn) is compared against
            // *that object's* attach generation, so a stale post is dropped before it can
            // reach a new incarnation reusing the id, and a late delivery is pinned to its
            // own object. E1: retirement and this delivery are GUI-thread serialized.
            if (GhosttySession *session = registry().value(id);
                session != nullptr && session->attachEpoch() == epoch)
                session->handleOutputGeneration(bytes.constData(), bytes.size(), epoch);
        },
        Qt::QueuedConnection);
}

void postEofPtyGhostty(std::uint64_t id, std::uint64_t epoch)
{
    // The reader's last post: its pool goes (a reader still waiting for a slot gives up — what
    // it holds would arrive after the EOF and be dropped).
    cancelPtyFeedGhostty(id, epoch);
    QCoreApplication *app = QCoreApplication::instance();
    if (app == nullptr)
        return;
    QMetaObject::invokeMethod(
        app,
        [id, epoch] {
            // G6 + E2 (see postFeedPtyGhostty): the identity compare pins the EOF to its own
            // incarnation; E1 orders it against close()/retire(); E3 makes a
            // same-incarnation EOF after retirement benign.
            if (GhosttySession *session = registry().value(id);
                session != nullptr && session->attachEpoch() == epoch)
                session->handleEofGeneration(epoch);
        },
        Qt::QueuedConnection);
}

std::uint64_t ghosttySessionHolder(std::uint64_t id)
{
    // The registry's production holder port: a plain lookup, no queueing or dispatch, so it
    // never reenters Rust. Callers still copy the token before taking a registry borrow.
    const GhosttySession *session = registry().value(id);
    return session != nullptr ? session->objectToken() : 0;
}

void releaseSession(std::uint64_t id, std::uint64_t holderToken)
{
    // Failure path only: the object whose start failed after registering gives up the id
    // claim. Token-checked, so it can never free a foreign object's claim; close()/retire()
    // never release the claim (plan §9).
    if (const GhosttySession *session = registry().value(id);
        session != nullptr && session->objectToken() == holderToken)
        registry().remove(id);
}

// Test-only seam (plan §9): direct entry into the generation-parameterized paths and the
// proof counter, driving the real session object.

void debugInvokeEof(std::uint64_t id, std::uint64_t epoch)
{
    if (GhosttySession *session = registry().value(id))
        session->handleEofGeneration(epoch);
}

void debugInvokeFlush(std::uint64_t id, std::uint64_t epoch)
{
    // T19 (plan §9/D36): the flush's own two-step gate must be observable — production
    // callers (drainEvents, sendText…) check activity *before* calling flushPending, so the
    // detached-flush branch would be unreachable from any other seam.
    if (GhosttySession *session = registry().value(id))
        session->flushPending(epoch);
}

void debugInvokeResize(std::uint64_t id, std::uint64_t epoch, int cols, int rows, int cellWidth,
                       int cellHeight)
{
    if (GhosttySession *session = registry().value(id))
        session->runResizeGeneration(cols, rows, cellWidth, cellHeight, epoch);
}

std::uint64_t debugAttachEpoch(std::uint64_t id)
{
    const GhosttySession *session = registry().value(id);
    return session != nullptr ? session->attachEpoch() : 0;
}

bool debugAttached(std::uint64_t id)
{
    const GhosttySession *session = registry().value(id);
    return session != nullptr && session->attached();
}

std::uint64_t debugPendingBytes(std::uint64_t id)
{
    const GhosttySession *session = registry().value(id);
    return session != nullptr ? static_cast<std::uint64_t>(session->m_pending.size()) : 0;
}

std::uint64_t debugStaleDrops(std::uint64_t id)
{
    const GhosttySession *session = registry().value(id);
    return session != nullptr ? session->m_staleDrops : 0;
}

rust::String debugEngineSnapshot(std::uint64_t id)
{
    GhosttySession *session = registry().value(id);
    return session != nullptr ? rust::String(session->snapshotJson().toStdString())
                              : rust::String();
}

} // namespace termigator::term
