#pragma once

// GhosttySession: one terminal session on the Rust engine.
//
// PTY ownership stays in Rust (`termigator_core::proc::pty`): a reader thread there reads the
// pty and posts the bytes here (`postFeedPtyGhostty`), which calls `on_output` (Rust taps the
// raw bytes first) and then feeds the engine. Program replies (DSR/DA, OSC 52 answers) come
// back from the engine as queued bytes and go back to Rust (`on_write`), which queues them to
// its writer thread. Views draw the packed snapshot (`snapshotBinary`).
//
// Registered as the application's `ExternalSession` (registerGhosttyTypes) and, under its own
// name, in the spike module (`registerSpikeTypes`).

#include <QtCore/QByteArray>
#include <QtCore/QObject>
#include <QtCore/QStringList>

#include "rust/cxx.h"

namespace termigator::term {

struct SessionEngine;

class GhosttySession : public QObject
{
    Q_OBJECT
    Q_PROPERTY(quint64 sessionId READ sessionId WRITE setSessionId NOTIFY sessionIdChanged)
    Q_PROPERTY(bool attached READ attached NOTIFY attachedChanged)
    Q_PROPERTY(bool finished READ finished NOTIFY finishedChanged)
    Q_PROPERTY(QString title READ title NOTIFY titleChanged)
    Q_PROPERTY(QString history READ historyText NOTIFY historyChanged)
    Q_PROPERTY(QString colorScheme READ colorScheme WRITE setColorScheme NOTIFY colorSchemeChanged)
    Q_PROPERTY(int historySize READ historySize WRITE setHistorySize NOTIFY historySizeChanged)
    Q_PROPERTY(bool monitorActivity READ monitorActivity WRITE setMonitorActivity NOTIFY monitorActivityChanged)
    // A program may set the clipboard with OSC 52 (vim, tmux, nvim over ssh); off by default.
    Q_PROPERTY(bool clipboardWriteAllowed READ clipboardWriteAllowed WRITE setClipboardWriteAllowed NOTIFY clipboardWriteAllowedChanged)

public:
    explicit GhosttySession(QObject *parent = nullptr);
    ~GhosttySession() override;

    // Test-only seam (plan §9): the debug* free functions below drive the generation
    // gates and read the proof counters directly.
    friend void debugInvokeEof(std::uint64_t id, std::uint64_t epoch);
    friend void debugInvokeFlush(std::uint64_t id, std::uint64_t epoch);
    friend void debugInvokeResize(std::uint64_t id, std::uint64_t epoch, int cols, int rows,
                                  int cellWidth, int cellHeight);
    friend std::uint64_t debugAttachEpoch(std::uint64_t id);
    friend bool debugAttached(std::uint64_t id);
    friend std::uint64_t debugPendingBytes(std::uint64_t id);
    friend std::uint64_t debugStaleDrops(std::uint64_t id);
    friend rust::String debugEngineSnapshot(std::uint64_t id);

    static GhosttySession *find(quint64 id);
    quint64 sessionId() const { return m_id; }
    void setSessionId(quint64 id);

    /// The immutable object token (plan §4): the attach identity anchor the session
    /// registry's holder port and the attach token check compare against.
    quint64 objectToken() const { return m_objectToken; }
    /// The attach generation, set only by `attachFeed`, never zeroed (D23).
    quint64 attachEpoch() const { return m_attachEpoch; }

    bool attached() const { return m_feed; }
    bool finished() const { return m_finished; }
    QString title() const { return m_title; }
    QString colorScheme() const { return m_schemeName; }
    void setColorScheme(const QString &name);
    int historySize() const { return m_historySize; }
    void setHistorySize(int lines);
    bool monitorActivity() const { return m_monitorActivity; }
    void setMonitorActivity(bool monitor);
    bool clipboardWriteAllowed() const { return m_clipboardWriteAllowed; }
    void setClipboardWriteAllowed(bool allowed);

    /// The only mode: Rust reads the pty on a thread and calls `postFeedPtyGhostty`; input goes
    /// back through `on_write`, resizes through `on_resize`.
    /// `epoch` is the registry-assigned attach generation.
    Q_INVOKABLE void attachFeed(quint64 epoch);
    Q_INVOKABLE void detach();
    Q_INVOKABLE void sendText(const QString &text);
    Q_INVOKABLE void sendBytes(const QByteArray &data);
    Q_INVOKABLE void pasteText(const QString &text);
    Q_INVOKABLE void pasteTextMode(const QString &text, bool bracketed);
    Q_INVOKABLE bool pasteSafe(const QString &text);
    Q_INVOKABLE bool bracketedPaste();
    Q_INVOKABLE bool findNext(const QString &needle, bool caseSensitive, bool regex, bool forward,
                              bool current);
    Q_INVOKABLE QString urlAt(int col, int row);
    static QStringList availableSchemes();
    Q_INVOKABLE void sendKey(int key, int modifiers, const QString &text);
    // The grid in cells and the view's cell size in pixels (pixel reports).
    Q_INVOKABLE void resizeTerminal(int cols, int rows, int cellWidth, int cellHeight);
    Q_INVOKABLE void clear();
    Q_INVOKABLE void scrollBy(int rows);
    Q_INVOKABLE void scrollToRow(int row);
    Q_INVOKABLE void select(int startCol, int startRow, int endCol, int endRow, bool rectangle);
    // Rows count from the oldest scrollback row (the scrollbar offset is the top visible one).
    Q_INVOKABLE void selectScreen(int startCol, int startRow, int endCol, int endRow,
                                  bool rectangle);
    Q_INVOKABLE void selectWord(int col, int row);
    Q_INVOKABLE void selectLine(int col, int row);
    Q_INVOKABLE void clearSelection();
    Q_INVOKABLE QString selectedText();
    Q_INVOKABLE int scrollbarTotal();
    Q_INVOKABLE int scrollbarOffset();
    Q_INVOKABLE int scrollbarLen();
    // `button` is the pressed / released button, or for a motion (action 2) the held buttons.
    Q_INVOKABLE QByteArray encodeMouse(int x, int y, int button, int action, int modifiers,
                                       int cellWidth, int cellHeight);
    // Where a wheel turn goes: WheelScrollback, WheelReport (a step is a notch) or WheelArrows
    // (a step is a line). Shift keeps it in the view.
    enum WheelTarget { WheelScrollback = 0, WheelReport = 1, WheelArrows = 2 };
    Q_INVOKABLE int wheelTarget(int modifiers);
    // The bytes for `steps` wheel steps (negative is up) at a cell; empty for the scrollback.
    Q_INVOKABLE QByteArray encodeWheel(int x, int y, int steps, int modifiers, int cellWidth,
                                       int cellHeight);
    Q_INVOKABLE QString snapshotJson();
    Q_INVOKABLE QByteArray snapshotBinary();
    Q_INVOKABLE QString historyText();
    Q_INVOKABLE QString scrollbarJson();
    Q_INVOKABLE void feedBytes(const QByteArray &data);

    /// Output of the pty, from the reader thread via the GUI queue: Rust taps it, then the
    /// engine eats it. `epoch` is the emission context's attach generation, captured by the
    /// delivery lambda (source-side immutable, plan §4).
    void handleOutputGeneration(const char *data, qsizetype size, quint64 epoch);
    /// The child side is closed: detaches and tells Rust. Identity-only entry (D33/D38).
    void handleEofGeneration(quint64 epoch);

signals:
    void sessionIdChanged();
    void attachedChanged();
    void finishedChanged();
    void titleChanged();
    void historyChanged();
    void colorSchemeChanged();
    void historySizeChanged();
    void monitorActivityChanged();
    void clipboardWriteAllowedChanged();
    void bell(const QString &message);
    void activity();
    void clipboardWrite(bool selection, const QString &text);
    void notification(const QString &title, const QString &body);
    void updated();

private:
    // Generation-parameterized bodies (plan §4): every entry validates `epoch` before any
    // resource access (G1); `epoch` is always a captured source-side value, never a read of
    // the mutable current one — except the live Q_INVOKABLE entries below, whose caller is
    // in the current generation by definition.
    void flushPending(quint64 epoch);
    void drainEvents(quint64 epoch);
    void runResizeGeneration(int cols, int rows, int cellWidth, int cellHeight, quint64 epoch);
    // Identity: the attach generation only, unaffected by detach (D23). Activity: identity
    // plus a live transport (D31).
    bool isCurrentGeneration(quint64 epoch) const { return epoch == m_attachEpoch; }
    bool isActiveGeneration(quint64 epoch) const { return isCurrentGeneration(epoch) && attached(); }
    void setFinished(bool finished);

    // Immutable per object (plan §4): assigned once in the constructor, the attach identity
    // anchor the registry's holder port answers with.
    const quint64 m_objectToken;
    quint64 m_id = 0;
    // Identity: the attach generation, set only in attachFeed and never zeroed by
    // detach() or EOF (D23).
    quint64 m_attachEpoch = 0;
    bool m_feed = false;
    int m_cols = 80;
    int m_rows = 24;
    int m_cellWidth = 8;
    int m_cellHeight = 16;
    int m_historySize = -1;
    bool m_finished = false;
    bool m_monitorActivity = false;
    bool m_activitySent = false;
    bool m_clipboardWriteAllowed = false;
    QString m_title;
    QString m_schemeName;
    QByteArray m_pending;
    rust::Box<SessionEngine> m_engine;
    // Proof counter (D39, test seam for commit 3): stale-event drops.
    quint64 m_staleDrops = 0;
};

/// Puts the live session with this id in feed mode; throws `std::runtime_error` otherwise
/// (holder-token check: attach always targets the initiating object, site 1).
void attachPtyFeed(std::uint64_t id, std::uint64_t epoch, std::uint64_t holderToken);

/// From any thread: output of the session's pty, delivered in order on the GUI thread (dropped
/// when the session is gone or the posted epoch is not the object's own attach generation, G6).
void postFeedPtyGhostty(std::uint64_t id, std::uint64_t epoch, rust::Slice<const std::uint8_t> data);

/// From any thread: the pty is closed; delivered after the output posted before it. Identity
/// compare as above (E2: a late EOF can never reach a different incarnation).
void postEofPtyGhostty(std::uint64_t id, std::uint64_t epoch);
/// Ends the back-pressure wait of the feed reader of `(id, epoch)` and drops its pool: later
/// output of that pty is discarded. Any thread; called before the pty is closed.
void cancelPtyFeedGhostty(std::uint64_t id, std::uint64_t epoch);

/// The immutable object token of the `GhosttySession` holding the id, `0` = none. The session
/// registry's production holder port (plan §2). GUI thread only.
std::uint64_t ghosttySessionHolder(std::uint64_t id);

/// Failure path only (plan §6/§8): the caller proved the object cannot own the session (its
/// start failed after registering), so its C++ id claim is released when the token matches.
/// Never called by close()/retire().
void releaseSession(std::uint64_t id, std::uint64_t holderToken);

// Test-only seam (plan §9, commit 3's deterministic offscreen tests): direct entry into the
// generation-parameterized paths and the proof counter, driving the real GhosttySession.
void debugInvokeEof(std::uint64_t id, std::uint64_t epoch);
void debugInvokeFlush(std::uint64_t id, std::uint64_t epoch);
void debugInvokeResize(std::uint64_t id, std::uint64_t epoch, int cols, int rows, int cellWidth,
                       int cellHeight);
std::uint64_t debugAttachEpoch(std::uint64_t id);
bool debugAttached(std::uint64_t id);
std::uint64_t debugPendingBytes(std::uint64_t id);
std::uint64_t debugStaleDrops(std::uint64_t id);
rust::String debugEngineSnapshot(std::uint64_t id);

} // namespace termigator::term
