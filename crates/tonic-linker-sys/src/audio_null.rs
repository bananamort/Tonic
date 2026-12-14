//! Safe Rust wrapper for the null AAudio + OpenSL ES audio shim.

use std::ffi::{c_char, c_void, CStr};
use std::ptr;

pub type AaudioDataCallback =
    Option<extern "C" fn(*mut c_void, *mut c_void, *mut c_void, i32) -> i32>;
pub type AaudioErrorCallback = Option<extern "C" fn(*mut c_void, *mut c_void, i32)>;

pub const AAUDIO_OK: i32 = 0;
pub const AAUDIO_ERROR_ILLEGAL_ARGUMENT: i32 = -898;
pub const AAUDIO_ERROR_INVALID_STATE: i32 = -895;
pub const AAUDIO_ERROR_UNIMPLEMENTED: i32 = -890;
pub const AAUDIO_DIRECTION_OUTPUT: i32 = 0;
pub const AAUDIO_DIRECTION_INPUT: i32 = 1;
pub const AAUDIO_FORMAT_PCM_I16: i32 = 1;
pub const AAUDIO_FORMAT_PCM_FLOAT: i32 = 2;
pub const AAUDIO_FORMAT_PCM_I24_PACKED: i32 = 3;
pub const AAUDIO_FORMAT_PCM_I32: i32 = 4;
pub const AAUDIO_STREAM_STATE_OPEN: i32 = 2;
pub const AAUDIO_STREAM_STATE_STARTED: i32 = 4;
pub const AAUDIO_STREAM_STATE_PAUSED: i32 = 6;
pub const AAUDIO_STREAM_STATE_STOPPED: i32 = 10;

const SL_RESULT_SUCCESS: u32 = 0;
const SL_OBJECT_STATE_REALIZED: u32 = 2;
const SL_DATALOCATOR_ANDROIDSIMPLEBUFFERQUEUE: u32 = 0x8000_07BD;
const SL_DATALOCATOR_OUTPUTMIX: u32 = 4;
const SL_DATAFORMAT_PCM: u32 = 2;
const SL_BYTEORDER_LITTLEENDIAN: u32 = 2;

extern "C" {
    fn tonic_audio_null_available() -> i32;
    fn tonic_audio_null_backend_name() -> *const c_char;
    fn tonic_audio_null_aaudio_streams_opened() -> u64;
    fn tonic_audio_null_aaudio_streams_closed() -> u64;
    fn tonic_audio_null_opensl_engines_created() -> u64;

    fn AAudio_createStreamBuilder(builder: *mut *mut c_void) -> i32;
    fn AAudioStreamBuilder_delete(builder: *mut c_void) -> i32;
    fn AAudioStreamBuilder_openStream(
        builder: *mut c_void,
        stream_out: *mut *mut c_void,
    ) -> i32;
    fn AAudioStreamBuilder_setDirection(builder: *mut c_void, direction: i32);
    fn AAudioStreamBuilder_setFormat(builder: *mut c_void, format: i32);
    fn AAudioStreamBuilder_setBufferCapacityInFrames(builder: *mut c_void, num_frames: i32);
    fn AAudioStreamBuilder_setPerformanceMode(builder: *mut c_void, mode: i32);
    fn AAudioStreamBuilder_setUsage(builder: *mut c_void, usage: i32);
    fn AAudioStreamBuilder_setInputPreset(builder: *mut c_void, preset: i32);
    fn AAudioStreamBuilder_setDataCallback(
        builder: *mut c_void,
        callback: AaudioDataCallback,
        user_data: *mut c_void,
    );
    fn AAudioStreamBuilder_setErrorCallback(
        builder: *mut c_void,
        callback: AaudioErrorCallback,
        user_data: *mut c_void,
    );

    fn AAudioStream_close(stream: *mut c_void) -> i32;
    fn AAudioStream_requestStart(stream: *mut c_void) -> i32;
    fn AAudioStream_requestPause(stream: *mut c_void) -> i32;
    fn AAudioStream_requestStop(stream: *mut c_void) -> i32;
    fn AAudioStream_getState(stream: *mut c_void) -> i32;
    fn AAudioStream_getSampleRate(stream: *mut c_void) -> i32;
    fn AAudioStream_getChannelCount(stream: *mut c_void) -> i32;
    fn AAudioStream_getFormat(stream: *mut c_void) -> i32;
    fn AAudioStream_getFramesPerBurst(stream: *mut c_void) -> i32;
    fn AAudioStream_getBufferCapacityInFrames(stream: *mut c_void) -> i32;
    fn AAudioStream_getBufferSizeInFrames(stream: *mut c_void) -> i32;
    fn AAudioStream_setBufferSizeInFrames(stream: *mut c_void, num_frames: i32) -> i32;
    fn AAudioStream_getXRunCount(stream: *mut c_void) -> i32;
    fn AAudioStream_read(
        stream: *mut c_void,
        buffer: *mut c_void,
        num_frames: i32,
        timeout_nanoseconds: i64,
    ) -> i32;

    fn slCreateEngine(
        p_engine: *mut *mut c_void,
        num_options: u32,
        p_engine_options: *const c_void,
        num_interfaces: u32,
        p_interface_ids: *const *mut c_void,
        p_interface_required: *const u32,
    ) -> u32;

    static SL_IID_ENGINE: *mut c_void;
    static SL_IID_PLAY: *mut c_void;
    static SL_IID_RECORD: *mut c_void;
    static SL_IID_VOLUME: *mut c_void;
    static SL_IID_BUFFERQUEUE: *mut c_void;
    static SL_IID_ANDROIDSIMPLEBUFFERQUEUE: *mut c_void;
    static SL_IID_ANDROIDCONFIGURATION: *mut c_void;
    static SL_IID_OUTPUTMIX: *mut c_void;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AaudioSmokeReport {
    pub sample_rate: i32,
    pub channels: i32,
    pub format: i32,
    pub frames_per_burst: i32,
    pub buffer_capacity: i32,
    pub input_read_frames: i32,
    pub input_all_zero: bool,
    pub streams_opened: u64,
    pub streams_closed: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenSlSmokeReport {
    pub engine_realized: bool,
    pub output_mix_created: bool,
    pub audio_player_created: bool,
    pub play_interface_present: bool,
    pub engines_created: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NullAudioReport {
    pub aaudio: AaudioSmokeReport,
    pub opensl: OpenSlSmokeReport,
}

pub fn available() -> bool {
    // SAFETY: availability query takes no arguments and reads a constant.
    unsafe { tonic_audio_null_available() != 0 }
}

pub fn backend_name() -> String {
    // SAFETY: the shim returns a pointer to a static NUL-terminated string.
    let raw = unsafe { tonic_audio_null_backend_name() };
    if raw.is_null() {
        return String::new();
    }
    // SAFETY: non-null pointer is NUL-terminated by the C API contract.
    unsafe { CStr::from_ptr(raw) }.to_string_lossy().into_owned()
}

pub fn aaudio_streams_opened() -> u64 {
    // SAFETY: counter getter takes no arguments and reads an atomic.
    unsafe { tonic_audio_null_aaudio_streams_opened() }
}

pub fn aaudio_streams_closed() -> u64 {
    // SAFETY: counter getter takes no arguments and reads an atomic.
    unsafe { tonic_audio_null_aaudio_streams_closed() }
}

pub fn opensl_engines_created() -> u64 {
    // SAFETY: counter getter takes no arguments and reads an atomic.
    unsafe { tonic_audio_null_opensl_engines_created() }
}

pub struct AaudioStreamBuilder {
    raw: *mut c_void,
}

impl AaudioStreamBuilder {
    pub fn new() -> Result<Self, String> {
        let mut raw = ptr::null_mut();
        // SAFETY: `raw` is a valid stack out-pointer; the shim writes the new builder pointer.
        let rc = unsafe { AAudio_createStreamBuilder(&mut raw) };
        if rc != AAUDIO_OK || raw.is_null() {
            return Err(format!("AAudio_createStreamBuilder failed: {rc}"));
        }
        Ok(Self { raw })
    }

    pub fn set_direction(&mut self, direction: i32) {
        // SAFETY: builder handle is live for the lifetime of `self`.
        unsafe { AAudioStreamBuilder_setDirection(self.raw, direction) };
    }

    pub fn set_format(&mut self, format: i32) {
        // SAFETY: builder handle is live for the lifetime of `self`.
        unsafe { AAudioStreamBuilder_setFormat(self.raw, format) };
    }

    pub fn set_buffer_capacity_in_frames(&mut self, num_frames: i32) {
        // SAFETY: builder handle is live for the lifetime of `self`.
        unsafe { AAudioStreamBuilder_setBufferCapacityInFrames(self.raw, num_frames) };
    }

    pub fn set_performance_mode(&mut self, mode: i32) {
        // SAFETY: builder handle is live for the lifetime of `self`.
        unsafe { AAudioStreamBuilder_setPerformanceMode(self.raw, mode) };
    }

    pub fn set_usage(&mut self, usage: i32) {
        // SAFETY: builder handle is live for the lifetime of `self`.
        unsafe { AAudioStreamBuilder_setUsage(self.raw, usage) };
    }

    pub fn set_input_preset(&mut self, preset: i32) {
        // SAFETY: builder handle is live for the lifetime of `self`.
        unsafe { AAudioStreamBuilder_setInputPreset(self.raw, preset) };
    }

    pub fn set_data_callback(&mut self, callback: AaudioDataCallback) {
        // SAFETY: builder handle is live and a null user-data pointer is accepted.
        unsafe { AAudioStreamBuilder_setDataCallback(self.raw, callback, ptr::null_mut()) };
    }

    pub fn set_error_callback(&mut self, callback: AaudioErrorCallback) {
        // SAFETY: builder handle is live and a null user-data pointer is accepted.
        unsafe { AAudioStreamBuilder_setErrorCallback(self.raw, callback, ptr::null_mut()) };
    }

    pub fn open_stream(&self) -> Result<AaudioStream, String> {
        let mut raw = ptr::null_mut();
        // SAFETY: builder handle is live and `raw` is a valid out-pointer.
        let rc = unsafe { AAudioStreamBuilder_openStream(self.raw, &mut raw) };
        if rc != AAUDIO_OK || raw.is_null() {
            return Err(format!("AAudioStreamBuilder_openStream failed: {rc}"));
        }
        Ok(AaudioStream { raw })
    }
}

impl Drop for AaudioStreamBuilder {
    fn drop(&mut self) {
        if self.raw.is_null() {
            return;
        }
        // SAFETY: `raw` is a live builder allocated by AAudio_createStreamBuilder and freed once here.
        unsafe { AAudioStreamBuilder_delete(self.raw) };
    }
}

pub struct AaudioStream {
    raw: *mut c_void,
}

impl AaudioStream {
    fn close_raw(&mut self) -> i32 {
        if self.raw.is_null() {
            return AAUDIO_OK;
        }
        // SAFETY: `raw` is a live stream handle owned by this wrapper and closed once.
        let rc = unsafe { AAudioStream_close(self.raw) };
        self.raw = ptr::null_mut();
        rc
    }

    pub fn close(mut self) -> Result<(), String> {
        let rc = self.close_raw();
        if rc == AAUDIO_OK {
            Ok(())
        } else {
            Err(format!("AAudioStream_close failed: {rc}"))
        }
    }

    pub fn request_start(&mut self) -> i32 {
        // SAFETY: stream handle is live for the lifetime of `self`.
        unsafe { AAudioStream_requestStart(self.raw) }
    }

    pub fn request_pause(&mut self) -> i32 {
        // SAFETY: stream handle is live for the lifetime of `self`.
        unsafe { AAudioStream_requestPause(self.raw) }
    }

    pub fn request_stop(&mut self) -> i32 {
        // SAFETY: stream handle is live for the lifetime of `self`.
        unsafe { AAudioStream_requestStop(self.raw) }
    }

    pub fn get_state(&self) -> i32 {
        // SAFETY: stream handle is live for the lifetime of `self`.
        unsafe { AAudioStream_getState(self.raw) }
    }

    pub fn get_sample_rate(&self) -> i32 {
        // SAFETY: stream handle is live for the lifetime of `self`.
        unsafe { AAudioStream_getSampleRate(self.raw) }
    }

    pub fn get_channel_count(&self) -> i32 {
        // SAFETY: stream handle is live for the lifetime of `self`.
        unsafe { AAudioStream_getChannelCount(self.raw) }
    }

    pub fn get_format(&self) -> i32 {
        // SAFETY: stream handle is live for the lifetime of `self`.
        unsafe { AAudioStream_getFormat(self.raw) }
    }

    pub fn get_frames_per_burst(&self) -> i32 {
        // SAFETY: stream handle is live for the lifetime of `self`.
        unsafe { AAudioStream_getFramesPerBurst(self.raw) }
    }

    pub fn get_buffer_capacity_in_frames(&self) -> i32 {
        // SAFETY: stream handle is live for the lifetime of `self`.
        unsafe { AAudioStream_getBufferCapacityInFrames(self.raw) }
    }

    pub fn get_buffer_size_in_frames(&self) -> i32 {
        // SAFETY: stream handle is live for the lifetime of `self`.
        unsafe { AAudioStream_getBufferSizeInFrames(self.raw) }
    }

    pub fn set_buffer_size_in_frames(&mut self, num_frames: i32) -> i32 {
        // SAFETY: stream handle is live for the lifetime of `self`.
        unsafe { AAudioStream_setBufferSizeInFrames(self.raw, num_frames) }
    }

    pub fn get_xrun_count(&self) -> i32 {
        // SAFETY: stream handle is live for the lifetime of `self`.
        unsafe { AAudioStream_getXRunCount(self.raw) }
    }

    pub fn read(
        &mut self,
        buffer: &mut [u8],
        num_frames: i32,
        timeout_nanoseconds: i64,
    ) -> i32 {
        // SAFETY: stream handle is live and `buffer` is valid for its full length.
        unsafe {
            AAudioStream_read(
                self.raw,
                buffer.as_mut_ptr().cast::<c_void>(),
                num_frames,
                timeout_nanoseconds,
            )
        }
    }

    pub fn read_zeros(&mut self, num_frames: i32) -> Result<Vec<u8>, String> {
        if num_frames <= 0 {
            return Err("frame count must be positive".to_string());
        }
        let bytes_per_sample = match self.get_format() {
            AAUDIO_FORMAT_PCM_I16 => 2usize,
            AAUDIO_FORMAT_PCM_FLOAT | AAUDIO_FORMAT_PCM_I32 => 4usize,
            AAUDIO_FORMAT_PCM_I24_PACKED => 3usize,
            other => return Err(format!("unsupported PCM format {other}")),
        };
        let channels = usize::try_from(self.get_channel_count())
            .map_err(|_| "invalid channel count".to_string())?;
        let frames = usize::try_from(num_frames)
            .map_err(|_| "invalid frame count".to_string())?;
        let len = frames
            .checked_mul(channels)
            .and_then(|samples| samples.checked_mul(bytes_per_sample))
            .ok_or_else(|| "audio read buffer size overflow".to_string())?;
        let mut buffer = vec![0u8; len];
        let rc = self.read(&mut buffer, num_frames, 0);
        if rc == num_frames {
            Ok(buffer)
        } else {
            Err(format!(
                "AAudioStream_read returned {rc}, expected {num_frames}"
            ))
        }
    }
}

impl Drop for AaudioStream {
    fn drop(&mut self) {
        let _ = self.close_raw();
    }
}

#[allow(dead_code)]
#[repr(C)]
struct SlObjectVtable {
    realize: Option<unsafe extern "C" fn(*const *const SlObjectVtable, u32) -> u32>,
    resume: Option<unsafe extern "C" fn(*const *const SlObjectVtable, u32) -> u32>,
    get_state: Option<unsafe extern "C" fn(*const *const SlObjectVtable, *mut u32) -> u32>,
    get_interface: Option<
        unsafe extern "C" fn(
            *const *const SlObjectVtable,
            *mut c_void,
            *mut c_void,
        ) -> u32,
    >,
    register_callback: Option<
        unsafe extern "C" fn(*const *const SlObjectVtable, *mut c_void, *mut c_void) -> u32,
    >,
    abort_async_operation: Option<unsafe extern "C" fn(*const *const SlObjectVtable)>,
    destroy: Option<unsafe extern "C" fn(*const *const SlObjectVtable)>,
    set_priority: Option<
        unsafe extern "C" fn(*const *const SlObjectVtable, i32, u32) -> u32,
    >,
    get_priority: Option<
        unsafe extern "C" fn(*const *const SlObjectVtable, *mut i32, *mut u32) -> u32,
    >,
    set_loss_of_control_interfaces: Option<
        unsafe extern "C" fn(*const *const SlObjectVtable, i16, *mut c_void, u32) -> u32,
    >,
}

#[allow(dead_code)]
#[repr(C)]
struct SlEngineVtable {
    create_led_device: Option<unsafe extern "C" fn()>,
    create_vibra_device: Option<unsafe extern "C" fn()>,
    create_audio_player: Option<
        unsafe extern "C" fn(
            *mut c_void,
            *mut *mut c_void,
            *mut SlDataSource,
            *mut SlDataSink,
            u32,
            *const *mut c_void,
            *const u32,
        ) -> u32,
    >,
    create_audio_recorder: Option<unsafe extern "C" fn()>,
    create_midi_player: Option<unsafe extern "C" fn()>,
    create_listener: Option<unsafe extern "C" fn()>,
    create_3d_group: Option<unsafe extern "C" fn()>,
    create_output_mix: Option<
        unsafe extern "C" fn(
            *mut c_void,
            *mut *mut c_void,
            u32,
            *const *mut c_void,
            *const u32,
        ) -> u32,
    >,
    create_metadata_extractor: Option<unsafe extern "C" fn()>,
    create_extension_object: Option<unsafe extern "C" fn()>,
    query_num_supported_interfaces: Option<unsafe extern "C" fn()>,
    query_supported_interfaces: Option<unsafe extern "C" fn()>,
    query_num_supported_extensions: Option<unsafe extern "C" fn()>,
    query_supported_extension: Option<unsafe extern "C" fn()>,
    is_extension_supported: Option<unsafe extern "C" fn()>,
}

#[allow(dead_code)]
#[repr(C)]
struct SlDataSource {
    locator: *mut c_void,
    format: *mut c_void,
}

type SlDataSink = SlDataSource;

#[allow(dead_code)]
#[repr(C)]
struct SlDataLocatorAndroidSimpleBufferQueue {
    locator_type: u32,
    num_buffers: u32,
}

#[allow(dead_code)]
#[repr(C)]
struct SlDataLocatorOutputMix {
    locator_type: u32,
    output_mix: *mut c_void,
}

#[allow(dead_code)]
#[repr(C)]
struct SlDataFormatPcm {
    format_type: u32,
    num_channels: u32,
    samples_per_sec: u32,
    bits_per_sample: u32,
    container_size: u32,
    channel_mask: u32,
    endianness: u32,
}

struct SlObject {
    raw: *mut c_void,
}

impl SlObject {
    fn new(raw: *mut c_void) -> Self {
        Self { raw }
    }

    fn raw_as_itf(&self) -> *const *const SlObjectVtable {
        self.raw as *const *const SlObjectVtable
    }

    fn vtable(&self) -> Option<&'static SlObjectVtable> {
        // SAFETY: raw points to an OpenSL object whose first field is a vtable
        // pointer that stays valid for the process lifetime.
        let table = unsafe { *(self.raw as *const *const SlObjectVtable) };
        if table.is_null() {
            None
        } else {
            // SAFETY: table points to a static OpenSL vtable owned by the shim.
            Some(unsafe { &*table })
        }
    }

    fn realize(&self) -> Result<(), String> {
        let vtable = self
            .vtable()
            .ok_or_else(|| "OpenSL object has null vtable".to_string())?;
        let func = vtable
            .realize
            .ok_or_else(|| "OpenSL vtable missing Realize".to_string())?;
        // SAFETY: self.raw_as_itf() is the object's SLObjectItf self pointer.
        let rc = unsafe { func(self.raw_as_itf(), 0) };
        if rc == SL_RESULT_SUCCESS {
            Ok(())
        } else {
            Err(format!("OpenSL Realize failed: {rc}"))
        }
    }

    fn get_state(&self) -> Result<u32, String> {
        let vtable = self
            .vtable()
            .ok_or_else(|| "OpenSL object has null vtable".to_string())?;
        let func = vtable
            .get_state
            .ok_or_else(|| "OpenSL vtable missing GetState".to_string())?;
        let mut state = 0u32;
        // SAFETY: state is a valid out pointer and self.raw_as_itf() matches the object.
        let rc = unsafe { func(self.raw_as_itf(), &mut state) };
        if rc == SL_RESULT_SUCCESS {
            Ok(state)
        } else {
            Err(format!("OpenSL GetState failed: {rc}"))
        }
    }

    fn get_interface(&self, iid: *mut c_void) -> Result<*mut c_void, String> {
        let vtable = self
            .vtable()
            .ok_or_else(|| "OpenSL object has null vtable".to_string())?;
        let func = vtable
            .get_interface
            .ok_or_else(|| "OpenSL vtable missing GetInterface".to_string())?;
        let mut interface = ptr::null_mut();
        // SAFETY: interface is a valid out pointer, iid came from an exported
        // SL_IID_* symbol, and self.raw_as_itf() matches the object.
        let rc = unsafe {
            func(
                self.raw_as_itf(),
                iid,
                (&mut interface as *mut *mut c_void).cast::<c_void>(),
            )
        };
        if rc != SL_RESULT_SUCCESS {
            return Err(format!("OpenSL GetInterface failed: {rc}"));
        }
        if interface.is_null() {
            return Err("OpenSL GetInterface returned a null interface".to_string());
        }
        Ok(interface)
    }
}

impl Drop for SlObject {
    fn drop(&mut self) {
        if self.raw.is_null() {
            return;
        }
        if let Some(destroy) = self.vtable().and_then(|vtable| vtable.destroy) {
            // SAFETY: raw is a live OpenSL object owned by this guard and
            // is destroyed exactly once here.
            unsafe { destroy(self.raw_as_itf()) };
        }
        self.raw = ptr::null_mut();
    }
}

struct SlEngine {
    iface: *mut c_void,
}

impl SlEngine {
    fn new(iface: *mut c_void) -> Self {
        Self { iface }
    }

    fn vtable(&self) -> Option<&'static SlEngineVtable> {
        // SAFETY: iface is SLEngineItf returned by GetInterface(SL_IID_ENGINE):
        // the address of the engine's vtable pointer field.
        let table = unsafe { *(self.iface as *const *const SlEngineVtable) };
        if table.is_null() {
            None
        } else {
            // SAFETY: table points to a static OpenSL engine vtable owned by the shim.
            Some(unsafe { &*table })
        }
    }

    fn create_output_mix(&self) -> Result<SlObject, String> {
        let check = self
            .vtable()
            .ok_or_else(|| "OpenSL engine has null vtable".to_string())?;
        let func = check
            .create_output_mix
            .ok_or_else(|| "OpenSL engine vtable missing CreateOutputMix".to_string())?;
        let mut mix = ptr::null_mut();
        // SAFETY: mix is a valid out pointer; zero interface descriptors with
        // null arrays are accepted by the shim.
        let rc = unsafe { func(self.iface, &mut mix, 0, ptr::null(), ptr::null()) };
        if rc != SL_RESULT_SUCCESS || mix.is_null() {
            return Err(format!("OpenSL CreateOutputMix failed: {rc}"));
        }
        Ok(SlObject::new(mix))
    }

    fn create_audio_player(
        &self,
        source: &mut SlDataSource,
        sink: &mut SlDataSink,
    ) -> Result<SlObject, String> {
        let check = self
            .vtable()
            .ok_or_else(|| "OpenSL engine has null vtable".to_string())?;
        let func = check
            .create_audio_player
            .ok_or_else(|| "OpenSL engine vtable missing CreateAudioPlayer".to_string())?;
        let mut player = ptr::null_mut();
        // SAFETY: player is a valid out pointer, source/sink are valid locals,
        // and zero interface descriptors with null arrays are accepted.
        let rc = unsafe {
            func(
                self.iface,
                &mut player,
                source,
                sink,
                0,
                ptr::null(),
                ptr::null(),
            )
        };
        if rc != SL_RESULT_SUCCESS || player.is_null() {
            return Err(format!("OpenSL CreateAudioPlayer failed: {rc}"));
        }
        Ok(SlObject::new(player))
    }
}

pub fn opensl_iid_pointers() -> [usize; 8] {
    // SAFETY: reading the exported SL_IID_* pointer globals is valid once the
    // static audio shim is linked into the executable.
    unsafe {
        [
            SL_IID_ENGINE as usize,
            SL_IID_PLAY as usize,
            SL_IID_RECORD as usize,
            SL_IID_VOLUME as usize,
            SL_IID_BUFFERQUEUE as usize,
            SL_IID_ANDROIDSIMPLEBUFFERQUEUE as usize,
            SL_IID_ANDROIDCONFIGURATION as usize,
            SL_IID_OUTPUTMIX as usize,
        ]
    }
}

extern "C" fn dummy_data_callback(
    _stream: *mut c_void,
    _user_data: *mut c_void,
    _audio_data: *mut c_void,
    _num_frames: i32,
) -> i32 {
    0
}

extern "C" fn dummy_error_callback(
    _stream: *mut c_void,
    _user_data: *mut c_void,
    _error: i32,
) {
}

fn run_aaudio_smoke() -> Result<AaudioSmokeReport, String> {
    let opened_before = aaudio_streams_opened();
    let closed_before = aaudio_streams_closed();

    let mut builder = AaudioStreamBuilder::new()?;
    builder.set_direction(AAUDIO_DIRECTION_OUTPUT);
    builder.set_format(AAUDIO_FORMAT_PCM_FLOAT);
    builder.set_buffer_capacity_in_frames(9216);
    builder.set_performance_mode(1);
    builder.set_usage(1);
    builder.set_input_preset(1);
    builder.set_data_callback(Some(dummy_data_callback));
    builder.set_error_callback(Some(dummy_error_callback));
    let mut stream = builder.open_stream()?;
    drop(builder);

    let sample_rate = stream.get_sample_rate();
    let channels = stream.get_channel_count();
    let format = stream.get_format();
    let frames_per_burst = stream.get_frames_per_burst();
    let buffer_capacity = stream.get_buffer_capacity_in_frames();
    if sample_rate != 48000
        || channels != 2
        || format != AAUDIO_FORMAT_PCM_FLOAT
        || frames_per_burst != 1024
        || buffer_capacity != 1024
    {
        return Err(format!(
            "unexpected AAudio output stream format: {sample_rate} Hz, {channels} ch, format {format}, burst {frames_per_burst}, capacity {buffer_capacity}"
        ));
    }
    if stream.get_state() != AAUDIO_STREAM_STATE_OPEN {
        return Err("AAudio output stream did not open in OPEN state".to_string());
    }
    if stream.set_buffer_size_in_frames(512) != 512
        || stream.get_buffer_size_in_frames() != 512
    {
        return Err("AAudio setBufferSizeInFrames did not take effect".to_string());
    }
    if stream.request_start() != AAUDIO_OK
        || stream.get_state() != AAUDIO_STREAM_STATE_STARTED
        || stream.get_xrun_count() != 0
    {
        return Err("AAudio requestStart did not enter STARTED state".to_string());
    }
    if stream.request_pause() != AAUDIO_OK
        || stream.get_state() != AAUDIO_STREAM_STATE_PAUSED
    {
        return Err("AAudio requestPause did not enter PAUSED state".to_string());
    }
    if stream.request_stop() != AAUDIO_OK
        || stream.get_state() != AAUDIO_STREAM_STATE_STOPPED
    {
        return Err("AAudio requestStop did not enter STOPPED state".to_string());
    }
    stream.close()?;

    let mut input_builder = AaudioStreamBuilder::new()?;
    input_builder.set_direction(AAUDIO_DIRECTION_INPUT);
    input_builder.set_format(AAUDIO_FORMAT_PCM_I16);
    let mut input = input_builder.open_stream()?;
    drop(input_builder);
    if input.get_state() != AAUDIO_STREAM_STATE_OPEN {
        return Err("AAudio input stream did not open in OPEN state".to_string());
    }
    let mut probe = [0u8; 2];
    if input.read(&mut probe, 1, 0) != AAUDIO_ERROR_INVALID_STATE {
        return Err("AAudio input read before start did not fail with INVALID_STATE".to_string());
    }
    if input.request_start() != AAUDIO_OK {
        return Err("AAudio input requestStart failed".to_string());
    }
    let zeros = input.read_zeros(480)?;
    let input_all_zero = zeros.iter().all(|&byte| byte == 0);
    if !input_all_zero {
        return Err("AAudio null input read returned non-zero bytes".to_string());
    }
    if input.request_stop() != AAUDIO_OK {
        return Err("AAudio input requestStop failed".to_string());
    }
    input.close()?;

    let streams_opened = aaudio_streams_opened().saturating_sub(opened_before);
    let streams_closed = aaudio_streams_closed().saturating_sub(closed_before);
    Ok(AaudioSmokeReport {
        sample_rate,
        channels,
        format,
        frames_per_burst,
        buffer_capacity,
        input_read_frames: 480,
        input_all_zero,
        streams_opened,
        streams_closed,
    })
}

fn run_opensl_smoke() -> Result<OpenSlSmokeReport, String> {
    let engines_before = opensl_engines_created();
    let mut raw_engine = ptr::null_mut();
    // SAFETY: raw_engine is a valid out pointer and zero options/interfaces may
    // be passed with null descriptor arrays.
    let rc = unsafe {
        slCreateEngine(
            &mut raw_engine,
            0,
            ptr::null(),
            0,
            ptr::null(),
            ptr::null(),
        )
    };
    if rc != SL_RESULT_SUCCESS || raw_engine.is_null() {
        return Err(format!("slCreateEngine failed: {rc}"));
    }
    let engine = SlObject::new(raw_engine);
    engine.realize()?;
    if engine.get_state()? != SL_OBJECT_STATE_REALIZED {
        return Err("OpenSL engine did not reach REALIZED state".to_string());
    }
    // SAFETY: reading exported SL_IID_* pointer globals is valid after linking the shim.
    let (iid_engine, iid_play) = unsafe { (SL_IID_ENGINE, SL_IID_PLAY) };
    let engine_iface = engine.get_interface(iid_engine)?;
    let engine_api = SlEngine::new(engine_iface);
    let mix = engine_api.create_output_mix()?;
    mix.realize()?;
    if mix.get_state()? != SL_OBJECT_STATE_REALIZED {
        return Err("OpenSL output mix did not reach REALIZED state".to_string());
    }

    let mut src_locator = SlDataLocatorAndroidSimpleBufferQueue {
        locator_type: SL_DATALOCATOR_ANDROIDSIMPLEBUFFERQUEUE,
        num_buffers: 4,
    };
    let mut format = SlDataFormatPcm {
        format_type: SL_DATAFORMAT_PCM,
        num_channels: 2,
        samples_per_sec: 48_000_000,
        bits_per_sample: 16,
        container_size: 16,
        channel_mask: 3,
        endianness: SL_BYTEORDER_LITTLEENDIAN,
    };
    let mut sink_locator = SlDataLocatorOutputMix {
        locator_type: SL_DATALOCATOR_OUTPUTMIX,
        output_mix: mix.raw,
    };
    let mut source = SlDataSource {
        locator: (&mut src_locator as *mut SlDataLocatorAndroidSimpleBufferQueue)
            .cast::<c_void>(),
        format: (&mut format as *mut SlDataFormatPcm).cast::<c_void>(),
    };
    let mut sink = SlDataSource {
        locator: (&mut sink_locator as *mut SlDataLocatorOutputMix).cast::<c_void>(),
        format: ptr::null_mut(),
    };
    let player = engine_api.create_audio_player(&mut source, &mut sink)?;
    player.realize()?;
    if player.get_state()? != SL_OBJECT_STATE_REALIZED {
        return Err("OpenSL audio player did not reach REALIZED state".to_string());
    }
    let _play_interface = player.get_interface(iid_play)?;
    let engines_created = opensl_engines_created().saturating_sub(engines_before);
    Ok(OpenSlSmokeReport {
        engine_realized: true,
        output_mix_created: true,
        audio_player_created: true,
        play_interface_present: true,
        engines_created,
    })
}

pub fn run_smoke() -> Result<NullAudioReport, String> {
    let aaudio = run_aaudio_smoke()?;
    let opensl = run_opensl_smoke()?;
    Ok(NullAudioReport { aaudio, opensl })
}
