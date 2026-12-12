#include "termigator/src/update_native.h"

#include <QtCore/QCoreApplication>
#include <QtCore/QSaveFile>
#include <QtNetwork/QNetworkAccessManager>
#include <QtNetwork/QNetworkReply>
#include <QtNetwork/QNetworkRequest>

namespace termigator {

// No data for this long: the connection is given up (a stalled mirror, a dropped Wi-Fi).
static constexpr int IdleTimeoutMs = 30000;

// The one request setup of both transports: never from HTTPS down to HTTP, our User-Agent and the
// idle timeout (it takes over the old QML abort timers).
static QNetworkRequest releaseRequest(const QUrl &url)
{
    QNetworkRequest request(url);
    request.setAttribute(QNetworkRequest::RedirectPolicyAttribute, QNetworkRequest::NoLessSafeRedirectPolicy);
    request.setHeader(QNetworkRequest::UserAgentHeader,
                      QStringLiteral("Termigator/%1").arg(QCoreApplication::applicationVersion()));
    request.setTransferTimeout(IdleTimeoutMs);
    return request;
}

UpdateDownload::UpdateDownload(QObject *parent)
    : QObject(parent)
    , m_nam(new QNetworkAccessManager(this))
{
}

UpdateDownload::~UpdateDownload()
{
    if (m_reply) {
        m_reply->disconnect(this);
        m_reply->abort();
    }
    if (m_file)
        m_file->cancelWriting();
    delete m_file;
}

void UpdateDownload::start(const QUrl &url, const QString &path)
{
    if (m_reply) {
        m_reply->disconnect(this);
        m_reply->abort();
        m_reply->deleteLater();
    }
    delete m_file;
    m_file = new QSaveFile(path);
    m_received = 0;
    m_total = -1;
    m_cancelled = false;
    Q_EMIT progressChanged();
    if (!m_file->open(QIODevice::WriteOnly)) {
        const QString error = m_file->errorString();
        delete m_file;
        m_file = nullptr;
        Q_EMIT finished(QStringLiteral("cannot write %1: %2").arg(path, error));
        return;
    }

    QNetworkReply *reply = m_nam->get(releaseRequest(url));
    m_reply = reply;
    Q_EMIT runningChanged();

    connect(reply, &QNetworkReply::readyRead, this, [this, reply] {
        if (reply != m_reply || !m_file)
            return;
        const QByteArray chunk = reply->readAll();
        if (m_file->write(chunk) != chunk.size()) {
            const QString error = m_file->errorString();
            reply->disconnect(this);
            reply->abort();
            reply->deleteLater();
            done(QStringLiteral("cannot write the download: %1").arg(error));
        }
    });
    connect(reply, &QNetworkReply::downloadProgress, this, [this, reply](qint64 received, qint64 total) {
        if (reply != m_reply)
            return;
        m_received = received;
        m_total = total > 0 ? total : -1;
        Q_EMIT progressChanged();
    });
    connect(reply, &QNetworkReply::finished, this, [this, reply] {
        if (reply != m_reply)
            return;
        reply->deleteLater();
        if (m_cancelled) {
            done(QStringLiteral("cancelled"));
            return;
        }
        if (reply->error() != QNetworkReply::NoError) {
            done(reply->errorString());
            return;
        }
        // file:// (tests) has no status.
        const QVariant status = reply->attribute(QNetworkRequest::HttpStatusCodeAttribute);
        if (status.isValid() && status.toInt() != 200) {
            done(QStringLiteral("HTTP %1").arg(status.toInt()));
            return;
        }
        if (m_file) {
            const QByteArray rest = reply->readAll();
            if (m_file->write(rest) != rest.size() || !m_file->commit()) {
                done(QStringLiteral("cannot save the download: %1").arg(m_file->errorString()));
                return;
            }
            delete m_file;
            m_file = nullptr;
        }
        done(QString());
    });
}

void UpdateDownload::cancel()
{
    if (!m_reply)
        return;
    m_cancelled = true;
    m_reply->abort(); // finished() follows, with OperationCanceledError
}

void UpdateDownload::done(const QString &error)
{
    if (m_file) {
        m_file->cancelWriting();
        delete m_file;
        m_file = nullptr;
    }
    m_reply = nullptr;
    Q_EMIT runningChanged();
    Q_EMIT finished(error);
}

UpdateFetch::UpdateFetch(QObject *parent)
    : QObject(parent)
    , m_nam(new QNetworkAccessManager(this))
{
}

UpdateFetch::~UpdateFetch()
{
    if (m_reply) {
        m_reply->disconnect(this);
        m_reply->abort();
    }
}

void UpdateFetch::fetch(const QUrl &url, const QString &etag)
{
    if (m_reply) {
        m_reply->disconnect(this);
        m_reply->abort();
        m_reply->deleteLater();
        m_reply = nullptr;
    }
    m_cancelled = false;

    QNetworkRequest request = releaseRequest(url);
    request.setRawHeader(QByteArrayLiteral("Accept"), QByteArrayLiteral("application/vnd.github+json"));
    if (!etag.isEmpty())
        request.setRawHeader(QByteArrayLiteral("If-None-Match"), etag.toUtf8());
    QNetworkReply *reply = m_nam->get(request);
    m_reply = reply;
    Q_EMIT runningChanged();

    connect(reply, &QNetworkReply::finished, this, [this, reply] {
        if (reply != m_reply)
            return;
        reply->deleteLater();
        m_reply = nullptr;
        Q_EMIT runningChanged();
        if (m_cancelled) {
            Q_EMIT fetched(0, QString(), QString());
            return;
        }
        // HTTP (including the rate limit's 403 and a 304): status and headers as they came.
        const QVariant status = reply->attribute(QNetworkRequest::HttpStatusCodeAttribute);
        if (status.isValid()) {
            QString headers;
            const QList<QByteArray> names = reply->rawHeaderList();
            for (const QByteArray &name : names) {
                headers += QString::fromLatin1(name) + QStringLiteral(": ")
                    + QString::fromLatin1(reply->rawHeader(name)) + QStringLiteral("\r\n");
            }
            Q_EMIT fetched(status.toInt(), headers, QString::fromUtf8(reply->readAll()));
            return;
        }
        // file:// (the tests) has no status: a clean read answers 200, anything else (the
        // transfer timeout included) is no connection.
        Q_EMIT fetched(reply->error() == QNetworkReply::NoError ? 200 : 0, QString(),
                       reply->error() == QNetworkReply::NoError ? QString::fromUtf8(reply->readAll())
                                                               : QString());
    });
}

void UpdateFetch::cancel()
{
    if (!m_reply)
        return;
    m_cancelled = true;
    m_reply->abort(); // finished() follows, with OperationCanceledError
}

} // namespace termigator
