//! Media Foundation, on the graphics card if there's one that can, converted
//! to a shared texture that Flutter draws
//! (app/windows/runner/video_texture.cpp).

use std::ffi::c_void;
use std::mem::ManuallyDrop;
use std::sync::{Mutex, PoisonError};

use windows::Win32::Foundation::{HANDLE, HMODULE, RECT};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D10::ID3D10Multithread;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709, DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709, DXGI_FORMAT_B8G8R8A8_UNORM,
    DXGI_RATIONAL, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::IDXGIResource;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows::core::{Error, GUID, Interface, Result};

use super::rgb::{Nv12, to_bgra};
use super::{Picture, Pictures, Progress};

/// Microsoft's H.264 decoder, on every Windows but the N editions.
const H264_DECODER: GUID = GUID::from_u128(0x62ce7e72_4c71_4d20_b15d_452831a87d9d);

/// Media Foundation counts in 100 ns.
const TICKS_PER_MICROSECOND: i64 = 10;

/// What the runner draws. The handle is good for as long as the texture is
/// there. The one before is kept too: the runner may have just been given
/// it, and not have opened it yet.
struct Surface {
    handle: HANDLE,
    width: u32,
    height: u32,
    texture: ID3D11Texture2D,
    _previous: Option<ID3D11Texture2D>,
}

struct Output {
    surface: Option<Surface>,
    /// Told about each new picture, with its context.
    listener: Option<(extern "C" fn(*mut c_void), *mut c_void)>,
}

// SAFETY: the handle is good on any thread, the texture's device is
// protected for that, and the listener is called under the lock.
unsafe impl Send for Output {}

static OUTPUT: Mutex<Output> = Mutex::new(Output { surface: None, listener: None });

/// Sets what's called, from the decoder's thread, when there's a new picture
/// to draw. Null for nothing: once this returns, the old one isn't called.
#[unsafe(no_mangle)]
pub extern "C" fn hawk_video_listen(listener: Option<extern "C" fn(*mut c_void)>, context: *mut c_void) {
    OUTPUT.lock().unwrap_or_else(PoisonError::into_inner).listener = listener.map(|listener| (listener, context));
}

/// The texture to draw: a DXGI shared handle, and its size. False when there
/// is none yet.
///
/// # Safety
/// The three pointers must be good to write to.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn hawk_video_surface(handle: *mut *mut c_void, width: *mut u32, height: *mut u32) -> bool {
    let output = OUTPUT.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(surface) = &output.surface else {
        return false;
    };
    // SAFETY: as above.
    unsafe {
        *handle = surface.handle.0;
        *width = surface.width;
        *height = surface.height;
    }
    true
}

pub fn decode(pictures: &Pictures, progress: &Progress) {
    // SAFETY: undone below, on the same thread, after everything made in
    // between is gone.
    let result = unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok().and_then(|()| {
            let result = MFStartup(MF_VERSION, MFSTARTUP_LITE).and_then(|()| {
                let result = play(pictures, progress);
                let _ = MFShutdown();
                result
            });
            CoUninitialize();
            result
        })
    };
    if let Err(error) = result {
        progress.failed(error);
    }
}

fn play(pictures: &Pictures, progress: &Progress) -> Result<()> {
    let mut decoder = Decoder::new()?;
    let mut needs_keyframe = true;
    for picture in pictures {
        if needs_keyframe && !picture.keyframe {
            continue;
        }
        progress.decoding(&picture);
        needs_keyframe = match decoder.decode(&picture, progress) {
            Ok(()) => false,
            Err(error) => {
                progress.failed(error);
                decoder = Decoder::new()?;
                true
            }
        };
    }
    Ok(())
}

struct Decoder {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    transform: IMFTransform,
    /// Where the decoder puts a picture when the processor does it all, as in
    /// most virtual machines. On a graphics card it brings its own.
    sample: Option<IMFSample>,
    on_card: bool,
    converter: Option<Converter>,
}

enum Converter {
    Card(CardConverter),
    Processor(ProcessorConverter),
}

/// The same as `CardConverter` without a card, for one size.
struct ProcessorConverter {
    texture: ID3D11Texture2D,
    picture: RECT,
    stride: usize,
    rows: usize,
    pixels: Vec<u8>,
}

/// From the decoder's YUV to a texture Flutter can draw, for one size.
struct CardConverter {
    video: ID3D11VideoContext,
    device: ID3D11VideoDevice,
    enumerator: ID3D11VideoProcessorEnumerator,
    processor: ID3D11VideoProcessor,
    target: ID3D11VideoProcessorOutputView,
}

impl Decoder {
    fn new() -> Result<Self> {
        Self::open(true).or_else(|_| Self::open(false))
    }

    fn open(on_card: bool) -> Result<Self> {
        // SAFETY: plain calls into the system, each result checked; every
        // pointer is to something that outlives its call.
        unsafe {
            let (mut device, mut context) = (None, None);
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                if on_card {
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT
                } else {
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT
                },
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
            let (device, context) = (found(device)?, found(context)?);
            // The decoder uses the device from threads of its own.
            let _ = device.cast::<ID3D10Multithread>()?.SetMultithreadProtected(true);

            let transform: IMFTransform = CoCreateInstance(&H264_DECODER, None, CLSCTX_INPROC_SERVER)?;
            // Pictures out as soon as they're in: the stream has nothing to
            // reorder.
            transform.GetAttributes()?.SetUINT32(&MF_LOW_LATENCY, 1)?;
            if on_card {
                // Converting needs these, and a card may have neither.
                let _: (ID3D11VideoDevice, ID3D11VideoContext) = (device.cast()?, context.cast()?);
                let (mut token, mut manager) = (0, None);
                MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
                let manager = found(manager)?;
                manager.ResetDevice(&device, token)?;
                transform.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, manager.as_raw() as usize)?;
            }
            let input = MFCreateMediaType()?;
            input.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            input.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)?;
            transform.SetInputType(0, &input, 0)?;
            let mut decoder = Self { device, context, transform, sample: None, on_card, converter: None };
            decoder.choose_output()?;
            decoder.transform.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            decoder.transform.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
            Ok(decoder)
        }
    }

    /// NV12, at whatever size the stream turned out to be. Gives back the
    /// part of the buffer that's the picture.
    fn choose_output(&mut self) -> Result<RECT> {
        // SAFETY: as in `open`.
        unsafe {
            for index in 0.. {
                // Fails once there are no more.
                let offered = self.transform.GetOutputAvailableType(0, index)?;
                if offered.GetGUID(&MF_MT_SUBTYPE)? != MFVideoFormat_NV12 {
                    continue;
                }
                self.transform.SetOutputType(0, &offered, 0)?;
                if !self.on_card {
                    let sample = MFCreateSample()?;
                    sample.AddBuffer(&MFCreateMemoryBuffer(self.transform.GetOutputStreamInfo(0)?.cbSize)?)?;
                    self.sample = Some(sample);
                }
                let mut aperture = MFVideoArea::default();
                let bytes = std::slice::from_raw_parts_mut((&raw mut aperture).cast(), size_of::<MFVideoArea>());
                if offered.GetBlob(&MF_MT_MINIMUM_DISPLAY_APERTURE, bytes, None).is_ok() {
                    let (x, y) = (i32::from(aperture.OffsetX.value), i32::from(aperture.OffsetY.value));
                    return Ok(RECT { left: x, top: y, right: x + aperture.Area.cx, bottom: y + aperture.Area.cy });
                }
                let size = offered.GetUINT64(&MF_MT_FRAME_SIZE)?;
                #[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]
                return Ok(RECT { left: 0, top: 0, right: (size >> 32) as i32, bottom: size as u32 as i32 });
            }
        }
        Err(MF_E_TRANSFORM_TYPE_NOT_SET.into())
    }

    fn decode(&mut self, picture: &Picture, progress: &Progress) -> Result<()> {
        // SAFETY: as in `open`; the buffer is as long as what's copied to it.
        unsafe {
            let length = u32::try_from(picture.data.len()).map_err(|_| Error::from(MF_E_BUFFERTOOSMALL))?;
            let buffer = MFCreateMemoryBuffer(length)?;
            let mut to = std::ptr::null_mut();
            buffer.Lock(&mut to, None, None)?;
            std::ptr::copy_nonoverlapping(picture.data.as_ptr(), to, picture.data.len());
            buffer.Unlock()?;
            buffer.SetCurrentLength(length)?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(picture.timestamp * TICKS_PER_MICROSECOND)?;
            self.transform.ProcessInput(0, &sample, 0)?;
        }
        while let Some(decoded) = self.next_output()? {
            self.show(&decoded)?;
            // SAFETY: the sample is ours.
            let time = unsafe { decoded.GetSampleTime()? };
            progress.shown(progress.decoded(time / TICKS_PER_MICROSECOND));
            let output = OUTPUT.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(surface) = &output.surface {
                progress.size(surface.width, surface.height);
            }
            if let Some((listener, context)) = output.listener {
                listener(context);
            }
        }
        Ok(())
    }

    /// None when the decoder wants more first.
    fn next_output(&mut self) -> Result<Option<IMFSample>> {
        loop {
            if let Some(sample) = &self.sample {
                // What was in it has been shown by now, and it only takes a
                // picture when it's empty.
                // SAFETY: nothing else uses it.
                unsafe { sample.GetBufferByIndex(0)?.SetCurrentLength(0)? };
            }
            let mut output =
                [MFT_OUTPUT_DATA_BUFFER { pSample: ManuallyDrop::new(self.sample.clone()), ..Default::default() }];
            let mut status = 0;
            // SAFETY: with a device manager set, the decoder brings its own
            // samples, without one it has ours, and what's in `output` after
            // is released here.
            let (result, sample) = unsafe {
                let result = self.transform.ProcessOutput(0, &mut output, &mut status);
                let [output] = output;
                drop(ManuallyDrop::into_inner(output.pEvents));
                (result, ManuallyDrop::into_inner(output.pSample))
            };
            match result {
                Ok(()) => return Ok(sample),
                Err(error) if error.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(None),
                Err(error) if error.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                    let picture = self.choose_output()?;
                    self.converter = Some(if self.on_card {
                        Converter::Card(CardConverter::new(&self.device, &self.context, picture)?)
                    } else {
                        Converter::Processor(ProcessorConverter::new(&self.device, &self.transform, picture)?)
                    });
                }
                Err(error) => return Err(error),
            }
        }
    }

    fn show(&mut self, decoded: &IMFSample) -> Result<()> {
        // SAFETY: as in `open`.
        unsafe {
            let buffer = decoded.GetBufferByIndex(0)?;
            match self.converter.as_mut().ok_or_else(|| Error::from(MF_E_TRANSFORM_TYPE_NOT_SET))? {
                Converter::Card(converter) => {
                    let buffer: IMFDXGIBuffer = buffer.cast()?;
                    let mut texture = None;
                    buffer.GetResource(&ID3D11Texture2D::IID, (&raw mut texture).cast())?;
                    let texture: ID3D11Texture2D = found(texture)?;
                    converter.convert(&texture, buffer.GetSubresourceIndex()?)?;
                }
                Converter::Processor(converter) => converter.convert(&self.context, &buffer)?,
            }
            // Nothing else would send it to the card before Flutter draws it.
            self.context.Flush();
        }
        Ok(())
    }
}

fn size(picture: &RECT) -> (u32, u32) {
    ((picture.right - picture.left).unsigned_abs(), (picture.bottom - picture.top).unsigned_abs())
}

/// A texture Flutter can open, which it isn't told of yet.
struct Shared {
    handle: HANDLE,
    width: u32,
    height: u32,
    texture: ID3D11Texture2D,
}

impl Shared {
    fn new(device: &ID3D11Device, picture: &RECT) -> Result<Self> {
        let (width, height) = size(picture);
        let mut texture = None;
        // SAFETY: as in `Decoder::open`.
        unsafe {
            device.CreateTexture2D(
                &D3D11_TEXTURE2D_DESC {
                    Width: width,
                    Height: height,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    Usage: D3D11_USAGE_DEFAULT,
                    #[allow(clippy::cast_sign_loss)]
                    BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
                    #[allow(clippy::cast_sign_loss)]
                    MiscFlags: D3D11_RESOURCE_MISC_SHARED.0 as u32,
                    ..Default::default()
                },
                None,
                Some(&mut texture),
            )?;
            let texture = found(texture)?;
            let handle = texture.cast::<IDXGIResource>()?.GetSharedHandle()?;
            Ok(Self { handle, width, height, texture })
        }
    }

    /// Has Flutter use it from now on.
    fn publish(self) {
        let Self { handle, width, height, texture } = self;
        let mut output = OUTPUT.lock().unwrap_or_else(PoisonError::into_inner);
        let previous = output.surface.take().map(|surface| surface.texture);
        output.surface = Some(Surface { handle, width, height, texture, _previous: previous });
    }
}

impl ProcessorConverter {
    /// Also makes the shared texture, and has Flutter use it from now on.
    fn new(device: &ID3D11Device, transform: &IMFTransform, picture: RECT) -> Result<Self> {
        let shared = Shared::new(device, &picture)?;
        // SAFETY: as in `Decoder::open`.
        let (whole, stride) = unsafe {
            let chosen = transform.GetOutputCurrentType(0)?;
            (chosen.GetUINT64(&MF_MT_FRAME_SIZE)?, chosen.GetUINT32(&MF_MT_DEFAULT_STRIDE))
        };
        #[allow(clippy::cast_possible_truncation)]
        let (across, rows) = ((whole >> 32) as u32, whole as u32 as usize);
        let texture = shared.texture.clone();
        let pixels = vec![0; shared.width as usize * shared.height as usize * 4];
        shared.publish();
        Ok(Self { texture, picture, stride: stride.unwrap_or(across) as usize, rows, pixels })
    }

    fn convert(&mut self, context: &ID3D11DeviceContext, buffer: &IMFMediaBuffer) -> Result<()> {
        let (width, _) = size(&self.picture);
        // SAFETY: as in `Decoder::open`; the buffer is read while it's locked,
        // and the texture is as large as `pixels`.
        unsafe {
            let (mut from, mut length) = (std::ptr::null_mut(), 0);
            buffer.Lock(&mut from, None, Some(&mut length))?;
            let whole = Nv12 {
                bytes: std::slice::from_raw_parts(from, length as usize),
                stride: self.stride,
                rows: self.rows,
                left: self.picture.left.unsigned_abs() as usize,
                top: self.picture.top.unsigned_abs() as usize,
            };
            let done = to_bgra(&whole, width as usize, &mut self.pixels);
            buffer.Unlock()?;
            if !done {
                return Err(MF_E_BUFFERTOOSMALL.into());
            }
            context.UpdateSubresource(&self.texture, 0, None, self.pixels.as_ptr().cast(), width * 4, 0);
        }
        Ok(())
    }
}

impl CardConverter {
    /// Also makes the shared texture, and has Flutter use it from now on.
    fn new(device: &ID3D11Device, context: &ID3D11DeviceContext, picture: RECT) -> Result<Self> {
        let (width, height) = size(&picture);
        let shared = Shared::new(device, &picture)?;
        // SAFETY: as in `Decoder::open`.
        unsafe {
            let (video_device, video): (ID3D11VideoDevice, ID3D11VideoContext) = (device.cast()?, context.cast()?);
            let rate = DXGI_RATIONAL { Numerator: 60, Denominator: 1 };
            let enumerator = video_device.CreateVideoProcessorEnumerator(&D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
                InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
                InputFrameRate: rate,
                InputWidth: width,
                InputHeight: height,
                OutputFrameRate: rate,
                OutputWidth: width,
                OutputHeight: height,
                Usage: D3D11_VIDEO_USAGE_OPTIMAL_SPEED,
            })?;
            let processor = video_device.CreateVideoProcessor(&enumerator, 0)?;
            // The stream is studio-range BT.709, the screen full-range RGB, as
            // agent/windows/capture/encoder.cpp has it the other way round.
            if let Ok(video) = video.cast::<ID3D11VideoContext1>() {
                video.VideoProcessorSetStreamColorSpace1(&processor, 0, DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709);
                video.VideoProcessorSetOutputColorSpace1(&processor, DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709);
            } else {
                // Before Windows 10. Bit 2 is the matrix, and bits 4-5 the
                // range of YUV.
                let studio_709 = D3D11_VIDEO_PROCESSOR_COLOR_SPACE { _bitfield: 1 << 2 | 1 << 4 };
                video.VideoProcessorSetStreamColorSpace(&processor, 0, &studio_709);
                let full_rgb = D3D11_VIDEO_PROCESSOR_COLOR_SPACE { _bitfield: 0 };
                video.VideoProcessorSetOutputColorSpace(&processor, &full_rgb);
            }
            video.VideoProcessorSetStreamSourceRect(&processor, 0, true, Some(&picture));
            // As it is, without the driver's idea of improvements.
            video.VideoProcessorSetStreamAutoProcessingMode(&processor, 0, false);
            let mut target = None;
            video_device.CreateVideoProcessorOutputView(
                &shared.texture,
                &enumerator,
                &D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
                    ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
                    ..Default::default()
                },
                Some(&mut target),
            )?;
            let target = found(target)?;
            shared.publish();
            Ok(Self { video, device: video_device, enumerator, processor, target })
        }
    }

    fn convert(&self, texture: &ID3D11Texture2D, slice: u32) -> Result<()> {
        // SAFETY: as in `Decoder::open`; the view handed over in `stream` is
        // released after the call.
        unsafe {
            let mut view = None;
            self.device.CreateVideoProcessorInputView(
                texture,
                &self.enumerator,
                &D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
                    ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
                    Anonymous: D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 {
                        Texture2D: D3D11_TEX2D_VPIV { MipSlice: 0, ArraySlice: slice },
                    },
                    ..Default::default()
                },
                Some(&mut view),
            )?;
            let mut stream = [D3D11_VIDEO_PROCESSOR_STREAM {
                Enable: true.into(),
                pInputSurface: ManuallyDrop::new(view),
                ..Default::default()
            }];
            let result = self.video.VideoProcessorBlt(&self.processor, &self.target, 0, &stream);
            ManuallyDrop::drop(&mut stream[0].pInputSurface);
            result
        }
    }
}

fn found<T>(made: Option<T>) -> Result<T> {
    made.ok_or_else(|| Error::from(MF_E_UNEXPECTED))
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;

    /// Red, green and blue at the middle of each of the picture's six
    /// columns, a little above the bottom.
    fn columns(device: &ID3D11Device, texture: &ID3D11Texture2D) -> Vec<[u8; 3]> {
        // SAFETY: as in `Decoder::open`; what's read is within the picture.
        unsafe {
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            texture.GetDesc(&mut desc);
            (desc.Usage, desc.BindFlags, desc.MiscFlags) = (D3D11_USAGE_STAGING, 0, 0);
            desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0.cast_unsigned();
            let mut copy = None;
            device.CreateTexture2D(&desc, None, Some(&mut copy)).unwrap();
            let copy = copy.unwrap();
            let context = device.GetImmediateContext().unwrap();
            context.CopyResource(&copy, texture);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            context.Map(&copy, 0, D3D11_MAP_READ, 0, Some(&mut mapped)).unwrap();
            let row = (desc.Height * 19 / 20 * mapped.RowPitch) as usize;
            (0..6)
                .map(|column| {
                    let at = row + (desc.Width * (column * 2 + 1) / 12 * 4) as usize;
                    let pixel = mapped.pData.cast::<u8>().add(at).cast::<[u8; 4]>().read();
                    [pixel[2], pixel[1], pixel[0]]
                })
                .collect()
        }
    }

    /// The whole way to the texture Flutter opens, colours included, from the
    /// last picture: half a second in, nothing that moves is where it looks. It runs
    /// in Wine too, with DXVK's d3d11.dll and dxgi.dll, but fails there on the
    /// colours alone: DXVK 3.2 doesn't expand the range of the chroma.
    ///
    ///   ffmpeg -f lavfi -i testsrc2=size=1920x1080:rate=60 -t 0.5 -c:v libx264 -profile:v main \
    ///     -pix_fmt yuv420p -tune zerolatency -colorspace bt709 -vf scale=out_color_matrix=bt709 \
    ///     -x264-params aud=1 bars.h264
    #[test]
    #[ignore = "needs a video in HAWK_TEST_VIDEO"]
    fn decodes_into_a_texture_another_device_can_open() {
        let file = std::fs::read(std::env::var_os("HAWK_TEST_VIDEO").unwrap()).unwrap();
        let mut starts: Vec<_> = (0..file.len() - 4).filter(|at| file[*at..].starts_with(&[0, 0, 0, 1, 9])).collect();
        starts.push(file.len());
        let (sender, pictures) = std::sync::mpsc::channel();
        for (index, ends) in starts.windows(2).enumerate() {
            let data = file[ends[0]..ends[1]].to_vec();
            let timestamp = i64::try_from(index).unwrap() * 16_667;
            sender.send(Picture { keyframe: index == 0, timestamp, data, received: Instant::now() }).unwrap();
        }
        drop(sender);
        let progress = Progress::default();
        let start = Instant::now();
        decode(&pictures, &progress);
        let (failure, shown) = progress.with(|counts| (counts.failure.take(), counts.shown));
        assert_eq!(failure, None);
        let each = start.elapsed().as_secs_f64() * 1000.0 / f64::from(shown);
        println!("{shown} of {} pictures, {each:.2} ms each", starts.len() - 1);

        let output = OUTPUT.lock().unwrap();
        let surface = output.surface.as_ref().unwrap();
        // SAFETY: as in `Decoder::open`.
        let (ours, theirs) = unsafe {
            let ours = columns(&surface.texture.GetDevice().unwrap(), &surface.texture);
            let mut other = None;
            let flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT;
            let hardware = D3D_DRIVER_TYPE_HARDWARE;
            let none = HMODULE::default();
            D3D11CreateDevice(None, hardware, none, flags, None, D3D11_SDK_VERSION, Some(&mut other), None, None).unwrap();
            let other = other.unwrap();
            let mut shared: Option<ID3D11Texture2D> = None;
            other.OpenSharedResource(surface.handle, &mut shared).unwrap();
            (ours, columns(&other, &shared.unwrap()))
        };
        println!("decoded: {ours:?}\nshared:  {theirs:?}");
        let bars = [[255, 0, 0], [0, 255, 0], [255, 255, 0], [0, 0, 255], [255, 0, 255], [0, 255, 255]];
        for (seen, bar) in ours.iter().chain(&theirs).zip(bars.iter().cycle()) {
            assert!(seen.iter().zip(bar).all(|(seen, bar)| seen.abs_diff(*bar) < 12), "{seen:?} isn't {bar:?}");
        }
    }
}
