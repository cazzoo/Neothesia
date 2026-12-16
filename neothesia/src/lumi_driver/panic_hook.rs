//! Best-effort endAPIMode when the app panics mid-song, so the LUMI does not
//! stay in program mode. The hook opens its own output (the manager is not
//! reachable from a hook) and never panics itself.

use std::panic::{self, AssertUnwindSafe};
use std::sync::Mutex;

use devices::{MidirBackend, PortBackend};
use lumi::{DeviceCommand, HostMessage};

/// Port name of the LUMI currently in API mode, if any.
static TARGET: Mutex<Option<String>> = Mutex::new(None);

pub(super) fn set_target(name: Option<String>) {
    if let Ok(mut t) = TARGET.lock() {
        *t = name;
    }
}

fn send_end_api(name: &str) {
    let mut backend = MidirBackend::default();
    if let Ok(mut out) = backend.open_output(name, 0) {
        let msg = lumi::encode(0, &HostMessage::DeviceCommand(DeviceCommand::EndApiMode));
        let _ = out.send(&msg);
    }
}

/// Chain to the previous hook, then try to end API mode.
pub fn install() {
    let previous = panic::take_hook();
    panic::set_hook(Box::new(move |info| {
        previous(info);
        // try_lock: the panic may have happened while the lock was held.
        let name = TARGET.try_lock().ok().and_then(|mut t| t.take());
        if let Some(name) = name {
            let _ = panic::catch_unwind(AssertUnwindSafe(|| send_end_api(&name)));
        }
    }));
}
