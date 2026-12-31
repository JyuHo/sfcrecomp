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
use std::time::{Duration, Instant};

use libloading::Library;
use sfcrecomp_core::cpu::HaltState;
use sfcrecomp_core::{InputDevice, Region, Snes, SuperScopeInput};

const SDL_INIT_AUDIO: u32 = 0x0000_0010;
const SDL_INIT_VIDEO: u32 = 0x0000_0020;
const SDL_INIT_GAMEPAD: u32 = 0x0000_2000;
const SDL_AUDIO_S16LE: u32 = 0x8010;
const SDL_AUDIO_DEVICE_DEFAULT_PLAYBACK: u32 = 0xFFFF_FFFF;
const SDL_TEXTUREACCESS_STREAMING: c_int = 1;
const SDL_PIXELFORMAT_XRGB8888: u32 = 0x1616_1804;
const SDL_EVENT_QUIT: u32 = 0x100;

// Scancodes physiques SDL3 (positions USB HID).
const SC_A: c_int = 4;
const SC_C: c_int = 6;
const SC_Q: c_int = 20;
const SC_S: c_int = 22;
const SC_W: c_int = 26;
const SC_X: c_int = 27;
const SC_Z: c_int = 29;
const SC_RETURN: c_int = 40;
const SC_ESCAPE: c_int = 41;
const SC_BACKSPACE: c_int = 42;
const SC_SPACE: c_int = 44;
const SC_RIGHT: c_int = 79;
const SC_LEFT: c_int = 80;
const SC_DOWN: c_int = 81;
const SC_UP: c_int = 82;
const SC_P: c_int = 19;

// Masques de boutons souris SDL3 (SDL_GetMouseState / GetRelativeMouseState).
const SDL_BUTTON_LMASK: u32 = 0x01;
const SDL_BUTTON_MMASK: u32 = 0x02;
const SDL_BUTTON_RMASK: u32 = 0x04;

// Boutons SDL_Gamepad (SDL3).
const GP_BUTTON_SOUTH: c_int = 0; // Croix (PS) / A (Xbox)
const GP_BUTTON_EAST: c_int = 1; // Rond (PS) / B (Xbox)
const GP_BUTTON_WEST: c_int = 2; // Carré (PS) / X (Xbox)
const GP_BUTTON_NORTH: c_int = 3; // Triangle (PS) / Y (Xbox)
const GP_BUTTON_BACK: c_int = 4; // Share / Back
const GP_BUTTON_START: c_int = 6;
const GP_BUTTON_LEFT_SHOULDER: c_int = 9;
const GP_BUTTON_RIGHT_SHOULDER: c_int = 10;
const GP_BUTTON_DPAD_UP: c_int = 11;
const GP_BUTTON_DPAD_DOWN: c_int = 12;
const GP_BUTTON_DPAD_LEFT: c_int = 13;
const GP_BUTTON_DPAD_RIGHT: c_int = 14;

const GP_AXIS_LEFT_TRIGGER: c_int = 4;
const GP_AXIS_RIGHT_TRIGGER: c_int = 5;

#[repr(C)]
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

/// Fenêtre SDL3 + texture de rendu + entrées clavier/manette.
pub struct Frontend {
    sdl: Sdl,
    window: *mut c_void,
    renderer: *mut c_void,
    texture: *mut c_void,
    pixels: Vec<u32>,
    width: i32,
    height: i32,
    scale: i32,
    pub quit: bool,
    gamepads: [*mut c_void; 8],
    gamepad_ids: [u32; 8],
    gamepad_names: [String; 8],
    next_gamepad_scan: Instant,
    port_devices: [InputDevice; 2],
    input_debug: bool,
    debug_last_input: u16,
    debug_last_scancodes: [u64; 8],
    audio_stream: *mut c_void,
    audio_buf: Vec<i16>,
    audio_pending: VecDeque<i16>,
}

impl Frontend {
    pub fn new(title: &str) -> Result<Self, String> {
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
        // 256×239 ×3 = 768×717.
        let scale = 3;
        let w = 256 * scale;
        let h = 239 * scale;
        let window = unsafe { (sdl.create_window)(c_title.as_ptr(), w, h, 0) };
        if window.is_null() {
            let e = sdl.err();
            unsafe { (sdl.quit)() };
            return Err(format!("SDL_CreateWindow a échoué : {e}"));
        }
        let renderer = unsafe { (sdl.create_renderer)(window, std::ptr::null()) };
        if renderer.is_null() {
            let e = sdl.err();
            unsafe {
                (sdl.destroy_window)(window);
                (sdl.quit)();
            }
            return Err(format!("SDL_CreateRenderer a échoué : {e}"));
        }
        unsafe {
            let _ = (sdl.set_render_vsync)(renderer, 1);
        }
        let texture = unsafe {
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
        let input_debug = std::env::var_os("SFCRECOMP_INPUT_DEBUG").is_some();
        let mut frontend = Self {
            sdl,
            window,
            renderer,
            texture,
            pixels: vec![0u32; 256 * 239],
            width: 256,
            height: 239,
            scale,
            quit: false,
            gamepads: [std::ptr::null_mut(); 8],
            gamepad_ids: [0; 8],
            gamepad_names: std::array::from_fn(|_| String::new()),
            next_gamepad_scan: Instant::now(),
            port_devices: [InputDevice::Standard; 2],
            input_debug,
            debug_last_input: 0,
            debug_last_scancodes: [0; 8],
            audio_stream: std::ptr::null_mut(),
            audio_buf: Vec::new(),
            audio_pending: VecDeque::new(),
        };
        frontend.try_open_gamepads();
        frontend.try_open_audio();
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

    fn pump_audio(&mut self, snes: &mut Snes) {
        // Toujours vider le buffer du cœur, même sans périphérique audio.
        self.audio_buf.clear();
        snes.drain_audio(&mut self.audio_buf);
        if self.audio_stream.is_null() {
            return;
        }
        let (Some(put), Some(queued_fn)) = (
            self.sdl.put_audio_stream_data,
            self.sdl.get_audio_stream_queued,
        ) else {
            return;
        };
        self.audio_pending.extend(self.audio_buf.iter().copied());
        // File d'attente de sortie (~64 ms de latence cible), sans perte :
        // on alimente le flux SDL par morceaux et on garde le surplus en
        // attente. Le ratio de fréquence SDL est ajusté doucement pour
        // résorber les dérives d'horloge A/V.
        const TARGET_BYTES: usize = 8_192;
        const MAX_PENDING_I16: usize = 32_040 * 4; // 2 s de stéréo i16
        let stream = self.audio_stream;
        let mut queued = unsafe { queued_fn(stream) }.max(0) as usize;
        if queued < TARGET_BYTES && !self.audio_pending.is_empty() {
            let mut n = ((TARGET_BYTES - queued) / 2).min(self.audio_pending.len());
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
            let ratio = ((queued + pending_bytes) as f32 / TARGET_BYTES as f32).clamp(0.985, 1.015);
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
        if down(SC_ESCAPE) {
            self.quit = true;
        }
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
        // Format joypad SNES : B,Y,Select,Start,Up,Down,Left,Right,A,X,L,R.
        // Les libellés Z/A diffèrent entre AZERTY et QWERTY : on accepte les
        // deux positions physiques pour Z (scancodes W et Z) et A (Q et A).
        let mut j = 0u16;
        if down(SC_W) || down(SC_Z) {
            j |= 1 << 0; // B : touche Z (AZERTY physique W, QWERTY physique Z)
        }
        if down(SC_Q) || down(SC_A) {
            j |= 1 << 1; // Y : touche A (AZERTY physique Q, QWERTY physique A)
        }
        if down(SC_BACKSPACE) {
            j |= 1 << 2; // Select
        }
        if down(SC_RETURN) {
            j |= 1 << 3; // Start
        }
        if down(SC_UP) {
            j |= 1 << 4;
        }
        if down(SC_DOWN) {
            j |= 1 << 5;
        }
        if down(SC_LEFT) {
            j |= 1 << 6;
        }
        if down(SC_RIGHT) {
            j |= 1 << 7;
        }
        if down(SC_X) {
            j |= 1 << 8; // A : touche X
        }
        if down(SC_S) {
            j |= 1 << 9; // X : touche S
        }
        if down(SC_C) {
            j |= 1 << 10; // L : touche C
        }
        if down(SC_SPACE) {
            j |= 1 << 11; // R : Espace
        }
        j
    }

    fn poll_gamepads(&mut self) -> [u16; 8] {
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
            out[slot] = read_gamepad_mask(&self.sdl, gp);
        }
        out
    }

    /// Affiche la dernière frame rendue par `snes`.
    pub fn present(&mut self, snes: &Snes) {
        let (w, h) = snes.frame_dimensions();
        if w != self.width as usize || h != self.height as usize {
            let nw = w as i32;
            let nh = h as i32;
            unsafe {
                let new_texture = (self.sdl.create_texture)(
                    self.renderer,
                    SDL_PIXELFORMAT_XRGB8888,
                    SDL_TEXTUREACCESS_STREAMING,
                    nw,
                    nh,
                );
                if !new_texture.is_null() {
                    (self.sdl.destroy_texture)(self.texture);
                    self.texture = new_texture;
                }
            }
            self.width = nw;
            self.height = nh;
            self.scale = if w > 256 { 1 } else { 3 };
            self.pixels.resize(w * h, 0);
        }
        let rgb = snes.frame_rgb();
        let n = (w * h).min(self.pixels.len()).min(rgb.len() / 3);
        for i in 0..n {
            let r = rgb[i * 3] as u32;
            let g = rgb[i * 3 + 1] as u32;
            let b = rgb[i * 3 + 2] as u32;
            self.pixels[i] = (r << 16) | (g << 8) | b;
        }
        unsafe {
            let _ = (self.sdl.update_texture)(
                self.texture,
                std::ptr::null(),
                self.pixels.as_ptr() as *const c_void,
                self.width * 4,
            );
            let _ = (self.sdl.set_draw_color)(self.renderer, 0, 0, 0, 255);
            let _ = (self.sdl.render_clear)(self.renderer);
            let dst = FRect {
                x: 0.0,
                y: 0.0,
                w: (self.width * self.scale) as f32,
                h: (self.height * self.scale) as f32,
            };
            let _ = (self.sdl.render_texture)(self.renderer, self.texture, std::ptr::null(), &dst);
            let _ = (self.sdl.render_present)(self.renderer);
        }
    }

    /// Boucle principale : exécute la SNES frame par frame et affiche. Si
    /// `max_frames` est `Some(n)`, s'arrête après n frames.
    pub fn run(&mut self, snes: &mut Snes, max_frames: Option<u64>) -> Result<(), String> {
        snes.reset();
        let start_frame = snes.frames();
        let mut done = 0u64;
        // Période moyenne d'une frame : NTSC 60,0988 Hz (357 366 clocks
        // master), PAL 50,007 Hz (425 566 clocks master).
        let frame_period = match snes.bus.region {
            Region::Ntsc => Duration::from_nanos(16_639_264),
            Region::Pal => Duration::from_nanos(19_997_115),
        };
        let mut next_frame = Instant::now() + frame_period;
        while !self.quit {
            self.poll_events();
            let kb = self.read_keys();
            let pads = self.poll_gamepads();
            let mut mouse_rel: Option<(i16, i16, u32)> = None;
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
                        let (x, y) =
                            pointer_to_framebuffer(mx, my, self.width, self.height, self.scale);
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
            self.present(snes);
            self.pump_audio(snes);
            done += 1;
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
        Ok(())
    }
}

fn read_gamepad_mask(sdl: &Sdl, gp: *mut c_void) -> u16 {
    let pressed = |b: c_int| -> bool { unsafe { (sdl.get_gamepad_button)(gp, b) != 0 } };
    let axis = |a: c_int| -> i16 { unsafe { (sdl.get_gamepad_axis)(gp, a) } };
    // Disposition SNES (B bas, A droite, Y gauche, X haut) = positions
    // DualShock 4 (Croix bas, Rond droite, Carré gauche, Triangle haut).
    let mut j = 0u16;
    if pressed(GP_BUTTON_SOUTH) {
        j |= 1 << 0; // B
    }
    if pressed(GP_BUTTON_WEST) {
        j |= 1 << 1; // Y
    }
    if pressed(GP_BUTTON_BACK) {
        j |= 1 << 2; // Select (Share)
    }
    if pressed(GP_BUTTON_START) {
        j |= 1 << 3; // Start (Options)
    }
    if pressed(GP_BUTTON_DPAD_UP) {
        j |= 1 << 4;
    }
    if pressed(GP_BUTTON_DPAD_DOWN) {
        j |= 1 << 5;
    }
    if pressed(GP_BUTTON_DPAD_LEFT) {
        j |= 1 << 6;
    }
    if pressed(GP_BUTTON_DPAD_RIGHT) {
        j |= 1 << 7;
    }
    if pressed(GP_BUTTON_EAST) {
        j |= 1 << 8; // A
    }
    if pressed(GP_BUTTON_NORTH) {
        j |= 1 << 9; // X
    }
    if pressed(GP_BUTTON_LEFT_SHOULDER) || axis(GP_AXIS_LEFT_TRIGGER) > 16000 {
        j |= 1 << 10; // L (L1 ou L2)
    }
    if pressed(GP_BUTTON_RIGHT_SHOULDER) || axis(GP_AXIS_RIGHT_TRIGGER) > 16000 {
        j |= 1 << 11; // R (R1 ou R2)
    }
    j
}

/// Convertit la position souris relative à la fenêtre vers le framebuffer SNES
/// (256×239 ou 512×478) ; renvoie (-1, -1) hors écran.
fn pointer_to_framebuffer(mx: f32, my: f32, width: i32, height: i32, scale: i32) -> (i16, i16) {
    let canvas_w = (width * scale).max(1) as f32;
    let canvas_h = (height * scale).max(1) as f32;
    let sx = mx * width as f32 / canvas_w;
    let sy = my * height as f32 / canvas_h;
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
            (self.sdl.destroy_texture)(self.texture);
            (self.sdl.destroy_renderer)(self.renderer);
            (self.sdl.destroy_window)(self.window);
            (self.sdl.quit)();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{normalize_joypad, pointer_to_framebuffer};

    #[test]
    fn pointer_maps_to_standard_and_hires_framebuffers() {
        // 256×239 affiché en ×3 dans 768×717.
        assert_eq!(pointer_to_framebuffer(0.0, 0.0, 256, 239, 3), (0, 0));
        assert_eq!(
            pointer_to_framebuffer(767.0, 716.0, 256, 239, 3),
            (255, 238)
        );
        assert_eq!(pointer_to_framebuffer(768.0, 0.0, 256, 239, 3), (-1, -1));
        // 512×478 affiché en ×1.
        assert_eq!(
            pointer_to_framebuffer(511.0, 477.0, 512, 478, 1),
            (511, 477)
        );
        assert_eq!(pointer_to_framebuffer(-1.0, 0.0, 512, 478, 1), (-1, -1));
    }

    #[test]
    fn opposing_directions_are_cleared() {
        assert_eq!(normalize_joypad(0x0030), 0x0000); // Up+Down
        assert_eq!(normalize_joypad(0x00C0), 0x0000); // Left+Right
        assert_eq!(normalize_joypad(0x0010 | 0x0040), 0x0050); // Up+Left conservés
        assert_eq!(normalize_joypad(0x0FFF), 0x0F0F);
    }
}
