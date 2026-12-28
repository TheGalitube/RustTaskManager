//! Text that must not outlive its use: passwords.

/// Overwritten when dropped and never printed. Copies made elsewhere, for example by Windows,
/// are out of reach.
#[derive(Clone, Default)]
pub struct Secret(String);

impl Secret {
    /// Room for a password, so typing does not leave shorter copies behind.
    pub fn new() -> Self {
        Self(String::with_capacity(512))
    }

    pub fn text(&self) -> &str {
        &self.0
    }

    pub fn edit(&mut self) -> &mut String {
        &mut self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// NUL-terminated UTF-16.
    pub fn wide(&self) -> Wiped<u16> {
        let mut v = Vec::with_capacity(self.0.len() + 1);
        v.extend(self.0.encode_utf16().chain(Some(0)));
        Wiped(v)
    }
}

impl From<String> for Secret {
    fn from(s: String) -> Self {
        Self(s)
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret(..)")
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        Wiped(std::mem::take(&mut self.0).into_bytes());
    }
}

/// A buffer that is zeroed when dropped.
pub struct Wiped<T: Copy + Default>(pub Vec<T>);

impl<T: Copy + Default> Drop for Wiped<T> {
    fn drop(&mut self) {
        for x in &mut self.0 {
            // Volatile, or the compiler would drop writes nobody reads.
            unsafe { std::ptr::write_volatile(x, T::default()) };
        }
        std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_never_printed() {
        let s = Secret::from("hunter2".to_owned());
        assert!(!format!("{s:?}").contains("hunter2"));
        assert_eq!(s.wide().0.len(), 8);
    }
}
