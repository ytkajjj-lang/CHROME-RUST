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
mod registry;
#[cfg(windows)]
pub use native::DownloadManager;
#[cfg(test)]
mod tests;
