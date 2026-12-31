//! What this machine can decode: the profiles its graphics card reports through VA-API, and the decoders built into
//! mpv. A server decides from this whether a file can be played as it is, so nothing here is guessed from a list.

use std::ffi::{c_int, c_uint, c_void};
use std::os::fd::{AsRawFd, RawFd};
use std::path::PathBuf;

use serde::Deserialize;

use crate::dmabuf::DrmDevice;
use crate::player::Player;

/// One codec at one speed: with the graphics card or without.
#[derive(Clone, Debug, PartialEq)]
pub struct Decoder {
    /// FFmpeg's name: `h264`, `hevc`…
    pub codec: String,
    pub hardware: bool,
    pub depths: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub frame_rate: u32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Decoders {
    pub video: Vec<Decoder>,
    /// FFmpeg's names of the audio codecs.
    pub audio: Vec<String>,
}

/// VA-API profile, codec and bits per sample.
const PROFILES: [(c_int, &str, u8); 10] = [
    (1, "mpeg2video", 8),
    (6, "h264", 8),
    (7, "h264", 8),
    (36, "h264", 10),
    (10, "vc1", 8),
    (17, "hevc", 8),
    (18, "hevc", 10),
    (19, "vp9", 8),
    (21, "vp9", 10),
    // One profile covers both depths, the driver tells no more.
    (32, "av1", 8),
];

/// What is decoded without the graphics card, and at which depths.
const SOFTWARE: [(&str, &[u8]); 9] = [
    ("h264", &[8, 10]),
    ("hevc", &[8, 10]),
    ("av1", &[8, 10]),
    ("vp9", &[8, 10]),
    ("vp8", &[8]),
    ("mpeg2video", &[8]),
    ("mpeg4", &[8]),
    ("msmpeg4v3", &[8]),
    ("vc1", &[8]),
];

const AUDIO: [&str; 16] = [
    "aac",
    "ac3",
    "eac3",
    "dts",
    "truehd",
    "mlp",
    "flac",
    "alac",
    "opus",
    "vorbis",
    "mp3",
    "mp2",
    "pcm_s16le",
    "pcm_s24le",
    "pcm_bluray",
    "wmav2",
];

/// Asks the driver of `device` and mpv. Opens a device: not on the UI thread.
pub fn decoders(player: &Player, device: Option<DrmDevice>) -> Decoders {
    let built_in = built_in(&player.property("decoder-list").unwrap_or_default());
    let mut video = hardware(device);
    let (width, height, frame_rate) = without_card(std::thread::available_parallelism().map_or(1, usize::from));
    for (codec, depths) in SOFTWARE.iter().filter(|(codec, _)| built_in.iter().any(|b| b == codec)) {
        let codec = (*codec).to_owned();
        video.push(Decoder { codec, hardware: false, depths: depths.to_vec(), width, height, frame_rate });
    }
    let audio = AUDIO.iter().filter(|codec| built_in.iter().any(|b| b == *codec)).map(|c| (*c).to_owned()).collect();
    Decoders { video, audio }
}

/// The largest picture that this many threads decode in time, with room for the rest of the machine.
fn without_card(threads: usize) -> (u32, u32, u32) {
    match threads {
        0..=3 => (1920, 1080, 30),
        4..=7 => (1920, 1080, 60),
        _ => (3840, 2160, 30),
    }
}

/// The codecs in mpv's `decoder-list`.
fn built_in(json: &str) -> Vec<String> {
    #[derive(Deserialize)]
    struct Entry {
        codec: String,
    }
    let entries: Vec<Entry> = serde_json::from_str(json).unwrap_or_default();
    let mut codecs: Vec<String> = entries.into_iter().map(|e| e.codec).collect();
    codecs.sort();
    codecs.dedup();
    codecs
}

fn hardware(device: Option<DrmDevice>) -> Vec<Decoder> {
    let node = |device: DrmDevice| PathBuf::from(format!("/dev/dri/renderD{}", device.minor));
    let any = || {
        let entries = std::fs::read_dir("/dev/dri").into_iter().flatten().flatten().map(|e| e.path());
        entries.filter(|p| p.to_string_lossy().contains("renderD")).min()
    };
    let Some(path) = device.map(node).filter(|p| p.exists()).or_else(any) else { return Vec::new() };
    let probed = std::fs::File::open(&path).map_err(|e| e.to_string()).and_then(|file| probe(file.as_raw_fd()));
    match probed {
        Ok(found) => found,
        Err(error) => {
            tracing::info!("no hardware decoding: {error}");
            Vec::new()
        }
    }
}

type Display = *mut c_void;

#[repr(C)]
struct Attribute {
    kind: c_int,
    value: c_uint,
}

const DECODE: c_int = 1;
const MAX_WIDTH: c_int = 18;
const MAX_HEIGHT: c_int = 19;
const NOT_SUPPORTED: c_uint = 0x8000_0000;

#[allow(unsafe_code)]
fn probe(node: RawFd) -> Result<Vec<Decoder>, String> {
    let text = |error: libloading::Error| error.to_string();
    // SAFETY: libva has no constructor with side effects. The signatures are the ones of `va.h` and `va_drm.h`, whose
    // ABI is fixed by the version in the names. `node` stays open until the display is terminated, at the end of this
    // function, and the libraries outlive every call. The buffers have the sizes libva asks for.
    unsafe {
        let va = libloading::Library::new("libva.so.2").map_err(text)?;
        let drm = libloading::Library::new("libva-drm.so.2").map_err(text)?;
        let open: libloading::Symbol<unsafe extern "C" fn(c_int) -> Display> =
            drm.get(b"vaGetDisplayDRM").map_err(text)?;
        let start: libloading::Symbol<unsafe extern "C" fn(Display, *mut c_int, *mut c_int) -> c_int> =
            va.get(b"vaInitialize").map_err(text)?;
        let end: libloading::Symbol<unsafe extern "C" fn(Display) -> c_int> = va.get(b"vaTerminate").map_err(text)?;
        let count: libloading::Symbol<unsafe extern "C" fn(Display) -> c_int> =
            va.get(b"vaMaxNumProfiles").map_err(text)?;
        let list: libloading::Symbol<unsafe extern "C" fn(Display, *mut c_int, *mut c_int) -> c_int> =
            va.get(b"vaQueryConfigProfiles").map_err(text)?;
        let ask: libloading::Symbol<unsafe extern "C" fn(Display, c_int, c_int, *mut Attribute, c_int) -> c_int> =
            va.get(b"vaGetConfigAttributes").map_err(text)?;

        let display = open(node);
        if display.is_null() {
            return Err("no VA display".into());
        }
        let (mut major, mut minor) = (0, 0);
        let status = start(display, &mut major, &mut minor);
        if status != 0 {
            end(display);
            return Err(format!("the VA driver does not start ({status})"));
        }
        let mut profiles = vec![0; usize::try_from(count(display)).unwrap_or(0)];
        let mut found = 0;
        if list(display, profiles.as_mut_ptr(), &mut found) != 0 {
            found = 0;
        }
        profiles.truncate(usize::try_from(found).unwrap_or(0));

        let mut decoders: Vec<Decoder> = Vec::new();
        for (profile, codec, depth) in PROFILES.into_iter().filter(|(profile, ..)| profiles.contains(profile)) {
            let mut limits = [Attribute { kind: MAX_WIDTH, value: 0 }, Attribute { kind: MAX_HEIGHT, value: 0 }];
            // Refused when the profile only encodes.
            if ask(display, profile, DECODE, limits.as_mut_ptr(), 2) != 0 {
                continue;
            }
            // A driver that does not say handles at least 4K for what is recent, 1080p for the rest.
            let recent = matches!(codec, "h264" | "hevc" | "vp9" | "av1");
            let [width, height] = [(0, 3840, 1920), (1, 2160, 1088)].map(|(k, large, small)| match limits[k].value {
                0 | NOT_SUPPORTED => {
                    if recent {
                        large
                    } else {
                        small
                    }
                }
                limit => limit,
            });
            let depths: &[u8] = if codec == "av1" { &[8, 10] } else { &[depth] };
            match decoders.iter_mut().find(|d| d.codec == codec && (d.width, d.height) == (width, height)) {
                Some(known) => known.depths.extend(depths),
                None => decoders.push(Decoder {
                    codec: codec.to_owned(),
                    hardware: true,
                    depths: depths.to_vec(),
                    width,
                    height,
                    // Fixed-function decoders of this generation do 4K at 60.
                    frame_rate: 60,
                }),
            }
        }
        end(display);
        for decoder in &mut decoders {
            decoder.depths.sort_unstable();
            decoder.depths.dedup();
        }
        Ok(decoders)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codecs_come_from_the_list_of_mpv() {
        let json = r#"[{"codec":"hevc","driver":"lavc","description":""},{"codec":"hevc","driver":"hevc_qsv"},
            {"codec":"aac","driver":"aac"}]"#;
        assert_eq!(built_in(json), ["aac", "hevc"]);
        assert!(built_in("").is_empty());
    }

    /// Says what this machine can do; the values depend on it.
    #[test]
    fn this_machine_decodes_something() {
        let (player, _events) = Player::new(Default::default(), crate::Backend::Headless).unwrap();
        let found = decoders(&player, None);
        eprintln!("{found:#?}");
        assert!(found.video.iter().any(|d| d.codec == "h264" && !d.hardware));
        assert!(found.audio.iter().any(|c| c == "aac"));
    }
}
