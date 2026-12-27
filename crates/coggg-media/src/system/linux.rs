//! Linux: GStreamer for pictures, sound and the loudspeaker. It is loaded
//! when it is there (`dlopen`), so CoGgg starts without it; then only what
//! CoGgg decodes itself plays (Vorbis, plain sound).
//!
//! Each decoder is a small pipeline: what comes in goes to an `appsrc`, what
//! comes out is taken from an `appsink`. All sound goes to one loudspeaker
//! ([`super::mixer`]), opened before the sandbox closes, as the sandbox lets
//! no new connection to the sound server be made.

use super::mixer::{Mixer, Output, RATE};
use super::{Microphone, Picture, Pictures, Sounds, Speaker};
use crate::film::{Codec, Kind, Track};
use std::collections::VecDeque;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::fmt::Write as _;
use std::ptr::null_mut;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

type P = *mut c_void;

extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> P;
    fn dlsym(lib: P, name: *const c_char) -> P;
}

const RTLD_NOW: c_int = 2;
const RTLD_GLOBAL: c_int = 0x100;

const STATE_NULL: c_int = 1;
const STATE_PAUSED: c_int = 3;
const STATE_PLAYING: c_int = 4;
const CHANGE_FAILURE: c_int = 0;
const FORMAT_TIME: c_int = 3;
const MAP_READ: c_int = 1;
const MESSAGE_ERROR: c_int = 1 << 1;
const NO_TIME: u64 = u64::MAX;
/// Where a `GstBuffer` has its times, on 64-bit computers: after the
/// `GstMiniObject` (64 bytes) and the pool.
const PTS_AT: usize = 72;

#[repr(C)]
struct MapInfo {
    memory: P,
    flags: c_int,
    data: *mut u8,
    size: usize,
    maxsize: usize,
    user_data: [P; 4],
    reserved: [P; 4],
}

#[repr(C)]
struct GError {
    domain: u32,
    code: c_int,
    message: *const c_char,
}

/// The parts of GStreamer that CoGgg uses.
struct Gst {
    parse_launch: unsafe extern "C" fn(*const c_char, *mut *mut GError) -> P,
    ref_sink: unsafe extern "C" fn(P) -> P,
    bin_get_by_name: unsafe extern "C" fn(P, *const c_char) -> P,
    set_state: unsafe extern "C" fn(P, c_int) -> c_int,
    get_state: unsafe extern "C" fn(P, *mut c_int, *mut c_int, u64) -> c_int,
    object_unref: unsafe extern "C" fn(P),
    mini_unref: unsafe extern "C" fn(P),
    caps_from_string: unsafe extern "C" fn(*const c_char) -> P,
    buffer_new_allocate: unsafe extern "C" fn(P, usize, P) -> P,
    buffer_fill: unsafe extern "C" fn(P, usize, *const c_void, usize) -> usize,
    buffer_map: unsafe extern "C" fn(P, *mut MapInfo, c_int) -> c_int,
    buffer_unmap: unsafe extern "C" fn(P, *mut MapInfo),
    sample_get_buffer: unsafe extern "C" fn(P) -> P,
    sample_get_caps: unsafe extern "C" fn(P) -> P,
    caps_get_structure: unsafe extern "C" fn(P, c_uint) -> P,
    structure_get_int: unsafe extern "C" fn(P, *const c_char, *mut c_int) -> c_int,
    query_position: unsafe extern "C" fn(P, c_int, *mut i64) -> c_int,
    set_object_arg: unsafe extern "C" fn(P, *const c_char, *const c_char),
    factory_find: unsafe extern "C" fn(*const c_char) -> P,
    get_bus: unsafe extern "C" fn(P) -> P,
    bus_pop_filtered: unsafe extern "C" fn(P, c_int) -> P,
    parse_error: unsafe extern "C" fn(P, *mut *mut GError, *mut *mut c_char),
    plugin_load_by_name: unsafe extern "C" fn(*const c_char) -> P,
    error_free: unsafe extern "C" fn(*mut GError),
    free: unsafe extern "C" fn(P),
    src_push: unsafe extern "C" fn(P, P) -> c_int,
    src_set_caps: unsafe extern "C" fn(P, P),
    src_eos: unsafe extern "C" fn(P) -> c_int,
    sink_try_pull: unsafe extern "C" fn(P, u64) -> P,
    sink_is_eos: unsafe extern "C" fn(P) -> c_int,
}

// SAFETY: only function pointers, which any thread may call.
unsafe impl Send for Gst {}
// SAFETY: as above.
unsafe impl Sync for Gst {}

const NO_GSTREAMER: &str = "CoGgg needs GStreamer to play this on Linux, and it isn't installed";

fn gst() -> Result<&'static Gst, &'static str> {
    static GST: OnceLock<Option<Gst>> = OnceLock::new();
    GST.get_or_init(load).as_ref().ok_or(NO_GSTREAMER)
}

/// A function of a library.
///
/// # Safety
/// `T` has to be the function's type, as the library declares it.
unsafe fn sym<T: Copy>(lib: P, name: &str) -> Option<T> {
    assert_eq!(std::mem::size_of::<T>(), std::mem::size_of::<P>());
    let name = CString::new(name).ok()?;
    // SAFETY: a name that ends with a zero.
    let f = unsafe { dlsym(lib, name.as_ptr()) };
    // SAFETY: as the caller says.
    (!f.is_null()).then(|| unsafe { std::mem::transmute_copy::<P, T>(&f) })
}

fn load() -> Option<Gst> {
    if std::env::var_os("COGGG_NO_GSTREAMER").is_some() {
        return None;
    }
    let open = |name: &str| {
        let n = CString::new(name).ok()?;
        // SAFETY: a library by its name; GStreamer's run nothing on loading.
        let lib = unsafe { dlopen(n.as_ptr(), RTLD_NOW | RTLD_GLOBAL) };
        (!lib.is_null()).then_some(lib)
    };
    let core = open("libgstreamer-1.0.so.0")?;
    let app = open("libgstapp-1.0.so.0")?;
    macro_rules! find {
        ($lib:expr, $name:literal) => {
            // SAFETY: the field it goes to has the type that GStreamer's
            // headers declare for the function.
            match unsafe { sym($lib, $name) } {
                Some(f) => f,
                None => return None,
            }
        };
    }
    let init: unsafe extern "C" fn(*mut c_int, *mut P, *mut P) -> c_int =
        find!(core, "gst_init_check");
    // SAFETY: no arguments to read; errors are left to the decoders.
    if unsafe { init(null_mut(), null_mut(), null_mut()) } == 0 {
        return None;
    }
    Some(Gst {
        parse_launch: find!(core, "gst_parse_launch"),
        ref_sink: find!(core, "gst_object_ref_sink"),
        bin_get_by_name: find!(core, "gst_bin_get_by_name"),
        set_state: find!(core, "gst_element_set_state"),
        get_state: find!(core, "gst_element_get_state"),
        object_unref: find!(core, "gst_object_unref"),
        mini_unref: find!(core, "gst_mini_object_unref"),
        caps_from_string: find!(core, "gst_caps_from_string"),
        buffer_new_allocate: find!(core, "gst_buffer_new_allocate"),
        buffer_fill: find!(core, "gst_buffer_fill"),
        buffer_map: find!(core, "gst_buffer_map"),
        buffer_unmap: find!(core, "gst_buffer_unmap"),
        sample_get_buffer: find!(core, "gst_sample_get_buffer"),
        sample_get_caps: find!(core, "gst_sample_get_caps"),
        caps_get_structure: find!(core, "gst_caps_get_structure"),
        structure_get_int: find!(core, "gst_structure_get_int"),
        query_position: find!(core, "gst_element_query_position"),
        set_object_arg: find!(core, "gst_util_set_object_arg"),
        factory_find: find!(core, "gst_element_factory_find"),
        get_bus: find!(core, "gst_element_get_bus"),
        bus_pop_filtered: find!(core, "gst_bus_pop_filtered"),
        parse_error: find!(core, "gst_message_parse_error"),
        plugin_load_by_name: find!(core, "gst_plugin_load_by_name"),
        error_free: find!(core, "g_error_free"),
        free: find!(core, "g_free"),
        src_push: find!(app, "gst_app_src_push_buffer"),
        src_set_caps: find!(app, "gst_app_src_set_caps"),
        src_eos: find!(app, "gst_app_src_end_of_stream"),
        sink_try_pull: find!(app, "gst_app_sink_try_pull_sample"),
        sink_is_eos: find!(app, "gst_app_sink_is_eos"),
    })
}

/// The plugins CoGgg may want: loaded before the sandbox closes, which lets
/// no file be opened afterwards.
const PLUGINS: &[&str] = &[
    "coreelements",
    "app",
    "videoconvertscale",
    "videoconvert",
    "videoscale",
    "audioconvert",
    "audioresample",
    "autodetect",
    "pulseaudio",
    "pipewire",
    "alsa",
    "libav",
    "vpx",
    "opus",
    "dav1d",
    "rsdav1d",
    "aom",
    "openh264",
    "de265",
    "flac",
    "mpg123",
    "audioparsersbad",
    "audioparsers",
    "videoparsersbad",
    "faad",
    "fdkaac",
];

pub fn prepare() {
    let Ok(g) = gst() else { return };
    load_plugins(g, PLUGINS);
    // The loudspeaker is opened now, while that can be done.
    let _ = mixer();
}

fn load_plugins(g: &Gst, names: &[&str]) {
    for name in names {
        let Ok(n) = CString::new(*name) else { continue };
        // SAFETY: a plugin by its name, or null if there is none.
        let p = unsafe { (g.plugin_load_by_name)(n.as_ptr()) };
        if !p.is_null() {
            // SAFETY: the reference the call gave.
            unsafe { (g.object_unref)(p) };
        }
    }
}

fn have(g: &Gst, element: &str) -> bool {
    let name = element.split(' ').next().unwrap_or("");
    let Ok(n) = CString::new(name) else {
        return false;
    };
    // SAFETY: a factory by its name, or null.
    let f = unsafe { (g.factory_find)(n.as_ptr()) };
    if f.is_null() {
        return false;
    }
    // SAFETY: the reference the call gave.
    unsafe { (g.object_unref)(f) };
    true
}

/// The elements that unpack `c`, of those this computer has; the first one
/// that is there in full.
fn chain(g: &Gst, c: Codec) -> Option<&'static str> {
    let options: &[&str] = match c {
        Codec::H264 => &["avdec_h264", "h264parse ! openh264dec"],
        Codec::H265 => &["avdec_h265", "h265parse ! libde265dec"],
        Codec::Vp8 => &["vp8dec", "avdec_vp8"],
        Codec::Vp9 => &["vp9dec", "avdec_vp9"],
        Codec::Av1 => &["av1parse ! dav1ddec", "dav1ddec", "av1dec", "avdec_av1"],
        Codec::Aac => &["avdec_aac", "faad", "fdkaacdec"],
        Codec::Mp3 => &[
            "mpegaudioparse ! mpg123audiodec",
            "mpegaudioparse ! avdec_mp3",
        ],
        Codec::Opus => &["opusdec", "avdec_opus"],
        Codec::Flac => &["flacdec", "avdec_flac"],
        Codec::Vorbis | Codec::Pcm(_) => return None,
    };
    options
        .iter()
        .find(|o| o.split(" ! ").all(|e| have(g, e)))
        .copied()
}

pub fn missing() -> Option<&'static str> {
    gst().err().map(|_| {
        "CoGgg plays films on Linux with GStreamer, which isn't installed: \
         install GStreamer with its good plugins and libav"
    })
}

pub fn can(c: Codec, _: &[u8]) -> bool {
    gst().is_ok_and(|g| chain(g, c).is_some())
}

fn hex(b: &[u8]) -> String {
    b.iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

/// What `appsrc` says it gives, as GStreamer writes kinds of data.
fn caps_of(t: &Track) -> Result<String, String> {
    let config = |name: &str| match t.config.is_empty() {
        true => String::new(),
        false => format!(",{name}=(buffer){}", hex(&t.config)),
    };
    let caps = match (&t.kind, t.codec) {
        (Kind::Video { width, height, .. }, c) => {
            let size = format!(",width={width},height={height}");
            match c {
                Codec::H264 => format!(
                    "video/x-h264,stream-format=avc,alignment=au{size}{}",
                    config("codec_data")
                ),
                Codec::H265 => format!(
                    "video/x-h265,stream-format=hvc1,alignment=au{size}{}",
                    config("codec_data")
                ),
                Codec::Vp8 => format!("video/x-vp8{size}"),
                Codec::Vp9 => format!("video/x-vp9{size}"),
                Codec::Av1 => format!(
                    "video/x-av1,stream-format=obu-stream,alignment=tu{size}{}",
                    config("codec_data")
                ),
                _ => return Err("not a kind of pictures".into()),
            }
        }
        (Kind::Audio { rate, channels }, c) => {
            let plain = format!(",rate={rate},channels={channels}");
            match c {
                Codec::Aac if t.config.is_empty() => {
                    format!("audio/mpeg,mpegversion=4,stream-format=adts{plain}")
                }
                Codec::Aac => format!(
                    "audio/mpeg,mpegversion=4,stream-format=raw{plain}{}",
                    config("codec_data")
                ),
                Codec::Mp3 => format!("audio/mpeg,mpegversion=1,layer=3{plain}"),
                Codec::Opus => {
                    // What the header says, the header itself, and comments
                    // that say nothing.
                    let h = &t.config;
                    let family = h.get(18).copied().unwrap_or(0);
                    let mut caps = format!(
                        "audio/x-opus,channel-mapping-family={family},channels={channels},rate=48000"
                    );
                    if let (true, Some(&[streams, coupled]), Some(map)) = (
                        family > 0,
                        h.get(19..21),
                        h.get(21..21 + usize::from(*channels)),
                    ) {
                        let map: Vec<String> = map.iter().map(u8::to_string).collect();
                        let _ = write!(
                            caps,
                            ",stream-count={streams},coupled-count={coupled},\
                             channel-mapping=(int)<{}>",
                            map.join(",")
                        );
                    }
                    let tags = b"OpusTags\0\0\0\0\0\0\0\0";
                    let _ = write!(caps, ",streamheader=(buffer)<{},{}>", hex(h), hex(tags));
                    caps
                }
                // The marker and STREAMINFO, as a stream of FLAC begins.
                Codec::Flac => format!(
                    "audio/x-flac,framed=true{plain},streamheader=(buffer)<664c6143,80000022{}>",
                    hex(&t.config)
                ),
                _ => return Err("not a kind of sound".into()),
            }
        }
    };
    Ok(caps)
}

/// Which loudspeakers sound with more than two channels: as WAV files have
/// it.
fn channel_mask(channels: u16) -> &'static str {
    match channels {
        3 => ",channel-mask=(bitmask)0x7",
        4 => ",channel-mask=(bitmask)0x33",
        5 => ",channel-mask=(bitmask)0x37",
        6 => ",channel-mask=(bitmask)0x3f",
        7 => ",channel-mask=(bitmask)0x13f",
        8 => ",channel-mask=(bitmask)0x63f",
        _ => "",
    }
}

// ------------------------------------------------------------- pipelines

/// A pipeline from `appsrc` (`src`) to `appsink` (`sink`), and maybe a
/// `capsfilter` named `size`.
struct Pipe {
    g: &'static Gst,
    pipe: P,
    src: P,
    sink: P,
    size: P,
    bus: P,
}

// SAFETY: GStreamer's objects may be used from any thread, and at the same
// time: they lock what they have to.
unsafe impl Send for Pipe {}
// SAFETY: as above.
unsafe impl Sync for Pipe {}

struct Sample {
    pts: Option<i64>,
    width: u32,
    height: u32,
    bytes: Vec<u8>,
}

fn text(g: &Gst, e: *mut GError) -> String {
    if e.is_null() {
        return "GStreamer can't".into();
    }
    // SAFETY: an error GStreamer made, with its message, which is freed
    // after it is read.
    unsafe {
        let m = (*e).message;
        let s = if m.is_null() {
            String::new()
        } else {
            CStr::from_ptr(m).to_string_lossy().into_owned()
        };
        (g.error_free)(e);
        s
    }
}

impl Pipe {
    fn new(description: &str, caps: Option<&str>, state: c_int) -> Result<Pipe, String> {
        let g = gst()?;
        let d = CString::new(description).map_err(|e| e.to_string())?;
        let mut e = null_mut();
        // SAFETY: the description lives across the call. The pipeline is
        // ours to keep (`ref_sink`) and to give back (`drop`).
        let pipe = unsafe { (g.parse_launch)(d.as_ptr(), &mut e) };
        if pipe.is_null() {
            return Err(text(g, e));
        }
        if !e.is_null() {
            // Something was missing but the pipeline was made anyway.
            let why = text(g, e);
            // SAFETY: as above.
            unsafe { (g.object_unref)((g.ref_sink)(pipe)) };
            return Err(why);
        }
        // SAFETY: as above; the names are those in the description.
        let p = unsafe {
            let pipe = (g.ref_sink)(pipe);
            Pipe {
                g,
                pipe,
                src: (g.bin_get_by_name)(pipe, c"src".as_ptr()),
                sink: (g.bin_get_by_name)(pipe, c"sink".as_ptr()),
                size: (g.bin_get_by_name)(pipe, c"size".as_ptr()),
                bus: (g.get_bus)(pipe),
            }
        };
        if p.src.is_null() {
            return Err("a pipeline without its source".into());
        }
        if let Some(caps) = caps {
            let c = CString::new(caps).map_err(|e| e.to_string())?;
            // SAFETY: the caps are made, given to the source, and let go.
            unsafe {
                let caps = (g.caps_from_string)(c.as_ptr());
                if caps.is_null() {
                    return Err(format!("GStreamer doesn't understand {caps:?}"));
                }
                (g.src_set_caps)(p.src, caps);
                (g.mini_unref)(caps);
            }
        }
        // SAFETY: a pipeline of ours.
        if unsafe { (g.set_state)(p.pipe, state) } == CHANGE_FAILURE {
            return Err(p.failed().unwrap_or_else(|| "GStreamer can't start".into()));
        }
        Ok(p)
    }

    /// What went wrong in the pipeline, if anything did.
    fn failed(&self) -> Option<String> {
        if self.bus.is_null() {
            return None;
        }
        // SAFETY: the bus is ours; the message is read and let go.
        unsafe {
            let m = (self.g.bus_pop_filtered)(self.bus, MESSAGE_ERROR);
            if m.is_null() {
                return None;
            }
            let (mut e, mut debug) = (null_mut(), null_mut());
            (self.g.parse_error)(m, &mut e, &mut debug);
            if !debug.is_null() {
                (self.g.free)(debug.cast());
            }
            (self.g.mini_unref)(m);
            Some(text(self.g, e))
        }
    }

    fn push(&self, bytes: &[u8], pts: Option<i64>) -> Result<(), String> {
        let g = self.g;
        // SAFETY: a buffer with room for the bytes, which are copied into it;
        // the source takes it over.
        let r = unsafe {
            let b = (g.buffer_new_allocate)(null_mut(), bytes.len(), null_mut());
            if b.is_null() {
                return Err("no memory for a buffer".into());
            }
            (g.buffer_fill)(b, 0, bytes.as_ptr().cast(), bytes.len());
            let times = b.cast::<u8>().add(PTS_AT).cast::<u64>();
            // PTS, then DTS.
            times.write(pts.map_or(NO_TIME, |t| t.max(0) as u64 * 1000));
            times.add(1).write(NO_TIME);
            (g.src_push)(self.src, b)
        };
        match r {
            0 => Ok(()),
            r => Err(self
                .failed()
                .unwrap_or_else(|| format!("GStreamer took nothing more ({r})"))),
        }
    }

    fn end(&self) {
        // SAFETY: the source is ours.
        unsafe { (self.g.src_eos)(self.src) };
    }

    fn is_over(&self) -> bool {
        // SAFETY: the sink is ours.
        !self.sink.is_null() && unsafe { (self.g.sink_is_eos)(self.sink) } != 0
    }

    fn pull(&self, wait: Duration) -> Option<Sample> {
        if self.sink.is_null() {
            return None;
        }
        let g = self.g;
        // SAFETY: what the sink gives is ours until it is let go; the
        // buffer and caps belong to the sample, and the buffer is read while
        // it is mapped.
        unsafe {
            let s = (g.sink_try_pull)(self.sink, wait.as_nanos() as u64);
            if s.is_null() {
                return None;
            }
            let b = (g.sample_get_buffer)(s);
            let caps = (g.sample_get_caps)(s);
            let (mut width, mut height) = (0, 0);
            if !caps.is_null() {
                let st = (g.caps_get_structure)(caps, 0);
                if !st.is_null() {
                    (g.structure_get_int)(st, c"width".as_ptr(), &mut width);
                    (g.structure_get_int)(st, c"height".as_ptr(), &mut height);
                }
            }
            let mut out = Sample {
                pts: None,
                width: width.max(0) as u32,
                height: height.max(0) as u32,
                bytes: Vec::new(),
            };
            if !b.is_null() {
                let pts = b.cast::<u8>().add(PTS_AT).cast::<u64>().read();
                out.pts = (pts != NO_TIME).then_some((pts / 1000) as i64);
                let mut info: MapInfo = std::mem::zeroed();
                if (g.buffer_map)(b, &mut info, MAP_READ) != 0 {
                    if !info.data.is_null() {
                        out.bytes = std::slice::from_raw_parts(info.data, info.size).to_vec();
                    }
                    (g.buffer_unmap)(b, &mut info);
                }
            }
            (g.mini_unref)(s);
            Some(out)
        }
    }

    fn set(&self, element: P, name: &CStr, value: &str) {
        let Ok(v) = CString::new(value) else { return };
        if !element.is_null() {
            // SAFETY: an element of ours, a property of it, and a value
            // that GStreamer reads from text.
            unsafe { (self.g.set_object_arg)(element, name.as_ptr(), v.as_ptr()) };
        }
    }

    fn state(&self, state: c_int) {
        // SAFETY: a pipeline of ours.
        unsafe { (self.g.set_state)(self.pipe, state) };
    }

    /// The time it has played up to, in nanoseconds.
    fn position(&self) -> Option<i64> {
        let mut at = 0;
        // SAFETY: a pipeline of ours, and a number to write to.
        let ok = unsafe { (self.g.query_position)(self.pipe, FORMAT_TIME, &mut at) };
        (ok != 0 && at >= 0).then_some(at)
    }

    /// Wait until a change of state is done, at most `wait`.
    fn settle(&self, wait: Duration) -> bool {
        let (mut now, mut pending) = (0, 0);
        // SAFETY: as above.
        let r = unsafe {
            (self.g.get_state)(self.pipe, &mut now, &mut pending, wait.as_nanos() as u64)
        };
        r != CHANGE_FAILURE
    }
}

impl Drop for Pipe {
    fn drop(&mut self) {
        let g = self.g;
        // SAFETY: all of these are ours and not used afterwards.
        unsafe {
            (g.set_state)(self.pipe, STATE_NULL);
            for o in [self.src, self.sink, self.size, self.bus] {
                if !o.is_null() {
                    (g.object_unref)(o);
                }
            }
            (g.object_unref)(self.pipe);
        }
    }
}

// ---------------------------------------------------------------- pictures

/// Pictures waiting in the decoder that make it wait for them.
const MANY: usize = 8;

struct Video {
    description: String,
    caps: String,
    pipe: Pipe,
    size: Option<(u32, u32)>,
    turned: u16,
    /// What was given and hasn't come out yet: its time, and whether it is
    /// shown.
    inside: VecDeque<(i64, bool)>,
}

fn wanted(size: Option<(u32, u32)>, turned: u16) -> String {
    let mut caps = "video/x-raw,format=RGBA,pixel-aspect-ratio=1/1".to_string();
    if let Some((w, h)) = size {
        let (w, h) = if matches!(turned, 90 | 270) {
            (h, w)
        } else {
            (w, h)
        };
        let _ = write!(caps, ",width={w},height={h}");
    }
    caps
}

pub fn pictures(track: &Track) -> Result<Box<dyn Pictures>, String> {
    let g = gst()?;
    let Kind::Video { turned, .. } = track.kind else {
        return Err("not a track with pictures".into());
    };
    let chain = chain(g, track.codec).ok_or("GStreamer has no decoder for these pictures")?;
    let description = format!(
        "appsrc name=src format=time ! {chain} ! videoconvert ! videoscale ! \
         capsfilter name=size caps={} ! appsink name=sink sync=false",
        wanted(None, turned)
    );
    let caps = caps_of(track)?;
    let pipe = Pipe::new(&description, Some(&caps), STATE_PLAYING)?;
    Ok(Box::new(Video {
        description,
        caps,
        pipe,
        size: None,
        turned,
        inside: VecDeque::new(),
    }))
}

impl Video {
    fn take(&mut self, s: Sample, out: &mut Vec<Picture>) {
        let Some(pts) = s.pts else { return };
        // Decoders give pictures in the order they are shown: none of those
        // before this one comes any more.
        let mut shown = true;
        while let Some(i) = self.inside.front().copied().filter(|i| i.0 <= pts) {
            if i.0 == pts {
                shown = i.1;
            }
            self.inside.pop_front();
        }
        let (w, h) = (s.width as usize, s.height as usize);
        if !shown || w == 0 || h == 0 || s.bytes.len() < w * h * 4 {
            return;
        }
        // Rows may be longer than their pixels.
        let row = s.bytes.len() / h;
        let mut pixels = Vec::with_capacity(w * h * 4);
        for y in 0..h {
            pixels.extend_from_slice(&s.bytes[y * row..y * row + w * 4]);
        }
        let mut p = Picture {
            pts,
            width: s.width,
            height: s.height,
            pixels,
        };
        super::turn(&mut p, self.turned);
        out.push(p);
    }

    fn collect(&mut self, out: &mut Vec<Picture>) -> Result<(), String> {
        loop {
            let wait = match self.inside.len() > MANY {
                true => Duration::from_millis(200),
                false => Duration::ZERO,
            };
            match self.pipe.pull(wait) {
                Some(s) => self.take(s, out),
                None if wait > Duration::ZERO => {
                    // The decoder keeps them: they won't come.
                    self.inside.pop_front();
                }
                None => break,
            }
        }
        match self.pipe.failed() {
            Some(why) => Err(why),
            None => Ok(()),
        }
    }

    fn begin(&mut self) -> Result<(), String> {
        let d = self.description.replacen(
            &wanted(None, self.turned),
            &wanted(self.size, self.turned),
            1,
        );
        self.pipe = Pipe::new(&d, Some(&self.caps), STATE_PLAYING)?;
        self.inside.clear();
        Ok(())
    }
}

impl Pictures for Video {
    fn feed(
        &mut self,
        bytes: &[u8],
        pts: i64,
        shown: bool,
        out: &mut Vec<Picture>,
    ) -> Result<(), String> {
        if bytes.is_empty() {
            return Ok(());
        }
        self.pipe.push(bytes, Some(pts))?;
        let at = self.inside.partition_point(|i| i.0 <= pts);
        self.inside.insert(at, (pts, shown));
        self.collect(out)
    }

    fn scale(&mut self, width: u32, height: u32) {
        let size = Some((width, height)).filter(|s| s.0 > 0 && s.1 > 0);
        if size != self.size {
            self.size = size;
            let caps = wanted(size, self.turned);
            self.pipe.set(self.pipe.size, c"caps", &caps);
        }
    }

    fn reset(&mut self) {
        let _ = self.begin();
    }

    fn holds(&self) -> Option<i64> {
        self.inside.front().map(|i| i.0)
    }

    fn finish(&mut self, out: &mut Vec<Picture>) {
        self.pipe.end();
        let until = Instant::now() + Duration::from_secs(2);
        while !self.pipe.is_over() && Instant::now() < until {
            if let Some(s) = self.pipe.pull(Duration::from_millis(100)) {
                self.take(s, out);
            }
        }
        self.inside.clear();
    }
}

// ------------------------------------------------------------------- sound

struct Audio {
    description: String,
    caps: String,
    pipe: Pipe,
    /// Packets given that nothing came out for yet.
    owed: usize,
}

pub fn sounds(track: &Track) -> Result<Box<dyn Sounds>, String> {
    let g = gst()?;
    let Kind::Audio { rate, channels } = track.kind else {
        return Err("not a track with sound".into());
    };
    let chain = chain(g, track.codec).ok_or("GStreamer has no decoder for this sound")?;
    let description = format!(
        "appsrc name=src format=time ! {chain} ! audioconvert ! audioresample ! \
         audio/x-raw,format=F32LE,layout=interleaved,rate={rate},channels={channels}{} ! \
         appsink name=sink sync=false",
        channel_mask(channels)
    );
    let caps = caps_of(track)?;
    Ok(Box::new(Audio {
        pipe: Pipe::new(&description, Some(&caps), STATE_PLAYING)?,
        description,
        caps,
        owed: 0,
    }))
}

impl Sounds for Audio {
    fn feed(&mut self, bytes: &[u8], out: &mut Vec<f32>) -> Result<(), String> {
        if bytes.is_empty() {
            return Ok(());
        }
        self.pipe.push(bytes, None)?;
        self.owed += 1;
        loop {
            // A decoder may be a packet or two behind; more, and it is
            // waited for.
            let wait = match self.owed > 2 {
                true => Duration::from_millis(30),
                false => Duration::ZERO,
            };
            let Some(s) = self.pipe.pull(wait) else {
                if wait > Duration::ZERO {
                    self.owed -= 1;
                    continue;
                }
                break;
            };
            self.owed = self.owed.saturating_sub(1);
            let (values, _) = s.bytes.as_chunks::<4>();
            out.extend(values.iter().map(|v| f32::from_le_bytes(*v)));
        }
        match self.pipe.failed() {
            Some(why) => Err(why),
            None => Ok(()),
        }
    }

    fn reset(&mut self) {
        if let Ok(p) = Pipe::new(&self.description, Some(&self.caps), STATE_PLAYING) {
            self.pipe = p;
            self.owed = 0;
        }
    }
}

// ------------------------------------------------------------- loudspeaker

/// The sound server, through a pipeline that is fed in the mixer's order.
struct Server(Pipe);

impl Output for Server {
    fn heard(&self) -> u64 {
        let ns = self.0.position().unwrap_or(0);
        (ns as u128 * u128::from(RATE) / 1_000_000_000) as u64
    }

    fn give(&self, values: &[[f32; 2]], at: u64) -> Result<(), String> {
        let bytes: Vec<u8> = values
            .iter()
            .flatten()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        let pts = at as i64 * 1_000_000 / i64::from(RATE);
        self.0.push(&bytes, Some(pts))
    }

    fn play(&self, on: bool) {
        self.0.state(if on { STATE_PLAYING } else { STATE_PAUSED });
    }
}

fn mixer() -> Option<&'static Mixer> {
    static MIXER: OnceLock<Option<Mixer>> = OnceLock::new();
    MIXER
        .get_or_init(|| {
            let caps =
                format!("audio/x-raw,format=F32LE,layout=interleaved,rate={RATE},channels=2");
            // A small buffer, so that the mixer need not be far ahead: a
            // sound server starts only once it has as much as that.
            let g = gst().ok()?;
            let sink = [
                "pulsesink buffer-time=50000 latency-time=10000",
                "pipewiresink",
                "alsasink buffer-time=50000 latency-time=10000",
                "autoaudiosink",
            ]
            .into_iter()
            .find(|s| have(g, s))?;
            let d = format!(
                "appsrc name=src format=time ! audioconvert ! audioresample ! {sink} name=out"
            );
            let pipe = Pipe::new(&d, Some(&caps), STATE_PAUSED).ok()?;
            // Opening the sound device may take a moment; it has to be done
            // now. It is done once the first moments are there, so it gets
            // a little silence.
            let out = Server(pipe);
            let silence = [[0.0; 2]; RATE as usize / 100];
            out.give(&silence, 0).ok()?;
            out.0.settle(Duration::from_secs(2));
            if out.0.failed().is_some() {
                return None;
            }
            Some(Mixer::new(Box::new(out), silence.len() as u64))
        })
        .as_ref()
}

pub fn speaker(rate: u32, channels: u16) -> Result<Box<dyn Speaker>, String> {
    gst()?;
    let mixer = mixer().ok_or("there is no loudspeaker")?;
    Ok(mixer.speaker(rate, channels))
}

// -------------------------------------------------------------- microphone

struct Ear(Pipe);

/// Where microphones come from, the usual one first.
const EARS: &[(&str, &str)] = &[
    ("pulsesrc", " buffer-time=40000 latency-time=10000"),
    ("pipewiresrc", ""),
    ("alsasrc", " buffer-time=40000 latency-time=10000"),
];

pub fn microphone() -> Result<Box<dyn Microphone>, String> {
    let g =
        gst().map_err(|_| "CoGgg needs GStreamer for the microphone, and it isn't installed")?;
    load_plugins(
        g,
        &[
            "coreelements",
            "app",
            "audioconvert",
            "audioresample",
            "pulseaudio",
            "pipewire",
            "alsa",
        ],
    );
    let mut why = "there is no microphone".to_string();
    for (source, more) in EARS {
        if !have(g, source) {
            continue;
        }
        let d = format!(
            "{source} name=src{more} ! audioconvert ! audioresample ! \
             audio/x-raw,format=F32LE,rate=48000,channels=1,layout=interleaved ! \
             appsink name=sink sync=false max-buffers=100 drop=true"
        );
        let opened = Pipe::new(&d, None, STATE_PLAYING);
        match opened {
            Ok(p) if p.settle(Duration::from_secs(3)) => return Ok(Box::new(Ear(p))),
            Ok(p) => why = p.failed().unwrap_or(why),
            Err(e) => why = e,
        }
    }
    Err(why)
}

impl Microphone for Ear {
    fn take(&mut self, wait: Duration, out: &mut Vec<f32>) -> Result<(), String> {
        let mut wait = wait;
        while let Some(s) = self.0.pull(wait) {
            let one = |c: &[u8; 4]| f32::from_ne_bytes(*c);
            out.extend(s.bytes.as_chunks().0.iter().map(one));
            wait = Duration::ZERO;
        }
        match self.0.failed() {
            Some(why) => Err(why),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_gstreamer_is_given_looks_right() {
        let t = Track {
            id: 1,
            kind: Kind::Video {
                width: 320,
                height: 180,
                turned: 0,
            },
            codec: Codec::H264,
            config: vec![1, 0x42, 0xc0],
            language: String::new(),
            label: String::new(),
            prefix: Vec::new(),
        };
        assert_eq!(
            caps_of(&t).unwrap(),
            "video/x-h264,stream-format=avc,alignment=au,width=320,height=180,\
             codec_data=(buffer)0142c0"
        );
        assert_eq!(
            wanted(Some((100, 50)), 90),
            "video/x-raw,format=RGBA,pixel-aspect-ratio=1/1,width=50,height=100"
        );
        assert_eq!(std::mem::size_of::<MapInfo>(), 104);
    }
}
