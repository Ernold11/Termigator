#include "termigator/src/files_native.h"

namespace termigator {

FolderWatch::FolderWatch(QObject *parent)
    : QObject(parent)
{
    m_settle.setSingleShot(true);
    m_settle.setInterval(300);
    // Not restarted by later changes: a folder that never rests is still listed.
    connect(&m_watcher, &QFileSystemWatcher::directoryChanged, this, [this] {
        if (!m_settle.isActive())
            m_settle.start();
    });
    connect(&m_settle, &QTimer::timeout, this, &FolderWatch::folderChanged);
}

void FolderWatch::setPath(const QString &path)
{
    if (path == m_path)
        return;
    if (!m_watcher.directories().isEmpty())
        m_watcher.removePaths(m_watcher.directories());
    m_settle.stop();
    m_path = path;
    if (!path.isEmpty())
        m_watcher.addPath(path);
    Q_EMIT pathChanged();
}

} // namespace termigator
