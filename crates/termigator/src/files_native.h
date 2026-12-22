#pragma once

// Tells when the entries of a folder on this computer change, for the Files panel. GUI thread only.

#include <QtCore/QFileSystemWatcher>
#include <QtCore/QObject>
#include <QtCore/QString>
#include <QtCore/QTimer>
#include <QtQml/qqmlregistration.h>

namespace termigator {

class FolderWatch : public QObject
{
    Q_OBJECT
    QML_ELEMENT
    // The folder in this computer's own form; empty: none.
    Q_PROPERTY(QString path READ path WRITE setPath NOTIFY pathChanged)

public:
    explicit FolderWatch(QObject *parent = nullptr);
    QString path() const { return m_path; }
    void setPath(const QString &path);

Q_SIGNALS:
    void pathChanged();
    // Once per burst of changes.
    void folderChanged();

private:
    QString m_path;
    QFileSystemWatcher m_watcher;
    QTimer m_settle;
};

} // namespace termigator
