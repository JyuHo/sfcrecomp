//! Frontend SDL3 pour sfcrecomp.
//!
//! SDL3 est chargé dynamiquement (`libSDL3.so.0` / `SDL3.dll`) via `libloading`
//! afin que le dépôt et la CI compilent sans dépendre des bibliothèques de
//! développement SDL. Le rendu utilise une texture XRGB8888 dynamique
//! (256×239 ou 512×478 en hi-res/entrelacé), mise à l'échelle ×3 en 256×239
//! dans une fenêtre 768×717 (×1 en 512×478), avec vsync.
//!
//! Entrées : clavier (touches repérées par leur position physique compatible
//! AZERTY et QWERTY) + jusqu'à 8 manettes SDL Gamepad (DualShock 4, Xbox, etc.),
//! souris SDL pour la souris SNES et le SuperScope, multitap 4 manettes par port
//! (sélectionnable par `--port1`/`--port2`).
//! Audio : flux SDL3 stéréo S16 (32 040 Hz fourni par le S-DSP, rééchantillonné
//! par SDL vers le format du périphérique de sortie), avec file d'attente sans
//! perte et régulation douce du ratio de fréquence.

use std::collections::VecDeque;
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

mod bindings;
mod gl;
mod library;
mod rewind;
mod shader;
mod text;
mod theme;

use libloading::Library;
use sfcrecomp_core::cartridge::Coprocessor;
use sfcrecomp_core::cpu::HaltState;
use sfcrecomp_core::replay::Replay;
use sfcrecomp_core::widescreen::WsObj;
use sfcrecomp_core::{InputDevice, Region, Snes, SuperScopeInput};
use sfcrecomp_recomp::OptLevel;

use bindings::Shortcut;

const SDL_INIT_AUDIO: u32 = 0x0000_0010;
const SDL_INIT_VIDEO: u32 = 0x0000_0020;
const SDL_INIT_GAMEPAD: u32 = 0x0000_2000;
const SDL_AUDIO_S16LE: u32 = 0x8010;
const SDL_AUDIO_DEVICE_DEFAULT_PLAYBACK: u32 = 0xFFFF_FFFF;
const SDL_TEXTUREACCESS_STREAMING: c_int = 1;
const SDL_TEXTUREACCESS_TARGET: c_int = 2;
const SDL_PIXELFORMAT_XRGB8888: u32 = 0x1616_1804;
const SDL_PIXELFORMAT_ARGB8888: u32 = 0x1636_2004;
const SDL_EVENT_QUIT: u32 = 0x100;
const SDL_EVENT_MOUSE_BUTTON_DOWN: u32 = 0x401;
const SDL_WINDOW_FULLSCREEN: u64 = 0x0001;
const SDL_WINDOW_RESIZABLE: u64 = 0x0020;
const SDL_WINDOW_OPENGL: u64 = 0x0002;
const SDL_BLENDMODE_NONE: c_int = 0;
const SDL_BLENDMODE_BLEND: c_int = 1;
const SDL_SCALEMODE_NEAREST: c_int = 0;
const SDL_SCALEMODE_LINEAR: c_int = 1;

// Scancodes physiques SDL3 (positions USB HID).
const SC_RETURN: c_int = 40;
const SC_ESCAPE: c_int = 41;
const SC_RIGHT: c_int = 79;
const SC_LEFT: c_int = 80;
const SC_DOWN: c_int = 81;
const SC_UP: c_int = 82;
const SC_P: c_int = 19;
const SC_TAB: c_int = 43;
const SC_1: c_int = 30;
const SC_2: c_int = 31;
const SC_3: c_int = 32;
const SC_4: c_int = 33;
const SC_5: c_int = 34;
const SC_PAGEUP: c_int = 75;
const SC_PAGEDOWN: c_int = 78;

// Masques de boutons souris SDL3 (SDL_GetMouseState / GetRelativeMouseState).
const SDL_BUTTON_LMASK: u32 = 0x01;
const SDL_BUTTON_MMASK: u32 = 0x02;
const SDL_BUTTON_RMASK: u32 = 0x04;

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
struct FRect {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

#[repr(C)]
struct AudioSpec {
    format: u32,
    channels: c_int,
    freq: c_int,
}

#[repr(C)]
struct UiMouseButtonEvent {
    ty: u32,
    reserved: u32,
    timestamp: u64,
    window_id: u32,
    which: u32,
    button: u8,
    down: u8,
    clicks: u8,
    padding: u8,
    x: f32,
    y: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OverlayAction {
    Tab(usize),
    Row(usize),
    Set {
        tab: usize,
        row: usize,
        value: usize,
    },
    Step {
        tab: usize,
        row: usize,
        delta: i32,
    },
    Close,
    Apply,
}

/// Pages du viewer debug en jeu (F6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DebugPage {
    Vram = 0,
    Oam = 1,
    Cgram = 2,
}

impl DebugPage {
    pub(crate) fn next(self) -> Self {
        match self {
            DebugPage::Vram => DebugPage::Oam,
            DebugPage::Oam => DebugPage::Cgram,
            DebugPage::Cgram => DebugPage::Vram,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DebugVramFormat {
    Bpp2,
    Bpp4,
    Bpp8,
    Mode7,
}

impl DebugVramFormat {
    pub(crate) fn words_per_tile(self) -> usize {
        match self {
            DebugVramFormat::Bpp2 => 8,
            DebugVramFormat::Bpp4 => 16,
            DebugVramFormat::Bpp8 | DebugVramFormat::Mode7 => 32,
        }
    }

    pub(crate) fn max_tiles(self) -> usize {
        0x8000 / self.words_per_tile()
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            DebugVramFormat::Bpp2 => "2bpp planaire",
            DebugVramFormat::Bpp4 => "4bpp planaire",
            DebugVramFormat::Bpp8 => "8bpp planaire",
            DebugVramFormat::Mode7 => "8bpp linéaire Mode 7",
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct DebugState {
    pub(crate) page: DebugPage,
    pub(crate) vram_format: DebugVramFormat,
    /// Tuile 4bpp sélectionnée (0..0x800) pour la page VRAM.
    pub(crate) vram_sel: usize,
    /// Sprite sélectionné (0..128) pour la page OAM.
    pub(crate) oam_sel: usize,
    /// Couleur CGRAM sélectionnée (0..256).
    pub(crate) cgram_sel: usize,
}

impl Default for DebugState {
    fn default() -> Self {
        Self {
            page: DebugPage::Vram,
            vram_format: DebugVramFormat::Bpp4,
            vram_sel: 0,
            oam_sel: 0,
            cgram_sel: 0,
        }
    }
}

/// Copie de l'état PPU affiché par les viewers debug (mise à jour à chaque
/// frame uniquement quand le viewer est ouvert).
#[derive(Debug, Clone)]
pub(crate) struct DebugSnapshot {
    pub(crate) vram: Vec<u16>,
    pub(crate) cgram: [u16; 256],
    pub(crate) oam: [u8; 544],
    pub(crate) bgmode: u8,
    pub(crate) obsel: u8,
    pub(crate) inidisp: u8,
    pub(crate) tm: u8,
    pub(crate) ts: u8,
    pub(crate) setini: u8,
    pub(crate) frame_margin: usize,
    pub(crate) frame: u64,
}

impl DebugSnapshot {
    pub(crate) fn new() -> Self {
        Self {
            vram: vec![0u16; 0x8000],
            cgram: [0u16; 256],
            oam: [0u8; 544],
            bgmode: 0,
            obsel: 0,
            inidisp: 0,
            tm: 0,
            ts: 0,
            setini: 0,
            frame_margin: 0,
            frame: 0,
        }
    }
}

struct ReplayPlayback {
    inputs: Vec<(u16, u16)>,
    pos: usize,
}

type FnInit = unsafe extern "C" fn(u32) -> u8;
type FnInitSubSystem = unsafe extern "C" fn(u32) -> u8;
type FnQuit = unsafe extern "C" fn();
type FnGetError = unsafe extern "C" fn() -> *const c_char;
type FnCreateWindow = unsafe extern "C" fn(*const c_char, c_int, c_int, u64) -> *mut c_void;
type FnDestroyWindow = unsafe extern "C" fn(*mut c_void);
type FnCreateRenderer = unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_void;
type FnDestroyRenderer = unsafe extern "C" fn(*mut c_void);
type FnSetRenderVSync = unsafe extern "C" fn(*mut c_void, c_int) -> u8;
type FnCreateTexture = unsafe extern "C" fn(*mut c_void, u32, c_int, c_int, c_int) -> *mut c_void;
type FnDestroyTexture = unsafe extern "C" fn(*mut c_void);
type FnUpdateTexture = unsafe extern "C" fn(*mut c_void, *const c_void, *const c_void, c_int) -> u8;
type FnRenderClear = unsafe extern "C" fn(*mut c_void) -> u8;
type FnSetDrawColor = unsafe extern "C" fn(*mut c_void, u8, u8, u8, u8) -> u8;
type FnRenderTexture =
    unsafe extern "C" fn(*mut c_void, *mut c_void, *const FRect, *const FRect) -> u8;
type FnRenderPresent = unsafe extern "C" fn(*mut c_void) -> u8;
type FnPollEvent = unsafe extern "C" fn(*mut c_void) -> u8;
type FnGetKeyboardState = unsafe extern "C" fn(*mut c_int) -> *const u8;
type FnGetGamepads = unsafe extern "C" fn(*mut c_int) -> *mut u32;
type FnFree = unsafe extern "C" fn(*mut c_void);
type FnOpenGamepad = unsafe extern "C" fn(u32) -> *mut c_void;
type FnCloseGamepad = unsafe extern "C" fn(*mut c_void);
type FnGetGamepadButton = unsafe extern "C" fn(*mut c_void, c_int) -> u8;
type FnGetGamepadAxis = unsafe extern "C" fn(*mut c_void, c_int) -> i16;
type FnGamepadConnected = unsafe extern "C" fn(*mut c_void) -> u8;
type FnGetGamepadName = unsafe extern "C" fn(*mut c_void) -> *const c_char;
type FnOpenAudioDeviceStream =
    unsafe extern "C" fn(u32, *const AudioSpec, *mut c_void, *mut c_void) -> *mut c_void;
type FnSetAudioStreamFormat =
    unsafe extern "C" fn(*mut c_void, *const AudioSpec, *const AudioSpec) -> u8;
type FnPutAudioStreamData = unsafe extern "C" fn(*mut c_void, *const c_void, c_int) -> u8;
type FnGetAudioStreamQueued = unsafe extern "C" fn(*mut c_void) -> c_int;
type FnResumeAudioStreamDevice = unsafe extern "C" fn(*mut c_void) -> u8;
type FnDestroyAudioStream = unsafe extern "C" fn(*mut c_void);
type FnSetAudioStreamFrequencyRatio = unsafe extern "C" fn(*mut c_void, f32) -> u8;
type FnGetMouseState = unsafe extern "C" fn(*mut f32, *mut f32) -> u32;
type FnGetRelativeMouseState = unsafe extern "C" fn(*mut f32, *mut f32) -> u32;
type FnSetRenderTarget = unsafe extern "C" fn(*mut c_void, *mut c_void) -> u8;
type FnSetTextureScaleMode = unsafe extern "C" fn(*mut c_void, c_int) -> u8;
type FnSetRenderDrawBlendMode = unsafe extern "C" fn(*mut c_void, c_int) -> u8;
type FnRenderFillRects = unsafe extern "C" fn(*mut c_void, *const FRect, c_int) -> u8;
type FnSetWindowSize = unsafe extern "C" fn(*mut c_void, c_int, c_int) -> u8;
type FnSetWindowFullscreen = unsafe extern "C" fn(*mut c_void, u64) -> u8;
type FnGetWindowSizeInPixels = unsafe extern "C" fn(*mut c_void, *mut c_int, *mut c_int) -> u8;
type FnStartTextInput = unsafe extern "C" fn(*mut c_void) -> u8;
type FnStopTextInput = unsafe extern "C" fn(*mut c_void);
type FnRenderReadPixels = unsafe extern "C" fn(*mut c_void, *const c_void) -> *mut c_void;
type FnSaveBmp = unsafe extern "C" fn(*mut c_void, *const c_char) -> u8;
type FnDestroySurface = unsafe extern "C" fn(*mut c_void);
type FnConvertSurface = unsafe extern "C" fn(*mut c_void, u32) -> *mut c_void;
type FnGlSetAttribute = unsafe extern "C" fn(c_int, c_int) -> u8;
type FnGlCreateContext = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type FnGlDestroyContext = unsafe extern "C" fn(*mut c_void);
type FnGlMakeCurrent = unsafe extern "C" fn(*mut c_void, *mut c_void) -> u8;
type FnGlSetSwapInterval = unsafe extern "C" fn(c_int) -> u8;
type FnGlSwapWindow = unsafe extern "C" fn(*mut c_void) -> u8;
type FnDialogCallback = unsafe extern "C" fn(*mut c_void, *const *const c_char, c_int);
type FnGetWindowFlags = unsafe extern "C" fn(*mut c_void) -> u64;
type FnKeyFromScancode = unsafe extern "C" fn(c_int, u16, bool) -> u32;
type FnKeyName = unsafe extern "C" fn(u32) -> *const c_char;
type FnOpenUrl = unsafe extern "C" fn(*const c_char) -> bool;
type FnShowOpenFileDialog = unsafe extern "C" fn(
    FnDialogCallback,
    *mut c_void,
    *mut c_void,
    *const c_void,
    c_int,
    *const c_char,
    bool,
);
type FnShowOpenFolderDialog =
    unsafe extern "C" fn(FnDialogCallback, *mut c_void, *mut c_void, *const c_char, bool);
type FnGlGetProcAddress = unsafe extern "C" fn(*const c_char) -> *const c_void;

struct Sdl {
    _lib: Library,
    init: FnInit,
    init_subsystem: FnInitSubSystem,
    quit: FnQuit,
    get_error: FnGetError,
    create_window: FnCreateWindow,
    destroy_window: FnDestroyWindow,
    create_renderer: FnCreateRenderer,
    destroy_renderer: FnDestroyRenderer,
    set_render_vsync: FnSetRenderVSync,
    create_texture: FnCreateTexture,
    destroy_texture: FnDestroyTexture,
    update_texture: FnUpdateTexture,
    render_clear: FnRenderClear,
    set_draw_color: FnSetDrawColor,
    render_texture: FnRenderTexture,
    render_present: FnRenderPresent,
    poll_event: FnPollEvent,
    get_keyboard_state: FnGetKeyboardState,
    get_gamepads: FnGetGamepads,
    free: FnFree,
    open_gamepad: FnOpenGamepad,
    close_gamepad: FnCloseGamepad,
    get_gamepad_button: FnGetGamepadButton,
    get_gamepad_axis: FnGetGamepadAxis,
    gamepad_connected: FnGamepadConnected,
    get_gamepad_name: FnGetGamepadName,
    get_mouse_state: Option<FnGetMouseState>,
    get_relative_mouse_state: Option<FnGetRelativeMouseState>,
    open_audio_device_stream: Option<FnOpenAudioDeviceStream>,
    set_audio_stream_format: Option<FnSetAudioStreamFormat>,
    put_audio_stream_data: Option<FnPutAudioStreamData>,
    get_audio_stream_queued: Option<FnGetAudioStreamQueued>,
    resume_audio_stream_device: Option<FnResumeAudioStreamDevice>,
    destroy_audio_stream: Option<FnDestroyAudioStream>,
    set_audio_stream_frequency_ratio: Option<FnSetAudioStreamFrequencyRatio>,
    set_render_target: FnSetRenderTarget,
    set_texture_scale_mode: FnSetTextureScaleMode,
    set_render_draw_blend_mode: FnSetRenderDrawBlendMode,
    render_fill_rects: FnRenderFillRects,
    set_window_size: FnSetWindowSize,
    set_window_fullscreen: FnSetWindowFullscreen,
    get_window_size_in_pixels: FnGetWindowSizeInPixels,
    start_text_input: Option<FnStartTextInput>,
    stop_text_input: Option<FnStopTextInput>,
    render_read_pixels: Option<FnRenderReadPixels>,
    save_bmp: Option<FnSaveBmp>,
    destroy_surface: Option<FnDestroySurface>,
    convert_surface: Option<FnConvertSurface>,
    gl_set_attribute: Option<FnGlSetAttribute>,
    gl_create_context: Option<FnGlCreateContext>,
    gl_destroy_context: Option<FnGlDestroyContext>,
    gl_make_current: Option<FnGlMakeCurrent>,
    gl_set_swap_interval: Option<FnGlSetSwapInterval>,
    gl_swap_window: Option<FnGlSwapWindow>,
    gl_get_proc_address: Option<FnGlGetProcAddress>,
    show_open_folder_dialog: Option<FnShowOpenFolderDialog>,
    show_open_file_dialog: Option<FnShowOpenFileDialog>,
    get_window_flags: Option<FnGetWindowFlags>,
    key_from_scancode: Option<FnKeyFromScancode>,
    key_name: Option<FnKeyName>,
    open_url: Option<FnOpenUrl>,
}

impl Sdl {
    fn load() -> Result<Self, String> {
        let mut lib = None;
        let mut last_err = String::new();
        for name in ["libSDL3.so.0", "libSDL3.so", "SDL3.dll", "libSDL3.dylib"] {
            match unsafe { Library::new(name) } {
                Ok(l) => {
                    lib = Some(l);
                    break;
                }
                Err(e) => last_err = e.to_string(),
            }
        }
        let lib = lib.ok_or_else(|| {
            format!("impossible de charger SDL3 (libSDL3.so.0 / SDL3.dll) : {last_err}")
        })?;
        macro_rules! sym {
            ($name:literal : $ty:ty) => {{
                unsafe {
                    let s: libloading::Symbol<$ty> = lib
                        .get($name)
                        .map_err(|e| format!("symbole SDL3 introuvable : {e}"))?;
                    *s
                }
            }};
        }
        let opt = |name: &[u8]| -> Option<*const ()> {
            unsafe { lib.get::<*const ()>(name).ok().map(|s| *s) }
        };
        let open_audio_device_stream = opt(b"SDL_OpenAudioDeviceStream\0")
            .map(|p| unsafe { std::mem::transmute::<*const (), FnOpenAudioDeviceStream>(p) });
        let set_audio_stream_format = opt(b"SDL_SetAudioStreamFormat\0")
            .map(|p| unsafe { std::mem::transmute::<*const (), FnSetAudioStreamFormat>(p) });
        let put_audio_stream_data = opt(b"SDL_PutAudioStreamData\0")
            .map(|p| unsafe { std::mem::transmute::<*const (), FnPutAudioStreamData>(p) });
        let get_audio_stream_queued = opt(b"SDL_GetAudioStreamQueued\0")
            .map(|p| unsafe { std::mem::transmute::<*const (), FnGetAudioStreamQueued>(p) });
        let resume_audio_stream_device = opt(b"SDL_ResumeAudioStreamDevice\0")
            .map(|p| unsafe { std::mem::transmute::<*const (), FnResumeAudioStreamDevice>(p) });
        let destroy_audio_stream = opt(b"SDL_DestroyAudioStream\0")
            .map(|p| unsafe { std::mem::transmute::<*const (), FnDestroyAudioStream>(p) });
        let set_audio_stream_frequency_ratio =
            opt(b"SDL_SetAudioStreamFrequencyRatio\0").map(|p| unsafe {
                std::mem::transmute::<*const (), FnSetAudioStreamFrequencyRatio>(p)
            });
        let get_mouse_state = opt(b"SDL_GetMouseState\0")
            .map(|p| unsafe { std::mem::transmute::<*const (), FnGetMouseState>(p) });
        let get_relative_mouse_state = opt(b"SDL_GetRelativeMouseState\0")
            .map(|p| unsafe { std::mem::transmute::<*const (), FnGetRelativeMouseState>(p) });
        let start_text_input = opt(b"SDL_StartTextInput\0")
            .map(|p| unsafe { std::mem::transmute::<*const (), FnStartTextInput>(p) });
        let stop_text_input = opt(b"SDL_StopTextInput\0")
            .map(|p| unsafe { std::mem::transmute::<*const (), FnStopTextInput>(p) });
        let render_read_pixels = opt(b"SDL_RenderReadPixels\0")
            .map(|p| unsafe { std::mem::transmute::<*const (), FnRenderReadPixels>(p) });
        let save_bmp = opt(b"SDL_SaveBMP\0")
            .map(|p| unsafe { std::mem::transmute::<*const (), FnSaveBmp>(p) });
        let destroy_surface = opt(b"SDL_DestroySurface\0")
            .map(|p| unsafe { std::mem::transmute::<*const (), FnDestroySurface>(p) });
        let convert_surface = opt(b"SDL_ConvertSurface\0")
            .map(|p| unsafe { std::mem::transmute::<*const (), FnConvertSurface>(p) });
        let gl_set_attribute = opt(b"SDL_GL_SetAttribute\0")
            .map(|p| unsafe { std::mem::transmute::<*const (), FnGlSetAttribute>(p) });
        let gl_create_context = opt(b"SDL_GL_CreateContext\0")
            .map(|p| unsafe { std::mem::transmute::<*const (), FnGlCreateContext>(p) });
        let gl_destroy_context = opt(b"SDL_GL_DestroyContext\0")
            .map(|p| unsafe { std::mem::transmute::<*const (), FnGlDestroyContext>(p) });
        let gl_make_current = opt(b"SDL_GL_MakeCurrent\0")
            .map(|p| unsafe { std::mem::transmute::<*const (), FnGlMakeCurrent>(p) });
        let gl_set_swap_interval = opt(b"SDL_GL_SetSwapInterval\0")
            .map(|p| unsafe { std::mem::transmute::<*const (), FnGlSetSwapInterval>(p) });
        let gl_swap_window = opt(b"SDL_GL_SwapWindow\0")
            .map(|p| unsafe { std::mem::transmute::<*const (), FnGlSwapWindow>(p) });
        let gl_get_proc_address = opt(b"SDL_GL_GetProcAddress\0")
            .map(|p| unsafe { std::mem::transmute::<*const (), FnGlGetProcAddress>(p) });
        let show_open_file_dialog = opt(b"SDL_ShowOpenFileDialog\0")
            .map(|p| unsafe { std::mem::transmute::<*const (), FnShowOpenFileDialog>(p) });
        let get_window_flags = opt(b"SDL_GetWindowFlags\0")
            .map(|p| unsafe { std::mem::transmute::<*const (), FnGetWindowFlags>(p) });
        let key_from_scancode = opt(b"SDL_GetKeyFromScancode\0")
            .map(|p| unsafe { std::mem::transmute::<*const (), FnKeyFromScancode>(p) });
        let key_name = opt(b"SDL_GetKeyName\0")
            .map(|p| unsafe { std::mem::transmute::<*const (), FnKeyName>(p) });
        let open_url = opt(b"SDL_OpenURL\0")
            .map(|p| unsafe { std::mem::transmute::<*const (), FnOpenUrl>(p) });
        let show_open_folder_dialog = opt(b"SDL_ShowOpenFolderDialog\0")
            .map(|p| unsafe { std::mem::transmute::<*const (), FnShowOpenFolderDialog>(p) });
        let sdl = Self {
            init: sym!(b"SDL_Init\0": FnInit),
            init_subsystem: sym!(b"SDL_InitSubSystem\0": FnInitSubSystem),
            quit: sym!(b"SDL_Quit\0": FnQuit),
            get_error: sym!(b"SDL_GetError\0": FnGetError),
            create_window: sym!(b"SDL_CreateWindow\0": FnCreateWindow),
            destroy_window: sym!(b"SDL_DestroyWindow\0": FnDestroyWindow),
            create_renderer: sym!(b"SDL_CreateRenderer\0": FnCreateRenderer),
            destroy_renderer: sym!(b"SDL_DestroyRenderer\0": FnDestroyRenderer),
            set_render_vsync: sym!(b"SDL_SetRenderVSync\0": FnSetRenderVSync),
            create_texture: sym!(b"SDL_CreateTexture\0": FnCreateTexture),
            destroy_texture: sym!(b"SDL_DestroyTexture\0": FnDestroyTexture),
            update_texture: sym!(b"SDL_UpdateTexture\0": FnUpdateTexture),
            render_clear: sym!(b"SDL_RenderClear\0": FnRenderClear),
            set_draw_color: sym!(b"SDL_SetRenderDrawColor\0": FnSetDrawColor),
            render_texture: sym!(b"SDL_RenderTexture\0": FnRenderTexture),
            render_present: sym!(b"SDL_RenderPresent\0": FnRenderPresent),
            poll_event: sym!(b"SDL_PollEvent\0": FnPollEvent),
            get_keyboard_state: sym!(b"SDL_GetKeyboardState\0": FnGetKeyboardState),
            get_gamepads: sym!(b"SDL_GetGamepads\0": FnGetGamepads),
            free: sym!(b"SDL_free\0": FnFree),
            open_gamepad: sym!(b"SDL_OpenGamepad\0": FnOpenGamepad),
            close_gamepad: sym!(b"SDL_CloseGamepad\0": FnCloseGamepad),
            get_gamepad_button: sym!(b"SDL_GetGamepadButton\0": FnGetGamepadButton),
            get_gamepad_axis: sym!(b"SDL_GetGamepadAxis\0": FnGetGamepadAxis),
            gamepad_connected: sym!(b"SDL_GamepadConnected\0": FnGamepadConnected),
            get_gamepad_name: sym!(b"SDL_GetGamepadName\0": FnGetGamepadName),
            get_mouse_state,
            get_relative_mouse_state,
            open_audio_device_stream,
            set_audio_stream_format,
            put_audio_stream_data,
            get_audio_stream_queued,
            resume_audio_stream_device,
            destroy_audio_stream,
            set_audio_stream_frequency_ratio,
            set_render_target: sym!(b"SDL_SetRenderTarget\0": FnSetRenderTarget),
            set_texture_scale_mode: sym!(b"SDL_SetTextureScaleMode\0": FnSetTextureScaleMode),
            set_render_draw_blend_mode: sym!(b"SDL_SetRenderDrawBlendMode\0": FnSetRenderDrawBlendMode),
            render_fill_rects: sym!(b"SDL_RenderFillRects\0": FnRenderFillRects),
            set_window_size: sym!(b"SDL_SetWindowSize\0": FnSetWindowSize),
            set_window_fullscreen: sym!(b"SDL_SetWindowFullscreen\0": FnSetWindowFullscreen),
            get_window_size_in_pixels: sym!(b"SDL_GetWindowSizeInPixels\0": FnGetWindowSizeInPixels),
            start_text_input,
            stop_text_input,
            render_read_pixels,
            save_bmp,
            destroy_surface,
            convert_surface,
            gl_set_attribute,
            gl_create_context,
            gl_destroy_context,
            gl_make_current,
            gl_set_swap_interval,
            gl_swap_window,
            gl_get_proc_address,
            show_open_folder_dialog,
            show_open_file_dialog,
            get_window_flags,
            key_from_scancode,
            key_name,
            open_url,
            _lib: lib,
        };
        Ok(sdl)
    }

    fn err(&self) -> String {
        unsafe {
            let p = (self.get_error)();
            if p.is_null() {
                "erreur SDL inconnue".to_string()
            } else {
                CStr::from_ptr(p).to_string_lossy().into_owned()
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FilterMode {
    Nearest,
    Linear,
    Scanlines,
}

impl FilterMode {
    const ALL: [FilterMode; 3] = [
        FilterMode::Nearest,
        FilterMode::Linear,
        FilterMode::Scanlines,
    ];

    #[allow(dead_code)]
    fn label(self) -> &'static str {
        match self {
            FilterMode::Nearest => "Net",
            FilterMode::Linear => "Lissé",
            FilterMode::Scanlines => "Lignes CRT",
        }
    }

    fn from_config(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "nearest" => Some(FilterMode::Nearest),
            "linear" | "lineaire" => Some(FilterMode::Linear),
            "scanlines" | "crt" => Some(FilterMode::Scanlines),
            _ => None,
        }
    }

    fn config_value(self) -> &'static str {
        match self {
            FilterMode::Nearest => "nearest",
            FilterMode::Linear => "linear",
            FilterMode::Scanlines => "scanlines",
        }
    }

    fn next(self) -> Self {
        let i = Self::ALL.iter().position(|&x| x == self).unwrap_or(0);
        Self::ALL[(i + 1) % Self::ALL.len()]
    }

    fn prev(self) -> Self {
        let i = Self::ALL.iter().position(|&x| x == self).unwrap_or(0);
        Self::ALL[(i + Self::ALL.len() - 1) % Self::ALL.len()]
    }
}

/// Résolutions 16:9 disponibles (fenêtre et cible de rendu interne).
const RES_PRESETS: [(i32, i32, &str); 4] = [
    (1280, 720, "720P"),
    (1920, 1080, "1080P"),
    (2560, 1440, "1440P"),
    (3840, 2160, "4K UHD"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AspectMode {
    Widescreen16x9,
    Classic4x3,
    Native,
}

impl AspectMode {
    const ALL: [AspectMode; 3] = [
        AspectMode::Widescreen16x9,
        AspectMode::Classic4x3,
        AspectMode::Native,
    ];

    #[allow(dead_code)]
    fn label(self) -> &'static str {
        match self {
            AspectMode::Widescreen16x9 => "16:9",
            AspectMode::Classic4x3 => "4:3",
            AspectMode::Native => "Natif",
        }
    }

    fn config_value(self) -> &'static str {
        match self {
            AspectMode::Widescreen16x9 => "16:9",
            AspectMode::Classic4x3 => "4:3",
            AspectMode::Native => "native",
        }
    }

    fn from_config(v: &str) -> Option<Self> {
        match v.trim().to_ascii_lowercase().as_str() {
            "16:9" | "16x9" | "widescreen" | "wide" | "fill" => Some(AspectMode::Widescreen16x9),
            "4:3" | "4x3" | "classic" => Some(AspectMode::Classic4x3),
            "native" | "natif" => Some(AspectMode::Native),
            _ => None,
        }
    }

    fn next(self) -> Self {
        let i = Self::ALL.iter().position(|&x| x == self).unwrap_or(0);
        Self::ALL[(i + 1) % Self::ALL.len()]
    }

    fn prev(self) -> Self {
        let i = Self::ALL.iter().position(|&x| x == self).unwrap_or(0);
        Self::ALL[(i + Self::ALL.len() - 1) % Self::ALL.len()]
    }
}

fn parse_res_preset(v: &str, default: usize) -> usize {
    let t = v.trim().to_ascii_lowercase();
    match t.as_str() {
        "720p" | "hd" => 0,
        "1080p" | "fhd" => 1,
        "1440p" | "qhd" => 2,
        "4k" | "4k uhd" | "uhd" | "2160p" => 3,
        _ => t
            .parse::<usize>()
            .ok()
            .filter(|&i| i < RES_PRESETS.len())
            .unwrap_or(default),
    }
}

fn preset_dims(index: usize) -> (i32, i32) {
    let (w, h, _) = RES_PRESETS[index.min(RES_PRESETS.len() - 1)];
    (w, h)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Settings {
    /// Index dans RES_PRESETS pour la cible de rendu interne (défaut 4K UHD).
    internal_res: usize,
    filter: FilterMode,
    /// Index dans RES_PRESETS pour la taille de fenêtre 16:9 (défaut 720p).
    window_preset: usize,
    aspect: AspectMode,
    fullscreen: bool,
    show_ips: bool,
    /// Mode sprites BSO : 0 safe, 1 unsafe, 2 clip.
    ws_sprites: u8,
    /// Sortie audio active (mutable via le menu F1).
    audio_enabled: bool,
    /// Preset de shader GLSL RetroArch (`.glslp`) à charger au démarrage
    /// (relatif au dossier du fichier de configuration).
    shader: Option<String>,
    theme: theme::ThemeMode,
    /// Volume de 0 à 100.
    volume: u8,
    /// Délai du son : 0 court, 1 normal, 2 long.
    audio_delay: u8,
    mute_background: bool,
    vsync: bool,
    /// Durée du rembobinage en secondes, 0 pour aucun.
    rewind_seconds: u8,
    /// Taille de l'interface en pour cent.
    ui_size: u8,
    ports: [InputDevice; 2],
    bindings: bindings::Bindings,
    /// Compilateur C choisi ; `None` : détection.
    compiler: Option<String>,
    opt_level: OptLevel,
    /// Compilations en parallèle ; 0 : automatique.
    jobs: u8,
    /// Base de noms locale (DAT).
    dat: Option<PathBuf>,
    /// Réglages généraux mis de côté pendant un jeu qui a les siens : ce sont
    /// eux qui sont enregistrés.
    shared_image: Option<ImageSound>,
}

/// Image et volume, communs ou propres à un jeu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ImageSound {
    aspect: AspectMode,
    filter: FilterMode,
    volume: u8,
}

/// Rembobinage : durées proposées, et un état gardé toutes les 12 images.
const REWIND_CHOICES: [u8; 3] = [0, 10, 30];
const REWIND_INTERVAL: u64 = 12;

const UI_SIZES: [u8; 3] = [100, 115, 130];

const PORT_DEVICES: [(InputDevice, &str, &str); 5] = [
    (InputDevice::Standard, "manette", "Manette"),
    (InputDevice::Mouse, "souris", "Souris"),
    (InputDevice::Multitap, "multitap", "Multitap"),
    (InputDevice::SuperScope, "superscope", "SuperScope"),
    (InputDevice::None, "rien", "Rien"),
];

const OPT_LEVELS: [(OptLevel, &str, &str); 3] = [
    (OptLevel::Light, "legere", "Légère"),
    (OptLevel::Balanced, "equilibree", "Équilibrée"),
    (OptLevel::Strong, "forte", "Forte"),
];

fn is_yes(v: &str) -> bool {
    matches!(v, "1" | "true" | "oui" | "yes")
}

/// Multiplie les échantillons par le volume (0 à 100).
fn apply_volume(samples: &mut [i16], volume: u8) {
    if volume < 100 {
        for s in samples {
            *s = (i32::from(*s) * i32::from(volume) / 100) as i16;
        }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            internal_res: 3, // 3840×2160 (4K UHD)
            filter: FilterMode::Nearest,
            window_preset: 0, // 1280×720
            aspect: AspectMode::Widescreen16x9,
            fullscreen: false,
            show_ips: false,
            ws_sprites: 0,
            audio_enabled: true,
            shader: None,
            theme: theme::ThemeMode::default(),
            volume: 100,
            audio_delay: 1,
            mute_background: true,
            vsync: true,
            rewind_seconds: 10,
            ui_size: 100,
            ports: [InputDevice::Standard; 2],
            bindings: bindings::Bindings::default(),
            compiler: None,
            opt_level: OptLevel::default(),
            jobs: 0,
            dat: None,
            shared_image: None,
        }
    }
}

impl Settings {
    fn image_sound(&self) -> ImageSound {
        ImageSound {
            aspect: self.aspect,
            filter: self.filter,
            volume: self.volume,
        }
    }

    fn set_image_sound(&mut self, image: ImageSound) {
        self.aspect = image.aspect;
        self.filter = image.filter;
        self.volume = image.volume;
    }

    fn parse(text: &str) -> Self {
        let mut s = Self::default();
        for line in text.lines() {
            let line = line.trim();
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let v = v.trim();
            match k.trim() {
                "internal_res" => s.internal_res = parse_res_preset(v, s.internal_res),
                "filter" => {
                    if let Some(f) = FilterMode::from_config(v) {
                        s.filter = f;
                    }
                }
                "window_preset" => s.window_preset = parse_res_preset(v, s.window_preset),
                "aspect" => {
                    if let Some(a) = AspectMode::from_config(v) {
                        s.aspect = a;
                    }
                }
                "fullscreen" => {
                    s.fullscreen = matches!(v, "1" | "true" | "oui" | "yes");
                }
                "show_ips" => {
                    s.show_ips = matches!(v, "1" | "true" | "oui" | "yes");
                }
                "ws_sprites" => {
                    s.ws_sprites = v.parse::<u8>().map(|n| n.min(2)).unwrap_or(0);
                }
                "audio_enabled" => {
                    s.audio_enabled = !matches!(v, "0" | "false" | "non" | "no");
                }
                "theme" => {
                    s.theme = theme::ThemeMode::from_config(v).unwrap_or_default();
                }
                "volume" => s.volume = v.parse().map_or(s.volume, |n: u8| n.min(100)),
                "audio_delay" => s.audio_delay = v.parse().map_or(1, |n: u8| n.min(2)),
                "mute_background" => s.mute_background = is_yes(v),
                "vsync" => s.vsync = is_yes(v),
                "rewind_seconds" => {
                    if let Some(n) = v.parse().ok().filter(|n| REWIND_CHOICES.contains(n)) {
                        s.rewind_seconds = n;
                    }
                }
                "ui_size" => {
                    if let Some(n) = v.parse().ok().filter(|n| UI_SIZES.contains(n)) {
                        s.ui_size = n;
                    }
                }
                "port1" | "port2" => {
                    if let Some((device, ..)) = PORT_DEVICES.iter().find(|(_, id, _)| *id == v) {
                        s.ports[usize::from(k.trim() == "port2")] = *device;
                    }
                }
                "compiler" => s.compiler = Some(v.to_string()).filter(|v| !v.is_empty()),
                "opt_level" => {
                    if let Some((level, ..)) = OPT_LEVELS.iter().find(|(_, id, _)| *id == v) {
                        s.opt_level = *level;
                    }
                }
                "jobs" => s.jobs = v.parse().unwrap_or(0),
                "dat" => s.dat = Some(PathBuf::from(v)).filter(|p| !p.as_os_str().is_empty()),
                "shader" => {
                    let v = v.trim();
                    s.shader = if v.is_empty() {
                        None
                    } else {
                        Some(v.to_string())
                    };
                }
                other => s.bindings.parse_line(other, v),
            }
        }
        s
    }

    fn serialize(&self) -> String {
        let image = self.shared_image.unwrap_or(self.image_sound());
        let mut out = format!(
            "internal_res={}\nfilter={}\nwindow_preset={}\naspect={}\nfullscreen={}\nshow_ips={}\nws_sprites={}\naudio_enabled={}\ntheme={}\n",
            self.internal_res,
            image.filter.config_value(),
            self.window_preset,
            image.aspect.config_value(),
            if self.fullscreen { 1 } else { 0 },
            if self.show_ips { 1 } else { 0 },
            self.ws_sprites,
            if self.audio_enabled { 1 } else { 0 },
            self.theme.config_value()
        );
        if let Some(shader) = &self.shader {
            if !shader.is_empty() {
                out.push_str(&format!("shader={shader}\n"));
            }
        }
        let port = |device| {
            let found = PORT_DEVICES.iter().find(|(d, ..)| *d == device);
            found.map_or("manette", |(_, id, _)| id)
        };
        let opt_level = OPT_LEVELS.iter().find(|(l, ..)| *l == self.opt_level);
        out.push_str(&format!(
            "volume={}\naudio_delay={}\nmute_background={}\nvsync={}\nrewind_seconds={}\nui_size={}\nport1={}\nport2={}\nopt_level={}\njobs={}\n",
            image.volume,
            self.audio_delay,
            u8::from(self.mute_background),
            u8::from(self.vsync),
            self.rewind_seconds,
            self.ui_size,
            port(self.ports[0]),
            port(self.ports[1]),
            opt_level.map_or("equilibree", |(_, id, _)| id),
            self.jobs,
        ));
        if let Some(compiler) = &self.compiler {
            out.push_str(&format!("compiler={compiler}\n"));
        }
        if let Some(dat) = &self.dat {
            out.push_str(&format!("dat={}\n", dat.display()));
        }
        out.push_str(&self.bindings.to_text());
        out
    }

    fn load() -> Self {
        let Some(path) = config_path() else {
            return Self::default();
        };
        match std::fs::read_to_string(&path) {
            Ok(text) => Self::parse(&text),
            Err(_) => Self::default(),
        }
    }

    fn save(&self) {
        let Some(path) = config_path() else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(path, self.serialize());
    }
}

fn config_path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("SFCRECOMP_CONFIG") {
        if !p.is_empty() {
            return Some(PathBuf::from(p));
        }
    }
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME") {
        if !xdg.is_empty() {
            return Some(PathBuf::from(xdg).join("sfcrecomp").join("settings.conf"));
        }
    }
    if let Some(home) = std::env::var_os("HOME") {
        if !home.is_empty() {
            return Some(
                PathBuf::from(home)
                    .join(".config")
                    .join("sfcrecomp")
                    .join("settings.conf"),
            );
        }
    }
    if let Some(appdata) = std::env::var_os("APPDATA") {
        if !appdata.is_empty() {
            return Some(
                PathBuf::from(appdata)
                    .join("sfcrecomp")
                    .join("settings.conf"),
            );
        }
    }
    None
}

/// Résout un preset de shader relatif au dossier du fichier de configuration.
fn resolve_shader_path(raw: &str) -> PathBuf {
    let p = PathBuf::from(raw);
    if p.is_absolute() {
        return p;
    }
    if let Some(cfg) = config_path() {
        if let Some(parent) = cfg.parent() {
            if !parent.as_os_str().is_empty() {
                return parent.join(p);
            }
        }
    }
    p
}

/// Preset de shader découvert sous `<config>/shaders/`.
struct ShaderPresetEntry {
    label: String,
    path: PathBuf,
    setting: String,
}

/// Convertit un chemin de preset en valeur `shader=` de `settings.conf`
/// (relatif au dossier de configuration si possible).
fn shader_setting_value(path: &Path) -> String {
    if let Some(cfg) = config_path() {
        if let Some(parent) = cfg.parent() {
            if let Ok(rel) = path.strip_prefix(parent) {
                return rel.to_string_lossy().replace('\\', "/");
            }
        }
    }
    path.to_string_lossy().into_owned()
}

fn scan_shader_presets_in(root: &Path) -> Vec<ShaderPresetEntry> {
    fn walk(root: &Path, dir: &Path, depth: usize, out: &mut Vec<ShaderPresetEntry>) {
        if depth > 6 || out.len() >= 64 {
            return;
        }
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        let mut entries: Vec<_> = rd.filter_map(|e| e.ok()).collect();
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            if out.len() >= 64 {
                break;
            }
            let name = entry.file_name();
            let name_s = name.to_string_lossy();
            if name_s.starts_with('.') {
                continue;
            }
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            if ft.is_dir() {
                walk(root, &path, depth + 1, out);
            } else if ft.is_file() && name_s.to_ascii_lowercase().ends_with(".glslp") {
                if let Ok(rel) = path.strip_prefix(root) {
                    let rel_s = rel.to_string_lossy().replace('\\', "/");
                    let label = if rel_s.len() >= 6 {
                        rel_s[..rel_s.len() - 6].to_string()
                    } else {
                        rel_s.clone()
                    };
                    out.push(ShaderPresetEntry {
                        label,
                        path,
                        setting: format!("shaders/{rel_s}"),
                    });
                }
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, 0, &mut out);
    out.sort_by(|a, b| {
        a.label
            .to_ascii_lowercase()
            .cmp(&b.label.to_ascii_lowercase())
    });
    out
}

/// Liste les presets `.glslp` sous `<config>/shaders/` (relatif au dossier de
/// configuration, trié, plafonné à 64 entrées).
fn discover_shader_presets() -> Vec<ShaderPresetEntry> {
    let Some(cfg) = config_path() else {
        return Vec::new();
    };
    let Some(parent) = cfg.parent() else {
        return Vec::new();
    };
    scan_shader_presets_in(&parent.join("shaders"))
}

/// Dossier de ce jeu sous `<config>/<kind>/` : nom du fichier simplifié et
/// empreinte du chemin.
fn game_dir(kind: &str, rom: &Path) -> Option<PathBuf> {
    let base = config_path()?.parent()?.join(kind);
    let raw = rom.file_stem().and_then(|s| s.to_str()).unwrap_or("rom");
    let simple = |c: char| match c {
        '-' | '_' => c,
        c if c.is_ascii_alphanumeric() => c,
        _ => '_',
    };
    let stem: String = raw.chars().map(simple).take(40).collect();
    let hash = library::path_seed(rom) as u32;
    Some(base.join(format!("{stem}-{hash:08x}")))
}

fn state_slot(dir: &Path, slot: usize) -> PathBuf {
    dir.join(format!("slot{}.state", slot + 1))
}

/// Ce qu'on demande à l'utilisateur de choisir dans la fenêtre du système.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pick {
    GameFolder,
    Dat,
    Compiler,
    Firmware(Coprocessor),
    /// Pour le jeu dont la fiche est ouverte.
    Patch,
    WideProfile,
}

impl Pick {
    const ALL: [Self; 9] = [
        Self::GameFolder,
        Self::Dat,
        Self::Compiler,
        Self::Firmware(Coprocessor::Dsp1),
        Self::Firmware(Coprocessor::Dsp2),
        Self::Firmware(Coprocessor::Dsp3),
        Self::Firmware(Coprocessor::Dsp4),
        Self::Patch,
        Self::WideProfile,
    ];
}

/// Dernier choix fait dans la fenêtre du système, en attente de lecture :
/// indice dans [`Pick::ALL`] et chemin.
static CHOSEN: std::sync::Mutex<Option<(usize, PathBuf)>> = std::sync::Mutex::new(None);

/// Appelée par SDL, parfois depuis un autre fil ; liste nulle en cas d'erreur
/// et vide en cas d'annulation. `pick` est un indice, pas une adresse.
unsafe extern "C" fn path_chosen(pick: *mut c_void, files: *const *const c_char, _: c_int) {
    if files.is_null() {
        return;
    }
    let first = unsafe { *files };
    if first.is_null() {
        return;
    }
    let path = unsafe { CStr::from_ptr(first) }
        .to_string_lossy()
        .into_owned();
    if let Ok(mut slot) = CHOSEN.lock() {
        *slot = Some((pick as usize, PathBuf::from(path)));
    }
}

fn take_chosen() -> Option<(Pick, PathBuf)> {
    let (pick, path) = CHOSEN.lock().ok()?.take()?;
    Some((*Pick::ALL.get(pick)?, path))
}

/// Adresse `file://` d'un dossier, pour l'ouvrir dans le gestionnaire de
/// fichiers.
fn file_url(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    let mut url = String::from(if text.starts_with('/') {
        "file://"
    } else {
        "file:///"
    });
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b"/:-_.~".contains(&b) {
            url.push(b as char);
        } else {
            url.push_str(&format!("%{b:02X}"));
        }
    }
    url
}

/// Fenêtre SDL3 + texture de rendu + entrées clavier/manette.
pub struct Frontend {
    sdl: Sdl,
    window: *mut c_void,
    renderer: *mut c_void,
    gl_ctx: *mut c_void,
    gl_backend: Option<gl::GlBackend>,
    text_engine: std::cell::RefCell<text::TextEngine>,
    shader_preset: Option<PathBuf>,
    texture: *mut c_void,
    scene_texture: *mut c_void,
    scene_w: i32,
    scene_h: i32,
    pixels: Vec<u32>,
    /// Dimensions de l'image affichée (framebuffer recadré sur la zone
    /// active et l'overscan éventuel ; voir [`display_source_rect`]).
    width: i32,
    height: i32,
    /// Coin de la zone affichée dans le framebuffer PPU d'origine (pour
    /// ramener les coordonnées souris/SuperScope dans le repère complet).
    src_x: i32,
    src_y: i32,
    /// Un `.bso` est chargé pour la session : les clés `o`/`p` pilotent le
    /// recadrage overscan et l'aspect (PAR) à l'affichage.
    bso_attached: bool,
    content_rect: FRect,
    settings: Settings,
    menu_open: bool,
    menu_selected: usize,
    menu_tab: usize,
    menu_hits: Vec<(f32, f32, f32, f32, OverlayAction)>,
    /// Viewer debug VRAM/OAM/CGRAM (F6), indépendant de l'overlay F1.
    debug_view: Option<DebugState>,
    debug_snapshot: DebugSnapshot,
    debug_hits: Vec<(f32, f32, f32, f32, u8)>,
    ui_click: Option<(f32, f32)>,
    prev_hotkeys: u32,
    ips: f32,
    ips_frames: u32,
    ips_t0: Instant,
    pub quit: bool,
    /// Vrai si la fermeture vient de la fenêtre (SDL_EVENT_QUIT), à distinguer
    /// d'Échap en jeu pour revenir à la bibliothèque.
    window_close: bool,
    gamepads: [*mut c_void; 8],
    gamepad_ids: [u32; 8],
    gamepad_names: [String; 8],
    next_gamepad_scan: Instant,
    port_devices: [InputDevice; 2],
    /// Ports réglés pour ce jeu seulement.
    local_ports: [bool; 2],
    input_debug: bool,
    debug_last_input: u16,
    debug_last_scancodes: [u64; 8],
    audio_stream: *mut c_void,
    audio_buf: Vec<i16>,
    audio_pending: VecDeque<i16>,
    ui_frame_count: u64,
    paused: bool,
    game_toast: Option<(String, Instant)>,
    state_dir: Option<PathBuf>,
    state_slot: usize,
    /// Replay déterministe en GUI (F10 enregistrer, F12 lire) : répertoire
    /// `<config>/replays/<stem>-<hash>/`, enregistrement en cours, lecture en
    /// cours et dernier replay enregistré.
    replay_dir: Option<PathBuf>,
    replay_recording: Option<Replay>,
    replay_record_start: u64,
    replay_playback: Option<ReplayPlayback>,
    last_replay: Option<Replay>,
    replay_auto_save: Option<PathBuf>,
}

impl Frontend {
    pub fn new(title: &str) -> Result<Self, String> {
        let settings = Settings::load();
        let sdl = Sdl::load()?;
        unsafe {
            if (sdl.init)(SDL_INIT_VIDEO) == 0 {
                return Err(format!("SDL_Init a échoué : {}", sdl.err()));
            }
            // Sous-systèmes manette et audio optionnels : si leur
            // initialisation échoue, le clavier et la vidéo restent utilisables.
            let _ = (sdl.init_subsystem)(SDL_INIT_GAMEPAD);
            let _ = (sdl.init_subsystem)(SDL_INIT_AUDIO);
        }
        let c_title = CString::new(title).unwrap_or_else(|_| CString::new("sfcrecomp").unwrap());
        // Fenêtre 16:9 (1280×720 par défaut).
        let (w, h) = preset_dims(settings.window_preset);
        let force_sdl = std::env::var("SFCRECOMP_BACKEND")
            .map(|v| v.eq_ignore_ascii_case("sdl"))
            .unwrap_or(false);
        let mut window: *mut c_void = std::ptr::null_mut();
        let mut renderer: *mut c_void = std::ptr::null_mut();
        let mut gl_ctx: *mut c_void = std::ptr::null_mut();
        let mut gl_backend: Option<gl::GlBackend> = None;
        if !force_sdl {
            if let (
                Some(set_attr),
                Some(create_ctx),
                Some(destroy_ctx),
                Some(make_current),
                Some(set_swap),
            ) = (
                sdl.gl_set_attribute,
                sdl.gl_create_context,
                sdl.gl_destroy_context,
                sdl.gl_make_current,
                sdl.gl_set_swap_interval,
            ) {
                unsafe {
                    let _ = set_attr(17, 3); // major
                    let _ = set_attr(18, 3); // minor
                    let _ = set_attr(20, 0x0001); // core profile
                }
                let win = unsafe {
                    (sdl.create_window)(
                        c_title.as_ptr(),
                        w,
                        h,
                        SDL_WINDOW_RESIZABLE | SDL_WINDOW_OPENGL,
                    )
                };
                if !win.is_null() {
                    let ctx = unsafe { create_ctx(win) };
                    if !ctx.is_null() && unsafe { make_current(win, ctx) } != 0 {
                        match gl::GlBackend::new(&sdl) {
                            Ok(backend) => {
                                unsafe {
                                    let _ = set_swap(c_int::from(settings.vsync));
                                }
                                eprintln!(
                                    "sfcrecomp: backend graphique OpenGL actif ({})",
                                    backend.renderer_name
                                );
                                window = win;
                                gl_ctx = ctx;
                                gl_backend = Some(backend);
                            }
                            Err(e) => {
                                eprintln!(
                                    "sfcrecomp: OpenGL indisponible ({e}), repli SDL_Renderer"
                                );
                                unsafe {
                                    destroy_ctx(ctx);
                                    (sdl.destroy_window)(win);
                                }
                            }
                        }
                    } else {
                        if !ctx.is_null() {
                            unsafe { destroy_ctx(ctx) };
                        }
                        unsafe { (sdl.destroy_window)(win) };
                    }
                }
            }
        }
        let texture;
        if gl_backend.is_some() {
            texture = std::ptr::null_mut();
            if settings.fullscreen {
                unsafe {
                    let _ = (sdl.set_window_fullscreen)(window, SDL_WINDOW_FULLSCREEN);
                }
            }
        } else {
            window = unsafe { (sdl.create_window)(c_title.as_ptr(), w, h, SDL_WINDOW_RESIZABLE) };
            if window.is_null() {
                let e = sdl.err();
                unsafe { (sdl.quit)() };
                return Err(format!("SDL_CreateWindow a échoué : {e}"));
            }
            renderer = unsafe { (sdl.create_renderer)(window, std::ptr::null()) };
            if renderer.is_null() {
                let e = sdl.err();
                unsafe {
                    (sdl.destroy_window)(window);
                    (sdl.quit)();
                }
                return Err(format!("SDL_CreateRenderer a échoué : {e}"));
            }
            unsafe {
                let _ = (sdl.set_render_vsync)(renderer, c_int::from(settings.vsync));
                if settings.fullscreen {
                    let _ = (sdl.set_window_fullscreen)(window, SDL_WINDOW_FULLSCREEN);
                }
            }
            texture = unsafe {
                (sdl.create_texture)(
                    renderer,
                    SDL_PIXELFORMAT_XRGB8888,
                    SDL_TEXTUREACCESS_STREAMING,
                    256,
                    239,
                )
            };
            if texture.is_null() {
                let e = sdl.err();
                unsafe {
                    (sdl.destroy_renderer)(renderer);
                    (sdl.destroy_window)(window);
                    (sdl.quit)();
                }
                return Err(format!("SDL_CreateTexture a échoué : {e}"));
            }
        }
        let input_debug = std::env::var_os("SFCRECOMP_INPUT_DEBUG").is_some();
        let now = Instant::now();
        let mut frontend = Self {
            sdl,
            window,
            renderer,
            gl_ctx,
            gl_backend,
            text_engine: Default::default(),
            shader_preset: None,
            texture,
            scene_texture: std::ptr::null_mut(),
            scene_w: 0,
            scene_h: 0,
            pixels: vec![0u32; 256 * 239],
            width: 256,
            height: 239,
            src_x: 0,
            src_y: 0,
            bso_attached: false,
            content_rect: FRect {
                x: 0.0,
                y: 0.0,
                w: w as f32,
                h: h as f32,
            },
            port_devices: settings.ports,
            local_ports: [false; 2],
            settings,
            menu_open: false,
            menu_selected: 0,
            menu_tab: 0,
            menu_hits: Vec::new(),
            debug_view: None,
            debug_snapshot: DebugSnapshot::new(),
            debug_hits: Vec::new(),
            ui_click: None,
            prev_hotkeys: 0,
            ips: 0.0,
            ips_frames: 0,
            ips_t0: now,
            quit: false,
            window_close: false,
            gamepads: [std::ptr::null_mut(); 8],
            gamepad_ids: [0; 8],
            gamepad_names: std::array::from_fn(|_| String::new()),
            next_gamepad_scan: Instant::now(),
            input_debug,
            debug_last_input: 0,
            debug_last_scancodes: [0; 8],
            audio_stream: std::ptr::null_mut(),
            audio_buf: Vec::new(),
            audio_pending: VecDeque::new(),
            ui_frame_count: 0,
            paused: false,
            game_toast: None,
            state_dir: None,
            state_slot: 0,
            replay_dir: None,
            replay_recording: None,
            replay_record_start: 0,
            replay_playback: None,
            last_replay: None,
            replay_auto_save: None,
        };
        frontend.try_open_gamepads();
        frontend.try_open_audio();
        let shader_path = std::env::var_os("SFCRECOMP_SHADER")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| {
                frontend
                    .settings
                    .shader
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .map(resolve_shader_path)
            });
        if let Some(path) = shader_path {
            if let Err(e) = frontend.set_shader_preset(&path) {
                eprintln!(
                    "sfcrecomp: preset de shader {} non chargé : {e}",
                    path.display()
                );
            }
        }
        if input_debug {
            eprintln!(
                "sfcrecomp: input debug actif (clavier AZERTY/QWERTY + manette) ; \
                 Z/W = B, X = A, A/Q = Y, S = X, C = L, Espace = R"
            );
        }
        Ok(frontend)
    }

    /// Configure les périphériques des deux ports (0 et 1).
    pub fn set_port_devices(&mut self, devices: [InputDevice; 2]) {
        self.port_devices = devices;
    }

    /// Indique qu'un fichier `.bso` est associé à la session en cours : son
    /// overscan (`o`) et son PAR (`p`) sont alors appliqués à l'affichage
    /// (recadrage 216/224 lignes et étirement 8:7 / pixels carrés). Sans
    /// `.bso`, le cadrage historique est conservé.
    pub fn set_bso_attached(&mut self, attached: bool) {
        self.bso_attached = attached;
    }

    /// Charge un preset de shader RetroArch GLSL (`.glslp`) sur le backend
    /// OpenGL. Échoue si le backend GL n'est pas actif ou si la compilation
    /// échoue (fail-loud).
    pub fn set_shader_preset(&mut self, path: &Path) -> Result<(), String> {
        let Some(mut gl) = self.gl_backend.take() else {
            return Err("backend OpenGL indisponible (repli SDL_Renderer)".to_string());
        };
        let result = crate::shader::ShaderPipeline::load(&gl, &self.sdl, path);
        match result {
            Ok(pipeline) => {
                if let Some(mut old) = gl.shader.take() {
                    old.cleanup(&gl);
                }
                gl.shader = Some(pipeline);
                self.gl_backend = Some(gl);
                self.shader_preset = Some(path.to_path_buf());
                eprintln!("sfcrecomp: shader chargé : {}", path.display());
                Ok(())
            }
            Err(e) => {
                self.gl_backend = Some(gl);
                Err(e)
            }
        }
    }

    /// Désactive le preset de shader actif (rendu OpenGL direct).
    pub fn clear_shader_preset(&mut self) {
        if let Some(mut gl) = self.gl_backend.take() {
            if let Some(mut old) = gl.shader.take() {
                old.cleanup(&gl);
            }
            self.gl_backend = Some(gl);
        }
        if self.shader_preset.take().is_some() {
            eprintln!("sfcrecomp: shader désactivé");
        }
    }

    /// Définit le répertoire des slots de save states pour cette ROM
    /// (`<config>/states/<stem>-<hash>/slotN.state`).
    pub fn set_state_dir_for_rom(&mut self, rom: &Path) {
        self.state_dir = game_dir("states", rom);
        self.replay_dir = game_dir("replays", rom);
    }

    fn state_slot_path(&self, slot: usize) -> Option<PathBuf> {
        self.state_dir.as_ref().map(|d| state_slot(d, slot))
    }

    /// Ouvre le choix de dossier ou de fichier du système ; la réponse arrive
    /// plus tard dans [`take_chosen`]. Renvoie `false` si SDL ne le permet pas.
    fn ask_path(&self, pick: Pick) -> bool {
        let index = Pick::ALL.iter().position(|p| *p == pick).unwrap_or(0);
        let tag = index as *mut c_void;
        let null = std::ptr::null();
        if pick == Pick::GameFolder {
            let Some(show) = self.sdl.show_open_folder_dialog else {
                return false;
            };
            unsafe { show(path_chosen, tag, self.window, null, false) };
        } else {
            let Some(show) = self.sdl.show_open_file_dialog else {
                return false;
            };
            unsafe { show(path_chosen, tag, self.window, null.cast(), 0, null, false) };
        }
        true
    }

    /// Ouvre un dossier dans le gestionnaire de fichiers du système.
    fn open_folder(&self, path: &Path) -> bool {
        let Ok(url) = CString::new(file_url(path)) else {
            return false;
        };
        self.sdl
            .open_url
            .is_some_and(|open| unsafe { open(url.as_ptr()) })
    }

    fn show_game_toast(&mut self, msg: impl Into<String>) {
        self.game_toast = Some((msg.into(), Instant::now()));
    }

    fn apply_window_size(&self) {
        let (w, h) = preset_dims(self.settings.window_preset);
        unsafe {
            let _ = (self.sdl.set_window_size)(self.window, w, h);
        }
    }

    fn toggle_fullscreen(&mut self) {
        self.settings.fullscreen = !self.settings.fullscreen;
        unsafe {
            let flag = if self.settings.fullscreen {
                SDL_WINDOW_FULLSCREEN
            } else {
                0
            };
            let _ = (self.sdl.set_window_fullscreen)(self.window, flag);
        }
        if !self.settings.fullscreen {
            self.apply_window_size();
        }
        self.settings.save();
    }

    fn handle_hotkeys(&mut self) {
        const H_F1: u32 = 1 << 0;
        const H_F11: u32 = 1 << 1;
        const H_F2: u32 = 1 << 2;
        const H_F3: u32 = 1 << 3;
        const H_ESC: u32 = 1 << 4;
        const H_UP: u32 = 1 << 5;
        const H_DOWN: u32 = 1 << 6;
        const H_LEFT: u32 = 1 << 7;
        const H_RIGHT: u32 = 1 << 8;
        const H_ENTER: u32 = 1 << 9;
        const H_TAB: u32 = 1 << 10;
        const H_F6: u32 = 1 << 11;
        const H_PGUP: u32 = 1 << 12;
        const H_PGDN: u32 = 1 << 13;
        const H_1: u32 = 1 << 14;
        const H_2: u32 = 1 << 15;
        const H_3: u32 = 1 << 16;
        const H_4: u32 = 1 << 17;
        let bindings = self.settings.bindings.clone();
        let shortcut = |s| bindings.shortcut(s);
        let mut cur = 0u32;
        for (sc, bit) in [
            (shortcut(Shortcut::Menu), H_F1),
            (shortcut(Shortcut::Fullscreen), H_F11),
            (shortcut(Shortcut::Fps), H_F2),
            (shortcut(Shortcut::Filter), H_F3),
            (SC_ESCAPE, H_ESC),
            (SC_UP, H_UP),
            (SC_DOWN, H_DOWN),
            (SC_LEFT, H_LEFT),
            (SC_RIGHT, H_RIGHT),
            (SC_RETURN, H_ENTER),
            (SC_TAB, H_TAB),
            (shortcut(Shortcut::Debug), H_F6),
            (SC_PAGEUP, H_PGUP),
            (SC_PAGEDOWN, H_PGDN),
            (SC_1, H_1),
            (SC_2, H_2),
            (SC_3, H_3),
            (SC_4, H_4),
        ] {
            if self.key_down(sc) {
                cur |= bit;
            }
        }
        let edges = cur & !self.prev_hotkeys;
        self.prev_hotkeys = cur;
        if edges & H_F6 != 0 {
            if self.debug_view.is_some() {
                self.debug_view = None;
                self.ui_click = None;
            } else {
                self.menu_open = false;
                self.debug_view = Some(DebugState::default());
                self.ui_click = None;
            }
        }
        if self.debug_view.is_some() {
            if let Some((cx, cy)) = self.ui_click.take() {
                let hits = self.debug_hits.clone();
                for (x, y, w, h, action) in hits {
                    if cx >= x && cx < x + w && cy >= y && cy < y + h {
                        match action {
                            0..=2 => {
                                if let Some(d) = self.debug_view.as_mut() {
                                    d.page = match action {
                                        0 => DebugPage::Vram,
                                        1 => DebugPage::Oam,
                                        _ => DebugPage::Cgram,
                                    };
                                }
                            }
                            3 => self.debug_view = None,
                            _ => {}
                        }
                        break;
                    }
                }
            }
            if edges & (H_ESC | H_F1) != 0 {
                self.debug_view = None;
                self.ui_click = None;
            } else if let Some(d) = self.debug_view.as_mut() {
                if edges & H_TAB != 0 {
                    d.page = d.page.next();
                }
                let pg_up = edges & H_PGUP != 0;
                let pg_down = edges & H_PGDN != 0;
                match d.page {
                    DebugPage::Vram => {
                        if edges & H_1 != 0 {
                            d.vram_format = DebugVramFormat::Bpp2;
                        }
                        if edges & H_2 != 0 {
                            d.vram_format = DebugVramFormat::Bpp4;
                        }
                        if edges & H_3 != 0 {
                            d.vram_format = DebugVramFormat::Bpp8;
                        }
                        if edges & H_4 != 0 {
                            d.vram_format = DebugVramFormat::Mode7;
                        }
                        let mut sel = d.vram_sel as isize;
                        if edges & H_LEFT != 0 {
                            sel -= 1;
                        }
                        if edges & H_RIGHT != 0 {
                            sel += 1;
                        }
                        if edges & H_UP != 0 {
                            sel -= 16;
                        }
                        if edges & H_DOWN != 0 {
                            sel += 16;
                        }
                        if pg_up {
                            sel -= 192;
                        }
                        if pg_down {
                            sel += 192;
                        }
                        let max = d.vram_format.max_tiles();
                        d.vram_sel = sel.clamp(0, max.saturating_sub(1) as isize) as usize;
                    }
                    DebugPage::Oam => {
                        let mut sel = d.oam_sel as isize;
                        if edges & (H_LEFT | H_UP) != 0 {
                            sel -= 1;
                        }
                        if edges & (H_RIGHT | H_DOWN) != 0 {
                            sel += 1;
                        }
                        if pg_up {
                            sel -= 16;
                        }
                        if pg_down {
                            sel += 16;
                        }
                        d.oam_sel = sel.clamp(0, 127) as usize;
                    }
                    DebugPage::Cgram => {
                        let mut sel = d.cgram_sel as isize;
                        if edges & H_LEFT != 0 {
                            sel -= 1;
                        }
                        if edges & H_RIGHT != 0 {
                            sel += 1;
                        }
                        if edges & H_UP != 0 {
                            sel -= 16;
                        }
                        if edges & H_DOWN != 0 {
                            sel += 16;
                        }
                        if pg_up {
                            sel -= 64;
                        }
                        if pg_down {
                            sel += 64;
                        }
                        d.cgram_sel = sel.clamp(0, 255) as usize;
                    }
                }
            }
            if edges & H_F11 != 0 {
                self.toggle_fullscreen();
            }
            return;
        }
        if edges & H_F1 != 0 {
            self.menu_open = !self.menu_open;
            if self.menu_open {
                self.menu_tab = 0;
                self.menu_selected = 0;
                self.menu_hits.clear();
            }
        }
        if self.menu_open {
            let mut close = false;
            if let Some((cx, cy)) = self.ui_click.take() {
                let hits = self.menu_hits.clone();
                for (x, y, w, h, action) in hits {
                    if cx >= x && cx < x + w && cy >= y && cy < y + h {
                        match action {
                            OverlayAction::Tab(tab) => {
                                self.menu_tab = tab.min(4);
                                self.menu_selected = 0;
                            }
                            OverlayAction::Row(row) => {
                                if row < Self::overlay_row_count(self.menu_tab) {
                                    self.menu_selected = row;
                                }
                            }
                            OverlayAction::Set { tab, row, value } => {
                                if tab == self.menu_tab {
                                    self.menu_selected = row;
                                    self.overlay_set(tab, row, value);
                                }
                            }
                            OverlayAction::Step { tab, row, delta } => {
                                if tab == self.menu_tab {
                                    self.menu_selected = row;
                                    self.overlay_adjust(tab, row, delta);
                                }
                            }
                            OverlayAction::Close => close = true,
                            OverlayAction::Apply => {
                                self.settings.save();
                                close = true;
                            }
                        }
                        break;
                    }
                }
            }
            if edges & H_ESC != 0 || (edges & H_ENTER != 0 && edges & H_F1 == 0) {
                close = true;
            }
            if close {
                self.menu_open = false;
                self.settings.save();
            } else {
                let rows = Self::overlay_row_count(self.menu_tab).max(1);
                if edges & H_TAB != 0 {
                    self.menu_tab = (self.menu_tab + 1) % 5;
                    self.menu_selected = 0;
                }
                if edges & H_UP != 0 {
                    self.menu_selected = (self.menu_selected + rows - 1) % rows;
                }
                if edges & H_DOWN != 0 {
                    self.menu_selected = (self.menu_selected + 1) % rows;
                }
                if edges & H_LEFT != 0 {
                    self.overlay_adjust(self.menu_tab, self.menu_selected, -1);
                }
                if edges & H_RIGHT != 0 {
                    self.overlay_adjust(self.menu_tab, self.menu_selected, 1);
                }
            }
        } else {
            self.ui_click = None;
            if edges & H_ESC != 0 {
                self.quit = true;
            }
        }
        if edges & H_F11 != 0 {
            self.toggle_fullscreen();
        }
        if edges & H_F2 != 0 {
            self.settings.show_ips = !self.settings.show_ips;
            self.settings.save();
        }
        if edges & H_F3 != 0 {
            self.settings.filter = self.settings.filter.next();
            self.settings.save();
        }
    }

    fn try_open_gamepads(&mut self) {
        let mut count: c_int = 0;
        let ids = unsafe { (self.sdl.get_gamepads)(&mut count) };
        let mut live: Vec<u32> = Vec::new();
        if !ids.is_null() && count > 0 {
            for i in 0..count {
                live.push(unsafe { *ids.add(i as usize) });
            }
        }
        if !ids.is_null() {
            unsafe { (self.sdl.free)(ids as *mut c_void) };
        }
        // Ferme les manettes débranchées / remplacées.
        for slot in 0..self.gamepads.len() {
            if self.gamepads[slot].is_null() {
                continue;
            }
            let gp = self.gamepads[slot];
            let connected = live.contains(&self.gamepad_ids[slot])
                && unsafe { (self.sdl.gamepad_connected)(gp) != 0 };
            if !connected {
                eprintln!("sfcrecomp: manette {} déconnectée", slot + 1);
                unsafe { (self.sdl.close_gamepad)(gp) };
                self.gamepads[slot] = std::ptr::null_mut();
                self.gamepad_ids[slot] = 0;
                self.gamepad_names[slot].clear();
            }
        }
        // Ouvre les nouvelles manettes dans les emplacements libres.
        for id in live {
            if self.gamepad_ids.contains(&id) {
                continue;
            }
            let Some(slot) = self.gamepads.iter().position(|p| p.is_null()) else {
                break;
            };
            let gp = unsafe { (self.sdl.open_gamepad)(id) };
            if !gp.is_null() {
                let name_ptr = unsafe { (self.sdl.get_gamepad_name)(gp) };
                let name = if name_ptr.is_null() {
                    "manette".to_string()
                } else {
                    unsafe { CStr::from_ptr(name_ptr).to_string_lossy().into_owned() }
                };
                self.gamepads[slot] = gp;
                self.gamepad_ids[slot] = id;
                self.gamepad_names[slot] = name;
                eprintln!(
                    "sfcrecomp: manette {} connectée : {}",
                    slot + 1,
                    self.gamepad_names[slot]
                );
            }
        }
        self.next_gamepad_scan = Instant::now() + Duration::from_secs(2);
    }

    fn read_mouse_relative(&self) -> (i16, i16, u32) {
        let Some(f) = self.sdl.get_relative_mouse_state else {
            return (0, 0, 0);
        };
        let mut x = 0.0f32;
        let mut y = 0.0f32;
        let flags = unsafe { f(&mut x, &mut y) };
        let dx = x.round().clamp(i16::MIN as f32, i16::MAX as f32) as i16;
        let dy = y.round().clamp(i16::MIN as f32, i16::MAX as f32) as i16;
        (dx, dy, flags)
    }

    fn read_mouse_absolute(&self) -> (f32, f32, u32) {
        let Some(f) = self.sdl.get_mouse_state else {
            return (-1.0, -1.0, 0);
        };
        let mut x = 0.0f32;
        let mut y = 0.0f32;
        let flags = unsafe { f(&mut x, &mut y) };
        (x, y, flags)
    }

    fn key_down(&self, sc: c_int) -> bool {
        let mut n: c_int = 0;
        let ptr = unsafe { (self.sdl.get_keyboard_state)(&mut n) };
        if ptr.is_null() || n <= 0 || sc < 0 || sc >= n {
            return false;
        }
        unsafe { *ptr.add(sc as usize) != 0 }
    }

    fn try_open_audio(&mut self) {
        if std::env::var_os("SFCRECOMP_NO_AUDIO").is_some() {
            return;
        }
        let (Some(open), Some(set_fmt), Some(resume)) = (
            self.sdl.open_audio_device_stream,
            self.sdl.set_audio_stream_format,
            self.sdl.resume_audio_stream_device,
        ) else {
            return;
        };
        // Ouvre le périphérique par défaut en 48 kHz S16 stéréo, puis règle
        // l'entrée du flux sur le format natif du S-DSP (32 040 Hz S16 stéréo) :
        // SDL rééchantillonne automatiquement vers le périphérique.
        let dev_spec = AudioSpec {
            format: SDL_AUDIO_S16LE,
            channels: 2,
            freq: 48_000,
        };
        let stream = unsafe {
            open(
                SDL_AUDIO_DEVICE_DEFAULT_PLAYBACK,
                &dev_spec,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        if stream.is_null() {
            return;
        }
        let src_spec = AudioSpec {
            format: SDL_AUDIO_S16LE,
            channels: 2,
            freq: 32_040,
        };
        let ok = unsafe { set_fmt(stream, &src_spec, std::ptr::null()) != 0 };
        if !ok {
            if let Some(destroy) = self.sdl.destroy_audio_stream {
                unsafe { destroy(stream) };
            }
            return;
        }
        unsafe {
            let _ = resume(stream);
        }
        self.audio_stream = stream;
    }

    /// Vrai si la fenêtre a le focus, ou si SDL ne sait pas le dire.
    fn window_focused(&self) -> bool {
        const SDL_WINDOW_INPUT_FOCUS: u64 = 0x200;
        self.sdl.get_window_flags.is_none_or(|flags| {
            let flags = unsafe { flags(self.window) };
            flags & SDL_WINDOW_INPUT_FOCUS != 0
        })
    }

    fn apply_vsync(&self) {
        let on = c_int::from(self.settings.vsync);
        unsafe {
            if self.gl_backend.is_none() {
                let _ = (self.sdl.set_render_vsync)(self.renderer, on);
            } else if let Some(set) = self.sdl.gl_set_swap_interval {
                let _ = set(on);
            }
        }
    }

    fn pump_audio(&mut self, snes: &mut Snes) {
        // Toujours vider le buffer du cœur, même sans périphérique audio.
        self.audio_buf.clear();
        snes.drain_audio(&mut self.audio_buf);
        if !self.settings.audio_enabled {
            self.audio_pending.clear();
            return;
        }
        if self.audio_stream.is_null() {
            return;
        }
        let (Some(put), Some(queued_fn)) = (
            self.sdl.put_audio_stream_data,
            self.sdl.get_audio_stream_queued,
        ) else {
            return;
        };
        let muted = self.settings.mute_background && !self.window_focused();
        let volume = if muted { 0 } else { self.settings.volume };
        apply_volume(&mut self.audio_buf, volume);
        self.audio_pending.extend(self.audio_buf.iter().copied());
        // File d'attente de sortie (32, 64 ou 128 ms selon le réglage), sans perte :
        // on alimente le flux SDL par morceaux et on garde le surplus en
        // attente. Le ratio de fréquence SDL est ajusté doucement pour
        // résorber les dérives d'horloge A/V.
        let target_bytes: usize = 4_096 << self.settings.audio_delay.min(2);
        const MAX_PENDING_I16: usize = 32_040 * 4; // 2 s de stéréo i16
        let stream = self.audio_stream;
        let mut queued = unsafe { queued_fn(stream) }.max(0) as usize;
        if queued < target_bytes && !self.audio_pending.is_empty() {
            let mut n = ((target_bytes - queued) / 2).min(self.audio_pending.len());
            n &= !1; // multiple de 2 échantillons i16 = trames stéréo entières
            if n > 0 {
                let slice = self.audio_pending.make_contiguous();
                let bytes = n * 2;
                let ok =
                    unsafe { put(stream, slice.as_ptr() as *const c_void, bytes as c_int) != 0 };
                if ok {
                    self.audio_pending.drain(..n);
                    queued += bytes;
                }
            }
        }
        let pending_bytes = self.audio_pending.len() * 2;
        if let Some(set_ratio) = self.sdl.set_audio_stream_frequency_ratio {
            let ratio = ((queued + pending_bytes) as f32 / target_bytes as f32).clamp(0.985, 1.015);
            unsafe {
                let _ = set_ratio(stream, ratio);
            }
        }
        if self.audio_pending.len() > MAX_PENDING_I16 {
            let excess = self.audio_pending.len() - MAX_PENDING_I16;
            self.audio_pending.drain(..excess);
        }
    }

    fn poll_events(&mut self) {
        let mut ev = [0u8; 256];
        loop {
            let has = unsafe { (self.sdl.poll_event)(ev.as_mut_ptr() as *mut c_void) };
            if has == 0 {
                break;
            }
            let ty = u32::from_le_bytes([ev[0], ev[1], ev[2], ev[3]]);
            if ty == SDL_EVENT_QUIT {
                self.quit = true;
                self.window_close = true;
            } else if ty == SDL_EVENT_MOUSE_BUTTON_DOWN {
                let e =
                    unsafe { std::ptr::read_unaligned(ev.as_ptr() as *const UiMouseButtonEvent) };
                if e.button == 1 && e.down != 0 {
                    self.ui_click = Some((e.x, e.y));
                }
            }
        }
    }

    fn read_keys(&mut self) -> u16 {
        let mut n: c_int = 0;
        let ptr = unsafe { (self.sdl.get_keyboard_state)(&mut n) };
        if ptr.is_null() || n <= 0 {
            return 0;
        }
        let keys = unsafe { std::slice::from_raw_parts(ptr, n as usize) };
        let down = |sc: c_int| -> bool { (sc as usize) < keys.len() && keys[sc as usize] != 0 };
        if self.input_debug {
            let mut mask = [0u64; 8];
            for (i, &v) in keys.iter().enumerate().take(512) {
                if v != 0 {
                    mask[i / 64] |= 1u64 << (i % 64);
                }
            }
            if mask != self.debug_last_scancodes {
                let active: Vec<usize> = (0..512)
                    .filter(|&i| mask[i / 64] & (1u64 << (i % 64)) != 0)
                    .collect();
                eprintln!("sfcrecomp: scancodes clavier actifs = {active:?}");
                self.debug_last_scancodes = mask;
            }
        }
        self.settings.bindings.key_mask(down)
    }

    fn pad_button(&self, gp: *mut c_void) -> impl Fn(c_int) -> bool + '_ {
        move |b| unsafe { (self.sdl.get_gamepad_button)(gp, b) != 0 }
    }

    fn pad_axis(&self, gp: *mut c_void) -> impl Fn(c_int) -> i16 + '_ {
        move |a| unsafe { (self.sdl.get_gamepad_axis)(gp, a) }
    }

    /// Touches du clavier appuyées, sous forme de positions physiques.
    fn pressed_keys(&self) -> Vec<u16> {
        let mut n: c_int = 0;
        let ptr = unsafe { (self.sdl.get_keyboard_state)(&mut n) };
        if ptr.is_null() || n <= 0 {
            return Vec::new();
        }
        let keys = unsafe { std::slice::from_raw_parts(ptr, n as usize) };
        (0..keys.len() as u16)
            .filter(|&i| keys[i as usize] != 0)
            .collect()
    }

    /// Boutons appuyés sur n'importe quelle manette.
    fn pressed_pad_codes(&self) -> Vec<u16> {
        let pads = self.gamepads.iter().filter(|p| !p.is_null());
        pads.flat_map(|&gp| bindings::pressed_pad_codes(self.pad_button(gp), self.pad_axis(gp)))
            .collect()
    }

    /// Nom d'une touche selon la disposition du clavier.
    fn key_name(&self, code: u16) -> String {
        if code == bindings::NONE {
            return "Non défini".to_string();
        }
        if let Some(name) = bindings::key_label(code) {
            return name;
        }
        let name = self.sdl.key_from_scancode.zip(self.sdl.key_name);
        let name = name.map_or(String::new(), |(key, name)| unsafe {
            let text = name(key(c_int::from(code), 0, false));
            if text.is_null() {
                String::new()
            } else {
                CStr::from_ptr(text).to_string_lossy().into_owned()
            }
        });
        if name.is_empty() {
            format!("Touche {code}")
        } else {
            name
        }
    }

    fn shortcut_name(&self, shortcut: Shortcut) -> String {
        let code = self.settings.bindings.shortcut(shortcut);
        self.key_name(u16::try_from(code).unwrap_or(bindings::NONE))
    }

    /// État des manettes, lu avec l'affectation `map`.
    fn poll_gamepads(&mut self, map: &bindings::PadMap) -> [u16; 8] {
        if Instant::now() >= self.next_gamepad_scan {
            self.try_open_gamepads();
        }
        let mut out = [0u16; 8];
        for slot in 0..self.gamepads.len() {
            let gp = self.gamepads[slot];
            if gp.is_null() {
                continue;
            }
            if unsafe { (self.sdl.gamepad_connected)(gp) } == 0 {
                eprintln!("sfcrecomp: manette {} déconnectée", slot + 1);
                unsafe { (self.sdl.close_gamepad)(gp) };
                self.gamepads[slot] = std::ptr::null_mut();
                self.gamepad_ids[slot] = 0;
                self.gamepad_names[slot].clear();
                continue;
            }
            out[slot] = bindings::pad_mask(map, self.pad_button(gp), self.pad_axis(gp));
        }
        out
    }

    fn fill_rects_rgba(&self, rects: &[FRect], r: u8, g: u8, b: u8, a: u8, blend: bool) {
        if rects.is_empty() {
            return;
        }
        if let Some(gl) = &self.gl_backend {
            let (ww, wh) = self.ui_window_pixels();
            gl.fill_rects(rects, r, g, b, a, blend, ww, wh);
            return;
        }
        unsafe {
            let mode = if blend {
                SDL_BLENDMODE_BLEND
            } else {
                SDL_BLENDMODE_NONE
            };
            let _ = (self.sdl.set_render_draw_blend_mode)(self.renderer, mode);
            let _ = (self.sdl.set_draw_color)(self.renderer, r, g, b, a);
            let _ =
                (self.sdl.render_fill_rects)(self.renderer, rects.as_ptr(), rects.len() as c_int);
            if blend {
                let _ = (self.sdl.set_render_draw_blend_mode)(self.renderer, SDL_BLENDMODE_NONE);
            }
        }
    }

    fn clear_rgb(&self, rgb: (u8, u8, u8)) {
        if let Some(gl) = &self.gl_backend {
            let (ww, wh) = self.ui_window_pixels();
            gl.clear(rgb, ww, wh);
            return;
        }
        unsafe {
            let _ = (self.sdl.set_render_draw_blend_mode)(self.renderer, SDL_BLENDMODE_NONE);
            let _ = (self.sdl.set_draw_color)(self.renderer, rgb.0, rgb.1, rgb.2, 255);
            let _ = (self.sdl.render_clear)(self.renderer);
        }
    }

    fn present_screen(&self) {
        if self.gl_backend.is_some() {
            if let Some(swap) = self.sdl.gl_swap_window {
                unsafe {
                    let _ = swap(self.window);
                }
            }
            return;
        }
        unsafe {
            let _ = (self.sdl.render_present)(self.renderer);
        }
    }

    /// Dessine une ligne de texte ; position et taille en pixels réels.
    fn draw_text(&self, text: &str, x: f32, y: f32, style: text::TextStyle, color: (u8, u8, u8)) {
        let mut engine = self.text_engine.borrow_mut();
        if let Some(gl) = &self.gl_backend {
            let data = engine.vertices(gl, text, x, y, style);
            let (ww, wh) = self.ui_window_pixels();
            gl.draw_glyphs(&data, color, ww, wh);
            return;
        }
        for (alpha, rects) in engine.spans(text, x, y, style) {
            self.fill_rects_rgba(&rects, color.0, color.1, color.2, alpha, alpha < 255);
        }
    }

    fn draw_ui(&mut self, win_w: i32, win_h: i32) {
        if self.settings.show_ips {
            let size = (win_h as f32 / 45.0).clamp(14.0, 32.0);
            let style = text::TextStyle::new(size, text::Face::SemiBold);
            let text = format!("{:.1} images/s", self.ips);
            let pad = (size * 0.5).round();
            let bg = [FRect {
                x: 8.0,
                y: 8.0,
                w: text::text_width(&text, style) + 2.0 * pad,
                h: style.cap() + 2.0 * pad,
            }];
            self.fill_rects_rgba(&bg, 0, 0, 0, 190, true);
            self.draw_text(&text, 8.0 + pad, 8.0 + pad, style, (255, 255, 255));
        }
        if self.menu_open {
            self.draw_game_menu_overlay(win_w, win_h);
        }
        if self.debug_view.is_some() {
            self.draw_debug_overlay(win_w, win_h);
        }
        // Les toasts restent visibles au-dessus de l'overlay (retour de
        // sélection de shader, sauvegarde/chargement d'état, pause…).
        self.draw_game_toast_overlay(win_w, win_h);
    }

    fn present_gl(&mut self, w: i32, h: i32, image_aspect: Option<f32>) {
        let Some(mut gl) = self.gl_backend.take() else {
            return;
        };
        let (ww_i, wh_i) = self.ui_window_pixels();
        let win_w = ww_i as f32;
        let win_h = wh_i as f32;
        let pixel_count = (w * h).max(0) as usize;
        gl.upload_game_texture(&self.pixels[..pixel_count.min(self.pixels.len())], w, h);
        let (target_w, target_h) = preset_dims(self.settings.internal_res);
        let scene_fw = target_w.max(1) as f32;
        let scene_fh = target_h.max(1) as f32;
        let fit = (win_w / scene_fw).min(win_h / scene_fh);
        let dw = (scene_fw * fit).round().max(1.0);
        let dh = (scene_fh * fit).round().max(1.0);
        let canvas = FRect {
            x: ((win_w - dw) * 0.5).floor(),
            y: ((win_h - dh) * 0.5).floor(),
            w: dw,
            h: dh,
        };
        let content = display_content_rect(
            dw,
            dh,
            w as f32,
            h as f32,
            self.settings.aspect,
            image_aspect,
        );
        let dest = FRect {
            x: canvas.x + content.x,
            y: canvas.y + content.y,
            w: content.w,
            h: content.h,
        };
        self.content_rect = dest;
        gl.clear((0, 0, 0), ww_i, wh_i);
        let mut shader = gl.shader.take();
        let mut shader_failed = false;
        let shader_ok = if let Some(pipeline) = shader.as_mut() {
            match pipeline.render(&gl, gl.game_tex, w, h, dest, ww_i, wh_i) {
                Ok(()) => true,
                Err(e) => {
                    eprintln!("sfcrecomp: rendu du shader échoué : {e}");
                    shader_failed = true;
                    false
                }
            }
        } else {
            false
        };
        if shader_failed {
            if let Some(mut pipeline) = shader.take() {
                pipeline.cleanup(&gl);
            }
        } else {
            gl.shader = shader;
        }
        if !shader_ok {
            let linear = matches!(
                self.settings.filter,
                FilterMode::Linear | FilterMode::Scanlines
            );
            gl.draw_texture(gl.game_tex, dest, linear, ww_i, wh_i);
            if self.settings.filter == FilterMode::Scanlines {
                let mut lines = Vec::new();
                let y0 = dest.y.floor() as i32;
                let y1 = (dest.y + dest.h).ceil() as i32;
                let mut y = y0;
                while y < y1 {
                    lines.push(FRect {
                        x: dest.x,
                        y: y as f32,
                        w: dest.w,
                        h: 1.0,
                    });
                    y += 2;
                }
                gl.fill_rects(&lines, 0, 0, 0, 85, true, ww_i, wh_i);
            }
        }
        unsafe {
            (gl.fns.glBindFramebuffer)(crate::gl::GL_FRAMEBUFFER, 0);
            (gl.fns.glViewport)(0, 0, ww_i.max(1), wh_i.max(1));
        }
        self.gl_backend = Some(gl);
        self.draw_ui(ww_i, wh_i);
        self.ui_frame_count += 1;
        if let Some(path) = std::env::var_os("SFCRECOMP_UI_SCREENSHOT") {
            let target = std::env::var("SFCRECOMP_UI_SCREENSHOT_FRAME")
                .ok()
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(2);
            if self.ui_frame_count == target {
                let path = PathBuf::from(path);
                if let Err(e) = self.ui_screenshot(&path) {
                    eprintln!("sfcrecomp: capture d'écran impossible : {e}");
                } else {
                    eprintln!("sfcrecomp: capture d'écran écrite : {}", path.display());
                }
            }
        }
        self.present_screen();
    }

    fn update_debug_snapshot(&mut self, snes: &Snes) {
        let ppu = &snes.bus.ppu;
        self.debug_snapshot.vram.copy_from_slice(&ppu.vram[..]);
        self.debug_snapshot.cgram = ppu.cgram;
        self.debug_snapshot.oam = ppu.oam;
        self.debug_snapshot.bgmode = ppu.bgmode;
        self.debug_snapshot.obsel = ppu.obsel;
        self.debug_snapshot.inidisp = ppu.inidisp;
        self.debug_snapshot.tm = ppu.tm;
        self.debug_snapshot.ts = ppu.ts;
        self.debug_snapshot.setini = ppu.setini;
        self.debug_snapshot.frame_margin = ppu.frame_margin();
        self.debug_snapshot.frame = snes.frames();
    }

    /// Affiche la dernière frame rendue par `snes`.
    pub fn present(&mut self, snes: &Snes) {
        if self.debug_view.is_some() {
            self.update_debug_snapshot(snes);
        }
        self.ips_frames += 1;
        let elapsed = self.ips_t0.elapsed().as_secs_f32();
        if elapsed >= 0.5 {
            self.ips = self.ips_frames as f32 / elapsed;
            self.ips_frames = 0;
            self.ips_t0 = Instant::now();
        }
        let (frame_w, frame_h) = snes.frame_dimensions();
        let bso_display = if self.bso_attached {
            let cfg = snes.bus.ppu.widescreen_config();
            Some(BsoDisplay {
                overscan: cfg.overscan,
                pixel_aspect: cfg.pixel_aspect,
            })
        } else {
            None
        };
        let (src_x, src_y, src_w, src_h) = display_source_rect(
            frame_w,
            frame_h,
            snes.bus.ppu.row_offset,
            snes.bus.ppu.visible_lines,
            snes.bus.ppu.high_res_output,
            bso_display,
        );
        let image_aspect = bso_display
            .map(|b| bso_image_aspect(src_w, src_h, b.pixel_aspect, self.settings.aspect));
        let (dwi, dhi) = (src_w as i32, src_h as i32);
        if dwi != self.width || dhi != self.height {
            if self.gl_backend.is_none() {
                unsafe {
                    let new_texture = (self.sdl.create_texture)(
                        self.renderer,
                        SDL_PIXELFORMAT_XRGB8888,
                        SDL_TEXTUREACCESS_STREAMING,
                        dwi,
                        dhi,
                    );
                    if !new_texture.is_null() {
                        (self.sdl.destroy_texture)(self.texture);
                        self.texture = new_texture;
                    }
                }
            }
            self.width = dwi;
            self.height = dhi;
            self.pixels.resize(src_w * src_h, 0);
        }
        self.src_x = src_x as i32;
        self.src_y = src_y as i32;
        let rgb = snes.frame_rgb();
        if rgb.len() >= frame_w * frame_h * 3 {
            for row in 0..src_h {
                let src_base = ((src_y + row) * frame_w + src_x) * 3;
                let dst_base = row * src_w;
                for col in 0..src_w {
                    let i = src_base + col * 3;
                    let r = rgb[i] as u32;
                    let g = rgb[i + 1] as u32;
                    let b = rgb[i + 2] as u32;
                    self.pixels[dst_base + col] = 0xFF00_0000 | (r << 16) | (g << 8) | b;
                }
            }
        } else {
            self.pixels.fill(0);
        }
        if self.gl_backend.is_some() {
            self.present_gl(src_w as i32, src_h as i32, image_aspect);
            return;
        }
        // Cible de rendu interne 16:9 (720p → 4K UHD). Le PPU fournit une
        // image native 256×239 ou 512×478, étirée/adaptée dans ce canvas 16:9.
        let (target_w, target_h) = preset_dims(self.settings.internal_res);
        if self.scene_texture.is_null() || self.scene_w != target_w || self.scene_h != target_h {
            unsafe {
                if !self.scene_texture.is_null() {
                    (self.sdl.destroy_texture)(self.scene_texture);
                    self.scene_texture = std::ptr::null_mut();
                }
                let scene = (self.sdl.create_texture)(
                    self.renderer,
                    SDL_PIXELFORMAT_ARGB8888,
                    SDL_TEXTUREACCESS_TARGET,
                    target_w,
                    target_h,
                );
                if !scene.is_null() {
                    self.scene_texture = scene;
                    self.scene_w = target_w;
                    self.scene_h = target_h;
                }
            }
        }
        unsafe {
            let _ = (self.sdl.update_texture)(
                self.texture,
                std::ptr::null(),
                self.pixels.as_ptr() as *const c_void,
                self.width * 4,
            );
            let use_scene = !self.scene_texture.is_null();
            let scene = self.scene_texture;
            let scene_scale_mode = if matches!(
                self.settings.filter,
                FilterMode::Linear | FilterMode::Scanlines
            ) {
                SDL_SCALEMODE_LINEAR
            } else {
                SDL_SCALEMODE_NEAREST
            };
            let scene_fw = self.scene_w.max(1) as f32;
            let scene_fh = self.scene_h.max(1) as f32;
            let content = display_content_rect(
                scene_fw,
                scene_fh,
                self.width as f32,
                self.height as f32,
                self.settings.aspect,
                image_aspect,
            );
            if use_scene {
                let _ = (self.sdl.set_render_target)(self.renderer, scene);
                let _ = (self.sdl.set_render_draw_blend_mode)(self.renderer, SDL_BLENDMODE_NONE);
                let _ = (self.sdl.set_draw_color)(self.renderer, 0, 0, 0, 255);
                let _ = (self.sdl.render_clear)(self.renderer);
                let _ = (self.sdl.set_texture_scale_mode)(self.texture, scene_scale_mode);
                let _ = (self.sdl.render_texture)(
                    self.renderer,
                    self.texture,
                    std::ptr::null(),
                    &content,
                );
                let _ = (self.sdl.set_render_target)(self.renderer, std::ptr::null_mut());
            }
            let mut ww: c_int = 0;
            let mut wh: c_int = 0;
            let got_size = (self.sdl.get_window_size_in_pixels)(self.window, &mut ww, &mut wh) != 0
                && ww > 0
                && wh > 0;
            if !got_size {
                let (pw, ph) = preset_dims(self.settings.window_preset);
                ww = pw.max(1);
                wh = ph.max(1);
            }
            let win_w = ww as f32;
            let win_h = wh as f32;
            // Le bord d'écran est le canvas 16:9 : si la fenêtre/le moniteur
            // est plus haut que 16:9, bandes noires en haut et en bas.
            let fit = (win_w / scene_fw).min(win_h / scene_fh);
            let dw = (scene_fw * fit).round().max(1.0);
            let dh = (scene_fh * fit).round().max(1.0);
            let canvas_dst = FRect {
                x: ((win_w - dw) * 0.5).floor(),
                y: ((win_h - dh) * 0.5).floor(),
                w: dw,
                h: dh,
            };
            let sx = canvas_dst.w / scene_fw;
            let sy = canvas_dst.h / scene_fh;
            self.content_rect = FRect {
                x: canvas_dst.x + content.x * sx,
                y: canvas_dst.y + content.y * sy,
                w: content.w * sx,
                h: content.h * sy,
            };
            let _ = (self.sdl.set_render_draw_blend_mode)(self.renderer, SDL_BLENDMODE_NONE);
            let _ = (self.sdl.set_draw_color)(self.renderer, 0, 0, 0, 255);
            let _ = (self.sdl.render_clear)(self.renderer);
            let final_tex = if use_scene { scene } else { self.texture };
            let final_dst = if use_scene {
                canvas_dst
            } else {
                self.content_rect
            };
            let final_scale_mode = if matches!(
                self.settings.filter,
                FilterMode::Linear | FilterMode::Scanlines
            ) {
                SDL_SCALEMODE_LINEAR
            } else {
                SDL_SCALEMODE_NEAREST
            };
            let _ = (self.sdl.set_texture_scale_mode)(final_tex, final_scale_mode);
            let _ =
                (self.sdl.render_texture)(self.renderer, final_tex, std::ptr::null(), &final_dst);
            if self.settings.filter == FilterMode::Scanlines {
                let mut lines = Vec::new();
                let y0 = canvas_dst.y.floor() as i32;
                let y1 = (canvas_dst.y + canvas_dst.h).ceil() as i32;
                let mut y = y0;
                while y < y1 {
                    lines.push(FRect {
                        x: canvas_dst.x,
                        y: y as f32,
                        w: canvas_dst.w,
                        h: 1.0,
                    });
                    y += 2;
                }
                self.fill_rects_rgba(&lines, 0, 0, 0, 85, true);
            }
            self.draw_ui(ww, wh);
            self.ui_frame_count += 1;
            if let Some(path) = std::env::var_os("SFCRECOMP_UI_SCREENSHOT") {
                let target = std::env::var("SFCRECOMP_UI_SCREENSHOT_FRAME")
                    .ok()
                    .and_then(|v| v.parse::<u64>().ok())
                    .unwrap_or(2);
                if self.ui_frame_count == target {
                    let path = PathBuf::from(path);
                    if let Err(e) = self.ui_screenshot(&path) {
                        eprintln!("sfcrecomp: capture d'écran impossible : {e}");
                    } else {
                        eprintln!("sfcrecomp: capture d'écran écrite : {}", path.display());
                    }
                }
            }
            let _ = (self.sdl.render_present)(self.renderer);
        }
    }

    /// Boucle principale : exécute la SNES frame par frame et affiche. Si
    /// `max_frames` est `Some(n)`, s'arrête après n frames.
    pub fn run(&mut self, snes: &mut Snes, max_frames: Option<u64>) -> Result<(), String> {
        self.run_with_state(snes, max_frames, None)
    }

    /// Variante de [`Frontend::run`] chargeant un snapshot d'état optionnel
    /// après le reset (état restauré avant la première frame affichée).
    pub fn run_with_state(
        &mut self,
        snes: &mut Snes,
        max_frames: Option<u64>,
        initial_state: Option<&[u8]>,
    ) -> Result<(), String> {
        // Activer le widescreen avant le reset (la frame 1 est étendue).
        snes.bus
            .ppu
            .set_widescreen(self.settings.aspect == AspectMode::Widescreen16x9);
        snes.reset();
        if let Some(data) = initial_state {
            let ws_config = snes.bus.ppu.widescreen_config().clone();
            snes.load_state(data)
                .map_err(|e| format!("chargement état: {e}"))?;
            // Le snapshot restaure la configuration PPU de l'état sauvegardé :
            // réappliquer le `.bso` de la session et le mode d'aspect courant.
            snes.bus.ppu.set_widescreen_config(ws_config);
            snes.bus
                .ppu
                .set_widescreen(self.settings.aspect == AspectMode::Widescreen16x9);
        }
        if let Ok(path) = std::env::var("SFCRECOMP_UI_REPLAY_LOAD") {
            let path = PathBuf::from(path);
            match Replay::read_from(&path) {
                Ok(replay) => match replay.validate_for(&snes.bus.cart.rom) {
                    Ok(()) => {
                        let loaded = if let Some(state) = replay.initial_state.as_ref() {
                            let ws_config = snes.bus.ppu.widescreen_config().clone();
                            match snes.load_state(state) {
                                Ok(()) => {
                                    snes.bus.ppu.set_widescreen_config(ws_config);
                                    snes.bus.ppu.set_widescreen(
                                        self.settings.aspect == AspectMode::Widescreen16x9,
                                    );
                                    true
                                }
                                Err(e) => {
                                    eprintln!(
                                        "sfcrecomp: replay {} non chargé : {e}",
                                        path.display()
                                    );
                                    false
                                }
                            }
                        } else {
                            true
                        };
                        if loaded {
                            eprintln!(
                                "sfcrecomp: replay chargé : {} ({} frames)",
                                path.display(),
                                replay.frame_count()
                            );
                            self.replay_playback = Some(ReplayPlayback {
                                inputs: replay.inputs.clone(),
                                pos: 0,
                            });
                            self.last_replay = Some(replay);
                        }
                    }
                    Err(e) => eprintln!("sfcrecomp: replay {} ignoré : {e}", path.display()),
                },
                Err(e) => eprintln!("sfcrecomp: replay {} illisible : {e}", path.display()),
            }
        }
        if let Ok(path) = std::env::var("SFCRECOMP_UI_REPLAY_SAVE") {
            match snes.save_state() {
                Ok(state) => {
                    self.replay_record_start = snes.frames();
                    self.replay_recording = Some(Replay::new(&snes.bus.cart.rom, Some(state)));
                    self.replay_auto_save = Some(PathBuf::from(path));
                    eprintln!(
                        "sfcrecomp: enregistrement replay automatique (frame {})",
                        snes.frames()
                    );
                }
                Err(e) => eprintln!("sfcrecomp: enregistrement replay impossible : {e}"),
            }
        }
        let start_frame = snes.frames();
        let mut done = 0u64;
        // Période moyenne d'une frame : NTSC 60,0988 Hz (357 366 clocks
        // master), PAL 50,007 Hz (425 566 clocks master).
        let frame_period = match snes.bus.region {
            Region::Ntsc => Duration::from_nanos(16_639_264),
            Region::Pal => Duration::from_nanos(19_997_115),
        };
        if std::env::var_os("SFCRECOMP_UI_MENU_OPEN").is_some() {
            self.menu_open = true;
            self.menu_tab = std::env::var("SFCRECOMP_UI_MENU_TAB")
                .ok()
                .and_then(|v| v.parse::<usize>().ok())
                .unwrap_or(0)
                .min(4);
            self.menu_selected = std::env::var("SFCRECOMP_UI_MENU_ROW")
                .ok()
                .and_then(|v| v.parse::<usize>().ok())
                .unwrap_or(0);
        }
        if let Ok(page) = std::env::var("SFCRECOMP_UI_DEBUG_PAGE") {
            let page = match page.to_ascii_lowercase().as_str() {
                "oam" => DebugPage::Oam,
                "cgram" => DebugPage::Cgram,
                _ => DebugPage::Vram,
            };
            let mut state = DebugState {
                page,
                ..DebugState::default()
            };
            if let Ok(fmt) = std::env::var("SFCRECOMP_UI_DEBUG_FORMAT") {
                state.vram_format = match fmt.to_ascii_lowercase().as_str() {
                    "2bpp" | "2" => DebugVramFormat::Bpp2,
                    "8bpp" | "8" => DebugVramFormat::Bpp8,
                    "mode7" | "m7" => DebugVramFormat::Mode7,
                    _ => DebugVramFormat::Bpp4,
                };
            }
            if let Ok(v) = std::env::var("SFCRECOMP_UI_DEBUG_SEL") {
                if let Ok(n) = v.parse::<usize>() {
                    match page {
                        DebugPage::Vram => {
                            state.vram_sel = n.min(state.vram_format.max_tiles() - 1)
                        }
                        DebugPage::Oam => state.oam_sel = n.min(127),
                        DebugPage::Cgram => state.cgram_sel = n.min(255),
                    }
                }
            }
            self.debug_view = Some(state);
        }
        let mut next_frame = Instant::now() + frame_period;
        let mut applied_devices = self.port_devices;
        let mut applied_ws_sprites = self.settings.ws_sprites;
        let mut paused = false;
        self.paused = false;
        let mut prev_state_keys = 0u16;
        let mut rewind_buf = rewind::RewindBuffer::default();
        let rewind_slots = std::env::var("SFCRECOMP_REWIND_SLOTS")
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(usize::from(self.settings.rewind_seconds) * 60 / REWIND_INTERVAL as usize);
        let rewind_interval = std::env::var("SFCRECOMP_REWIND_INTERVAL")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(REWIND_INTERVAL)
            .max(1);
        let mut last_snap_frame = u64::MAX;
        let mut last_rewind: Option<Instant> = None;
        while !self.quit {
            self.poll_events();
            self.handle_hotkeys();
            snes.bus
                .ppu
                .set_widescreen(self.settings.aspect == AspectMode::Widescreen16x9);
            if applied_devices != self.port_devices {
                for (port, device) in self.port_devices.iter().enumerate() {
                    snes.set_port_device(port, *device);
                }
                applied_devices = self.port_devices;
            }
            if applied_ws_sprites != self.settings.ws_sprites {
                let mut cfg = snes.bus.ppu.widescreen_config().clone();
                cfg.sprites = match self.settings.ws_sprites {
                    1 => WsObj::Unsafe,
                    2 => WsObj::Clip,
                    _ => WsObj::Safe,
                };
                snes.bus.ppu.set_widescreen_config(cfg);
                applied_ws_sprites = self.settings.ws_sprites;
            }

            // Raccourcis d'état : F4 rembobiner, F5/F9 sauver/charger le slot
            // courant, F7 frame suivante, F8 pause, chiffres 1-5 = slot.
            const SB_F4: u16 = 1 << 0;
            const SB_F5: u16 = 1 << 1;
            const SB_F7: u16 = 1 << 2;
            const SB_F8: u16 = 1 << 3;
            const SB_F9: u16 = 1 << 4;
            const SB_D1: u16 = 1 << 5;
            const SB_F10: u16 = 1 << 10;
            const SB_F12: u16 = 1 << 11;
            let bindings = self.settings.bindings.clone();
            let shortcut = |s| bindings.shortcut(s);
            let mut state_mask = 0u16;
            if !self.menu_open && self.debug_view.is_none() {
                for (sc, bit) in [
                    (shortcut(Shortcut::Rewind), SB_F4),
                    (shortcut(Shortcut::SaveState), SB_F5),
                    (shortcut(Shortcut::NextFrame), SB_F7),
                    (shortcut(Shortcut::Pause), SB_F8),
                    (shortcut(Shortcut::LoadState), SB_F9),
                    (SC_1, SB_D1),
                    (SC_2, SB_D1 << 1),
                    (SC_3, SB_D1 << 2),
                    (SC_4, SB_D1 << 3),
                    (SC_5, SB_D1 << 4),
                    (shortcut(Shortcut::Record), SB_F10),
                    (shortcut(Shortcut::Replay), SB_F12),
                ] {
                    if self.key_down(sc) {
                        state_mask |= bit;
                    }
                }
            }
            let state_edges = state_mask & !prev_state_keys;
            prev_state_keys = state_mask;
            for (bit, slot) in [
                (SB_D1, 0usize),
                (SB_D1 << 1, 1),
                (SB_D1 << 2, 2),
                (SB_D1 << 3, 3),
                (SB_D1 << 4, 4),
            ] {
                if state_edges & bit != 0 {
                    self.state_slot = slot;
                    self.show_game_toast(format!("Slot {} sélectionné", slot + 1));
                }
            }
            if state_edges & SB_F5 != 0 {
                let slot = self.state_slot.min(4);
                match self.state_slot_path(slot) {
                    Some(path) => match snes.save_state() {
                        Ok(data) => {
                            let write = (|| -> std::io::Result<()> {
                                if let Some(parent) = path.parent() {
                                    std::fs::create_dir_all(parent)?;
                                }
                                let tmp = path.with_file_name(format!(".slot{}.tmp", slot + 1));
                                std::fs::write(&tmp, &data)?;
                                std::fs::rename(&tmp, &path)
                            })();
                            match write {
                                Ok(()) => self.show_game_toast(format!(
                                    "État sauvegardé : slot {} (frame {})",
                                    slot + 1,
                                    snes.frames()
                                )),
                                Err(e) => {
                                    self.show_game_toast(format!("Sauvegarde impossible : {e}"))
                                }
                            }
                        }
                        Err(e) => self.show_game_toast(format!("Sauvegarde impossible : {e}")),
                    },
                    None => self
                        .show_game_toast("Sauvegarde impossible : répertoire d'états indisponible"),
                }
            }
            let mut loaded_state = false;
            if state_edges & SB_F9 != 0 {
                let slot = self.state_slot.min(4);
                match self.state_slot_path(slot).map(std::fs::read) {
                    Some(Ok(data)) => {
                        let ws_config = snes.bus.ppu.widescreen_config().clone();
                        match snes.load_state(&data) {
                            Ok(()) => {
                                // Le snapshot restaure la config PPU sauvegardée :
                                // conserver le `.bso`/aspect de la session courante.
                                snes.bus.ppu.set_widescreen_config(ws_config);
                                snes.bus.ppu.set_widescreen(
                                    self.settings.aspect == AspectMode::Widescreen16x9,
                                );
                                self.audio_pending.clear();
                                rewind_buf.clear();
                                last_snap_frame = snes.frames();
                                loaded_state = true;
                                self.replay_playback = None;
                                self.replay_recording = None;
                                self.show_game_toast(format!(
                                    "État chargé : slot {} (frame {})",
                                    slot + 1,
                                    snes.frames()
                                ));
                            }
                            Err(e) => self.show_game_toast(format!("Chargement impossible : {e}")),
                        }
                    }
                    Some(Err(e)) => self
                        .show_game_toast(format!("Aucun état lisible (slot {}) : {e}", slot + 1)),
                    None => self
                        .show_game_toast("Chargement impossible : répertoire d'états indisponible"),
                }
            }
            if state_edges & SB_F10 != 0 {
                if let Some(replay) = self.replay_recording.take() {
                    match self.replay_dir.clone() {
                        Some(dir) => {
                            let path =
                                dir.join(format!("replay_{:06}.replay", self.replay_record_start));
                            match replay.write_to(&path) {
                                Ok(()) => {
                                    self.show_game_toast(format!(
                                        "Replay enregistré : {} ({} frames)",
                                        path.display(),
                                        replay.frame_count()
                                    ));
                                    self.last_replay = Some(replay);
                                }
                                Err(e) => self.show_game_toast(format!("Replay non écrit : {e}")),
                            }
                        }
                        None => self
                            .show_game_toast("Replay impossible : répertoire config indisponible"),
                    }
                } else if self.replay_playback.is_some() {
                    self.show_game_toast("Replay : lecture en cours (F12 pour arrêter)");
                } else if self.port_devices != [InputDevice::Standard; 2] {
                    self.show_game_toast("Replay : manettes standard requises");
                } else {
                    match snes.save_state() {
                        Ok(state) => {
                            self.replay_record_start = snes.frames();
                            self.replay_recording =
                                Some(Replay::new(&snes.bus.cart.rom, Some(state)));
                            self.show_game_toast(format!(
                                "Replay : enregistrement (frame {})",
                                snes.frames()
                            ));
                        }
                        Err(e) => self.show_game_toast(format!("Replay impossible : {e}")),
                    }
                }
            }
            if state_edges & SB_F12 != 0 {
                if let Some(pb) = self.replay_playback.take() {
                    self.show_game_toast(format!(
                        "Replay arrêté (frame {}/{})",
                        pb.pos,
                        pb.inputs.len()
                    ));
                } else if self.replay_recording.is_some() {
                    self.show_game_toast("Replay : enregistrement en cours");
                } else if self.port_devices != [InputDevice::Standard; 2] {
                    self.show_game_toast("Replay : manettes standard requises");
                } else if let Some(replay) = self.last_replay.clone() {
                    if let Some(state) = replay.initial_state.as_ref() {
                        let ws_config = snes.bus.ppu.widescreen_config().clone();
                        match snes.load_state(state) {
                            Ok(()) => {
                                snes.bus.ppu.set_widescreen_config(ws_config);
                                snes.bus.ppu.set_widescreen(
                                    self.settings.aspect == AspectMode::Widescreen16x9,
                                );
                                self.audio_pending.clear();
                                rewind_buf.clear();
                                last_snap_frame = snes.frames();
                                loaded_state = true;
                                paused = false;
                                self.paused = false;
                                let total = replay.frame_count();
                                self.replay_playback = Some(ReplayPlayback {
                                    inputs: replay.inputs.clone(),
                                    pos: 0,
                                });
                                self.show_game_toast(format!(
                                    "Replay : lecture ({} frames)",
                                    total
                                ));
                            }
                            Err(e) => self
                                .show_game_toast(format!("Replay : chargement impossible : {e}")),
                        }
                    } else {
                        self.show_game_toast("Replay sans état initial : lecture GUI indisponible");
                    }
                } else {
                    self.show_game_toast("Aucun replay enregistré (F10 pour enregistrer)");
                }
            }
            if state_edges & SB_F8 != 0 {
                paused = !paused;
                self.paused = paused;
                if paused {
                    let next = self.shortcut_name(Shortcut::NextFrame);
                    let resume = self.shortcut_name(Shortcut::Pause);
                    self.show_game_toast(format!(
                        "Pause — {next} : image suivante, {resume} : reprendre"
                    ));
                } else {
                    self.show_game_toast("Reprise");
                    next_frame = Instant::now() + frame_period;
                }
            }
            let rewind_down = state_mask & SB_F4 != 0;
            if rewind_down {
                let repeat = last_rewind
                    .map(|t| t.elapsed() >= Duration::from_millis(140))
                    .unwrap_or(true);
                if repeat {
                    last_rewind = Some(Instant::now());
                    if let Some((frame, snap)) = rewind_buf.pop() {
                        let ws_config = snes.bus.ppu.widescreen_config().clone();
                        match snes.load_state(&snap) {
                            Ok(()) => {
                                snes.bus.ppu.set_widescreen_config(ws_config);
                                snes.bus.ppu.set_widescreen(
                                    self.settings.aspect == AspectMode::Widescreen16x9,
                                );
                                self.audio_pending.clear();
                                last_snap_frame = snes.frames();
                                self.replay_playback = None;
                                self.replay_recording = None;
                                self.show_game_toast(format!("Rembobinage : frame {frame}"));
                            }
                            Err(e) => self.show_game_toast(format!("Rembobinage impossible : {e}")),
                        }
                    } else {
                        self.show_game_toast("Début du tampon de rembobinage");
                    }
                }
            } else {
                last_rewind = None;
            }
            let frame_advance = state_edges & SB_F7 != 0;
            if frame_advance && !paused {
                paused = true;
                self.paused = true;
            }
            let advance = if rewind_down || loaded_state {
                false
            } else if paused {
                frame_advance
            } else {
                true
            };
            if !advance {
                self.present(snes);
                next_frame = Instant::now() + frame_period;
                std::thread::sleep(Duration::from_millis(6));
                continue;
            }

            let replay_playing = self.replay_playback.is_some();
            let kb = if self.menu_open || self.debug_view.is_some() || replay_playing {
                0
            } else {
                self.read_keys()
            };
            let pads = if replay_playing {
                [0u16; 8]
            } else {
                let map = self.settings.bindings.pads;
                self.poll_gamepads(&map)
            };
            let mut mouse_rel: Option<(i16, i16, u32)> = None;
            let mut playback_finished: Option<usize> = None;
            if replay_playing {
                if let Some(pb) = self.replay_playback.as_mut() {
                    let (j1, j2) = pb.inputs.get(pb.pos).copied().unwrap_or((0, 0));
                    snes.bus.joypad1 = normalize_joypad(j1);
                    snes.bus.joypad2 = normalize_joypad(j2);
                    pb.pos += 1;
                    if pb.pos >= pb.inputs.len() {
                        playback_finished = Some(pb.inputs.len());
                    }
                }
            } else {
                for port in 0..2 {
                    match self.port_devices[port] {
                        InputDevice::Standard => {
                            let input = if port == 0 {
                                normalize_joypad(kb | pads[0])
                            } else {
                                normalize_joypad(pads[1])
                            };
                            if port == 0 {
                                snes.bus.joypad1 = input;
                            } else {
                                snes.bus.joypad2 = input;
                            }
                            if self.input_debug && port == 0 && input != self.debug_last_input {
                                eprintln!(
                                    "sfcrecomp: joypad=0x{input:04x} B={} Y={} Select={} Start={} Up={} Down={} Left={} Right={} A={} X={} L={} R={}",
                                    input & 1,
                                    (input >> 1) & 1,
                                    (input >> 2) & 1,
                                    (input >> 3) & 1,
                                    (input >> 4) & 1,
                                    (input >> 5) & 1,
                                    (input >> 6) & 1,
                                    (input >> 7) & 1,
                                    (input >> 8) & 1,
                                    (input >> 9) & 1,
                                    (input >> 10) & 1,
                                    (input >> 11) & 1,
                                );
                                self.debug_last_input = input;
                            }
                        }
                        InputDevice::Multitap => {
                            let base = if port == 0 { 0 } else { 4 };
                            for slot in 0..4 {
                                let mut m = pads[base + slot];
                                if port == 0 && slot == 0 {
                                    m |= kb;
                                }
                                snes.set_multitap_joypad(port, slot, normalize_joypad(m));
                            }
                        }
                        InputDevice::Mouse => {
                            let rel = *mouse_rel.get_or_insert_with(|| self.read_mouse_relative());
                            let left = rel.2 & SDL_BUTTON_LMASK != 0;
                            let right = rel.2 & SDL_BUTTON_RMASK != 0;
                            snes.set_mouse_state(port, left, right, rel.0, rel.1);
                        }
                        InputDevice::SuperScope => {
                            let (mx, my, flags) = self.read_mouse_absolute();
                            let (px, py) = pointer_to_framebuffer_rect(
                                mx,
                                my,
                                self.width,
                                self.height,
                                &self.content_rect,
                            );
                            let (x, y) = if px >= 0 && py >= 0 {
                                (
                                    px.saturating_add(self.src_x as i16),
                                    py.saturating_add(self.src_y as i16),
                                )
                            } else {
                                (-1, -1)
                            };
                            snes.set_superscope_state(
                                port,
                                SuperScopeInput {
                                    x,
                                    y,
                                    fire: flags & SDL_BUTTON_LMASK != 0,
                                    cursor: flags & SDL_BUTTON_RMASK != 0,
                                    turbo: flags & SDL_BUTTON_MMASK != 0,
                                    pause: self.key_down(SC_P),
                                },
                            );
                        }
                        InputDevice::None => {
                            if port == 0 {
                                snes.bus.joypad1 = 0;
                            } else {
                                snes.bus.joypad2 = 0;
                            }
                        }
                    }
                }
            }
            if let Some(rec) = self.replay_recording.as_mut() {
                rec.push_input(snes.bus.joypad1, snes.bus.joypad2);
            }
            // Avance d'une frame (ou s'arrête si STP).
            let before = snes.frames();
            let mut guard = 0u32;
            while snes.frames() == before
                && snes.cpu.halt != HaltState::Stopped
                && guard < 2_000_000
            {
                snes.step();
                guard += 1;
            }
            if paused && frame_advance {
                self.show_game_toast(format!("Frame avancée : {}", snes.frames()));
            }
            if let Some(total) = playback_finished {
                self.replay_playback = None;
                self.show_game_toast(format!("Replay terminé ({} frames)", total));
            }
            self.present(snes);
            self.pump_audio(snes);
            done += 1;
            if rewind_slots > 0
                && snes.frames() % rewind_interval == 0
                && snes.frames() != last_snap_frame
            {
                if let Ok(snap) = snes.save_state() {
                    rewind_buf.push(snes.frames(), snap, rewind_slots);
                    last_snap_frame = snes.frames();
                }
            }
            if let Some(m) = max_frames {
                if snes.frames().saturating_sub(start_frame) >= m || done >= m {
                    break;
                }
            }
            if snes.cpu.halt == HaltState::Stopped {
                // Laisse la dernière image visible un court instant.
                std::thread::sleep(Duration::from_millis(500));
                break;
            }
            let now = Instant::now();
            if now + Duration::from_millis(100) < next_frame {
                next_frame = now;
            }
            if let Some(wait) = next_frame.checked_duration_since(now) {
                // Attente fine par petits pas pour rester réactif à Échap.
                let mut remaining = wait;
                while remaining > Duration::from_micros(500) && !self.quit {
                    let chunk =
                        (remaining - Duration::from_micros(500)).min(Duration::from_millis(2));
                    std::thread::sleep(chunk);
                    self.poll_events();
                    remaining = next_frame.saturating_duration_since(Instant::now());
                }
            }
            next_frame += frame_period;
        }
        self.paused = false;
        if let Some(path) = self.replay_auto_save.take() {
            if let Some(replay) = self.replay_recording.take() {
                match replay.write_to(&path) {
                    Ok(()) => eprintln!(
                        "sfcrecomp: replay écrit : {} ({} frames)",
                        path.display(),
                        replay.frame_count()
                    ),
                    Err(e) => eprintln!("sfcrecomp: replay non écrit : {e}"),
                }
            }
        }
        Ok(())
    }
}

/// Réglages d'affichage issus du `.bso` de la session (clés `o`/`p`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct BsoDisplay {
    overscan: bool,
    pixel_aspect: bool,
}

/// Zone source affichée dans le framebuffer PPU.
///
/// Sans `.bso` (`bso == None`), l'image complète est affichée comme
/// auparavant (cadrage historique). Avec un `.bso`, on ne garde que la zone
/// active (hors bandes noires Mesen 7/8 lignes en 256×239, ou 14/16 en
/// hi-res 512×478) ; si `o=0`, on recadre en plus 4 lignes en haut et en bas
/// (216 lignes visibles sur 224 actives, comme bsnes-hd ; 231 sur 239 si le
/// jeu a activé SETINI.2). Renvoie `(x, y, largeur, hauteur)` en pixels du
/// framebuffer (les lignes PPU sont doublées en hi-res/entrelacé).
fn display_source_rect(
    frame_w: usize,
    frame_h: usize,
    row_offset: usize,
    visible_lines: usize,
    high_res: bool,
    bso: Option<BsoDisplay>,
) -> (usize, usize, usize, usize) {
    let fw = frame_w.max(1);
    let fh = frame_h.max(1);
    let Some(bso) = bso else {
        return (0, 0, fw, fh);
    };
    let scale = if high_res { 2 } else { 1 };
    let mut top = row_offset;
    let mut lines = visible_lines.max(1);
    if !bso.overscan && lines >= 224 {
        top += 4;
        lines -= 8;
    }
    let y = (top * scale).min(fh - 1);
    let h = (lines * scale).min(fh - y).max(1);
    (0, y, fw, h)
}

/// Rapport d'aspect effectif de l'image affichée : largeur × PAR / hauteur.
/// `p=1` applique le PAR 8:7 des pixels SNES ; `p=0` laisse des pixels
/// carrés. Le mode `NATIF` affiche toujours des pixels carrés.
fn bso_image_aspect(src_w: usize, src_h: usize, pixel_aspect: bool, aspect: AspectMode) -> f32 {
    let par = if pixel_aspect && aspect != AspectMode::Native {
        8.0 / 7.0
    } else {
        1.0
    };
    (src_w.max(1) as f32 * par) / src_h.max(1) as f32
}

/// Ajuste un rapport d'aspect `aspect` dans `rect` en le centrant. Avec
/// `snap = true`, un écart relatif ≤ 2,5 % remplit directement `rect` (absorbe
/// les arrondis au multiple de 8 colonnes de la marge bsnes-hd, ex. 352×224
/// en PAR 8:7 ≈ 16:9 à 1 % près).
fn fit_aspect_in(rect: FRect, aspect: f32, snap: bool) -> FRect {
    if rect.w <= 0.0 || rect.h <= 0.0 {
        return rect;
    }
    let aspect = aspect.max(0.01);
    let box_aspect = rect.w / rect.h;
    if snap && ((aspect / box_aspect) - 1.0).abs() <= 0.025 {
        return rect;
    }
    let (w, h) = if aspect > box_aspect {
        (rect.w, rect.w / aspect)
    } else {
        (rect.h * aspect, rect.h)
    };
    FRect {
        x: rect.x + ((rect.w - w) * 0.5).floor(),
        y: rect.y + ((rect.h - h) * 0.5).floor(),
        w,
        h,
    }
}

/// Calcule la zone d'affichage de l'image dans un canvas local
/// `canvas_w × canvas_h`. `image_aspect = None` conserve le cadrage
/// historique (`content_rect_in_canvas`) ; `Some` applique le rapport
/// d'aspect effectif du `.bso` (PAR/overscan) :
/// - `16:9` : remplit le canvas (tolérance d'arrondi 2,5 %) ou ajoute des
///   bandes pour respecter le ratio demandé (ex. 21:9) ;
/// - `4:3` : ajuste l'image dans le cadre 4:3 centré ;
/// - `NATIF` : pixels carrés, sans PAR ni étirement.
fn display_content_rect(
    canvas_w: f32,
    canvas_h: f32,
    src_w: f32,
    src_h: f32,
    aspect: AspectMode,
    image_aspect: Option<f32>,
) -> FRect {
    let Some(ia) = image_aspect else {
        return content_rect_in_canvas(canvas_w, canvas_h, src_w, src_h, aspect);
    };
    let full = FRect {
        x: 0.0,
        y: 0.0,
        w: canvas_w,
        h: canvas_h,
    };
    match aspect {
        AspectMode::Widescreen16x9 => fit_aspect_in(full, ia, true),
        AspectMode::Classic4x3 => {
            let box43 = content_rect_in_canvas(canvas_w, canvas_h, src_w, src_h, aspect);
            fit_aspect_in(box43, ia, true)
        }
        AspectMode::Native => fit_aspect_in(full, ia, false),
    }
}

/// Calcule la zone d'affichage de l'image SNES dans le canvas 16:9 selon le
/// mode d'aspect.
fn content_rect_in_canvas(
    canvas_w: f32,
    canvas_h: f32,
    src_w: f32,
    src_h: f32,
    aspect: AspectMode,
) -> FRect {
    match aspect {
        AspectMode::Widescreen16x9 => FRect {
            x: 0.0,
            y: 0.0,
            w: canvas_w,
            h: canvas_h,
        },
        AspectMode::Classic4x3 => {
            let target_aspect = 4.0 / 3.0;
            let w = (canvas_h * target_aspect).min(canvas_w);
            let h = (w / target_aspect).min(canvas_h);
            FRect {
                x: ((canvas_w - w) * 0.5).floor(),
                y: ((canvas_h - h) * 0.5).floor(),
                w,
                h,
            }
        }
        AspectMode::Native => {
            let target_aspect = if src_h > 0.0 { src_w / src_h } else { 1.0 };
            let w = (canvas_h * target_aspect).min(canvas_w);
            let h = (w / target_aspect).min(canvas_h);
            FRect {
                x: ((canvas_w - w) * 0.5).floor(),
                y: ((canvas_h - h) * 0.5).floor(),
                w,
                h,
            }
        }
    }
}

/// Convertit la position souris (coordonnées fenêtre) vers le framebuffer SNES
/// (256×239 ou 512×478) en tenant compte du letterboxing ; renvoie (-1, -1)
/// hors de la zone affichée.
fn pointer_to_framebuffer_rect(
    mx: f32,
    my: f32,
    width: i32,
    height: i32,
    dst: &FRect,
) -> (i16, i16) {
    if dst.w <= 0.0 || dst.h <= 0.0 {
        return (-1, -1);
    }
    if mx < dst.x || my < dst.y || mx >= dst.x + dst.w || my >= dst.y + dst.h {
        return (-1, -1);
    }
    let sx = (mx - dst.x) * width as f32 / dst.w;
    let sy = (my - dst.y) * height as f32 / dst.h;
    if sx >= 0.0 && sy >= 0.0 && sx < width as f32 && sy < height as f32 {
        (sx.floor() as i16, sy.floor() as i16)
    } else {
        (-1, -1)
    }
}

/// Efface les combinatoires invalides haut+bas et gauche+droite (comme
/// Mesen avec `AllowInvalidInput = false`).
fn normalize_joypad(mut input: u16) -> u16 {
    if input & (1 << 4) != 0 && input & (1 << 5) != 0 {
        input &= !((1 << 4) | (1 << 5));
    }
    if input & (1 << 6) != 0 && input & (1 << 7) != 0 {
        input &= !((1 << 6) | (1 << 7));
    }
    input
}

impl Drop for Frontend {
    fn drop(&mut self) {
        unsafe {
            for slot in 0..self.gamepads.len() {
                if !self.gamepads[slot].is_null() {
                    (self.sdl.close_gamepad)(self.gamepads[slot]);
                }
            }
            if !self.audio_stream.is_null() {
                if let Some(destroy) = self.sdl.destroy_audio_stream {
                    destroy(self.audio_stream);
                }
            }
            if !self.scene_texture.is_null() {
                (self.sdl.destroy_texture)(self.scene_texture);
            }
            if !self.texture.is_null() {
                (self.sdl.destroy_texture)(self.texture);
            }
            if !self.renderer.is_null() {
                (self.sdl.destroy_renderer)(self.renderer);
            }
            if let Some(mut gl) = self.gl_backend.take() {
                gl.cleanup();
            }
            if !self.gl_ctx.is_null() {
                if let Some(destroy) = self.sdl.gl_destroy_context {
                    destroy(self.gl_ctx);
                }
            }
            if !self.window.is_null() {
                (self.sdl.destroy_window)(self.window);
            }
            (self.sdl.quit)();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        AspectMode, BsoDisplay, FRect, FilterMode, RES_PRESETS, Settings, bso_image_aspect,
        content_rect_in_canvas, display_content_rect, display_source_rect, fit_aspect_in,
        normalize_joypad, pointer_to_framebuffer_rect, preset_dims, scan_shader_presets_in,
    };
    use super::{
        InputDevice, OptLevel, PathBuf, Pick, apply_volume, file_url, path_chosen, take_chosen,
        theme,
    };
    use std::ffi::{CString, c_char};

    #[test]
    fn dialog_answers_are_read_once() {
        let path = CString::new("/jeux/été").unwrap();
        let files = [path.as_ptr(), std::ptr::null()];
        let empty = [std::ptr::null::<c_char>()];
        let tag = Pick::ALL
            .iter()
            .position(|p| *p == Pick::Dat)
            .map_or(std::ptr::null_mut(), |i| i as *mut _);
        unsafe {
            path_chosen(tag, std::ptr::null(), 0);
            path_chosen(tag, empty.as_ptr(), 0);
        }
        assert_eq!(take_chosen(), None);
        unsafe { path_chosen(tag, files.as_ptr(), 0) };
        assert_eq!(take_chosen(), Some((Pick::Dat, PathBuf::from("/jeux/été"))));
        assert_eq!(take_chosen(), None);
    }

    #[test]
    fn folder_addresses_are_escaped() {
        let url = |p: &str| file_url(&PathBuf::from(p));
        assert_eq!(url("/home/a/Mes jeux"), "file:///home/a/Mes%20jeux");
        assert_eq!(url("/é#1"), "file:///%C3%A9%231");
        assert_eq!(url("C:\\Jeux\\SNES"), "file:///C:/Jeux/SNES");
    }

    #[test]
    fn volume_scales_samples() {
        let mut samples = [1000, -1000, i16::MAX, i16::MIN];
        apply_volume(&mut samples, 100);
        assert_eq!(samples, [1000, -1000, i16::MAX, i16::MIN]);
        apply_volume(&mut samples, 50);
        assert_eq!(samples, [500, -500, 16383, -16384]);
        apply_volume(&mut samples, 0);
        assert_eq!(samples, [0; 4]);
    }

    #[test]
    fn new_settings_roundtrip_and_reject_bad_values() {
        let mut s = Settings {
            volume: 35,
            audio_delay: 2,
            mute_background: false,
            vsync: false,
            rewind_seconds: 30,
            ui_size: 130,
            ports: [InputDevice::Mouse, InputDevice::SuperScope],
            compiler: Some("/opt/mon gcc/bin/gcc".to_string()),
            opt_level: OptLevel::Strong,
            jobs: 6,
            dat: Some(PathBuf::from("/bases/a=b.dat")),
            ..Settings::default()
        };
        s.bindings.assign(super::bindings::Target::Key(0), 7);
        assert_eq!(Settings::parse(&s.serialize()), s);
        let bad = "volume=900\naudio_delay=x\nrewind_seconds=11\nui_size=3\nport1=?\nopt_level=?\njobs=-1\ndat=\ncompiler=\n";
        assert_eq!(Settings::parse(bad), Settings::default());
    }

    #[test]
    fn theme_setting_roundtrips() {
        let text = Settings {
            theme: theme::ThemeMode::Light,
            ..Settings::default()
        }
        .serialize();
        assert_eq!(Settings::parse(&text).theme, theme::ThemeMode::Light);
        assert_eq!(Settings::parse("theme=?").theme, theme::ThemeMode::Dark);
    }

    #[test]
    fn settings_parse_serialize_round_trip() {
        let raw = "internal_res=4k\nfilter=scanlines\nwindow_preset=1440p\naspect=4:3\nfullscreen=oui\nshow_ips=true\nshader=shaders/crt-royal.glslp\n";
        let s = Settings::parse(raw);
        assert_eq!(s.internal_res, 3);
        assert_eq!(s.filter, FilterMode::Scanlines);
        assert_eq!(s.window_preset, 2);
        assert_eq!(s.aspect, AspectMode::Classic4x3);
        assert!(s.fullscreen);
        assert!(s.show_ips);
        assert_eq!(s.shader.as_deref(), Some("shaders/crt-royal.glslp"));
        let out = s.serialize();
        let s2 = Settings::parse(&out);
        assert_eq!(s, s2);
        assert_eq!(Settings::parse("shader=\n").shader, None);
    }

    #[test]
    fn filter_cycles_and_defaults() {
        assert_eq!(FilterMode::Nearest.next(), FilterMode::Linear);
        assert_eq!(FilterMode::Linear.next(), FilterMode::Scanlines);
        assert_eq!(FilterMode::Scanlines.next(), FilterMode::Nearest);
        assert_eq!(FilterMode::Nearest.prev(), FilterMode::Scanlines);
        assert_eq!(AspectMode::Widescreen16x9.next(), AspectMode::Classic4x3);
        assert_eq!(AspectMode::Classic4x3.next(), AspectMode::Native);
        assert_eq!(AspectMode::Native.next(), AspectMode::Widescreen16x9);
        let d = Settings::default();
        assert_eq!(d.internal_res, 3);
        assert_eq!(preset_dims(d.internal_res), (3840, 2160));
        assert!(matches!(d.filter, FilterMode::Nearest));
        assert_eq!(d.window_preset, 0);
        assert_eq!(preset_dims(d.window_preset), (1280, 720));
        assert_eq!(d.aspect, AspectMode::Widescreen16x9);
        assert!(!d.fullscreen && !d.show_ips);
        assert_eq!(RES_PRESETS.len(), 4);
    }

    #[test]
    fn shader_presets_discovery_is_sorted_and_bounded() {
        let dir =
            std::env::temp_dir().join(format!("sfcrecomp_shader_scan_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("crt/sub")).unwrap();
        std::fs::write(dir.join("b.glslp"), "shaders = \"1\"\n").unwrap();
        std::fs::write(dir.join("crt/sub/A.GLSLP"), "shaders = \"1\"\n").unwrap();
        std::fs::write(dir.join("ignore.txt"), "x").unwrap();
        std::fs::create_dir_all(dir.join(".hidden")).unwrap();
        std::fs::write(dir.join(".hidden/x.glslp"), "x").unwrap();
        let found = scan_shader_presets_in(&dir);
        let labels: Vec<&str> = found.iter().map(|e| e.label.as_str()).collect();
        assert_eq!(labels, vec!["b", "crt/sub/A"]);
        assert_eq!(found[0].setting, "shaders/b.glslp");
        assert_eq!(found[1].setting, "shaders/crt/sub/A.GLSLP");
        assert!(found.iter().all(|e| e.path.starts_with(&dir)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn aspect_rects_inside_16_9_canvas() {
        let full = content_rect_in_canvas(3840.0, 2160.0, 256.0, 239.0, AspectMode::Widescreen16x9);
        assert_eq!((full.x, full.y, full.w, full.h), (0.0, 0.0, 3840.0, 2160.0));
        let classic = content_rect_in_canvas(3840.0, 2160.0, 256.0, 239.0, AspectMode::Classic4x3);
        assert_eq!((classic.y, classic.h), (0.0, 2160.0));
        assert_eq!((classic.w, classic.x), (2880.0, 480.0));
        let native = content_rect_in_canvas(3840.0, 2160.0, 256.0, 239.0, AspectMode::Native);
        assert_eq!((native.y, native.h), (0.0, 2160.0));
        assert!(native.w > 2313.0 && native.w < 2315.0);
        assert!(native.x > 762.0 && native.x < 764.0);
    }

    #[test]
    fn bso_display_source_crops_active_area_and_overscan() {
        let o1 = BsoDisplay {
            overscan: true,
            pixel_aspect: false,
        };
        let o0 = BsoDisplay {
            overscan: false,
            pixel_aspect: false,
        };
        // Sans .bso : image complète historique, bandes noires comprises.
        assert_eq!(
            display_source_rect(256, 239, 7, 224, false, None),
            (0, 0, 256, 239)
        );
        // 4:3 Mesen : 7+8 lignes noires autour des 224 lignes actives.
        assert_eq!(
            display_source_rect(256, 239, 7, 224, false, Some(o1)),
            (0, 7, 256, 224)
        );
        assert_eq!(
            display_source_rect(256, 239, 7, 224, false, Some(o0)),
            (0, 11, 256, 216)
        );
        // Wide 16:9 : pas de bandes noires intégrées ; o=0 retire 4+4 lignes.
        assert_eq!(
            display_source_rect(352, 224, 0, 224, false, Some(o1)),
            (0, 0, 352, 224)
        );
        assert_eq!(
            display_source_rect(352, 224, 0, 224, false, Some(o0)),
            (0, 4, 352, 216)
        );
        // Overscan matériel (SETINI.2) : 239 lignes actives, o=0 → 231.
        assert_eq!(
            display_source_rect(256, 239, 0, 239, false, Some(o0)),
            (0, 4, 256, 231)
        );
        assert_eq!(
            display_source_rect(256, 239, 0, 239, false, Some(o1)),
            (0, 0, 256, 239)
        );
        // Hi-res 512×478 : lignes doublées (14/16 bandes noires, 448 actives).
        assert_eq!(
            display_source_rect(512, 478, 7, 224, true, Some(o0)),
            (0, 22, 512, 432)
        );
        assert_eq!(
            display_source_rect(512, 478, 7, 224, true, Some(o1)),
            (0, 14, 512, 448)
        );
        // Wide hi-res 704×448 (marge 48, mode 5) : o=0 → 8+8 pixels.
        assert_eq!(
            display_source_rect(704, 448, 0, 224, true, Some(o0)),
            (0, 8, 704, 432)
        );
    }

    #[test]
    fn bso_display_aspect_par_and_overscan() {
        // W1609 o0 p0 : 384×216 pixels carrés = 16:9 exact → remplit le canvas.
        let ia = bso_image_aspect(384, 216, false, AspectMode::Widescreen16x9);
        assert!((ia - 16.0 / 9.0).abs() < 1e-4);
        let r = display_content_rect(
            3840.0,
            2160.0,
            384.0,
            216.0,
            AspectMode::Widescreen16x9,
            Some(ia),
        );
        assert_eq!((r.x, r.y, r.w, r.h), (0.0, 0.0, 3840.0, 2160.0));
        // W1609 o1 p1 : 352×224 avec PAR 8:7 ≈ 16:9 (1 % d'écart) → tolérance,
        // le canvas est rempli sans bandes noires (F-Zero).
        let ia = bso_image_aspect(352, 224, true, AspectMode::Widescreen16x9);
        assert!((ia - 352.0 * 8.0 / 7.0 / 224.0).abs() < 1e-4);
        let r = display_content_rect(
            3840.0,
            2160.0,
            352.0,
            224.0,
            AspectMode::Widescreen16x9,
            Some(ia),
        );
        assert_eq!((r.x, r.y, r.w, r.h), (0.0, 0.0, 3840.0, 2160.0));
        // W48 o0 p0 : 352×216 pixels carrés = 1.63 < 16:9 → pillarbox centré.
        let ia = bso_image_aspect(352, 216, false, AspectMode::Widescreen16x9);
        let r = display_content_rect(
            3840.0,
            2160.0,
            352.0,
            216.0,
            AspectMode::Widescreen16x9,
            Some(ia),
        );
        assert_eq!(r.h, 2160.0);
        assert!((r.w - 2160.0 * 352.0 / 216.0).abs() < 1.0);
        assert!((r.x - (3840.0 - r.w) * 0.5).abs() <= 1.0);
        assert_eq!(r.y, 0.0);
        // W48 o0 p1 : 352×216 en PAR 8:7 = 1.862 > 16:9 → bandes haut/bas.
        let ia = bso_image_aspect(352, 216, true, AspectMode::Widescreen16x9);
        let r = display_content_rect(
            3840.0,
            2160.0,
            352.0,
            216.0,
            AspectMode::Widescreen16x9,
            Some(ia),
        );
        assert_eq!(r.w, 3840.0);
        assert!((r.h - 3840.0 / ia).abs() < 1.0);
        assert!(r.h < 2160.0 && r.y > 0.0);
        // Ratio 21:9 (512×216) dans un canvas 16:9 : letterbox, pas d'étirement.
        let ia = bso_image_aspect(512, 216, false, AspectMode::Widescreen16x9);
        let r = display_content_rect(
            3840.0,
            2160.0,
            512.0,
            216.0,
            AspectMode::Widescreen16x9,
            Some(ia),
        );
        assert_eq!(r.w, 3840.0);
        assert!(r.h < 1800.0);
        assert!((r.y - (2160.0 - r.h) * 0.5).abs() <= 1.0);
        // 4:3 p1 : 256×224 en PAR 8:7 (2 % d'écart de 4:3) → cadre 4:3 rempli.
        let ia = bso_image_aspect(256, 224, true, AspectMode::Classic4x3);
        let r = display_content_rect(
            3840.0,
            2160.0,
            256.0,
            224.0,
            AspectMode::Classic4x3,
            Some(ia),
        );
        assert_eq!((r.x, r.y, r.w, r.h), (480.0, 0.0, 2880.0, 2160.0));
        // 4:3 p0 : 256×224 pixels carrés → pillarbox dans le cadre 4:3.
        let ia = bso_image_aspect(256, 224, false, AspectMode::Classic4x3);
        let r = display_content_rect(
            3840.0,
            2160.0,
            256.0,
            224.0,
            AspectMode::Classic4x3,
            Some(ia),
        );
        assert_eq!(r.h, 2160.0);
        assert!((r.w - 2160.0 * 256.0 / 224.0).abs() < 1.0);
        assert!(r.x > 480.0 && r.x + r.w <= 3360.0);
        // NATIF : pixels carrés, PAR ignoré.
        let ia = bso_image_aspect(256, 216, true, AspectMode::Native);
        assert!((ia - 256.0 / 216.0).abs() < 1e-4);
        let r = display_content_rect(3840.0, 2160.0, 256.0, 216.0, AspectMode::Native, Some(ia));
        assert_eq!(r.h, 2160.0);
        assert!((r.w - 2160.0 * 256.0 / 216.0).abs() < 1.0);
        assert!((r.x - (3840.0 - r.w) * 0.5).abs() <= 1.0);
        // Sans .bso : cadrage historique identique à content_rect_in_canvas.
        let legacy =
            display_content_rect(3840.0, 2160.0, 256.0, 239.0, AspectMode::Classic4x3, None);
        assert_eq!(
            legacy,
            content_rect_in_canvas(3840.0, 2160.0, 256.0, 239.0, AspectMode::Classic4x3)
        );
        // fit_aspect_in : hors tolérance, letterbox centré.
        let area = FRect {
            x: 10.0,
            y: 20.0,
            w: 400.0,
            h: 300.0,
        };
        let fit = fit_aspect_in(area, 2.0, true);
        assert_eq!((fit.x, fit.w), (10.0, 400.0));
        assert_eq!((fit.y, fit.h), (70.0, 200.0));
    }

    #[test]
    fn pointer_maps_letterboxed_viewport() {
        let dst = FRect {
            x: 100.0,
            y: 50.0,
            w: 512.0,
            h: 478.0,
        };
        assert_eq!(
            pointer_to_framebuffer_rect(100.0, 50.0, 256, 239, &dst),
            (0, 0)
        );
        assert_eq!(
            pointer_to_framebuffer_rect(611.9, 527.9, 256, 239, &dst),
            (255, 238)
        );
        assert_eq!(
            pointer_to_framebuffer_rect(99.0, 50.0, 256, 239, &dst),
            (-1, -1)
        );
        assert_eq!(
            pointer_to_framebuffer_rect(612.0, 50.0, 256, 239, &dst),
            (-1, -1)
        );
    }

    #[test]
    fn settings_ws_sprites_and_audio_roundtrip() {
        let raw = "ws_sprites=2\naudio_enabled=0\n";
        let s = Settings::parse(raw);
        assert_eq!(s.ws_sprites, 2);
        assert!(!s.audio_enabled);
        let s2 = Settings::parse(&s.serialize());
        assert_eq!(s, s2);
        assert_eq!(Settings::default().ws_sprites, 0);
        assert!(Settings::default().audio_enabled);
    }

    #[test]
    fn opposing_directions_are_cleared() {
        assert_eq!(normalize_joypad(0x0030), 0x0000); // Up+Down
        assert_eq!(normalize_joypad(0x00C0), 0x0000); // Left+Right
        assert_eq!(normalize_joypad(0x0010 | 0x0040), 0x0050); // Up+Left conservés
        assert_eq!(normalize_joypad(0x0FFF), 0x0F0F);
    }
}
