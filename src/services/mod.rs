//! Runs slow or blocking operations on short-lived threads and hands results to the UI.
//! There is no Windows service here; see `platform::windows::scm` for the SCM.
use crate::integration::{elevated::Action, startup, updates};
use crate::platform::windows::{Result, scm, shell, wait_chain, wts};
use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

pub enum Done {
    Services(Result<Vec<scm::Service>>),
    Startup(Vec<startup::Entry>),
    Sessions(Result<Vec<wts::Session>>),
    /// `label` names the target for the message shown on failure.
    Action {
        label: String,
        result: Result<()>,
        success: Option<String>,
    },
    /// The file chosen in a dialog of Windows.
    Picked(String),
    Update(updates::Outcome),
    Installer(std::result::Result<(), updates::InstallError>),
    WaitChain {
        name: String,
        result: Result<Vec<wait_chain::Chain>>,
    },
}

type Notify = Arc<dyn Fn() + Send + Sync>;

pub struct Jobs {
    tx: Sender<Done>,
    rx: Receiver<Done>,
    notify: Notify,
    /// Service configuration rarely changes and takes one round trip per service to read.
    configs: Arc<Mutex<HashMap<String, Arc<scm::Config>>>>,
    running: Arc<std::sync::atomic::AtomicUsize>,
}

impl Jobs {
    pub fn new(notify: Notify) -> Self {
        let (tx, rx) = channel();
        Self { tx, rx, notify, configs: Arc::default(), running: Arc::default() }
    }

    pub fn spawn(&self, f: impl FnOnce() -> Done + Send + 'static) {
        use std::sync::atomic::Ordering::Relaxed;
        let (tx, notify, running) = (self.tx.clone(), self.notify.clone(), self.running.clone());
        running.fetch_add(1, Relaxed);
        let r = std::thread::Builder::new().name("job".into()).stack_size(512 * 1024).spawn(move || {
            let d = f();
            running.fetch_sub(1, Relaxed);
            let _ = tx.send(d);
            notify();
        });
        if r.is_err() {
            self.running.fetch_sub(1, Relaxed);
        }
    }

    /// Lets the user choose a program. Cancelling reports nothing.
    pub fn pick_program(&self, owner: isize, filter: String) {
        let (tx, notify) = (self.tx.clone(), self.notify.clone());
        // Extensions of Explorer run in here and need a normal stack.
        let _ = std::thread::Builder::new().name("pick".into()).stack_size(4 << 20).spawn(move || {
            if let Some(file) = shell::pick_file(owner, &filter) {
                let _ = tx.send(Done::Picked(file));
                notify();
            }
        });
    }

    pub fn poll(&self) -> Option<Done> {
        self.rx.try_recv().ok()
    }

    pub fn busy(&self) -> bool {
        self.running.load(std::sync::atomic::Ordering::Relaxed) > 0
    }

    pub fn load_services(&self, reload_config: bool) {
        let cache = self.configs.clone();
        self.spawn(move || {
            let mut c = cache.lock().unwrap_or_else(|e| e.into_inner());
            if reload_config {
                c.clear();
            }
            Done::Services(scm::list().map(|mut l| {
                for s in &mut l {
                    let cfg =
                        c.entry(s.name.clone()).or_insert_with(|| Arc::new(scm::config(&s.name).unwrap_or_default()));
                    s.config = Some(cfg.clone());
                }
                l
            }))
        });
    }

    pub fn load_startup(&self) {
        self.spawn(|| Done::Startup(startup::list()));
    }

    pub fn load_sessions(&self) {
        self.spawn(|| Done::Sessions(wts::sessions()));
    }

    /// Runs with the current rights first and asks for elevation only if that is refused.
    pub fn act(&self, label: String, success: Option<String>, a: Action) {
        self.spawn(move || Done::Action { label, result: a.run_or_elevate(), success });
    }

    pub fn run(&self, label: String, success: Option<String>, f: impl FnOnce() -> Result<()> + Send + 'static) {
        self.spawn(move || Done::Action { label, result: f(), success });
    }

    pub fn check_updates(&self, channel: crate::config::Channel) {
        self.spawn(move || Done::Update(updates::check(channel)));
    }

    pub fn install_update(&self, setup: updates::Setup, progress: Arc<updates::Progress>) {
        let notify = self.notify.clone();
        self.spawn(move || Done::Installer(updates::install(&setup, &progress, &*notify)));
    }

    pub fn wait_chain(&self, pid: u32, name: String) {
        self.spawn(move || Done::WaitChain { name, result: wait_chain::analyze(pid) });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn results_arrive() {
        let (tx, rx) = channel();
        let tx = Mutex::new(tx);
        let j = Jobs::new(Arc::new(move || {
            let _ = tx.lock().unwrap().send(());
        }));
        j.load_services(false);
        rx.recv_timeout(std::time::Duration::from_secs(30)).unwrap();
        match j.poll() {
            Some(Done::Services(Ok(l))) => assert!(l.len() > 20 && l.iter().all(|s| s.config.is_some())),
            _ => panic!("no service list"),
        }
        assert!(!j.busy());
    }
}
