//! Local media controls shared by native resource preview widgets.

#[derive(Clone, Debug, PartialEq)]
pub(super) enum AudioOp {
    Play,
    Pause,
    Stop,
    Seek { seconds: f64 },
    Volume { volume: f32 },
    Filter { query: String },
    Entry { index: u32 },
    Layout { layout: BagLayout },
    Retry,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BagLayout {
    Auto,
    Stock,
    Ares,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum VideoOp {
    Play,
    Pause,
    Stop,
    Previous,
    Next,
    Seek { frame: u32 },
    Volume { volume: f32 },
    Track { index: Option<u32> },
    RetryAudio,
    Retry,
}
