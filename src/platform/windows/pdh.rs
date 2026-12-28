//! Performance Data Helper. Counters are always added by their English name so that the
//! program works on localized systems.
use super::{AlignedBuf, Result, check_code, wide};
use std::sync::mpsc::{Receiver, TryRecvError};
use windows_sys::Win32::System::Performance::*;

const PDH_MORE_DATA: u32 = 0x8000_07D2;
/// Do not clamp percentages at 100 (multi-engine and turbo values exceed it).
const PDH_FMT_NOCAP100: u32 = 0x8000;

pub struct Query {
    raw: PDH_HQUERY,
    buf: AlignedBuf,
}

/// Belongs to the `Query` that created it and dies with it.
#[derive(Clone, Copy)]
pub struct Counter(PDH_HCOUNTER);

unsafe impl Send for Query {}
unsafe impl Send for Counter {}

impl Drop for Query {
    fn drop(&mut self) {
        unsafe { PdhCloseQuery(self.raw) };
    }
}

impl Query {
    pub fn new() -> Result<Self> {
        let mut raw = unsafe { std::mem::zeroed() };
        check_code(unsafe { PdhOpenQueryW(std::ptr::null(), 0, &mut raw) })?;
        Ok(Self { raw, buf: AlignedBuf::default() })
    }

    pub fn add(&self, path: &str) -> Result<Counter> {
        let mut c = unsafe { std::mem::zeroed() };
        check_code(unsafe { PdhAddEnglishCounterW(self.raw, wide(path).as_ptr(), 0, &mut c) })?;
        Ok(Counter(c))
    }

    pub fn collect(&self) -> Result<()> {
        check_code(unsafe { PdhCollectQueryData(self.raw) })
    }

    /// `None` until two samples exist (rate counters) or when the counter has no data.
    pub fn value(&self, c: Counter) -> Option<f64> {
        let mut v: PDH_FMT_COUNTERVALUE = unsafe { std::mem::zeroed() };
        let code = unsafe {
            PdhGetFormattedCounterValue(c.0, PDH_FMT_DOUBLE | PDH_FMT_NOCAP100, std::ptr::null_mut(), &mut v)
        };
        (code == 0 && v.CStatus <= 1).then_some(unsafe { v.Anonymous.doubleValue })
    }

    /// Calls `f(instance, value)` for each instance of a wildcard counter.
    pub fn each(&mut self, c: Counter, mut f: impl FnMut(&[u16], f64)) {
        let (mut size, mut count) = (self.buf.len() as u32, 0u32);
        let fmt = PDH_FMT_DOUBLE | PDH_FMT_NOCAP100;
        let mut code = unsafe { PdhGetFormattedCounterArrayW(c.0, fmt, &mut size, &mut count, self.buf.as_mut_ptr()) };
        if code == PDH_MORE_DATA {
            self.buf.ensure(size as usize * 5 / 4);
            size = self.buf.len() as u32;
            code = unsafe { PdhGetFormattedCounterArrayW(c.0, fmt, &mut size, &mut count, self.buf.as_mut_ptr()) };
        }
        if code != 0 {
            return;
        }
        // SAFETY: PDH wrote `count` items followed by their names into the buffer.
        let items =
            unsafe { std::slice::from_raw_parts(self.buf.as_ptr::<PDH_FMT_COUNTERVALUE_ITEM_W>(), count as usize) };
        for it in items {
            if it.FmtValue.CStatus > 1 {
                continue;
            }
            unsafe {
                let len = (0..).take_while(|&i| *it.szName.add(i) != 0).count();
                f(std::slice::from_raw_parts(it.szName, len), it.FmtValue.Anonymous.doubleValue);
            }
        }
    }
}

/// Counters that a helper thread opens. The first use of PDH in a process takes about half a
/// second, which must not delay the first process list.
pub struct Lazy<T> {
    open: fn() -> Option<T>,
    value: Option<T>,
    pending: Option<Receiver<Option<T>>>,
    /// Calls to skip after a failure, so that a missing counter costs nothing.
    pause: u32,
}

impl<T: Send + 'static> Lazy<T> {
    pub fn new(open: fn() -> Option<T>) -> Self {
        let mut l = Self { open, value: None, pending: None, pause: 0 };
        l.start();
        l
    }

    fn start(&mut self) {
        let (tx, rx) = std::sync::mpsc::channel();
        let open = self.open;
        let spawned = std::thread::Builder::new().name("counters".into()).spawn(move || {
            let _ = tx.send(open());
        });
        self.pending = spawned.ok().map(|_| rx);
    }

    /// The counters once they are open. Never waits.
    pub fn get(&mut self) -> Option<&mut T> {
        if self.value.is_none() {
            match self.pending.as_ref().map(Receiver::try_recv) {
                Some(Err(TryRecvError::Empty)) => {}
                Some(Ok(Some(v))) => (self.value, self.pending) = (Some(v), None),
                Some(_) => (self.pending, self.pause) = (None, 60),
                None if self.pause > 0 => self.pause -= 1,
                None => self.start(),
            }
        }
        self.value.as_mut()
    }

    /// Opens the counters again, for example after an error.
    pub fn reset(&mut self) {
        self.value = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lazy_opens_and_backs_off() {
        let wait = |l: &mut Lazy<u32>, n| {
            (0..n).any(|_| {
                std::thread::sleep(std::time::Duration::from_millis(1));
                l.get().is_some()
            })
        };
        let mut l = Lazy::new(|| Some(1));
        assert!(wait(&mut l, 2000));
        l.reset();
        assert!(wait(&mut l, 2000));
        let mut none = Lazy::<u32>::new(|| None);
        assert!(!wait(&mut none, 50));
        assert!(none.pending.is_none() && none.pause > 0);
    }

    #[test]
    fn english_names_resolve() {
        let q = Query::new().unwrap();
        let c = q.add("\\Memory\\Available Bytes").unwrap();
        q.collect().unwrap();
        assert!(q.value(c).unwrap() > 0.0);
        assert!(q.add("\\No Such Object\\Nope").is_err());
    }
}
