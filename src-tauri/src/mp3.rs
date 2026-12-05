use std::sync::mpsc::{self, SyncSender};

type Audio = Result<Vec<u8>, String>;
type Job = (Option<Vec<u8>>, SyncSender<Audio>);

pub const UNAVAILABLE: &str = "mp3_encoder_unavailable";

pub struct Worker(SyncSender<Job>);

impl Worker {
    pub fn start() -> Result<Self, String> {
        #[cfg(not(windows))]
        return Err(UNAVAILABLE.into());
        #[cfg(windows)]
        {
            let (send, receive) = mpsc::sync_channel::<Job>(0);
            let (ready, started) = mpsc::sync_channel(0);
            std::thread::Builder::new()
                .name("mp3-encoder".into())
                .spawn(move || {
                    let encoder = native::Encoder::new();
                    match encoder {
                        Ok(mut encoder) => {
                            if ready.send(Ok(())).is_err() {
                                return;
                            }
                            while let Ok((pcm, result)) = receive.recv() {
                                let finish = pcm.is_none();
                                let bytes = match pcm {
                                    Some(pcm) => encoder.encode(&pcm),
                                    None => encoder.finish(),
                                }
                                .map_err(|error| format!("Media Foundation MP3: {error}"));
                                let failed = bytes.is_err();
                                if result.send(bytes).is_err() || finish || failed {
                                    break;
                                }
                            }
                        }
                        Err(error) => {
                            let _ = ready.send(Err(format!("{UNAVAILABLE}: {error}")));
                        }
                    }
                })
                .map_err(|error| format!("{UNAVAILABLE}: {error}"))?;
            started.recv().map_err(|_| UNAVAILABLE.to_string())??;
            Ok(Self(send))
        }
    }

    pub fn process(&self, pcm: Option<&[u8]>) -> Audio {
        let (send, receive) = mpsc::sync_channel(0);
        self.0
            .send((pcm.map(<[u8]>::to_vec), send))
            .map_err(|_| "The Windows MP3 encoder stopped.".to_string())?;
        receive
            .recv()
            .map_err(|_| "The Windows MP3 encoder stopped.".to_string())?
    }
}

#[cfg(windows)]
mod native {
    use std::{
        mem::{self, ManuallyDrop},
        ptr, slice,
    };
    use windows::{
        core::{s, w, Error, Interface, Result, HRESULT, PCSTR},
        Win32::{
            Foundation::{FreeLibrary, E_FAIL, HMODULE},
            Media::{
                Audio::WAVEFORMATEX,
                DirectShow::{MPEGLAYER3WAVEFORMAT, MPEGLAYER3WAVEFORMAT_FLAGS},
                MediaFoundation::*,
            },
            System::{
                Com::{
                    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
                    COINIT_MULTITHREADED,
                },
                LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32},
            },
        },
    };

    const RATE: u32 = 48_000;
    const PCM_BYTES: u32 = RATE * 2;
    const MP3_BYTES: u32 = 16_000;

    struct Com;
    impl Com {
        fn initialize() -> Result<Self> {
            unsafe {
                CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
            }
            Ok(Self)
        }
    }
    impl Drop for Com {
        fn drop(&mut self) {
            unsafe { CoUninitialize() }
        }
    }

    struct Library(HMODULE);
    impl Library {
        fn procedure<T: Copy>(&self, name: PCSTR) -> Result<T> {
            let address = unsafe { GetProcAddress(self.0, name) }.ok_or_else(Error::from_thread)?;
            // Each call site supplies the ABI signature of the named SDK export.
            Ok(unsafe { mem::transmute_copy(&address) })
        }
    }
    impl Drop for Library {
        fn drop(&mut self) {
            let _ = unsafe { FreeLibrary(self.0) };
        }
    }

    type Create<T> = unsafe extern "system" fn(*mut Option<T>) -> HRESULT;
    struct MediaFoundation {
        shutdown: unsafe extern "system" fn() -> HRESULT,
        create_sample: Create<IMFSample>,
        create_buffer: unsafe extern "system" fn(u32, *mut Option<IMFMediaBuffer>) -> HRESULT,
        create_type: Create<IMFMediaType>,
        wave_type:
            unsafe extern "system" fn(*mut core::ffi::c_void, *const WAVEFORMATEX, u32) -> HRESULT,
        _library: Library,
    }

    impl MediaFoundation {
        fn start() -> Result<Self> {
            // A delay-loaded, system-directory DLL lets WebM run on Windows N
            // even when Media Foundation is missing.
            let library = Library(unsafe {
                LoadLibraryExW(w!("mfplat.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32)?
            });
            let start: unsafe extern "system" fn(u32, u32) -> HRESULT =
                library.procedure(s!("MFStartup"))?;
            let shutdown = library.procedure(s!("MFShutdown"))?;
            let create_sample = library.procedure(s!("MFCreateSample"))?;
            let create_buffer = library.procedure(s!("MFCreateMemoryBuffer"))?;
            let create_type = library.procedure(s!("MFCreateMediaType"))?;
            let wave_type = library.procedure(s!("MFInitMediaTypeFromWaveFormatEx"))?;
            unsafe {
                start(MF_VERSION, 0).ok()?;
            }
            Ok(Self {
                shutdown,
                create_sample,
                create_buffer,
                create_type,
                wave_type,
                _library: library,
            })
        }

        fn sample(&self, capacity: u32) -> Result<(IMFSample, IMFMediaBuffer)> {
            let mut sample = None;
            let mut buffer = None;
            unsafe {
                (self.create_sample)(&mut sample).ok()?;
                (self.create_buffer)(capacity, &mut buffer).ok()?;
                let sample = sample.ok_or(E_FAIL)?;
                let buffer = buffer.ok_or(E_FAIL)?;
                sample.AddBuffer(&buffer)?;
                Ok((sample, buffer))
            }
        }

        fn media_type(&self) -> Result<IMFMediaType> {
            let mut value = None;
            unsafe {
                (self.create_type)(&mut value).ok()?;
            }
            value.ok_or_else(|| E_FAIL.into())
        }
    }
    impl Drop for MediaFoundation {
        fn drop(&mut self) {
            let _ = unsafe { (self.shutdown)() };
        }
    }

    pub struct Encoder {
        transform: IMFTransform,
        samples: u64,
        info: MFT_OUTPUT_STREAM_INFO,
        mf: MediaFoundation,
        _com: Com,
    }

    fn ticks(samples: u64) -> i64 {
        (samples * 10_000_000 / u64::from(RATE)) as i64
    }

    impl Encoder {
        pub fn new() -> Result<Self> {
            let com = Com::initialize()?;
            let mf = MediaFoundation::start()?;
            unsafe {
                let transform: IMFTransform =
                    CoCreateInstance(&MP3ACMCodecWrapper, None, CLSCTX_INPROC_SERVER)?;
                let output = mf.media_type()?;
                let format = MPEGLAYER3WAVEFORMAT {
                    wfx: WAVEFORMATEX {
                        wFormatTag: 0x55,
                        nChannels: 1,
                        nSamplesPerSec: RATE,
                        nAvgBytesPerSec: MP3_BYTES,
                        nBlockAlign: 1,
                        wBitsPerSample: 0,
                        cbSize: 12,
                    },
                    wID: 1,
                    fdwFlags: MPEGLAYER3WAVEFORMAT_FLAGS(2),
                    nBlockSize: 384,
                    nFramesPerBlock: 1,
                    nCodecDelay: 0,
                };
                (mf.wave_type)(
                    output.as_raw(),
                    ptr::addr_of!(format.wfx),
                    mem::size_of_val(&format) as u32,
                )
                .ok()?;
                transform.SetOutputType(0, &output, 0)?;
                let input = mf.media_type()?;
                input.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
                input.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)?;
                input.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
                input.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, RATE)?;
                input.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 1)?;
                input.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 2)?;
                input.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, PCM_BYTES)?;
                transform.SetInputType(0, &input, 0)?;
                transform.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
                transform.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
                let info = transform.GetOutputStreamInfo(0)?;
                Ok(Self {
                    transform,
                    samples: 0,
                    info,
                    mf,
                    _com: com,
                })
            }
        }

        pub fn encode(&mut self, pcm: &[u8]) -> Result<Vec<u8>> {
            let (sample, buffer) = self.mf.sample(pcm.len() as u32)?;
            let mut address = ptr::null_mut();
            let end = self.samples + pcm.len() as u64 / 2;
            unsafe {
                buffer.Lock(&mut address, None, None)?;
                ptr::copy_nonoverlapping(pcm.as_ptr(), address, pcm.len());
                buffer.Unlock()?;
                buffer.SetCurrentLength(pcm.len() as u32)?;
                sample.SetSampleTime(ticks(self.samples))?;
                sample.SetSampleDuration(ticks(end) - ticks(self.samples))?;
                self.transform.ProcessInput(0, &sample, 0)?;
            }
            self.samples = end;
            self.output()
        }

        pub fn finish(&self) -> Result<Vec<u8>> {
            unsafe {
                self.transform
                    .ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0)?;
                self.transform
                    .ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0)?;
            }
            self.output()
        }

        fn output(&self) -> Result<Vec<u8>> {
            let mut bytes = Vec::new();
            loop {
                let provides = self.info.dwFlags & MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32 != 0;
                let supplied = if provides {
                    None
                } else {
                    Some(self.mf.sample(self.info.cbSize.max(65_536))?.0)
                };
                let mut output = [MFT_OUTPUT_DATA_BUFFER {
                    pSample: ManuallyDrop::new(supplied),
                    ..Default::default()
                }];
                let mut status = 0;
                unsafe {
                    let result = self.transform.ProcessOutput(0, &mut output, &mut status);
                    drop(ManuallyDrop::take(&mut output[0].pEvents));
                    let sample = ManuallyDrop::take(&mut output[0].pSample);
                    if result
                        .as_ref()
                        .is_err_and(|error| error.code() == MF_E_TRANSFORM_NEED_MORE_INPUT)
                    {
                        break;
                    }
                    result?;
                    let buffer = sample.ok_or(E_FAIL)?.ConvertToContiguousBuffer()?;
                    let mut address = ptr::null_mut();
                    let mut length = 0;
                    buffer.Lock(&mut address, None, Some(&mut length))?;
                    if length != 0 {
                        bytes.extend_from_slice(slice::from_raw_parts(address, length as usize));
                    }
                    buffer.Unlock()?;
                    if length == 0 && output[0].dwStatus == 0 {
                        return Err(E_FAIL.into());
                    }
                    if bytes.len() > crate::recordings::MAX_CHUNK_BYTES {
                        return Err(E_FAIL.into());
                    }
                }
            }
            Ok(bytes)
        }
    }
}
