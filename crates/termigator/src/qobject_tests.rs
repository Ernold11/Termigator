//! In-process adapter tests. QML constructs the real QObjects, but none needs a window or an
//! event loop. Keep the cases in one test so there is only one QCoreApplication on one thread.

use std::pin::Pin;
use std::ptr;
use std::sync::{
    Arc,
    atomic::{AtomicPtr, Ordering},
};

use cxx_qt::QObject;
use cxx_qt::casting::{Downcast, Upcast};
use cxx_qt_lib::{QByteArray, QCoreApplication, QQmlApplicationEngine, QUrl};
use termigator_core::{config::doc::Value, paths::Paths};

use crate::inject::{AppStateHandle, hand_over};
use crate::shell_qobj::AppState;

pub(crate) fn with_core<T: Upcast<QObject>>(
    kind: &str,
    check: impl FnOnce(Pin<&mut T>, AppStateHandle),
) {
    let root = std::env::temp_dir().join(format!("tg-qobject-{}", std::process::id()));
    let app = hand_over(AppState {
        cfg: Value::Null,
        paths: Paths {
            repo_root: root.clone(),
            config_dir: root.clone(),
            config_path: root.join("config.yaml"),
            session_path: root.join("session.yaml"),
            config_example_path: root.join("example.yaml"),
            session_example_path: root.join("session.example.yaml"),
        },
        last_konsole_pid: None,
        supervisor: Arc::default(),
        gates: crate::app::gates::GateRegistry::new(crate::app::cm_gate::Budgets::default()),
        plain_shell_lines: Vec::new(),
        transfer_queues: Default::default(),
        commander_conns: Default::default(),
        restart: false,
        update: Default::default(),
    });
    let created = Arc::new(AtomicPtr::<QObject>::new(ptr::null_mut()));
    let mut engine = QQmlApplicationEngine::new();
    let _connection = engine.pin_mut().on_object_created({
        let created = Arc::clone(&created);
        move |_, object, _| created.store(object, Ordering::Relaxed)
    });
    let qml = QByteArray::from(&format!("import Termigator\n{kind} {{}}"));
    engine.pin_mut().load_data(&qml, &QUrl::default());
    let object = created.load(Ordering::Relaxed);
    assert!(!object.is_null(), "QML did not construct {kind}");
    // SAFETY: this is the root of the engine above, which owns it until after `check` returns.
    // It has no QML references to itself and no other thread uses it. Downcast verifies the type.
    let object = unsafe { Pin::new_unchecked(&mut *object) };
    check(
        object.downcast_pin().expect("the requested QObject type"),
        app,
    );
}

#[test]
fn qobjects_report_starts_refused_during_shutdown() {
    let qt = QCoreApplication::new();
    assert!(!qt.is_null());
    crate::files_sync_qobj::check_sync_refusal();
    crate::transfers_qobj::check_transfer_refusal();
}
