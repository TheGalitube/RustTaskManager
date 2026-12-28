//! Resolves slow, unchanging process facts (icon, description, user) off the sampling thread.
use crate::core::model::{Meta, ProcKey};
use crate::platform::windows::{icons, icons::IconPixels, process, version_info};
use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

pub struct Resolver {
    tx: Sender<ProcKey>,
    done: Arc<Mutex<Vec<(ProcKey, Arc<Meta>)>>>,
}

/// Facts shared by every process started from the same file.
struct FileFacts {
    path: Arc<str>,
    description: String,
    publisher: String,
    icon: Option<Arc<IconPixels>>,
}

const ICON_SIZE: u32 = 32;

impl Resolver {
    /// `notify` is called when the queue has been drained.
    pub fn new(notify: impl Fn() + Send + 'static) -> Self {
        let (tx, rx) = channel();
        let done = Arc::new(Mutex::new(Vec::new()));
        let out = done.clone();
        std::thread::Builder::new()
            .name("meta".into())
            .stack_size(256 * 1024)
            .spawn(move || run(&rx, &out, &notify))
            .expect("thread creation cannot fail at startup");
        Self { tx, done }
    }

    pub fn request(&self, key: ProcKey) {
        // The receiver lives as long as the process.
        let _ = self.tx.send(key);
    }

    pub fn take(&self) -> Vec<(ProcKey, Arc<Meta>)> {
        std::mem::take(&mut *self.done.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

fn run(rx: &Receiver<ProcKey>, out: &Mutex<Vec<(ProcKey, Arc<Meta>)>>, notify: &dyn Fn()) {
    use windows_sys::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
    // Icon extraction may go through shell extensions, which need COM.
    unsafe { CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32) };
    let mut files: HashMap<String, Arc<FileFacts>> = HashMap::new();
    let mut users: Vec<Arc<str>> = Vec::new();
    while let Ok(key) = rx.recv() {
        let meta = resolve(key, &mut files, &mut users);
        out.lock().unwrap_or_else(|e| e.into_inner()).push((key, Arc::new(meta)));
        // Publish in batches: one notification once nothing else is waiting.
        let mut next = rx.try_recv();
        while let Ok(key) = next {
            let meta = resolve(key, &mut files, &mut users);
            out.lock().unwrap_or_else(|e| e.into_inner()).push((key, Arc::new(meta)));
            next = rx.try_recv();
        }
        notify();
    }
}

fn resolve(key: ProcKey, files: &mut HashMap<String, Arc<FileFacts>>, users: &mut Vec<Arc<str>>) -> Meta {
    let i = process::static_info(key);
    let file = i.path.map(|p| {
        if let Some(f) = files.get(&p) {
            return f.clone();
        }
        let v = version_info::read(&p).unwrap_or_default();
        let f = Arc::new(FileFacts {
            path: p.as_str().into(),
            description: v.description,
            publisher: v.company,
            icon: icons::extract(&p, 0, ICON_SIZE).map(Arc::new),
        });
        files.insert(p, f.clone());
        f
    });
    let user = i.user.map(|u| {
        if let Some(k) = users.iter().find(|k| ***k == *u) {
            return k.clone();
        }
        let k: Arc<str> = u.into();
        users.push(k.clone());
        k
    });
    Meta {
        resolved: true,
        path: file.as_ref().map(|f| f.path.clone()),
        command_line: i.command_line,
        description: file.as_ref().map(|f| f.description.clone()).unwrap_or_default(),
        publisher: file.as_ref().map(|f| f.publisher.clone()).unwrap_or_default(),
        user,
        elevated: i.elevated,
        arch: i.arch,
        critical: i.critical,
        package: i.package,
        icon: file.and_then(|f| f.icon.clone()),
    }
}
