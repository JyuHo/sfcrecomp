//! Backend graphique OpenGL 3.3 (chargé dynamiquement via SDL_GL).
//!
//! Remplace SDL_Renderer pour le rendu du jeu, des shaders multi-passes
//! (presets RetroArch `.glslp`) et de l'interface (rectangles colorés /
//! textures). Repli automatique sur SDL_Renderer si OpenGL est indisponible
//! (pilote vidéo `dummy`, CI headless, etc.).

use std::ffi::{CStr, CString, c_char, c_void};
use std::fs;
use std::path::Path;

use super::{FRect, Sdl};

pub(super) const GL_COLOR_BUFFER_BIT: u32 = 0x4000;
pub(super) const GL_TRIANGLES: u32 = 0x0004;
pub(super) const GL_TRIANGLE_STRIP: u32 = 0x0005;
pub(super) const GL_DEPTH_TEST: u32 = 0x0B71;
pub(super) const GL_BLEND: u32 = 0x0BE2;
pub(super) const GL_CULL_FACE: u32 = 0x0B44;
pub(super) const GL_FRAMEBUFFER_SRGB: u32 = 0x8DB9;
pub(super) const GL_SRC_ALPHA: u32 = 0x0302;
pub(super) const GL_ONE_MINUS_SRC_ALPHA: u32 = 0x0303;
pub(super) const GL_VERTEX_SHADER: u32 = 0x8B31;
pub(super) const GL_FRAGMENT_SHADER: u32 = 0x8B30;
pub(super) const GL_COMPILE_STATUS: u32 = 0x8B81;
pub(super) const GL_LINK_STATUS: u32 = 0x8B82;
pub(super) const GL_INFO_LOG_LENGTH: u32 = 0x8B84;
pub(super) const GL_ACTIVE_UNIFORMS: u32 = 0x8B86;
pub(super) const GL_FLOAT: u32 = 0x1406;
pub(super) const GL_ARRAY_BUFFER: u32 = 0x8892;
pub(super) const GL_DYNAMIC_DRAW: u32 = 0x88E8;
pub(super) const GL_TEXTURE_2D: u32 = 0x0DE1;
pub(super) const GL_TEXTURE0: u32 = 0x84C0;
pub(super) const GL_TEXTURE_MIN_FILTER: u32 = 0x2801;
pub(super) const GL_TEXTURE_MAG_FILTER: u32 = 0x2800;
pub(super) const GL_TEXTURE_WRAP_S: u32 = 0x2802;
pub(super) const GL_TEXTURE_WRAP_T: u32 = 0x2803;
pub(super) const GL_TEXTURE_MAX_LEVEL: u32 = 0x813C;
pub(super) const GL_NEAREST: u32 = 0x2600;
pub(super) const GL_LINEAR: u32 = 0x2601;
pub(super) const GL_LINEAR_MIPMAP_LINEAR: u32 = 0x2703;
pub(super) const GL_CLAMP_TO_EDGE: u32 = 0x812F;
pub(super) const GL_REPEAT: u32 = 0x2901;
pub(super) const GL_RGBA: u32 = 0x1908;
pub(super) const GL_BGRA: u32 = 0x80E1;
pub(super) const GL_RGBA8: u32 = 0x8058;
pub(super) const GL_SRGB8_ALPHA8: u32 = 0x8C43;
pub(super) const GL_UNSIGNED_BYTE: u32 = 0x1401;
pub(super) const GL_UNPACK_ALIGNMENT: u32 = 0x0CF5;
pub(super) const GL_PACK_ALIGNMENT: u32 = 0x0D05;
pub(super) const GL_FRAMEBUFFER: u32 = 0x8D40;
pub(super) const GL_COLOR_ATTACHMENT0: u32 = 0x8CE0;
pub(super) const GL_FRAMEBUFFER_COMPLETE: u32 = 0x8CD5;
pub(super) const GL_RENDERER: u32 = 0x1F01;
pub(super) const GL_FUNC_ADD: u32 = 0x8006;
const GL_RED: u32 = 0x1903;
const GL_R8: u32 = 0x8229;

macro_rules! gl_fns {
    ($( $name:ident : $ty:ty ),* $(,)?) => {
        #[allow(non_snake_case)]
        pub(super) struct GlFns {
            $(pub(super) $name: $ty,)*
        }
        impl GlFns {
            #[allow(non_snake_case)]
            fn load(sdl: &Sdl) -> Result<Self, String> {
                let get = sdl
                    .gl_get_proc_address
                    .ok_or_else(|| "SDL_GL_GetProcAddress indisponible".to_string())?;
                $(
                    let name = stringify!($name);
                    let c_name = CString::new(name).map_err(|_| "nom GL invalide".to_string())?;
                    let ptr = unsafe { get(c_name.as_ptr()) };
                    if ptr.is_null() {
                        return Err(format!("fonction OpenGL introuvable : {name}"));
                    }
                    let $name: $ty = unsafe { std::mem::transmute(ptr) };
                )*
                Ok(Self { $($name,)* })
            }
        }
    };
}

gl_fns! {
    glGetString: unsafe extern "system" fn(u32) -> *const u8,
    glViewport: unsafe extern "system" fn(i32, i32, i32, i32),
    glClearColor: unsafe extern "system" fn(f32, f32, f32, f32),
    glClear: unsafe extern "system" fn(u32),
    glEnable: unsafe extern "system" fn(u32),
    glDisable: unsafe extern "system" fn(u32),
    glBlendFunc: unsafe extern "system" fn(u32, u32),
    glBlendEquation: unsafe extern "system" fn(u32),
    glPixelStorei: unsafe extern "system" fn(u32, i32),
    glReadPixels: unsafe extern "system" fn(i32, i32, i32, i32, u32, u32, *mut c_void),
    glDrawBuffers: unsafe extern "system" fn(i32, *const u32),
    glDrawArrays: unsafe extern "system" fn(u32, i32, i32),
    glFinish: unsafe extern "system" fn(),
    glCreateShader: unsafe extern "system" fn(u32) -> u32,
    glShaderSource: unsafe extern "system" fn(u32, i32, *const *const c_char, *const i32),
    glCompileShader: unsafe extern "system" fn(u32),
    glGetShaderiv: unsafe extern "system" fn(u32, u32, *mut i32),
    glGetShaderInfoLog: unsafe extern "system" fn(u32, i32, *mut i32, *mut c_char),
    glDeleteShader: unsafe extern "system" fn(u32),
    glCreateProgram: unsafe extern "system" fn() -> u32,
    glAttachShader: unsafe extern "system" fn(u32, u32),
    glBindAttribLocation: unsafe extern "system" fn(u32, u32, *const c_char),
    glLinkProgram: unsafe extern "system" fn(u32),
    glGetProgramiv: unsafe extern "system" fn(u32, u32, *mut i32),
    glGetProgramInfoLog: unsafe extern "system" fn(u32, i32, *mut i32, *mut c_char),
    glUseProgram: unsafe extern "system" fn(u32),
    glDeleteProgram: unsafe extern "system" fn(u32),
    glGetUniformLocation: unsafe extern "system" fn(u32, *const c_char) -> i32,
    glGetActiveUniform: unsafe extern "system" fn(u32, u32, i32, *mut i32, *mut i32, *mut u32, *mut c_char),
    glUniform1i: unsafe extern "system" fn(i32, i32),
    glUniform1f: unsafe extern "system" fn(i32, f32),
    glUniform2f: unsafe extern "system" fn(i32, f32, f32),
    glUniform4f: unsafe extern "system" fn(i32, f32, f32, f32, f32),
    glUniformMatrix4fv: unsafe extern "system" fn(i32, i32, u8, *const f32),
    glGenVertexArrays: unsafe extern "system" fn(i32, *mut u32),
    glBindVertexArray: unsafe extern "system" fn(u32),
    glDeleteVertexArrays: unsafe extern "system" fn(i32, *const u32),
    glGenBuffers: unsafe extern "system" fn(i32, *mut u32),
    glBindBuffer: unsafe extern "system" fn(u32, u32),
    glBufferData: unsafe extern "system" fn(u32, isize, *const c_void, u32),
    glDeleteBuffers: unsafe extern "system" fn(i32, *const u32),
    glEnableVertexAttribArray: unsafe extern "system" fn(u32),
    glVertexAttribPointer: unsafe extern "system" fn(u32, i32, u32, u8, i32, *const c_void),
    glGenTextures: unsafe extern "system" fn(i32, *mut u32),
    glDeleteTextures: unsafe extern "system" fn(i32, *const u32),
    glBindTexture: unsafe extern "system" fn(u32, u32),
    glActiveTexture: unsafe extern "system" fn(u32),
    glTexParameteri: unsafe extern "system" fn(u32, u32, i32),
    glTexImage2D: unsafe extern "system" fn(u32, i32, i32, i32, i32, i32, u32, u32, *const c_void),
    glTexSubImage2D: unsafe extern "system" fn(u32, i32, i32, i32, i32, i32, u32, u32, *const c_void),
    glGenerateMipmap: unsafe extern "system" fn(u32),
    glGenFramebuffers: unsafe extern "system" fn(i32, *mut u32),
    glBindFramebuffer: unsafe extern "system" fn(u32, u32),
    glFramebufferTexture2D: unsafe extern "system" fn(u32, u32, u32, u32, i32),
    glCheckFramebufferStatus: unsafe extern "system" fn(u32) -> u32,
    glDeleteFramebuffers: unsafe extern "system" fn(i32, *const u32),
}

/// Forme lissée : rectangle arrondi, cercle, contour ou trait incliné.
pub(super) struct Shape {
    pub(super) center: (f32, f32),
    pub(super) half: (f32, f32),
    /// Haut gauche, haut droit, bas droit, bas gauche.
    pub(super) radii: [f32; 4],
    /// Épaisseur du contour, ou 0 pour une forme pleine.
    pub(super) stroke: f32,
    pub(super) angle: f32,
    pub(super) color: (u8, u8, u8),
    pub(super) alpha: u8,
}

pub(super) struct GlBackend {
    pub(super) fns: GlFns,
    rect_program: u32,
    rect_vao: u32,
    rect_vbo: u32,
    rect_u_viewport: i32,
    rect_u_color: i32,
    tex_program: u32,
    tex_vao: u32,
    tex_vbo: u32,
    tex_u_viewport: i32,
    tex_u_sampler: i32,
    shape_program: u32,
    shape_u: [i32; 5],
    text_program: u32,
    text_u_viewport: i32,
    text_u_sampler: i32,
    text_u_color: i32,
    text_tex: u32,
    pub(super) game_tex: u32,
    game_tex_w: i32,
    game_tex_h: i32,
    pub(super) shader: Option<super::shader::ShaderPipeline>,
    pub(super) renderer_name: String,
}

const RECT_VS: &str = r#"#version 330 core
layout(location = 0) in vec2 aPos;
uniform vec2 uViewport;
void main() {
    vec2 ndc = vec2(aPos.x / uViewport.x * 2.0 - 1.0,
                    1.0 - aPos.y / uViewport.y * 2.0);
    gl_Position = vec4(ndc, 0.0, 1.0);
}
"#;

const RECT_FS: &str = r#"#version 330 core
uniform vec4 uColor;
out vec4 oColor;
void main() { oColor = uColor; }
"#;

const TEX_VS: &str = r#"#version 330 core
layout(location = 0) in vec2 aPos;
layout(location = 1) in vec2 aUV;
uniform vec2 uViewport;
out vec2 vUV;
void main() {
    vec2 ndc = vec2(aPos.x / uViewport.x * 2.0 - 1.0,
                    1.0 - aPos.y / uViewport.y * 2.0);
    gl_Position = vec4(ndc, 0.0, 1.0);
    vUV = aUV;
}
"#;

const TEX_FS: &str = r#"#version 330 core
uniform sampler2D uTex;
in vec2 vUV;
out vec4 oColor;
void main() { oColor = texture(uTex, vUV); }
"#;

/// Rectangle à coins arrondis, plein ou en contour, avec bord lissé. `vUV` est
/// la position en pixels depuis le centre de la forme.
const SHAPE_FS: &str = r#"#version 330 core
uniform vec2 uHalf;
uniform vec4 uRadii;
uniform float uStroke;
uniform vec4 uColor;
in vec2 vUV;
out vec4 oColor;
void main() {
    float r = vUV.y < 0.0 ? (vUV.x < 0.0 ? uRadii.x : uRadii.y)
                          : (vUV.x < 0.0 ? uRadii.w : uRadii.z);
    vec2 q = abs(vUV) - uHalf + r;
    float d = min(max(q.x, q.y), 0.0) + length(max(q, 0.0)) - r;
    float a = clamp(0.5 - d, 0.0, 1.0);
    if (uStroke > 0.0) a *= clamp(0.5 + d + uStroke, 0.0, 1.0);
    oColor = vec4(uColor.rgb, uColor.a * a);
}
"#;

const TEXT_FS: &str = r#"#version 330 core
uniform sampler2D uTex;
uniform vec4 uColor;
in vec2 vUV;
out vec4 oColor;
void main() { oColor = vec4(uColor.rgb, uColor.a * texture(uTex, vUV).r); }
"#;

impl GlBackend {
    pub(super) fn new(sdl: &Sdl) -> Result<Self, String> {
        let fns = GlFns::load(sdl)?;
        let renderer_name = unsafe {
            let p = (fns.glGetString)(GL_RENDERER);
            if p.is_null() {
                "inconnu".to_string()
            } else {
                CStr::from_ptr(p as *const c_char)
                    .to_string_lossy()
                    .into_owned()
            }
        };
        let mut gl = Self {
            fns,
            rect_program: 0,
            rect_vao: 0,
            rect_vbo: 0,
            rect_u_viewport: -1,
            rect_u_color: -1,
            tex_program: 0,
            tex_vao: 0,
            tex_vbo: 0,
            tex_u_viewport: -1,
            tex_u_sampler: -1,
            shape_program: 0,
            shape_u: [-1; 5],
            text_program: 0,
            text_u_viewport: -1,
            text_u_sampler: -1,
            text_u_color: -1,
            text_tex: 0,
            game_tex: 0,
            game_tex_w: 0,
            game_tex_h: 0,
            shader: None,
            renderer_name,
        };
        gl.rect_program = gl.compile_program(RECT_VS, RECT_FS, &[])?;
        gl.tex_program = gl.compile_program(TEX_VS, TEX_FS, &[])?;
        gl.text_program = gl.compile_program(TEX_VS, TEXT_FS, &[])?;
        gl.shape_program = gl.compile_program(TEX_VS, SHAPE_FS, &[])?;
        unsafe {
            gl.shape_u = [c"uViewport", c"uHalf", c"uRadii", c"uStroke", c"uColor"]
                .map(|name| (gl.fns.glGetUniformLocation)(gl.shape_program, name.as_ptr()));
            gl.text_u_viewport =
                (gl.fns.glGetUniformLocation)(gl.text_program, c"uViewport".as_ptr());
            gl.text_u_sampler = (gl.fns.glGetUniformLocation)(gl.text_program, c"uTex".as_ptr());
            gl.text_u_color = (gl.fns.glGetUniformLocation)(gl.text_program, c"uColor".as_ptr());
            let side = super::text::atlas_size() as i32;
            (gl.fns.glGenTextures)(1, &mut gl.text_tex);
            (gl.fns.glBindTexture)(GL_TEXTURE_2D, gl.text_tex);
            for (name, value) in [
                (GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE),
                (GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE),
                (GL_TEXTURE_MIN_FILTER, GL_NEAREST),
                (GL_TEXTURE_MAG_FILTER, GL_NEAREST),
            ] {
                (gl.fns.glTexParameteri)(GL_TEXTURE_2D, name, value as i32);
            }
            (gl.fns.glTexImage2D)(
                GL_TEXTURE_2D,
                0,
                GL_R8 as i32,
                side,
                side,
                0,
                GL_RED,
                GL_UNSIGNED_BYTE,
                std::ptr::null(),
            );
            gl.rect_u_viewport =
                (gl.fns.glGetUniformLocation)(gl.rect_program, c"uViewport".as_ptr());
            gl.rect_u_color = (gl.fns.glGetUniformLocation)(gl.rect_program, c"uColor".as_ptr());
            gl.tex_u_viewport =
                (gl.fns.glGetUniformLocation)(gl.tex_program, c"uViewport".as_ptr());
            gl.tex_u_sampler = (gl.fns.glGetUniformLocation)(gl.tex_program, c"uTex".as_ptr());
            (gl.fns.glGenVertexArrays)(1, &mut gl.rect_vao);
            (gl.fns.glGenBuffers)(1, &mut gl.rect_vbo);
            (gl.fns.glBindVertexArray)(gl.rect_vao);
            (gl.fns.glBindBuffer)(GL_ARRAY_BUFFER, gl.rect_vbo);
            (gl.fns.glEnableVertexAttribArray)(0);
            (gl.fns.glVertexAttribPointer)(0, 2, GL_FLOAT, 0, 8, std::ptr::null());
            (gl.fns.glGenVertexArrays)(1, &mut gl.tex_vao);
            (gl.fns.glGenBuffers)(1, &mut gl.tex_vbo);
            (gl.fns.glBindVertexArray)(gl.tex_vao);
            (gl.fns.glBindBuffer)(GL_ARRAY_BUFFER, gl.tex_vbo);
            (gl.fns.glEnableVertexAttribArray)(0);
            (gl.fns.glVertexAttribPointer)(0, 2, GL_FLOAT, 0, 16, std::ptr::null());
            (gl.fns.glEnableVertexAttribArray)(1);
            (gl.fns.glVertexAttribPointer)(1, 2, GL_FLOAT, 0, 16, 8 as *const c_void);
            (gl.fns.glBindVertexArray)(0);
            (gl.fns.glDisable)(GL_DEPTH_TEST);
            (gl.fns.glDisable)(GL_CULL_FACE);
            (gl.fns.glDisable)(GL_FRAMEBUFFER_SRGB);
            (gl.fns.glPixelStorei)(GL_UNPACK_ALIGNMENT, 1);
            (gl.fns.glPixelStorei)(GL_PACK_ALIGNMENT, 1);
        }
        Ok(gl)
    }

    pub(super) fn compile_program(
        &self,
        vs_src: &str,
        fs_src: &str,
        attribs: &[(&str, u32)],
    ) -> Result<u32, String> {
        let vs = self.compile_shader(GL_VERTEX_SHADER, vs_src)?;
        let fs = match self.compile_shader(GL_FRAGMENT_SHADER, fs_src) {
            Ok(fs) => fs,
            Err(e) => {
                unsafe { (self.fns.glDeleteShader)(vs) };
                return Err(e);
            }
        };
        let program = unsafe { (self.fns.glCreateProgram)() };
        if program == 0 {
            unsafe {
                (self.fns.glDeleteShader)(vs);
                (self.fns.glDeleteShader)(fs);
            }
            return Err("glCreateProgram a échoué".to_string());
        }
        unsafe {
            (self.fns.glAttachShader)(program, vs);
            (self.fns.glAttachShader)(program, fs);
            for (name, loc) in attribs {
                if let Ok(c) = CString::new(*name) {
                    (self.fns.glBindAttribLocation)(program, *loc, c.as_ptr());
                }
            }
            (self.fns.glLinkProgram)(program);
        }
        let mut ok: i32 = 0;
        unsafe { (self.fns.glGetProgramiv)(program, GL_LINK_STATUS, &mut ok) };
        if ok == 0 {
            let log = self.program_log(program);
            unsafe {
                (self.fns.glDeleteProgram)(program);
                (self.fns.glDeleteShader)(vs);
                (self.fns.glDeleteShader)(fs);
            }
            return Err(format!("édition de liens du programme GL échouée : {log}"));
        }
        unsafe {
            (self.fns.glDeleteShader)(vs);
            (self.fns.glDeleteShader)(fs);
        }
        Ok(program)
    }

    fn compile_shader(&self, kind: u32, src: &str) -> Result<u32, String> {
        let shader = unsafe { (self.fns.glCreateShader)(kind) };
        if shader == 0 {
            return Err("glCreateShader a échoué".to_string());
        }
        let c_src =
            CString::new(src).map_err(|_| "source GLSL contient un octet nul".to_string())?;
        let ptr = c_src.as_ptr();
        unsafe {
            (self.fns.glShaderSource)(shader, 1, &ptr, std::ptr::null());
            (self.fns.glCompileShader)(shader);
        }
        let mut ok: i32 = 0;
        unsafe { (self.fns.glGetShaderiv)(shader, GL_COMPILE_STATUS, &mut ok) };
        if ok == 0 {
            let log = self.shader_log(shader);
            unsafe { (self.fns.glDeleteShader)(shader) };
            return Err(format!("compilation GLSL échouée : {log}"));
        }
        Ok(shader)
    }

    fn shader_log(&self, shader: u32) -> String {
        let mut len: i32 = 0;
        unsafe { (self.fns.glGetShaderiv)(shader, GL_INFO_LOG_LENGTH, &mut len) };
        let mut buf = vec![0u8; len.max(1) as usize];
        let mut written: i32 = 0;
        unsafe {
            (self.fns.glGetShaderInfoLog)(
                shader,
                buf.len() as i32,
                &mut written,
                buf.as_mut_ptr() as *mut c_char,
            );
        }
        String::from_utf8_lossy(&buf[..written.max(0) as usize]).into_owned()
    }

    fn program_log(&self, program: u32) -> String {
        let mut len: i32 = 0;
        unsafe { (self.fns.glGetProgramiv)(program, GL_INFO_LOG_LENGTH, &mut len) };
        let mut buf = vec![0u8; len.max(1) as usize];
        let mut written: i32 = 0;
        unsafe {
            (self.fns.glGetProgramInfoLog)(
                program,
                buf.len() as i32,
                &mut written,
                buf.as_mut_ptr() as *mut c_char,
            );
        }
        String::from_utf8_lossy(&buf[..written.max(0) as usize]).into_owned()
    }

    pub(super) fn active_uniforms(&self, program: u32) -> Vec<(String, i32, u32)> {
        let mut count: i32 = 0;
        unsafe { (self.fns.glGetProgramiv)(program, GL_ACTIVE_UNIFORMS, &mut count) };
        let mut out = Vec::new();
        for i in 0..count.max(0) as u32 {
            let mut buf = [0u8; 128];
            let mut len: i32 = 0;
            let mut size: i32 = 0;
            let mut ty: u32 = 0;
            unsafe {
                (self.fns.glGetActiveUniform)(
                    program,
                    i,
                    buf.len() as i32,
                    &mut len,
                    &mut size,
                    &mut ty,
                    buf.as_mut_ptr() as *mut c_char,
                );
            }
            if len <= 0 {
                continue;
            }
            let name = String::from_utf8_lossy(&buf[..len as usize])
                .trim_end_matches('\0')
                .to_string();
            let name = name.split('[').next().unwrap_or(&name).to_string();
            let c = match CString::new(name.as_str()) {
                Ok(c) => c,
                Err(_) => continue,
            };
            let loc = unsafe { (self.fns.glGetUniformLocation)(program, c.as_ptr()) };
            if loc >= 0 {
                out.push((name, loc, ty));
            }
        }
        out
    }

    pub(super) fn clear(&self, rgb: (u8, u8, u8), w: i32, h: i32) {
        unsafe {
            (self.fns.glDisable)(GL_BLEND);
            (self.fns.glDisable)(GL_FRAMEBUFFER_SRGB);
            (self.fns.glBindFramebuffer)(GL_FRAMEBUFFER, 0);
            (self.fns.glViewport)(0, 0, w.max(1), h.max(1));
            (self.fns.glClearColor)(
                rgb.0 as f32 / 255.0,
                rgb.1 as f32 / 255.0,
                rgb.2 as f32 / 255.0,
                1.0,
            );
            (self.fns.glClear)(GL_COLOR_BUFFER_BIT);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn fill_rects(
        &self,
        rects: &[FRect],
        r: u8,
        g: u8,
        b: u8,
        a: u8,
        blend: bool,
        win_w: i32,
        win_h: i32,
    ) {
        if rects.is_empty() {
            return;
        }
        let mut data = Vec::with_capacity(rects.len() * 12);
        for rect in rects {
            if rect.w <= 0.0 || rect.h <= 0.0 {
                continue;
            }
            let x0 = rect.x;
            let y0 = rect.y;
            let x1 = rect.x + rect.w;
            let y1 = rect.y + rect.h;
            data.extend_from_slice(&[x0, y0, x1, y0, x1, y1, x0, y0, x1, y1, x0, y1]);
        }
        if data.is_empty() {
            return;
        }
        unsafe {
            if blend {
                (self.fns.glEnable)(GL_BLEND);
                (self.fns.glBlendEquation)(GL_FUNC_ADD);
                (self.fns.glBlendFunc)(GL_SRC_ALPHA, GL_ONE_MINUS_SRC_ALPHA);
            } else {
                (self.fns.glDisable)(GL_BLEND);
            }
            (self.fns.glDisable)(GL_FRAMEBUFFER_SRGB);
            (self.fns.glDisable)(GL_DEPTH_TEST);
            (self.fns.glUseProgram)(self.rect_program);
            (self.fns.glUniform2f)(
                self.rect_u_viewport,
                win_w.max(1) as f32,
                win_h.max(1) as f32,
            );
            (self.fns.glUniform4f)(
                self.rect_u_color,
                r as f32 / 255.0,
                g as f32 / 255.0,
                b as f32 / 255.0,
                a as f32 / 255.0,
            );
            (self.fns.glBindVertexArray)(self.rect_vao);
            (self.fns.glBindBuffer)(GL_ARRAY_BUFFER, self.rect_vbo);
            (self.fns.glBufferData)(
                GL_ARRAY_BUFFER,
                (data.len() * 4) as isize,
                data.as_ptr() as *const c_void,
                GL_DYNAMIC_DRAW,
            );
            (self.fns.glDrawArrays)(GL_TRIANGLES, 0, (data.len() / 2) as i32);
            (self.fns.glBindVertexArray)(0);
        }
    }

    pub(super) fn upload_game_texture(&mut self, pixels: &[u32], w: i32, h: i32) {
        if self.game_tex == 0 || self.game_tex_w != w || self.game_tex_h != h {
            if self.game_tex != 0 {
                unsafe { (self.fns.glDeleteTextures)(1, &self.game_tex) };
            }
            let mut tex = 0u32;
            unsafe { (self.fns.glGenTextures)(1, &mut tex) };
            self.game_tex = tex;
            self.game_tex_w = w;
            self.game_tex_h = h;
            unsafe {
                (self.fns.glBindTexture)(GL_TEXTURE_2D, tex);
                (self.fns.glTexParameteri)(
                    GL_TEXTURE_2D,
                    GL_TEXTURE_WRAP_S,
                    GL_CLAMP_TO_EDGE as i32,
                );
                (self.fns.glTexParameteri)(
                    GL_TEXTURE_2D,
                    GL_TEXTURE_WRAP_T,
                    GL_CLAMP_TO_EDGE as i32,
                );
                (self.fns.glTexParameteri)(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_NEAREST as i32);
                (self.fns.glTexParameteri)(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_NEAREST as i32);
                (self.fns.glTexImage2D)(
                    GL_TEXTURE_2D,
                    0,
                    GL_RGBA8 as i32,
                    w,
                    h,
                    0,
                    GL_BGRA,
                    GL_UNSIGNED_BYTE,
                    std::ptr::null(),
                );
            }
        }
        unsafe {
            (self.fns.glBindTexture)(GL_TEXTURE_2D, self.game_tex);
            (self.fns.glPixelStorei)(GL_UNPACK_ALIGNMENT, 1);
            (self.fns.glTexSubImage2D)(
                GL_TEXTURE_2D,
                0,
                0,
                0,
                w,
                h,
                GL_BGRA,
                GL_UNSIGNED_BYTE,
                pixels.as_ptr() as *const c_void,
            );
        }
    }

    pub(super) fn draw_texture(&self, tex: u32, dst: FRect, linear: bool, win_w: i32, win_h: i32) {
        let x0 = dst.x;
        let y0 = dst.y;
        let x1 = dst.x + dst.w;
        let y1 = dst.y + dst.h;
        let data: [f32; 24] = [
            x0, y0, 0.0, 0.0, x1, y0, 1.0, 0.0, x1, y1, 1.0, 1.0, x0, y0, 0.0, 0.0, x1, y1, 1.0,
            1.0, x0, y1, 0.0, 1.0,
        ];
        let filter = if linear { GL_LINEAR } else { GL_NEAREST };
        unsafe {
            (self.fns.glDisable)(GL_BLEND);
            (self.fns.glDisable)(GL_FRAMEBUFFER_SRGB);
            (self.fns.glUseProgram)(self.tex_program);
            (self.fns.glUniform2f)(
                self.tex_u_viewport,
                win_w.max(1) as f32,
                win_h.max(1) as f32,
            );
            (self.fns.glActiveTexture)(GL_TEXTURE0);
            (self.fns.glBindTexture)(GL_TEXTURE_2D, tex);
            (self.fns.glTexParameteri)(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, filter as i32);
            (self.fns.glTexParameteri)(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, filter as i32);
            (self.fns.glUniform1i)(self.tex_u_sampler, 0);
            (self.fns.glBindVertexArray)(self.tex_vao);
            (self.fns.glBindBuffer)(GL_ARRAY_BUFFER, self.tex_vbo);
            (self.fns.glBufferData)(
                GL_ARRAY_BUFFER,
                (data.len() * 4) as isize,
                data.as_ptr() as *const c_void,
                GL_DYNAMIC_DRAW,
            );
            (self.fns.glDrawArrays)(GL_TRIANGLES, 0, 6);
            (self.fns.glBindVertexArray)(0);
        }
    }

    /// Dessine une forme lissée, en pixels.
    pub(super) fn draw_shape(&self, shape: &Shape, win_w: i32, win_h: i32) {
        // Un pixel de plus de chaque côté pour le bord lissé.
        let (hw, hh) = (shape.half.0 + 1.0, shape.half.1 + 1.0);
        let (sin, cos) = shape.angle.sin_cos();
        let mut data = [0f32; 24];
        let corners = [
            (-hw, -hh),
            (hw, -hh),
            (hw, hh),
            (-hw, -hh),
            (hw, hh),
            (-hw, hh),
        ];
        for (out, (u, v)) in data.chunks_exact_mut(4).zip(corners) {
            out[0] = shape.center.0 + u * cos - v * sin;
            out[1] = shape.center.1 + u * sin + v * cos;
            out[2] = u;
            out[3] = v;
        }
        let [u_viewport, u_half, u_radii, u_stroke, u_color] = self.shape_u;
        let [r0, r1, r2, r3] = shape.radii;
        let (r, g, b) = shape.color;
        unsafe {
            (self.fns.glEnable)(GL_BLEND);
            (self.fns.glBlendEquation)(GL_FUNC_ADD);
            (self.fns.glBlendFunc)(GL_SRC_ALPHA, GL_ONE_MINUS_SRC_ALPHA);
            (self.fns.glDisable)(GL_FRAMEBUFFER_SRGB);
            (self.fns.glDisable)(GL_DEPTH_TEST);
            (self.fns.glUseProgram)(self.shape_program);
            (self.fns.glUniform2f)(u_viewport, win_w.max(1) as f32, win_h.max(1) as f32);
            (self.fns.glUniform2f)(u_half, shape.half.0, shape.half.1);
            (self.fns.glUniform4f)(u_radii, r0, r1, r2, r3);
            (self.fns.glUniform1f)(u_stroke, shape.stroke);
            (self.fns.glUniform4f)(
                u_color,
                r as f32 / 255.0,
                g as f32 / 255.0,
                b as f32 / 255.0,
                shape.alpha as f32 / 255.0,
            );
            (self.fns.glBindVertexArray)(self.tex_vao);
            (self.fns.glBindBuffer)(GL_ARRAY_BUFFER, self.tex_vbo);
            (self.fns.glBufferData)(
                GL_ARRAY_BUFFER,
                std::mem::size_of_val(&data) as isize,
                data.as_ptr() as *const c_void,
                GL_DYNAMIC_DRAW,
            );
            (self.fns.glDrawArrays)(GL_TRIANGLES, 0, 6);
            (self.fns.glBindVertexArray)(0);
            (self.fns.glDisable)(GL_BLEND);
        }
    }

    /// Copie un glyphe dans l'atlas de texte.
    pub(super) fn upload_glyph(&self, u: usize, v: usize, w: usize, h: usize, coverage: &[u8]) {
        if w == 0 || h == 0 || coverage.len() != w * h {
            return;
        }
        unsafe {
            (self.fns.glActiveTexture)(GL_TEXTURE0);
            (self.fns.glBindTexture)(GL_TEXTURE_2D, self.text_tex);
            (self.fns.glPixelStorei)(GL_UNPACK_ALIGNMENT, 1);
            (self.fns.glTexSubImage2D)(
                GL_TEXTURE_2D,
                0,
                u as i32,
                v as i32,
                w as i32,
                h as i32,
                GL_RED,
                GL_UNSIGNED_BYTE,
                coverage.as_ptr() as *const c_void,
            );
        }
    }

    /// Dessine des glyphes de l'atlas (sommets x, y, u, v) d'une seule couleur.
    pub(super) fn draw_glyphs(&self, data: &[f32], color: (u8, u8, u8), win_w: i32, win_h: i32) {
        if data.is_empty() {
            return;
        }
        unsafe {
            (self.fns.glEnable)(GL_BLEND);
            (self.fns.glBlendEquation)(GL_FUNC_ADD);
            (self.fns.glBlendFunc)(GL_SRC_ALPHA, GL_ONE_MINUS_SRC_ALPHA);
            (self.fns.glDisable)(GL_FRAMEBUFFER_SRGB);
            (self.fns.glDisable)(GL_DEPTH_TEST);
            (self.fns.glUseProgram)(self.text_program);
            (self.fns.glUniform2f)(
                self.text_u_viewport,
                win_w.max(1) as f32,
                win_h.max(1) as f32,
            );
            (self.fns.glUniform4f)(
                self.text_u_color,
                color.0 as f32 / 255.0,
                color.1 as f32 / 255.0,
                color.2 as f32 / 255.0,
                1.0,
            );
            (self.fns.glActiveTexture)(GL_TEXTURE0);
            (self.fns.glBindTexture)(GL_TEXTURE_2D, self.text_tex);
            (self.fns.glUniform1i)(self.text_u_sampler, 0);
            (self.fns.glBindVertexArray)(self.tex_vao);
            (self.fns.glBindBuffer)(GL_ARRAY_BUFFER, self.tex_vbo);
            (self.fns.glBufferData)(
                GL_ARRAY_BUFFER,
                std::mem::size_of_val(data) as isize,
                data.as_ptr() as *const c_void,
                GL_DYNAMIC_DRAW,
            );
            (self.fns.glDrawArrays)(GL_TRIANGLES, 0, (data.len() / 4) as i32);
            (self.fns.glBindVertexArray)(0);
            (self.fns.glDisable)(GL_BLEND);
        }
    }

    pub(super) fn screenshot_bmp(&self, path: &Path, w: i32, h: i32) -> Result<(), String> {
        if w <= 0 || h <= 0 {
            return Err("dimensions de capture invalides".to_string());
        }
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        unsafe {
            (self.fns.glBindFramebuffer)(GL_FRAMEBUFFER, 0);
            (self.fns.glPixelStorei)(GL_PACK_ALIGNMENT, 1);
            (self.fns.glFinish)();
            (self.fns.glReadPixels)(
                0,
                0,
                w,
                h,
                GL_RGBA,
                GL_UNSIGNED_BYTE,
                rgba.as_mut_ptr() as *mut c_void,
            );
        }
        write_bmp_bgr(path, &rgba, w, h, true)
    }

    pub(super) fn cleanup(&mut self) {
        if let Some(mut shader) = self.shader.take() {
            shader.cleanup(self);
        }
        if self.game_tex != 0 {
            unsafe { (self.fns.glDeleteTextures)(1, &self.game_tex) };
            self.game_tex = 0;
        }
        if self.text_tex != 0 {
            unsafe { (self.fns.glDeleteTextures)(1, &self.text_tex) };
            self.text_tex = 0;
        }
        if self.shape_program != 0 {
            unsafe { (self.fns.glDeleteProgram)(self.shape_program) };
            self.shape_program = 0;
        }
        if self.text_program != 0 {
            unsafe { (self.fns.glDeleteProgram)(self.text_program) };
            self.text_program = 0;
        }
        if self.rect_program != 0 {
            unsafe { (self.fns.glDeleteProgram)(self.rect_program) };
            self.rect_program = 0;
        }
        if self.tex_program != 0 {
            unsafe { (self.fns.glDeleteProgram)(self.tex_program) };
            self.tex_program = 0;
        }
        if self.rect_vao != 0 {
            unsafe {
                (self.fns.glDeleteVertexArrays)(1, &self.rect_vao);
                (self.fns.glDeleteBuffers)(1, &self.rect_vbo);
            }
            self.rect_vao = 0;
        }
        if self.tex_vao != 0 {
            unsafe {
                (self.fns.glDeleteVertexArrays)(1, &self.tex_vao);
                (self.fns.glDeleteBuffers)(1, &self.tex_vbo);
            }
            self.tex_vao = 0;
        }
    }
}

/// Écrit un BMP 24 bits à partir de pixels RGBA (origine bas-gauche si
/// `flip_v`, comme `glReadPixels`).
pub(super) fn write_bmp_bgr(
    path: &Path,
    rgba: &[u8],
    w: i32,
    h: i32,
    flip_v: bool,
) -> Result<(), String> {
    let w = w as usize;
    let h = h as usize;
    if rgba.len() < w * h * 4 {
        return Err("buffer de capture trop petit".to_string());
    }
    let row = (w * 3 + 3) & !3;
    let data_len = row * h;
    let file_len = 54 + data_len;
    let mut out = Vec::with_capacity(file_len);
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&(file_len as u32).to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&54u32.to_le_bytes());
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(w as i32).to_le_bytes());
    // Hauteur négative = BMP top-down (les lignes sont écrites de haut en bas).
    out.extend_from_slice(&(-(h as i32)).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&24u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&(data_len as u32).to_le_bytes());
    out.extend_from_slice(&2835i32.to_le_bytes());
    out.extend_from_slice(&2835i32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    let mut line = vec![0u8; row];
    for y in 0..h {
        let sy = if flip_v { h - 1 - y } else { y };
        for x in 0..w {
            let i = (sy * w + x) * 4;
            line[x * 3] = rgba[i + 2];
            line[x * 3 + 1] = rgba[i + 1];
            line[x * 3 + 2] = rgba[i];
        }
        out.extend_from_slice(&line);
    }
    fs::write(path, out).map_err(|e| format!("écriture {}: {e}", path.display()))
}
