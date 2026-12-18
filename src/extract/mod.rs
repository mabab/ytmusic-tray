//! Stream links via yt-dlp, a cache for them, and the background prefetcher.

mod cache;
mod prefetch;
pub(crate) mod spawn;
mod ytdlp;

pub use cache::LinkCache;
pub use prefetch::{ExtractFuture, Prefetcher, Priority};
pub use ytdlp::{ExtractError, StreamLink, YtDlp, stop_all};
