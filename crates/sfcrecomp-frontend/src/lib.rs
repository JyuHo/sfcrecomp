//! Frontend SDL3 pour sfcrecomp.
//!
//! SDL3 est chargé dynamiquement (`libSDL3.so.0` / `SDL3.dll`) via `libloading`
//! afin que le dépôt et la CI compilent sans dépendre des bibliothèques de
//! développement SDL. Le rendu utilise une texture XRGB8888 256×239 mise à
//! l'échelle ×3 dans une fenêtre 768×717, avec vsync.

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::time::{Duration, Instant};

use libloading::Library;
use sfcrecomp_core::cpu::HaltState;
use sfcrecomp_core::{Region, Snes};

const SDL_INIT_VIDEO: u32 = 0x0000_0020;
const SDL_TEXTUREACCESS_STREAMING: c_int = 1;
const SDL_PIXELFORMAT_XRGB8888: u32 = 0x1616_1804;
const SDL_EVENT_QUIT: u32 = 0x100;

// Scancodes SDL3.
const SC_A: c_int = 4;
const SC_C: c_int = 6;
const SC_S: c_int = 22;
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

// Keycodes SDL (libellés des touches, indépendants de la disposition).
const SDLK_A: u32 = 0x61;
const SDLK_C: u32 = 0x63;
const SDLK_S: u32 = 0x73;
const SDLK_X: u32 = 0x78;
const SDLK_Z: u32 = 0x7a;

#[repr(C)]
struct FRect {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

type FnInit = unsafe extern "C" fn(u32) -> u8;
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
type FnGetScancodeFromKey = unsafe extern "C" fn(u32, *mut c_void) -> c_int;

struct Sdl {
    _lib: Library,
    init: FnInit,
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
    get_scancode_from_key: Option<FnGetScancodeFromKey>,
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
        let get_scancode_from_key = unsafe {
            lib.get::<FnGetScancodeFromKey>(b"SDL_GetScancodeFromKey\0")
                .ok()
                .map(|s| *s)
        };
        let sdl = Self {
            init: sym!(b"SDL_Init\0": FnInit),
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
            get_scancode_from_key,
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

    /// Scancode physique correspondant au libellé de touche `keycode` dans la
    /// disposition clavier courante (AZERTY, QWERTY, QWERTZ…), avec repli sur
    /// le scancode QWERTY si l'API SDL 3.2+ n'est pas disponible.
    fn scancode_for_key(&self, keycode: u32, fallback: c_int) -> c_int {
        if let Some(f) = self.get_scancode_from_key {
            let sc = unsafe { f(keycode, std::ptr::null_mut()) };
            if (0..512).contains(&sc) {
                return sc;
            }
        }
        fallback
    }
}

/// Fenêtre SDL3 + texture de rendu.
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
    key_b: c_int,
    key_a: c_int,
    key_y: c_int,
    key_x: c_int,
    key_l: c_int,
}

impl Frontend {
    pub fn new(title: &str) -> Result<Self, String> {
        let sdl = Sdl::load()?;
        unsafe {
            if (sdl.init)(SDL_INIT_VIDEO) == 0 {
                return Err(format!("SDL_Init a échoué : {}", sdl.err()));
            }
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
        // Correspondance par libellé de touche : sur AZERTY, Z est au
        // scancode physique W et A au scancode physique Q ; sur QWERTY ce
        // sont Z et A. Les autres touches (X, S, C, Espace…) sont communes.
        let key_b = sdl.scancode_for_key(SDLK_Z, SC_Z);
        let key_a = sdl.scancode_for_key(SDLK_X, SC_X);
        let key_y = sdl.scancode_for_key(SDLK_A, SC_A);
        let key_x = sdl.scancode_for_key(SDLK_S, SC_S);
        let key_l = sdl.scancode_for_key(SDLK_C, SC_C);
        Ok(Self {
            sdl,
            window,
            renderer,
            texture,
            pixels: vec![0u32; 256 * 239],
            width: 256,
            height: 239,
            scale,
            quit: false,
            key_b,
            key_a,
            key_y,
            key_x,
            key_l,
        })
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
        // Format joypad SNES : B,Y,Select,Start,Up,Down,Left,Right,A,X,L,R.
        let mut j = 0u16;
        if down(self.key_b) {
            j |= 1 << 0;
        } // B (touche Z)
        if down(self.key_y) {
            j |= 1 << 1;
        } // Y (touche A)
        if down(SC_BACKSPACE) {
            j |= 1 << 2;
        } // Select
        if down(SC_RETURN) {
            j |= 1 << 3;
        } // Start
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
        if down(self.key_a) {
            j |= 1 << 8;
        } // A (touche X)
        if down(self.key_x) {
            j |= 1 << 9;
        } // X (touche S)
        if down(self.key_l) {
            j |= 1 << 10;
        } // L (touche C)
        if down(SC_SPACE) {
            j |= 1 << 11;
        } // R
        j
    }

    /// Affiche la dernière frame rendue par `snes`.
    pub fn present(&mut self, snes: &Snes) {
        let (w, h) = snes.frame_dimensions();
        if w != self.width as usize || h != self.height as usize {
            self.width = w as i32;
            self.height = h as i32;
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
            snes.bus.joypad1 = self.read_keys();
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

impl Drop for Frontend {
    fn drop(&mut self) {
        unsafe {
            (self.sdl.destroy_texture)(self.texture);
            (self.sdl.destroy_renderer)(self.renderer);
            (self.sdl.destroy_window)(self.window);
            (self.sdl.quit)();
        }
    }
}
