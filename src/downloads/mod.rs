//! Native CEF downloads: portable lifecycle/path model + Windows callback adapter.
#[cfg(any(windows, test))]
mod boundary;
#[cfg(any(windows, test))]
mod model;
#[cfg(windows)]
mod native;
#[cfg(any(windows, test))]
mod paths;
#[cfg(any(windows, test))]
mod registry {
    //! UI thread-local weak state lookup. Native CEF wrappers carry scalar IDs only.
    // CEF may release its ref-counted handler anywhere. Keep actual Rust Rc state in
    // a thread-local registry and pass only globally unique scalar IDs to CEF.
    pub struct LocalRegistry<T> {
        entries: std::collections::BTreeMap<u64, std::rc::Weak<T>>,
    }
    impl<T> LocalRegistry<T> {
        pub const fn new() -> Self {
            Self {
                entries: std::collections::BTreeMap::new(),
            }
        }
        pub fn register(&mut self, value: &std::rc::Rc<T>) -> u64 {
            use std::sync::atomic::{AtomicU64, Ordering};
            static NEXT_KEY: AtomicU64 = AtomicU64::new(1);
            let mut key = NEXT_KEY.load(Ordering::Relaxed);
            loop {
                let next = key.checked_add(1).expect("local registry keys exhausted");
                match NEXT_KEY.compare_exchange_weak(
                    key,
                    next,
                    Ordering::Relaxed,
                    Ordering::Relaxed,
                ) {
                    Ok(_) => break,
                    Err(actual) => key = actual,
                }
            }
            self.entries.retain(|_, value| value.strong_count() > 0);
            self.entries.insert(key, std::rc::Rc::downgrade(value));
            key
        }
        pub fn get(&self, key: u64) -> Option<std::rc::Rc<T>> {
            self.entries.get(&key)?.upgrade()
        }
        #[cfg(test)]
        pub fn len(&self) -> usize {
            self.entries.len()
        }
    }
}
#[cfg(windows)]
pub use native::DownloadManager;
#[cfg(test)]
mod tests;
