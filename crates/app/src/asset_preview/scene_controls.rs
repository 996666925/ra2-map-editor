//! Local control types used by the native 3D preview widgets.
//! These are application state, not remote resource browsing contracts.

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Projection {
    Perspective,
    Orthographic,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Style {
    Studio,
    Unlit,
    Normals,
    Game,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Preset {
    Game,
    Isometric,
    Front,
    Back,
    Left,
    Right,
    Top,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Settings {
    pub style: Style,
    pub grid: bool,
    pub axes: bool,
    pub background_rgba: [f32; 4],
    pub light_angle_degrees: f32,
    pub light_intensity: f32,
    pub ambient: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SceneDependencies {
    pub companions: bool,
    pub hva: String,
    pub vpl: String,
    pub model_sidecars: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum CameraOperation {
    Fit,
    Reset,
    Projection {
        projection: Projection,
    },
    Preset {
        preset: Preset,
    },
    Orbit {
        delta_radians: [f32; 2],
    },
    Pan {
        delta_points: [f32; 2],
        viewport_height_points: f32,
    },
    Zoom {
        scroll_units: f32,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum ModelOperation {
    SelectClip { clip: Option<u32> },
    Speed { speed: f32 },
    Play,
    Pause,
    SeekSeconds { seconds: f32 },
    SeekFrame { frame: u32 },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum PlaybackOperation {
    Configure { fps: f32 },
    Play,
    Pause,
    Seek { frame: u32 },
    Previous,
    Next,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct NativeSettings {
    pub frame: u32,
    pub facing: u8,
    pub buffered: bool,
    pub remap_enabled: bool,
    pub hsv: [u8; 3],
}
