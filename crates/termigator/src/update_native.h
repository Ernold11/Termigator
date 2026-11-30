#pragma once

// One file download for the update dialog (qml/shell/UpdateDialog.qml) over Qt's network stack:
// progress, cancel, a fresh start for a retry. The data goes to a temporary file next to `path`
// and replaces it only when complete (QSaveFile): a cancelled or broken download leaves nothing
// behind. Redirects are followed only to HTTPS (GitHub sends release files to its storage host).
// No decisions here: what to download and whether to trust it are update_qobj.rs and
// termigator-core update_install. GUI thread only.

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

} // namespace termigator
