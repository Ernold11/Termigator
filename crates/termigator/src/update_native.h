#pragma once

// The update traffic over Qt's network stack. UpdateDownload: one file download for the update
// dialog (qml/shell/UpdateDialog.qml) — progress, cancel, a fresh start for a retry. The data goes
// to a temporary file next to `path` and replaces it only when complete (QSaveFile): a cancelled
// or broken download leaves nothing behind. UpdateFetch: one plain request for the release check
// (UpdateBanner.qml, UpdateDialog.qml) — status, headers and body back. Both requests share the
// setup: redirects are followed only to HTTPS (GitHub sends release files to its storage host)
// and a stalled connection is given up after the transfer timeout. No decisions here: what to
// download, whether to trust it and what an answer means are update_qobj.rs and termigator-core
// update_install / update_check. GUI thread only.

#include <QtCore/QObject>
#include <QtCore/QPointer>
#include <QtCore/QString>
#include <QtCore/QUrl>
#include <QtQml/qqmlregistration.h>

class QNetworkAccessManager;
class QNetworkReply;
class QSaveFile;

namespace termigator {

class UpdateDownload : public QObject
{
    Q_OBJECT
    QML_ELEMENT
    Q_PROPERTY(bool running READ isRunning NOTIFY runningChanged)
    // Bytes so far and in all (-1 while unknown); doubles, as QML has no 64-bit integers.
    Q_PROPERTY(double received READ received NOTIFY progressChanged)
    Q_PROPERTY(double total READ total NOTIFY progressChanged)

public:
    explicit UpdateDownload(QObject *parent = nullptr);
    ~UpdateDownload() override;

    bool isRunning() const { return !m_reply.isNull(); }
    double received() const { return double(m_received); }
    double total() const { return double(m_total); }

    // Downloads `url` to `path` (replaced when complete); a download already running is dropped.
    Q_INVOKABLE void start(const QUrl &url, const QString &path);
    // Stops the download; `finished` reports "cancelled".
    Q_INVOKABLE void cancel();

Q_SIGNALS:
    void runningChanged();
    void progressChanged();
    // "" when the file is complete at `path`; else what went wrong ("cancelled" after cancel()).
    void finished(const QString &error);

private:
    void done(const QString &error);

    QNetworkAccessManager *m_nam = nullptr;
    QPointer<QNetworkReply> m_reply;
    QSaveFile *m_file = nullptr;
    qint64 m_received = 0;
    qint64 m_total = -1;
    bool m_cancelled = false;
};

// One plain request of the release check (UpdateBanner.qml's start(), UpdateDialog.qml's
// checkNow()): the answer comes back whole as a `fetched` signal. `status` is the HTTP status,
// 200 for a successful `file://` read (the smokes use `file://`) and 0 for a network error or a
// timeout (as XMLHttpRequest reported); a 304 stands for the stored answer, which the QML side
// keeps out of here. A fetch already running is dropped by the next one; `cancel` stops it.
class UpdateFetch : public QObject
{
    Q_OBJECT
    QML_ELEMENT
    Q_PROPERTY(bool running READ isRunning NOTIFY runningChanged)

public:
    explicit UpdateFetch(QObject *parent = nullptr);
    ~UpdateFetch() override;

    bool isRunning() const { return !m_reply.isNull(); }

    // Asks `url`; `etag` not empty goes out as `If-None-Match` (the stored answer's ETag).
    Q_INVOKABLE void fetch(const QUrl &url, const QString &etag);
    // Stops the fetch; `fetched` reports no connection (status 0), as an XHR abort did.
    Q_INVOKABLE void cancel();

Q_SIGNALS:
    void runningChanged();
    // The answer: `headers` as one "name: value\r\n…" string, like
    // XMLHttpRequest.getAllResponseHeaders(); `body` "" after cancel().
    void fetched(int status, const QString &headers, const QString &body);

private:
    QNetworkAccessManager *m_nam = nullptr;
    QPointer<QNetworkReply> m_reply;
    bool m_cancelled = false;
};

} // namespace termigator
