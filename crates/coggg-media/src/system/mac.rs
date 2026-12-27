//! macOS: VideoToolbox for pictures, AudioToolbox for sound.

use super::{Microphone, Picture, Pictures, Sounds, Speaker};
use crate::film::{Codec, Kind, Track};
use std::collections::VecDeque;
use std::ffi::{c_char, c_void, CString};
use std::ptr::{null, null_mut};
use std::sync::{Arc, Mutex, Once};

type Ref = *const c_void;
type Status = i32;

#[repr(C)]
#[derive(Clone, Copy)]
struct Time {
    value: i64,
    scale: i32,
    flags: u32,
    epoch: i64,
}

impl Time {
    const NONE: Time = Time {
        value: 0,
        scale: 0,
        flags: 0,
        epoch: 0,
    };

    fn micros(value: i64) -> Time {
        Time {
            value,
            scale: 1_000_000,
            flags: 1,
            epoch: 0,
        }
    }
}

#[repr(C)]
struct Timing {
    length: Time,
    pts: Time,
    dts: Time,
}

type OnPicture = extern "C" fn(*mut c_void, *mut c_void, Status, u32, Ref, Time, Time);

#[repr(C)]
struct PictureCall {
    call: OnPicture,
    with: *mut c_void,
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    static kCFTypeDictionaryKeyCallBacks: c_void;
    static kCFTypeDictionaryValueCallBacks: c_void;
    fn CFRelease(r: Ref);
    fn CFBundleGetMainBundle() -> Ref;
    fn CFDataCreate(a: Ref, bytes: *const u8, n: isize) -> Ref;
    fn CFNumberCreate(a: Ref, kind: isize, value: *const c_void) -> Ref;
    fn CFStringCreateWithCString(a: Ref, s: *const c_char, encoding: u32) -> Ref;
    fn CFDictionaryCreate(
        a: Ref,
        keys: *const Ref,
        values: *const Ref,
        n: isize,
        on_keys: *const c_void,
        on_values: *const c_void,
    ) -> Ref;
}

#[link(name = "CoreMedia", kind = "framework")]
extern "C" {
    fn CMVideoFormatDescriptionCreate(
        a: Ref,
        codec: u32,
        width: i32,
        height: i32,
        extensions: Ref,
        out: *mut Ref,
    ) -> Status;
    fn CMBlockBufferCreateWithMemoryBlock(
        a: Ref,
        block: *mut c_void,
        n: usize,
        block_allocator: Ref,
        source: *const c_void,
        from: usize,
        len: usize,
        flags: u32,
        out: *mut Ref,
    ) -> Status;
    fn CMBlockBufferReplaceDataBytes(
        from: *const c_void,
        block: Ref,
        at: usize,
        len: usize,
    ) -> Status;
    fn CMSampleBufferCreateReady(
        a: Ref,
        data: Ref,
        format: Ref,
        samples: isize,
        timings: isize,
        timing: *const Timing,
        sizes: isize,
        size: *const usize,
        out: *mut Ref,
    ) -> Status;
}

#[link(name = "CoreVideo", kind = "framework")]
extern "C" {
    fn CVPixelBufferLockBaseAddress(b: Ref, flags: u64) -> i32;
    fn CVPixelBufferUnlockBaseAddress(b: Ref, flags: u64) -> i32;
    fn CVPixelBufferGetBaseAddress(b: Ref) -> *const u8;
    fn CVPixelBufferGetBytesPerRow(b: Ref) -> usize;
    fn CVPixelBufferGetWidth(b: Ref) -> usize;
    fn CVPixelBufferGetHeight(b: Ref) -> usize;
}

#[link(name = "VideoToolbox", kind = "framework")]
extern "C" {
    fn VTDecompressionSessionCreate(
        a: Ref,
        format: Ref,
        decoder: Ref,
        pictures: Ref,
        call: *const PictureCall,
        out: *mut Ref,
    ) -> Status;
    fn VTDecompressionSessionDecodeFrame(
        session: Ref,
        sample: Ref,
        flags: u32,
        with: *mut c_void,
        info: *mut u32,
    ) -> Status;
    fn VTDecompressionSessionWaitForAsynchronousFrames(session: Ref) -> Status;
    fn VTDecompressionSessionInvalidate(session: Ref);
    fn VTIsHardwareDecodeSupported(codec: u32) -> u8;
    fn VTRegisterSupplementalVideoDecoderIfAvailable(codec: u32);
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Stream {
    rate: f64,
    format: u32,
    flags: u32,
    packet_bytes: u32,
    packet_frames: u32,
    frame_bytes: u32,
    channels: u32,
    bits: u32,
    reserved: u32,
}

/// A list with one buffer, which begins at a multiple of 8 bytes.
#[repr(C)]
struct Buffers {
    n: u32,
    one: Buffer,
}

#[repr(C)]
struct Buffer {
    channels: u32,
    size: u32,
    data: *mut c_void,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct PacketInfo {
    at: i64,
    frames: u32,
    size: u32,
}

#[repr(C)]
struct QueueBuffer {
    capacity: u32,
    data: *mut c_void,
    size: u32,
    with: *mut c_void,
    packets: u32,
    infos: *mut c_void,
    n: u32,
}

#[repr(C)]
#[derive(Default)]
struct QueueTime {
    moment: f64,
    host: u64,
    rate: f64,
    clock: u64,
    smpte: [u32; 6],
    flags: u32,
    reserved: u32,
}

type OnInput =
    extern "C" fn(Ref, *mut u32, *mut Buffers, *mut *const PacketInfo, *mut c_void) -> Status;
type OnHeard =
    extern "C" fn(*mut c_void, Ref, *mut QueueBuffer, *const c_void, u32, *const PacketInfo);
type OnQueue = extern "C" fn(*mut c_void, Ref, *mut QueueBuffer);

#[link(name = "AudioToolbox", kind = "framework")]
extern "C" {
    fn AudioConverterNew(from: *const Stream, to: *const Stream, out: *mut Ref) -> Status;
    fn AudioConverterDispose(c: Ref) -> Status;
    fn AudioConverterReset(c: Ref) -> Status;
    fn AudioConverterSetProperty(c: Ref, what: u32, n: u32, data: *const c_void) -> Status;
    fn AudioConverterFillComplexBuffer(
        c: Ref,
        input: OnInput,
        with: *mut c_void,
        packets: *mut u32,
        out: *mut Buffers,
        infos: *mut PacketInfo,
    ) -> Status;
    fn AudioQueueNewOutput(
        format: *const Stream,
        call: OnQueue,
        with: *mut c_void,
        run_loop: Ref,
        mode: Ref,
        flags: u32,
        out: *mut Ref,
    ) -> Status;
    fn AudioQueueNewInput(
        format: *const Stream,
        on: OnHeard,
        with: *mut c_void,
        run_loop: Ref,
        mode: Ref,
        flags: u32,
        out: *mut Ref,
    ) -> Status;
    fn AudioQueueDispose(q: Ref, now: u8) -> Status;
    fn AudioQueueAllocateBuffer(q: Ref, n: u32, out: *mut *mut QueueBuffer) -> Status;
    fn AudioQueueEnqueueBuffer(q: Ref, b: *mut QueueBuffer, n: u32, infos: Ref) -> Status;
    fn AudioQueueStart(q: Ref, at: Ref) -> Status;
    fn AudioQueuePause(q: Ref) -> Status;
    fn AudioQueueSetParameter(q: Ref, what: u32, value: f32) -> Status;
    fn AudioQueueSetProperty(q: Ref, what: u32, data: *const c_void, n: u32) -> Status;
    fn AudioQueueGetCurrentTime(q: Ref, line: Ref, out: *mut QueueTime, jump: *mut u8) -> Status;
}

const fn name(n: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*n)
}

/// Something of CoreFoundation that is given back in the end.
struct Own(Ref);

impl Drop for Own {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: it came from a function whose name has `Create` in it.
            unsafe { CFRelease(self.0) };
        }
    }
}

fn text(s: &str) -> Own {
    let s = CString::new(s).unwrap_or_default();
    // SAFETY: a C string; 0x08000100 is UTF-8.
    Own(unsafe { CFStringCreateWithCString(null(), s.as_ptr(), 0x0800_0100) })
}

fn whole(v: i32) -> Own {
    // SAFETY: 3 is a number of 32 bits, which `v` is.
    Own(unsafe { CFNumberCreate(null(), 3, (&raw const v).cast()) })
}

fn data(b: &[u8]) -> Own {
    // SAFETY: the bytes are copied.
    Own(unsafe { CFDataCreate(null(), b.as_ptr(), b.len() as isize) })
}

fn dictionary(items: &[(&str, &Own)]) -> Own {
    let names: Vec<Own> = items.iter().map(|i| text(i.0)).collect();
    let keys: Vec<Ref> = names.iter().map(|n| n.0).collect();
    let values: Vec<Ref> = items.iter().map(|i| i.1 .0).collect();
    // SAFETY: as many keys as values; the dictionary holds on to them.
    Own(unsafe {
        CFDictionaryCreate(
            null(),
            keys.as_ptr(),
            values.as_ptr(),
            keys.len() as isize,
            &raw const kCFTypeDictionaryKeyCallBacks,
            &raw const kCFTypeDictionaryValueCallBacks,
        )
    })
}

fn code(c: Codec) -> Option<u32> {
    Some(match c {
        Codec::H264 => name(b"avc1"),
        Codec::H265 => name(b"hvc1"),
        Codec::Vp9 => name(b"vp09"),
        Codec::Av1 => name(b"av01"),
        Codec::Aac => name(b"aac "),
        Codec::Mp3 => name(b".mp3"),
        Codec::Opus => name(b"opus"),
        Codec::Flac => name(b"flac"),
        Codec::Vp8 | Codec::Vorbis | Codec::Pcm(_) => return None,
    })
}

/// Decoders that macOS has, but only gives to those who ask for them.
fn ask_for_more() {
    static ONCE: Once = Once::new();
    // SAFETY: plain calls with the codes of codecs.
    ONCE.call_once(|| unsafe {
        VTRegisterSupplementalVideoDecoderIfAvailable(name(b"vp09"));
        VTRegisterSupplementalVideoDecoderIfAvailable(name(b"av01"));
    });
}

/// VideoToolbox asks which program it is in, and crashes if it can't look.
pub fn prepare() {
    // SAFETY: a plain call; what it finds is kept for later calls.
    unsafe { CFBundleGetMainBundle() };
}

pub fn can(c: Codec, _: &[u8]) -> bool {
    let Some(code) = code(c) else { return false };
    match c {
        Codec::Vp9 | Codec::Av1 => {
            ask_for_more();
            // SAFETY: a plain call.
            unsafe { VTIsHardwareDecodeSupported(code) != 0 }
        }
        _ => true,
    }
}

// ---------------------------------------------------------------- pictures

struct Video {
    format: Own,
    session: Ref,
    size: Option<(u32, u32)>,
    turned: u16,
    /// Where the callback puts pictures. In a box, as its address is known
    /// to the session.
    out: Box<Mutex<Vec<Picture>>>,
}

pub fn pictures(track: &Track) -> Result<Box<dyn Pictures>, String> {
    let Kind::Video {
        width,
        height,
        turned,
    } = track.kind
    else {
        return Err("not a track with pictures".into());
    };
    ask_for_more();
    let code = code(track.codec).ok_or("macOS has no decoder for these pictures")?;
    let atom = match track.codec {
        Codec::H264 => "avcC",
        Codec::H265 => "hvcC",
        Codec::Vp9 => "vpcC",
        _ => "av1C",
    };
    // WebM files say nothing about VP9: profile 0, level 5, 8 bits.
    let config = match (&track.config[..], track.codec) {
        ([], Codec::Vp9) => vec![1, 0, 0, 0, 0, 50, 0x82, 2, 2, 2, 0, 0],
        (c, _) => c.to_vec(),
    };
    let atoms = dictionary(&[(atom, &data(&config))]);
    let mut extensions = vec![("SampleDescriptionExtensionAtoms", &atoms)];
    // What colours mean, if the film itself doesn't say so: small ones are
    // like television before it had more lines.
    let old = (text("ITU_R_601_4"), text("ITU_R_709_2"), text("SMPTE_C"));
    if height < 720 && track.codec != Codec::Av1 {
        extensions.extend([
            ("CVImageBufferYCbCrMatrix", &old.0),
            ("CVImageBufferTransferFunction", &old.1),
            ("CVImageBufferColorPrimaries", &old.2),
        ]);
    }
    let extensions = dictionary(&extensions);
    let mut format = null();
    // SAFETY: the dictionary lives until after the call, which holds on to
    // what it needs.
    let r = unsafe {
        CMVideoFormatDescriptionCreate(
            null(),
            code,
            width as i32,
            height as i32,
            extensions.0,
            &mut format,
        )
    };
    if r != 0 || format.is_null() {
        return Err(format!("VideoToolbox doesn't know this format ({r})"));
    }
    let mut v = Video {
        format: Own(format),
        session: null(),
        size: None,
        turned,
        out: Box::default(),
    };
    v.begin()?;
    Ok(Box::new(v))
}

extern "C" fn on_picture(
    with: *mut c_void,
    pts: *mut c_void,
    status: Status,
    _: u32,
    image: Ref,
    _: Time,
    _: Time,
) {
    if status != 0 || image.is_null() {
        return;
    }
    // SAFETY: `with` is the box in `Video`, which outlives the session.
    let out = unsafe { &*with.cast::<Mutex<Vec<Picture>>>() };
    // SAFETY: the picture is locked while its bytes are read, and has
    // `height` rows of `row` bytes, of which `width` × 4 are pixels.
    let picture = unsafe {
        if CVPixelBufferLockBaseAddress(image, 1) != 0 {
            return;
        }
        let (w, h) = (CVPixelBufferGetWidth(image), CVPixelBufferGetHeight(image));
        let row = CVPixelBufferGetBytesPerRow(image);
        let base = CVPixelBufferGetBaseAddress(image);
        let mut pixels = Vec::new();
        if !base.is_null() && row >= w * 4 {
            pixels.reserve_exact(w * h * 4);
            for y in 0..h {
                let line = std::slice::from_raw_parts(base.add(y * row), w * 4);
                let (line, _) = line.as_chunks::<4>();
                pixels.extend(line.iter().flat_map(|p| [p[2], p[1], p[0], 255]));
            }
        }
        CVPixelBufferUnlockBaseAddress(image, 1);
        Picture {
            pts: pts as isize as i64,
            width: w as u32,
            height: h as u32,
            pixels,
        }
    };
    if !picture.pixels.is_empty() {
        out.lock().unwrap_or_else(|e| e.into_inner()).push(picture);
    }
}

impl Video {
    fn begin(&mut self) -> Result<(), String> {
        self.end();
        // 32 bits: blue, green, red and one that isn't used.
        let kind = whole(name(b"BGRA") as i32);
        let mut want = vec![("PixelFormatType", &kind)];
        let sides = self.size.map(|(w, h)| match self.turned {
            90 | 270 => (whole(h as i32), whole(w as i32)),
            _ => (whole(w as i32), whole(h as i32)),
        });
        if let Some((w, h)) = &sides {
            want.extend([("Width", w), ("Height", h)]);
        }
        let want = dictionary(&want);
        let call = PictureCall {
            call: on_picture,
            with: (&raw const *self.out).cast_mut().cast(),
        };
        // SAFETY: all arguments live until after the call; the callback's
        // box lives longer than the session (see `drop`).
        let r = unsafe {
            VTDecompressionSessionCreate(
                null(),
                self.format.0,
                null(),
                want.0,
                &call,
                &mut self.session,
            )
        };
        match r {
            0 => Ok(()),
            r => Err(format!("VideoToolbox can't decode these pictures ({r})")),
        }
    }

    fn end(&mut self) {
        if !self.session.is_null() {
            // SAFETY: a session of ours, which isn't used afterwards.
            unsafe {
                VTDecompressionSessionWaitForAsynchronousFrames(self.session);
                VTDecompressionSessionInvalidate(self.session);
                CFRelease(self.session);
            }
            self.session = null();
        }
    }
}

impl Drop for Video {
    fn drop(&mut self) {
        self.end();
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
        let (mut block, mut sample) = (null(), null());
        let timing = Timing {
            length: Time::NONE,
            pts: Time::micros(pts),
            dts: Time::NONE,
        };
        // SAFETY: the block has room for `bytes.len()` bytes, which are
        // copied into it; the sample holds on to the block.
        let r = unsafe {
            let n = bytes.len();
            let mut r = CMBlockBufferCreateWithMemoryBlock(
                null(),
                null_mut(),
                n,
                null(),
                null(),
                0,
                n,
                1,
                &mut block,
            );
            if r == 0 {
                r = CMBlockBufferReplaceDataBytes(bytes.as_ptr().cast(), block, 0, n);
            }
            if r == 0 {
                let f = self.format.0;
                r = CMSampleBufferCreateReady(null(), block, f, 1, 1, &timing, 1, &n, &mut sample);
            }
            r
        };
        let (_block, sample) = (Own(block), Own(sample));
        if r != 0 {
            return Err(format!("CoreMedia can't take a picture ({r})"));
        }
        // 2: only decode it, don't show it.
        let flags = if shown { 0 } else { 2 };
        // SAFETY: without the flag for it, the call ends after the callback
        // has. The time goes with it in place of a pointer.
        let r = unsafe {
            let with = pts as isize as *mut c_void;
            VTDecompressionSessionDecodeFrame(self.session, sample.0, flags, with, null_mut())
        };
        let mut done = self.out.lock().unwrap_or_else(|e| e.into_inner());
        for mut p in done.drain(..) {
            super::turn(&mut p, self.turned);
            out.push(p);
        }
        drop(done);
        match r {
            0 => Ok(()),
            // The session ended, as when the computer slept: a new one can
            // go on from the next key picture.
            -12903 | -12785 => self.begin(),
            r => Err(format!("a picture can't be decoded ({r})")),
        }
    }

    fn scale(&mut self, width: u32, height: u32) {
        let size = Some((width, height)).filter(|s| s.0 > 0 && s.1 > 0);
        if size != self.size {
            self.size = size;
            let _ = self.begin();
        }
    }
}

// ------------------------------------------------------------------- sound

/// What `on_input` gives when it has no more for now.
const EMPTY: Status = 1;

struct Audio {
    from: Stream,
    to: Stream,
    cookie: Vec<u8>,
    converter: Ref,
    /// The packet that the converter has. It may read it until it asks for
    /// the next one, also after the call in which it was given it.
    input: Box<Input>,
    before: Vec<u8>,
    opus: bool,
}

struct Input {
    bytes: Vec<u8>,
    info: PacketInfo,
    channels: u32,
    given: bool,
}

pub fn sounds(track: &Track) -> Result<Box<dyn Sounds>, String> {
    let Kind::Audio { rate, channels } = track.kind else {
        return Err("not a track with sound".into());
    };
    let format = code(track.codec).ok_or("macOS has no decoder for this sound")?;
    let mut from = Stream {
        rate: rate.into(),
        format,
        channels: channels.into(),
        ..Default::default()
    };
    let mut cookie = Vec::new();
    match track.codec {
        Codec::Aac => {
            from.packet_frames = 1024;
            // The kind of AAC: twice the values with HE-AAC (5 and 29).
            let kind = track.config.first().map_or(2, |b| b >> 3);
            if matches!(kind, 5 | 29) {
                from.format = name(if kind == 5 { b"aach" } else { b"aacp" });
                from.packet_frames = 2048;
            }
            cookie = super::esds(&track.config);
        }
        Codec::Mp3 => from.packet_frames = if rate >= 32000 { 1152 } else { 576 },
        Codec::Opus => from.packet_frames = 960,
        Codec::Flac => {
            // A `dfLa` box: version and flags, then STREAMINFO as the last
            // block.
            let mut b = vec![0, 0, 0, 0, 0x80, 0, 0, 34];
            b.extend(&track.config);
            cookie = ((b.len() + 8) as u32).to_be_bytes().to_vec();
            cookie.extend(b"dfLa");
            cookie.extend(b);
            let long = track.config.get(2..4);
            from.packet_frames = long.map_or(4096, |b| u16::from_be_bytes([b[0], b[1]]).into());
            let bits = track.config.get(12..14);
            let bits = bits.map_or(16, |b| (b[0] & 1) << 4 | b[1] >> 4) + 1;
            from.flags = match bits {
                0..=16 => 1,
                17..=20 => 2,
                21..=24 => 3,
                _ => 4,
            };
        }
        _ => {}
    }
    let mut a = Audio {
        from,
        to: plain(rate, channels),
        cookie,
        converter: null(),
        input: Box::new(Input {
            bytes: Vec::new(),
            info: PacketInfo::default(),
            channels: channels.into(),
            given: true,
        }),
        before: Vec::new(),
        opus: track.codec == Codec::Opus,
    };
    a.begin()?;
    Ok(Box::new(a))
}

impl Audio {
    fn begin(&mut self) -> Result<(), String> {
        self.end();
        // SAFETY: both descriptions live until after the call.
        let r = unsafe { AudioConverterNew(&self.from, &self.to, &mut self.converter) };
        if r != 0 || self.converter.is_null() {
            return Err(format!("AudioToolbox can't decode this sound ({r})"));
        }
        if !self.cookie.is_empty() {
            // SAFETY: the bytes are copied. Not all formats want them, so
            // that it isn't an error if they are refused.
            unsafe {
                let n = self.cookie.len() as u32;
                let bytes = self.cookie.as_ptr().cast();
                AudioConverterSetProperty(self.converter, name(b"dmgc"), n, bytes);
            }
        }
        Ok(())
    }

    fn end(&mut self) {
        if !self.converter.is_null() {
            // SAFETY: ours, and not used afterwards.
            unsafe { AudioConverterDispose(self.converter) };
            self.converter = null();
        }
    }
}

/// Values of 32 bits with a point, the channels in turn.
fn plain(rate: u32, channels: u16) -> Stream {
    let n = u32::from(channels);
    Stream {
        rate: rate.into(),
        format: name(b"lpcm"),
        // With a point, packed.
        flags: 1 | 8,
        packet_bytes: 4 * n,
        packet_frames: 1,
        frame_bytes: 4 * n,
        channels: n,
        bits: 32,
        reserved: 0,
    }
}

extern "C" fn on_input(
    _: Ref,
    packets: *mut u32,
    data: *mut Buffers,
    infos: *mut *const PacketInfo,
    with: *mut c_void,
) -> Status {
    // SAFETY: `with` is the `Input` in the box of an `Audio`, which lives
    // longer than its converter; the others belong to the converter.
    unsafe {
        let input = &mut *with.cast::<Input>();
        if input.given {
            *packets = 0;
            return EMPTY;
        }
        input.given = true;
        *packets = 1;
        (*data).n = 1;
        (*data).one = Buffer {
            channels: input.channels,
            size: input.info.size,
            data: input.bytes.as_ptr().cast_mut().cast(),
        };
        if !infos.is_null() {
            *infos = &input.info;
        }
    }
    0
}

impl Drop for Audio {
    fn drop(&mut self) {
        self.end();
    }
}

impl Sounds for Audio {
    fn feed(&mut self, bytes: &[u8], out: &mut Vec<f32>) -> Result<(), String> {
        if bytes.is_empty() {
            return Ok(());
        }
        // Opus packets may have other lengths than the usual one.
        if let (true, Some(n)) = (self.opus, crate::ogg::opus_length(bytes)) {
            if n as u32 != self.from.packet_frames {
                self.from.packet_frames = n as u32;
                self.begin()?;
            }
        }
        let info = PacketInfo {
            at: 0,
            frames: 0,
            size: bytes.len() as u32,
        };
        let input = &mut *self.input;
        // The last one goes only when this one has been asked for.
        self.before = std::mem::replace(&mut input.bytes, bytes.to_vec());
        (input.info, input.given) = (info, false);
        let channels = input.channels as usize;
        const ROOM: usize = 4096;
        let mut values = vec![0f32; ROOM * channels];
        // A packet gives a second of sound at most.
        for _ in 0..64 {
            let mut n = ROOM as u32;
            let mut to = Buffers {
                n: 1,
                one: Buffer {
                    channels: channels as u32,
                    size: (values.len() * 4) as u32,
                    data: values.as_mut_ptr().cast(),
                },
            };
            // SAFETY: `to` has room for `n` moments of all channels, and
            // `input` lives as long as the converter.
            let r = unsafe {
                let with = (&raw mut *self.input).cast();
                AudioConverterFillComplexBuffer(
                    self.converter,
                    on_input,
                    with,
                    &mut n,
                    &mut to,
                    null_mut(),
                )
            };
            out.extend(&values[..(n as usize).min(ROOM) * channels]);
            match r {
                0 if n > 0 => {}
                0 | EMPTY => return Ok(()),
                r => {
                    self.reset();
                    return Err(format!("sound can't be decoded ({r})"));
                }
            }
        }
        Ok(())
    }

    fn reset(&mut self) {
        // SAFETY: a converter of ours.
        unsafe { AudioConverterReset(self.converter) };
    }
}

// ------------------------------------------------------------- loudspeaker

#[derive(Default)]
struct Shared {
    /// What waits to be played.
    values: VecDeque<f32>,
    channels: usize,
    /// Moments that were given to the queue: of sound, or silence where
    /// there was none.
    runs: VecDeque<(u64, bool)>,
    /// The queue has its buffers.
    filled: bool,
}

struct Queue {
    queue: Ref,
    format: Stream,
    shared: Arc<Mutex<Shared>>,
    paused: bool,
    volume: f32,
    speed: (f32, bool),
}

/// How many buffers the queue has. All of them together, and one more, have
/// to be less than scripts' sound is ahead (80 thousandths of a second): what
/// isn't there yet when a buffer is filled is silence.
const PARTS: usize = 4;

/// Moments in each of them: about 11 thousandths of a second.
fn part(rate: f64) -> u32 {
    (rate / 94.0).clamp(64.0, 4096.0) as u32
}

pub fn speaker(rate: u32, channels: u16) -> Result<Box<dyn Speaker>, String> {
    let mut q = Queue {
        queue: null(),
        format: plain(rate, channels),
        shared: Arc::default(),
        paused: true,
        volume: 1.0,
        speed: (1.0, true),
    };
    q.begin()?;
    Ok(Box::new(q))
}

extern "C" fn on_queue(with: *mut c_void, queue: Ref, b: *mut QueueBuffer) {
    // SAFETY: `with` is the `Shared` that `Queue` holds on to; the buffer is
    // one of the queue's, with room for `capacity` bytes.
    unsafe {
        let shared = &*with.cast::<Mutex<Shared>>();
        let room = (*b).capacity as usize / 4;
        let to = std::slice::from_raw_parts_mut((*b).data.cast::<f32>(), room);
        let mut s = shared.lock().unwrap_or_else(|e| e.into_inner());
        let n = s.values.len().min(room);
        for (t, v) in to.iter_mut().zip(s.values.drain(..n)) {
            *t = v;
        }
        to[n..].fill(0.0);
        let c = s.channels.max(1);
        for (moments, sound) in [(n / c, true), ((room - n) / c, false)] {
            if moments == 0 {
                continue;
            }
            match s.runs.back_mut() {
                Some(r) if r.1 == sound => r.0 += moments as u64,
                _ => s.runs.push_back((moments as u64, sound)),
            }
        }
        drop(s);
        (*b).size = (*b).capacity;
        AudioQueueEnqueueBuffer(queue, b, 0, null());
    }
}

impl Drop for Queue {
    fn drop(&mut self) {
        self.end();
    }
}

impl Queue {
    fn begin(&mut self) -> Result<(), String> {
        self.end();
        let channels = self.format.channels;
        self.shared = Arc::new(Mutex::new(Shared {
            channels: channels as usize,
            ..Default::default()
        }));
        // SAFETY: the queue is told where `shared` is, which this holds on
        // to until the queue is gone.
        let r = unsafe {
            let with = Arc::as_ptr(&self.shared).cast_mut().cast();
            AudioQueueNewOutput(
                &self.format,
                on_queue,
                with,
                null(),
                null(),
                0,
                &mut self.queue,
            )
        };
        if r != 0 || self.queue.is_null() {
            return Err(format!("there is no loudspeaker ({r})"));
        }
        self.paused = true;
        let on = 1u32;
        // SAFETY: a number of 32 bits. It has to be set before the queue
        // starts.
        unsafe { AudioQueueSetProperty(self.queue, name(b"q_tp"), (&raw const on).cast(), 4) };
        self.volume(self.volume);
        self.speed(self.speed.0, self.speed.1);
        Ok(())
    }

    /// Moments of what it was given that are over. At twice the speed there
    /// are twice as many of them in a second.
    fn taken(&self) -> f64 {
        let mut t = QueueTime::default();
        let mut jump = 0;
        // SAFETY: both live until after the call.
        let r = unsafe { AudioQueueGetCurrentTime(self.queue, null(), &mut t, &mut jump) };
        if r == 0 {
            t.moment.max(0.0)
        } else {
            0.0
        }
    }

    /// Give the queue its first buffers, once there is something for them.
    fn fill(&mut self) {
        for _ in 0..PARTS {
            let mut b = null_mut();
            let n = part(self.format.rate) * self.format.frame_bytes;
            // SAFETY: a buffer of the queue, which `on_queue` fills.
            unsafe {
                if AudioQueueAllocateBuffer(self.queue, n, &mut b) == 0 && !b.is_null() {
                    let with = Arc::as_ptr(&self.shared).cast_mut().cast();
                    on_queue(with, self.queue, b);
                }
            }
        }
        self.shared().filled = true;
    }

    fn end(&mut self) {
        if !self.queue.is_null() {
            // SAFETY: ours; `1` waits until no callback runs any more.
            unsafe { AudioQueueDispose(self.queue, 1) };
            self.queue = null();
        }
    }

    fn shared(&self) -> std::sync::MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Speaker for Queue {
    fn put(&mut self, values: &[f32]) {
        self.shared().values.extend(values);
    }

    fn waiting(&self) -> usize {
        let s = self.shared();
        s.values.len() / s.channels.max(1)
    }

    fn heard(&self) -> f64 {
        let mut left = self.taken();
        let mut sound = 0.0;
        for (n, is) in &self.shared().runs {
            let part = left.min(*n as f64);
            if *is {
                sound += part;
            }
            left -= part;
        }
        sound
    }

    fn pause(&mut self, pause: bool) {
        if pause == self.paused {
            return;
        }
        self.paused = pause;
        if !pause && !self.shared().filled {
            self.fill();
        }
        // SAFETY: a queue of ours.
        unsafe {
            if pause {
                AudioQueuePause(self.queue);
            } else {
                AudioQueueStart(self.queue, null());
            }
        }
    }

    fn volume(&mut self, volume: f32) {
        self.volume = volume;
        // SAFETY: a plain call; 1 is the volume.
        unsafe { AudioQueueSetParameter(self.queue, 1, volume.clamp(0.0, 1.0)) };
    }

    fn speed(&mut self, speed: f32, same_pitch: bool) {
        let speed = speed.clamp(0.25, 4.0);
        self.speed = (speed, same_pitch);
        let how = name(if same_pitch { b"spec" } else { b"vspd" });
        // SAFETY: a number of 32 bits, and a plain call; 2 is the rate.
        unsafe {
            AudioQueueSetProperty(self.queue, name(b"qtpa"), (&raw const how).cast(), 4);
            AudioQueueSetParameter(self.queue, 2, speed);
        }
    }

    fn clear(&mut self) {
        // What the queue has already can't be taken back from it.
        let _ = self.begin();
    }
}

// -------------------------------------------------------------- microphone

/// What was heard and not taken yet.
#[derive(Default)]
struct Heard {
    values: Mutex<Vec<f32>>,
    news: std::sync::Condvar,
}

struct Ear {
    queue: Ref,
    heard: Arc<Heard>,
}

/// Moments in each buffer of the microphone's queue: ten milliseconds.
const BIT: u32 = 480;

extern "C" fn on_heard(
    with: *mut c_void,
    queue: Ref,
    b: *mut QueueBuffer,
    _: *const c_void,
    _: u32,
    _: *const PacketInfo,
) {
    // SAFETY: `with` is the `Heard` that `Ear` holds on to; the buffer is one
    // of the queue's and holds `size` bytes. It is given back to be filled
    // again.
    unsafe {
        let heard = &*with.cast::<Heard>();
        let n = (*b).size as usize / 4;
        let from = std::slice::from_raw_parts((*b).data.cast::<f32>(), n);
        let mut v = heard.values.lock().unwrap_or_else(|e| e.into_inner());
        // Nobody takes it: only the last second is kept.
        if v.len() > 48_000 {
            v.clear();
        }
        v.extend_from_slice(from);
        drop(v);
        heard.news.notify_all();
        AudioQueueEnqueueBuffer(queue, b, 0, null());
    }
}

/// macOS asks the user as well, the first time; if the answer is no, it gives
/// silence.
pub fn microphone() -> Result<Box<dyn Microphone>, String> {
    let mut e = Ear {
        queue: null(),
        heard: Arc::default(),
    };
    let format = plain(48_000, 1);
    // SAFETY: the queue is told where `heard` is, which `Ear` holds on to
    // until the queue is gone. The buffers are the queue's own.
    unsafe {
        let with = Arc::as_ptr(&e.heard).cast_mut().cast();
        let r = AudioQueueNewInput(&format, on_heard, with, null(), null(), 0, &mut e.queue);
        if r != 0 || e.queue.is_null() {
            return Err(format!("there is no microphone ({r})"));
        }
        for _ in 0..6 {
            let mut b = null_mut();
            let n = BIT * format.frame_bytes;
            if AudioQueueAllocateBuffer(e.queue, n, &mut b) == 0 && !b.is_null() {
                AudioQueueEnqueueBuffer(e.queue, b, 0, null());
            }
        }
        let r = AudioQueueStart(e.queue, null());
        if r != 0 {
            return Err(format!("the microphone can't be used ({r})"));
        }
    }
    Ok(Box::new(e))
}

impl Microphone for Ear {
    fn take(&mut self, wait: std::time::Duration, out: &mut Vec<f32>) -> Result<(), String> {
        let v = self.heard.values.lock();
        let mut v = v.unwrap_or_else(|e| e.into_inner());
        if v.is_empty() {
            let w = self.heard.news.wait_timeout(v, wait);
            v = w.unwrap_or_else(|e| e.into_inner()).0;
        }
        out.append(&mut v);
        Ok(())
    }
}

impl Drop for Ear {
    fn drop(&mut self) {
        if !self.queue.is_null() {
            // SAFETY: ours; `1` waits until no callback runs any more.
            unsafe { AudioQueueDispose(self.queue, 1) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{offset_of, size_of};

    /// As the headers of macOS have them, on 64-bit computers.
    #[test]
    fn structures_are_laid_out_like_the_systems() {
        assert_eq!(size_of::<Time>(), 24);
        assert_eq!(size_of::<Timing>(), 72);
        assert_eq!(size_of::<Stream>(), 40);
        assert_eq!(size_of::<PacketInfo>(), 16);
        assert_eq!((offset_of!(Buffers, one), size_of::<Buffers>()), (8, 24));
        assert_eq!(offset_of!(QueueBuffer, size), 16);
        assert_eq!(size_of::<QueueBuffer>(), 56);
        assert_eq!(size_of::<QueueTime>(), 64);
    }
}
