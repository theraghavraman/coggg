//! Windows: Media Foundation's decoders for pictures and sound, WASAPI for
//! the loudspeaker. The decoders are Media Foundation transforms that work
//! with the processor (no graphics card): H.264, H.265, VP9 and AV1 where
//! Windows has them (the last three come with its extensions), AAC, MP3,
//! FLAC and Opus.
//!
//! All sound goes to one loudspeaker ([`super::mixer`]), opened before the
//! sandbox closes.

use super::forms::{convert, nv12, parameter_sets, start_codes};
use super::mixer::{Mixer, Output, RATE};
use super::{Microphone, Picture, Pictures, Sounds, Speaker};
use crate::film::{Codec, Kind, Track};
use std::collections::VecDeque;
use std::mem::ManuallyDrop;
use std::sync::OnceLock;
use windows::core::{Interface, GUID};
use windows::Win32::Media::Audio::{
    eCapture, eConsole, eRender, IAudioCaptureClient, IAudioClient, IAudioClock,
    IAudioRenderClient, IMMDeviceEnumerator, MMDeviceEnumerator, AUDCLNT_SHAREMODE_SHARED,
    AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, WAVEFORMATEX,
};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::Media::Multimedia::WAVE_FORMAT_IEEE_FLOAT;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_ALL, COINIT_MULTITHREADED,
};

/// COM and Media Foundation, once for the process.
fn started() -> bool {
    static STARTED: OnceLock<bool> = OnceLock::new();
    *STARTED.get_or_init(|| {
        // SAFETY: plain calls; COM stays on for the life of the process, in
        // its multithreaded kind, which other threads join by themselves.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            MFStartup(MF_VERSION, MFSTARTUP_FULL).is_ok()
        }
    })
}

pub fn prepare() {
    if started() {
        // The loudspeaker is opened now, while that can be done.
        let _ = mixer();
    }
}

fn why(e: windows::core::Error) -> String {
    format!("Media Foundation: {} ({:#x})", e.message(), e.code().0)
}

/// The kind of data Media Foundation calls it.
fn subtype(c: Codec) -> Option<GUID> {
    Some(match c {
        Codec::H264 => MFVideoFormat_H264,
        Codec::H265 => MFVideoFormat_HEVC,
        Codec::Vp8 => MFVideoFormat_VP80,
        Codec::Vp9 => MFVideoFormat_VP90,
        Codec::Av1 => MFVideoFormat_AV1,
        Codec::Aac => MFAudioFormat_AAC,
        Codec::Mp3 => MFAudioFormat_MP3,
        Codec::Opus => MFAudioFormat_Opus,
        Codec::Flac => MFAudioFormat_FLAC,
        Codec::Vorbis | Codec::Pcm(_) => return None,
    })
}

fn is_video(c: Codec) -> bool {
    matches!(
        c,
        Codec::H264 | Codec::H265 | Codec::Vp8 | Codec::Vp9 | Codec::Av1
    )
}

/// The first decoder on this computer that takes `c`.
fn decoder(c: Codec) -> Option<IMFTransform> {
    if !started() {
        return None;
    }
    let video = is_video(c);
    let input = MFT_REGISTER_TYPE_INFO {
        guidMajorType: if video {
            MFMediaType_Video
        } else {
            MFMediaType_Audio
        },
        guidSubtype: subtype(c)?,
    };
    let category = if video {
        MFT_CATEGORY_VIDEO_DECODER
    } else {
        MFT_CATEGORY_AUDIO_DECODER
    };
    let flags = MFT_ENUM_FLAG(
        MFT_ENUM_FLAG_SYNCMFT.0 | MFT_ENUM_FLAG_LOCALMFT.0 | MFT_ENUM_FLAG_SORTANDFILTER.0,
    );
    let (mut list, mut n) = (std::ptr::null_mut(), 0u32);
    // SAFETY: Media Foundation fills `list` with `n` activators, each of
    // which is taken from it, and frees it with CoTaskMemFree.
    unsafe {
        MFTEnumEx(category, flags, Some(&input), None, &mut list, &mut n).ok()?;
        let all: Vec<Option<IMFActivate>> =
            (0..n as usize).map(|i| (*list.add(i)).take()).collect();
        CoTaskMemFree(Some(list.cast()));
        all.into_iter()
            .flatten()
            .find_map(|a| a.ActivateObject::<IMFTransform>().ok())
    }
}

pub fn can(c: Codec, _: &[u8]) -> bool {
    static KNOWN: std::sync::Mutex<Vec<(Codec, bool)>> = std::sync::Mutex::new(Vec::new());
    let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(k) = known.iter().find(|k| k.0 == c) {
        return k.1;
    }
    let can = decoder(c).is_some();
    known.push((c, can));
    can
}

fn media_type(major: GUID, sub: GUID) -> windows::core::Result<IMFMediaType> {
    // SAFETY: plain calls on a type of our own.
    unsafe {
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &major)?;
        t.SetGUID(&MF_MT_SUBTYPE, &sub)?;
        Ok(t)
    }
}

/// A sample of Media Foundation with these bytes, shown at `pts`
/// (millionths of a second).
fn sample(bytes: &[u8], pts: Option<i64>) -> windows::core::Result<IMFSample> {
    // SAFETY: the buffer has room for the bytes, which are copied while it
    // is locked.
    unsafe {
        let s = MFCreateSample()?;
        let b = MFCreateMemoryBuffer(bytes.len().max(1) as u32)?;
        let mut at = std::ptr::null_mut();
        b.Lock(&mut at, None, None)?;
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), at, bytes.len());
        b.Unlock()?;
        b.SetCurrentLength(bytes.len() as u32)?;
        s.AddBuffer(&b)?;
        if let Some(t) = pts {
            s.SetSampleTime(t * 10)?;
        }
        Ok(s)
    }
}

/// An empty sample with room for `size` bytes, for a transform to fill. Its
/// length has to be 0: the decoder of H.264 writes nothing to a buffer that
/// says it is full.
fn room(size: u32, alignment: u32) -> windows::core::Result<IMFSample> {
    // SAFETY: plain calls on a sample and a buffer of our own. Media
    // Foundation wants the alignment less one.
    unsafe {
        let s = MFCreateSample()?;
        let b = MFCreateAlignedMemoryBuffer(size.max(1), alignment.max(16) - 1)?;
        s.AddBuffer(&b)?;
        Ok(s)
    }
}

/// What a transform gave: a sample, or nothing more for now.
enum Out {
    Sample(IMFSample),
    More,
    Changed,
}

fn take_out(mft: &IMFTransform) -> Result<Out, String> {
    // SAFETY: the buffer gets a sample of ours if the transform doesn't
    // bring its own; whatever it holds afterwards is taken back.
    unsafe {
        let info = mft.GetOutputStreamInfo(0).map_err(why)?;
        let own = info.dwFlags & MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32 != 0;
        let given = match own {
            true => None,
            false => Some(room(info.cbSize, info.cbAlignment).map_err(why)?),
        };
        let mut b = [MFT_OUTPUT_DATA_BUFFER {
            dwStreamID: 0,
            pSample: ManuallyDrop::new(given),
            dwStatus: 0,
            pEvents: ManuallyDrop::new(None),
        }];
        let mut status = 0;
        let r = mft.ProcessOutput(0, &mut b, &mut status);
        let s = ManuallyDrop::take(&mut b[0].pSample);
        drop(ManuallyDrop::take(&mut b[0].pEvents));
        match r {
            Ok(()) => Ok(s.map_or(Out::More, Out::Sample)),
            Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => Ok(Out::More),
            Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => Ok(Out::Changed),
            Err(e) => Err(why(e)),
        }
    }
}

fn put_in(mft: &IMFTransform, s: &IMFSample) -> Result<bool, String> {
    // SAFETY: a sample of ours, which the transform holds on to if it
    // needs to.
    match unsafe { mft.ProcessInput(0, s, 0) } {
        Ok(()) => Ok(true),
        Err(e) if e.code() == MF_E_NOTACCEPTING => Ok(false),
        Err(e) => Err(why(e)),
    }
}

fn message(mft: &IMFTransform, m: MFT_MESSAGE_TYPE) {
    // SAFETY: a plain call.
    let _ = unsafe { mft.ProcessMessage(m, 0) };
}

// ---------------------------------------------------------------- pictures

/// Pictures waiting in the decoder that make it wait for them.
const MANY: usize = 8;

struct Video {
    mft: IMFTransform,
    codec: Codec,
    /// How large the pictures are to be seen, and the decoder's.
    width: u32,
    height: u32,
    plane: (u32, u32),
    size: Option<(u32, u32)>,
    turned: u16,
    /// H.264 and H.265 as Media Foundation wants them: with start codes, and
    /// the parameter sets first.
    head: Vec<u8>,
    length: usize,
    first: bool,
    inside: VecDeque<(i64, bool)>,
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
    let mft = decoder(track.codec).ok_or("Windows has no decoder for these pictures")?;
    let (head, length) = parameter_sets(track.codec, &track.config);
    let sub = subtype(track.codec).ok_or("not pictures")?;
    // SAFETY: plain calls on the transform and types of our own.
    unsafe {
        let t = media_type(MFMediaType_Video, sub).map_err(why)?;
        t.SetUINT64(
            &MF_MT_FRAME_SIZE,
            u64::from(width) << 32 | u64::from(height),
        )
        .map_err(why)?;
        mft.SetInputType(0, &t, 0).map_err(why)?;
    }
    let mut v = Video {
        mft,
        codec: track.codec,
        width,
        height,
        plane: (width, height),
        size: None,
        turned,
        head,
        length,
        first: true,
        inside: VecDeque::new(),
    };
    v.choose()?;
    message(&v.mft, MFT_MESSAGE_NOTIFY_BEGIN_STREAMING);
    Ok(Box::new(v))
}

impl Video {
    /// Pictures in NV12, which every decoder of Windows gives.
    fn choose(&mut self) -> Result<(), String> {
        for i in 0.. {
            // SAFETY: plain calls on the transform.
            let t = match unsafe { self.mft.GetOutputAvailableType(0, i) } {
                Ok(t) => t,
                Err(_) => break,
            };
            // SAFETY: as above.
            let sub = unsafe { t.GetGUID(&MF_MT_SUBTYPE) };
            if sub.ok() != Some(MFVideoFormat_NV12) {
                continue;
            }
            // SAFETY: as above.
            unsafe {
                self.mft.SetOutputType(0, &t, 0).map_err(why)?;
                if let Ok(s) = t.GetUINT64(&MF_MT_FRAME_SIZE) {
                    self.plane = ((s >> 32) as u32, s as u32);
                }
            }
            return Ok(());
        }
        Err("the decoder gives no pictures that CoGgg knows".into())
    }

    fn read(&mut self, s: IMFSample, out: &mut Vec<Picture>) {
        // SAFETY: the sample's time, and its buffer read while it is locked.
        let (pts, pixels) = unsafe {
            let Ok(t) = s.GetSampleTime() else { return };
            let pts = t / 10;
            let Ok(b) = s.ConvertToContiguousBuffer() else {
                return;
            };
            let (w, h) = (self.width as usize, self.height as usize);
            let (pw, ph) = (
                self.plane.0 as usize,
                self.plane.1.max(self.height) as usize,
            );
            let mut pixels = Vec::new();
            if let Ok(two) = b.cast::<IMF2DBuffer>() {
                let (mut at, mut pitch) = (std::ptr::null_mut(), 0);
                if two.Lock2D(&mut at, &mut pitch).is_ok() {
                    if pitch > 0 && !at.is_null() {
                        let all = std::slice::from_raw_parts(at, pitch as usize * ph * 3 / 2);
                        pixels = nv12(all, pitch as usize, ph, w.min(pw), h);
                    }
                    let _ = two.Unlock2D();
                }
            } else {
                let (mut at, mut n) = (std::ptr::null_mut(), 0);
                if b.Lock(&mut at, None, Some(&mut n)).is_ok() {
                    let all = std::slice::from_raw_parts(at, n as usize);
                    pixels = nv12(all, pw, ph, w.min(pw), h);
                    let _ = b.Unlock();
                }
            }
            (pts, pixels)
        };
        let mut shown = true;
        while let Some(i) = self.inside.front().copied().filter(|i| i.0 <= pts) {
            if i.0 == pts {
                shown = i.1;
            }
            self.inside.pop_front();
        }
        if !shown || pixels.is_empty() {
            return;
        }
        let mut p = Picture {
            pts,
            width: self.width,
            height: self.height,
            pixels,
        };
        if let Some((w, h)) = self.size {
            let (w, h) = if matches!(self.turned, 90 | 270) {
                (h, w)
            } else {
                (w, h)
            };
            p = super::forms::scaled(&p, w, h);
        }
        super::turn(&mut p, self.turned);
        out.push(p);
    }

    fn collect(&mut self, out: &mut Vec<Picture>) -> Result<(), String> {
        loop {
            match take_out(&self.mft)? {
                Out::Sample(s) => self.read(s, out),
                Out::Changed => self.choose()?,
                Out::More => return Ok(()),
            }
        }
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
        let mut b = match self.codec {
            Codec::H264 | Codec::H265 => start_codes(bytes, self.length),
            _ => bytes.to_vec(),
        };
        if std::mem::take(&mut self.first) && !self.head.is_empty() {
            b.splice(0..0, self.head.iter().copied());
        }
        let s = sample(&b, Some(pts)).map_err(why)?;
        while !put_in(&self.mft, &s)? {
            // It is full: take what it has first.
            let before = out.len();
            self.collect(out)?;
            if out.len() == before {
                return Err("the decoder takes nothing more".into());
            }
        }
        let at = self.inside.partition_point(|i| i.0 <= pts);
        self.inside.insert(at, (pts, shown));
        self.collect(out)?;
        if self.inside.len() > MANY {
            // The decoder keeps them: they won't come.
            self.inside.pop_front();
        }
        Ok(())
    }

    fn scale(&mut self, width: u32, height: u32) {
        self.size = Some((width, height)).filter(|s| s.0 > 0 && s.1 > 0);
    }

    fn reset(&mut self) {
        message(&self.mft, MFT_MESSAGE_COMMAND_FLUSH);
        self.inside.clear();
        self.first = true;
    }

    fn holds(&self) -> Option<i64> {
        self.inside.front().map(|i| i.0)
    }

    fn finish(&mut self, out: &mut Vec<Picture>) {
        message(&self.mft, MFT_MESSAGE_NOTIFY_END_OF_STREAM);
        message(&self.mft, MFT_MESSAGE_COMMAND_DRAIN);
        let _ = self.collect(out);
        self.inside.clear();
    }
}

// ------------------------------------------------------------------- sound

struct Audio {
    mft: IMFTransform,
    rate: u32,
    channels: u16,
    /// What the decoder gives, if it isn't the track's own.
    given: (u32, u16),
}

pub fn sounds(track: &Track) -> Result<Box<dyn Sounds>, String> {
    let Kind::Audio { rate, channels } = track.kind else {
        return Err("not a track with sound".into());
    };
    let mft = decoder(track.codec).ok_or("Windows has no decoder for this sound")?;
    let sub = subtype(track.codec).ok_or("not sound")?;
    // SAFETY: plain calls on the transform and types of our own.
    unsafe {
        let t = media_type(MFMediaType_Audio, sub).map_err(why)?;
        t.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, rate)
            .map_err(why)?;
        t.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, channels.into())
            .map_err(why)?;
        match track.codec {
            Codec::Aac => {
                // HEAACWAVEINFO after WAVEFORMATEX: raw AAC, any profile,
                // then the AudioSpecificConfig.
                let mut info = vec![0u8; 12];
                info[2..4].copy_from_slice(&0xfeu16.to_le_bytes());
                info.extend(&track.config);
                t.SetUINT32(&MF_MT_AAC_PAYLOAD_TYPE, 0).map_err(why)?;
                t.SetBlob(&MF_MT_USER_DATA, &info).map_err(why)?;
            }
            Codec::Opus | Codec::Flac if !track.config.is_empty() => {
                t.SetBlob(&MF_MT_USER_DATA, &track.config).map_err(why)?;
            }
            _ => {}
        }
        mft.SetInputType(0, &t, 0).map_err(why)?;
    }
    let mut a = Audio {
        mft,
        rate,
        channels,
        given: (rate, channels),
    };
    a.choose()?;
    message(&a.mft, MFT_MESSAGE_NOTIFY_BEGIN_STREAMING);
    Ok(Box::new(a))
}

impl Audio {
    /// Values of 32 bits, at the track's rate if the decoder can.
    fn choose(&mut self) -> Result<(), String> {
        // SAFETY: plain calls on the transform and a type of our own.
        unsafe {
            let t = media_type(MFMediaType_Audio, MFAudioFormat_Float).map_err(why)?;
            let block = u32::from(self.channels) * 4;
            let set = || -> windows::core::Result<()> {
                t.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, self.rate)?;
                t.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, self.channels.into())?;
                t.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 32)?;
                t.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, block)?;
                t.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, block * self.rate)
            };
            if set().is_ok() && self.mft.SetOutputType(0, &t, 0).is_ok() {
                self.given = (self.rate, self.channels);
                return Ok(());
            }
            for i in 0.. {
                let Ok(t) = self.mft.GetOutputAvailableType(0, i) else {
                    break;
                };
                if t.GetGUID(&MF_MT_SUBTYPE).ok() != Some(MFAudioFormat_Float) {
                    continue;
                }
                self.mft.SetOutputType(0, &t, 0).map_err(why)?;
                let rate = t
                    .GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND)
                    .unwrap_or(self.rate);
                let ch = t.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS).unwrap_or(1) as u16;
                self.given = (rate, ch.max(1));
                return Ok(());
            }
        }
        Err("the decoder gives no sound that CoGgg knows".into())
    }

    fn read(&self, s: IMFSample, out: &mut Vec<f32>) {
        // SAFETY: the buffer is read while it is locked.
        let values: Vec<f32> = unsafe {
            let Ok(b) = s.ConvertToContiguousBuffer() else {
                return;
            };
            let (mut at, mut n) = (std::ptr::null_mut(), 0);
            if b.Lock(&mut at, None, Some(&mut n)).is_err() {
                return;
            }
            let bytes = std::slice::from_raw_parts(at, n as usize);
            let (v, _) = bytes.as_chunks::<4>();
            let v = v.iter().map(|b| f32::from_le_bytes(*b)).collect();
            let _ = b.Unlock();
            v
        };
        out.extend(convert(&values, self.given, (self.rate, self.channels)));
    }
}

impl Sounds for Audio {
    fn feed(&mut self, bytes: &[u8], out: &mut Vec<f32>) -> Result<(), String> {
        if bytes.is_empty() {
            return Ok(());
        }
        let s = sample(bytes, None).map_err(why)?;
        while !put_in(&self.mft, &s)? {
            let before = out.len();
            self.collect(out)?;
            if out.len() == before {
                return Err("the decoder takes nothing more".into());
            }
        }
        self.collect(out)
    }

    fn reset(&mut self) {
        message(&self.mft, MFT_MESSAGE_COMMAND_FLUSH);
    }
}

impl Audio {
    fn collect(&mut self, out: &mut Vec<f32>) -> Result<(), String> {
        loop {
            match take_out(&self.mft)? {
                Out::Sample(s) => self.read(s, out),
                Out::Changed => self.choose()?,
                Out::More => return Ok(()),
            }
        }
    }
}

// ------------------------------------------------------------- loudspeaker

/// WASAPI's shared loudspeaker, for two channels at 48 kHz.
struct Device {
    client: IAudioClient,
    render: IAudioRenderClient,
    clock: IAudioClock,
    frequency: u64,
    size: u32,
}

// SAFETY: COM objects of the multithreaded kind, which any thread may use.
unsafe impl Send for Device {}
// SAFETY: as above; WASAPI locks what it has to.
unsafe impl Sync for Device {}

impl Device {
    fn open() -> windows::core::Result<Device> {
        // SAFETY: plain calls; the format lives across the call that reads
        // it.
        unsafe {
            let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let device = all.GetDefaultAudioEndpoint(eRender, eConsole)?;
            let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
            let format = WAVEFORMATEX {
                wFormatTag: WAVE_FORMAT_IEEE_FLOAT as u16,
                nChannels: 2,
                nSamplesPerSec: RATE,
                nAvgBytesPerSec: RATE * 8,
                nBlockAlign: 8,
                wBitsPerSample: 32,
                cbSize: 0,
            };
            // Windows changes the rate where the loudspeaker has another.
            let flags =
                AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
            client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 2_000_000, 0, &format, None)?;
            let render: IAudioRenderClient = client.GetService()?;
            let clock: IAudioClock = client.GetService()?;
            let frequency = clock.GetFrequency()?.max(1);
            let size = client.GetBufferSize()?;
            Ok(Device {
                client,
                render,
                clock,
                frequency,
                size,
            })
        }
    }
}

impl Output for Device {
    fn heard(&self) -> u64 {
        let mut at = 0;
        // SAFETY: a number to write to.
        match unsafe { self.clock.GetPosition(&mut at, None) } {
            Ok(()) => (u128::from(at) * u128::from(RATE) / u128::from(self.frequency)) as u64,
            Err(_) => 0,
        }
    }

    fn give(&self, values: &[[f32; 2]], _: u64) -> Result<(), String> {
        // SAFETY: the buffer WASAPI lends has room for `n` moments of two
        // values each, and is given back at once.
        unsafe {
            let waiting = self.client.GetCurrentPadding().map_err(why)?;
            let n = (self.size.saturating_sub(waiting) as usize).min(values.len());
            if n == 0 {
                return Err("the loudspeaker is full".into());
            }
            let to = self.render.GetBuffer(n as u32).map_err(why)?;
            let to = std::slice::from_raw_parts_mut(to.cast::<[f32; 2]>(), n);
            to.copy_from_slice(&values[..n]);
            self.render.ReleaseBuffer(n as u32, 0).map_err(why)?;
        }
        Ok(())
    }

    fn play(&self, on: bool) {
        // SAFETY: plain calls.
        let _ = unsafe {
            match on {
                true => self.client.Start(),
                false => self.client.Stop(),
            }
        };
    }
}

fn mixer() -> Option<&'static Mixer> {
    static MIXER: OnceLock<Option<Mixer>> = OnceLock::new();
    MIXER
        .get_or_init(|| {
            started().then_some(())?;
            Some(Mixer::new(Box::new(Device::open().ok()?), 0))
        })
        .as_ref()
}

pub fn speaker(rate: u32, channels: u16) -> Result<Box<dyn Speaker>, String> {
    let mixer = mixer().ok_or("there is no loudspeaker")?;
    Ok(mixer.speaker(rate, channels))
}

// -------------------------------------------------------------- microphone

/// WASAPI's shared microphone, for one channel at 48 kHz.
struct Ear {
    client: IAudioClient,
    capture: IAudioCaptureClient,
}

pub fn microphone() -> Result<Box<dyn Microphone>, String> {
    started().then_some(()).ok_or("COM can't be started")?;
    // SAFETY: plain calls; the format lives across the call that reads it.
    let open = || unsafe {
        let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let device = all.GetDefaultAudioEndpoint(eCapture, eConsole)?;
        let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
        let format = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_IEEE_FLOAT as u16,
            nChannels: 1,
            nSamplesPerSec: RATE,
            nAvgBytesPerSec: RATE * 4,
            nBlockAlign: 4,
            wBitsPerSample: 32,
            cbSize: 0,
        };
        let flags = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 1_000_000, 0, &format, None)?;
        let capture: IAudioCaptureClient = client.GetService()?;
        client.Start()?;
        windows::core::Result::Ok(Ear { client, capture })
    };
    // Windows' own settings can keep programs from the microphone.
    let e = open().map_err(|e| format!("the microphone can't be used ({})", e.message()))?;
    Ok(Box::new(e))
}

impl Microphone for Ear {
    fn take(&mut self, wait: std::time::Duration, out: &mut Vec<f32>) -> Result<(), String> {
        let until = std::time::Instant::now() + wait;
        let before = out.len();
        loop {
            // SAFETY: what WASAPI lends holds `n` values (or is silent, and
            // then says so), and is given back at once.
            unsafe {
                while self.capture.GetNextPacketSize().map_err(why)? > 0 {
                    let (mut data, mut n, mut flags) = (std::ptr::null_mut(), 0, 0);
                    self.capture
                        .GetBuffer(&mut data, &mut n, &mut flags, None, None)
                        .map_err(why)?;
                    // 2: AUDCLNT_BUFFERFLAGS_SILENT.
                    if flags & 2 != 0 || data.is_null() {
                        out.resize(out.len() + n as usize, 0.0);
                    } else {
                        let v = std::slice::from_raw_parts(data.cast::<f32>(), n as usize);
                        out.extend_from_slice(v);
                    }
                    self.capture.ReleaseBuffer(n).map_err(why)?;
                }
            }
            if out.len() > before || std::time::Instant::now() >= until {
                return Ok(());
            }
            std::thread::sleep(std::time::Duration::from_millis(3));
        }
    }
}

impl Drop for Ear {
    fn drop(&mut self) {
        // SAFETY: a plain call.
        let _ = unsafe { self.client.Stop() };
    }
}
