//! Chargement de presets de shaders RetroArch GLSL (`.glslp`) et rendu
//! multi-passes sur le backend OpenGL (crt-royal, etc.).
//!
//! Le format visé est celui des shaders GLSL libretro : plusieurs passes,
//! textures LUT (PNG), alias de passes (`ALIAStexture`/`ALIASvideo_size`),
//! `PassPrevNTexture`, paramètres `#pragma parameter` et tailles
//! `source`/`viewport`/`absolute`. Les shaders sont recompilés en GLSL 330
//! core au chargement du preset.

use std::collections::HashMap;
use std::ffi::{CString, c_void};
use std::fs;
use std::path::{Path, PathBuf};

use super::Sdl;
use super::gl::*;
use crate::FRect;

#[derive(Debug, Clone)]
struct ScaleSpec {
    kind_x: String,
    scale_x: f32,
    kind_y: String,
    scale_y: f32,
}

#[derive(Debug, Clone)]
struct PassSource {
    path: PathBuf,
    alias: Option<String>,
    filter_linear: bool,
    wrap: i32,
    srgb: bool,
    scale: ScaleSpec,
}

struct ShaderPass {
    program: u32,
    uniforms: Vec<(String, i32, u32)>,
    alias: Option<String>,
    filter_linear: bool,
    wrap: i32,
    srgb: bool,
    fbo: u32,
    tex: u32,
    out_w: i32,
    out_h: i32,
    in_w: i32,
    in_h: i32,
}

struct LutTexture {
    name: String,
    tex: u32,
}

pub(super) struct ShaderPipeline {
    passes: Vec<ShaderPass>,
    scales: Vec<ScaleSpec>,
    luts: Vec<LutTexture>,
    params: HashMap<String, f32>,
    source_w: i32,
    source_h: i32,
    viewport_w: i32,
    viewport_h: i32,
    frame_count: u32,
    quad_vao: u32,
    quad_vbo: u32,
}

fn strip_comment(line: &str) -> &str {
    let mut in_quote = false;
    let mut quote_char = '"';
    for (i, c) in line.char_indices() {
        if in_quote {
            if c == quote_char {
                in_quote = false;
            }
        } else if c == '"' || c == '\'' {
            in_quote = true;
            quote_char = c;
        } else if c == '#' {
            return &line[..i];
        }
    }
    line
}

fn parse_preset(text: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for raw in text.lines() {
        let line = strip_comment(raw).trim();
        if line.is_empty() {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim().to_ascii_lowercase();
        let mut value = value.trim();
        if value.len() >= 2
            && ((value.starts_with('"') && value.ends_with('"'))
                || (value.starts_with('\'') && value.ends_with('\'')))
        {
            value = &value[1..value.len() - 1];
        }
        map.insert(key, value.to_string());
    }
    map
}

fn parse_f32(map: &HashMap<String, String>, key: &str, default: f32) -> f32 {
    map.get(key)
        .and_then(|v| v.trim().parse::<f32>().ok())
        .unwrap_or(default)
}

fn parse_bool(map: &HashMap<String, String>, key: &str, default: bool) -> bool {
    match map.get(key).map(|v| v.trim().to_ascii_lowercase()) {
        Some(v) => matches!(v.as_str(), "true" | "1" | "yes" | "on"),
        None => default,
    }
}

fn parse_wrap(s: &str) -> i32 {
    match s.trim().to_ascii_lowercase().as_str() {
        "repeat" => GL_REPEAT as i32,
        _ => GL_CLAMP_TO_EDGE as i32,
    }
}

fn parse_parameters(sources: &[String], preset: &HashMap<String, String>) -> HashMap<String, f32> {
    let mut params = HashMap::new();
    for src in sources {
        for line in src.lines() {
            let line = line.trim();
            let Some(rest) = line.strip_prefix("#pragma parameter") else {
                continue;
            };
            let mut parts = rest.trim().splitn(2, '"');
            let Some(name_part) = parts.next() else {
                continue;
            };
            let name = name_part.trim();
            if name.is_empty() || params.contains_key(name) {
                continue;
            }
            let Some(after_quote) = parts.next() else {
                continue;
            };
            let Some(end_quote) = after_quote.find('"') else {
                continue;
            };
            let tail = &after_quote[end_quote + 1..];
            let default = tail
                .split_whitespace()
                .next()
                .and_then(|v| v.parse::<f32>().ok());
            if let Some(v) = default {
                params.insert(name.to_string(), v);
            }
        }
    }
    // Surcharges du preset : `parameters = "a;b;c"` + `a = "1.0"`.
    if let Some(list) = preset.get("parameters") {
        for name in list.split(';') {
            let name = name.trim();
            if let Some(v) = preset.get(name).and_then(|s| s.trim().parse::<f32>().ok()) {
                params.insert(name.to_string(), v);
            }
        }
    } else {
        for (k, v) in preset {
            if params.contains_key(k) {
                if let Ok(f) = v.trim().parse::<f32>() {
                    params.insert(k.clone(), f);
                }
            }
        }
    }
    params
}

#[repr(C)]
struct SdlSurface {
    _flags: u32,
    _format: u32,
    w: i32,
    h: i32,
    pitch: i32,
    pixels: *const u8,
}

type FnImgLoad = unsafe extern "C" fn(*const std::ffi::c_char) -> *mut c_void;

fn load_image_rgba(sdl: &Sdl, path: &Path) -> Result<(i32, i32, Vec<u8>), String> {
    let mut last_err = String::new();
    let mut lib = None;
    for name in [
        "libSDL3_image.so.0",
        "libSDL3_image.so",
        "SDL3_image.dll",
        "libSDL3_image.dylib",
    ] {
        match unsafe { libloading::Library::new(name) } {
            Ok(l) => {
                lib = Some(l);
                break;
            }
            Err(e) => last_err = e.to_string(),
        }
    }
    let lib = lib
        .ok_or_else(|| format!("chargement PNG impossible (libSDL3_image absente) : {last_err}"))?;
    let img_load: FnImgLoad = unsafe {
        *lib.get::<FnImgLoad>(b"IMG_Load\0")
            .map_err(|e| format!("symbole IMG_Load: {e}"))?
    };
    let convert = sdl
        .convert_surface
        .ok_or_else(|| "SDL_ConvertSurface indisponible".to_string())?;
    let destroy = sdl
        .destroy_surface
        .ok_or_else(|| "SDL_DestroySurface indisponible".to_string())?;
    let c_path = CString::new(path.to_string_lossy().as_bytes())
        .map_err(|_| "chemin image invalide".to_string())?;
    let raw = unsafe { img_load(c_path.as_ptr()) };
    if raw.is_null() {
        return Err(format!("chargement de {} impossible", path.display()));
    }
    // SDL_PIXELFORMAT_RGBA32 (octets RGBA sur little-endian) = 0x16762004.
    let conv = unsafe { convert(raw, 0x1676_2004) };
    unsafe { destroy(raw) };
    if conv.is_null() {
        return Err(format!("conversion RGBA de {} impossible", path.display()));
    }
    let surf = unsafe { &*(conv as *const SdlSurface) };
    if surf.pixels.is_null() || surf.w <= 0 || surf.h <= 0 {
        unsafe { destroy(conv) };
        return Err(format!("image {} invalide", path.display()));
    }
    let mut rgba = Vec::with_capacity((surf.w * surf.h * 4) as usize);
    for y in 0..surf.h {
        let row = unsafe {
            std::slice::from_raw_parts(
                surf.pixels.offset((y * surf.pitch) as isize),
                (surf.w * 4) as usize,
            )
        };
        rgba.extend_from_slice(row);
    }
    let (w, h) = (surf.w, surf.h);
    unsafe { destroy(conv) };
    Ok((w, h, rgba))
}

fn inject_stage(src: &str, stage: &str) -> String {
    let mut out = String::new();
    let mut injected = false;
    for line in src.lines() {
        if !injected && line.trim_start().starts_with("#version") {
            out.push_str("#version 330 core\n");
            out.push_str(&format!("#define {stage}\n"));
            out.push_str("#define PARAMETER_UNIFORM\n");
            injected = true;
        } else {
            out.push_str(line);
            out.push('\n');
        }
    }
    if !injected {
        let mut prefixed =
            format!("#version 330 core\n#define {stage}\n#define PARAMETER_UNIFORM\n");
        prefixed.push_str(src);
        prefixed
    } else {
        out
    }
}

fn resolve_axis(kind: &str, scale: f32, input: i32, source: i32, viewport: i32) -> i32 {
    let v = match kind {
        "absolute" => scale,
        "viewport" => viewport as f32 * scale,
        "original" | "orig" => source as f32 * scale,
        _ => input as f32 * scale,
    };
    v.round().max(1.0) as i32
}

/// Calcule pour chaque passe `(in_w, in_h, out_w, out_h)`.
/// La dernière passe rend toujours dans le viewport final (dest).
fn compute_pass_sizes(
    scales: &[ScaleSpec],
    src_w: i32,
    src_h: i32,
    vp_w: i32,
    vp_h: i32,
) -> Vec<(i32, i32, i32, i32)> {
    let mut sizes = Vec::with_capacity(scales.len());
    let mut prev = (src_w, src_h);
    let last = scales.len().saturating_sub(1);
    for (i, sc) in scales.iter().enumerate() {
        let input = prev;
        let out = if i == last {
            (vp_w.max(1), vp_h.max(1))
        } else {
            (
                resolve_axis(&sc.kind_x, sc.scale_x, input.0, src_w, vp_w),
                resolve_axis(&sc.kind_y, sc.scale_y, input.1, src_h, vp_h),
            )
        };
        sizes.push((input.0, input.1, out.0, out.1));
        prev = out;
    }
    sizes
}

impl ShaderPipeline {
    pub(super) fn load(gl: &GlBackend, sdl: &Sdl, preset_path: &Path) -> Result<Self, String> {
        let text = fs::read_to_string(preset_path)
            .map_err(|e| format!("lecture preset {}: {e}", preset_path.display()))?;
        let map = parse_preset(&text);
        let base_dir = preset_path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        let count = map
            .get("shaders")
            .and_then(|v| v.trim().parse::<usize>().ok())
            .ok_or_else(|| "preset sans clé `shaders`".to_string())?;
        if count == 0 {
            return Err("preset sans passe de shader".to_string());
        }
        let mut sources = Vec::with_capacity(count);
        let mut pass_sources = Vec::with_capacity(count);
        for i in 0..count {
            let file = map
                .get(&format!("shader{i}"))
                .ok_or_else(|| format!("preset : `shader{i}` manquant"))?;
            let path = base_dir.join(file);
            let src = fs::read_to_string(&path)
                .map_err(|e| format!("lecture shader {}: {e}", path.display()))?;
            let alias = map.get(&format!("alias{i}")).cloned();
            let filter_linear = parse_bool(&map, &format!("filter_linear{i}"), false);
            let wrap = map
                .get(&format!("texture_wrap_mode{i}"))
                .map(|s| parse_wrap(s))
                .unwrap_or(GL_CLAMP_TO_EDGE as i32);
            let srgb = parse_bool(&map, &format!("srgb_framebuffer{i}"), false);
            let default_type = map
                .get(&format!("scale_type{i}"))
                .map(|s| s.trim().to_ascii_lowercase())
                .unwrap_or_else(|| "source".to_string());
            let default_scale = parse_f32(&map, &format!("scale{i}"), 1.0);
            let kind_x = map
                .get(&format!("scale_type_x{i}"))
                .map(|s| s.trim().to_ascii_lowercase())
                .unwrap_or_else(|| default_type.clone());
            let kind_y = map
                .get(&format!("scale_type_y{i}"))
                .map(|s| s.trim().to_ascii_lowercase())
                .unwrap_or_else(|| default_type.clone());
            let scale_x = parse_f32(&map, &format!("scale_x{i}"), default_scale);
            let scale_y = parse_f32(&map, &format!("scale_y{i}"), default_scale);
            sources.push(src);
            pass_sources.push(PassSource {
                path,
                alias,
                filter_linear,
                wrap,
                srgb,
                scale: ScaleSpec {
                    kind_x,
                    scale_x,
                    kind_y,
                    scale_y,
                },
            });
        }
        let params = parse_parameters(&sources, &map);

        // Compilation des programmes (vertex + fragment).
        let mut programs = Vec::with_capacity(count);
        let attribs = [("VertexCoord", 0u32), ("COLOR", 1), ("TexCoord", 2)];
        for (i, src) in sources.iter().enumerate() {
            let vs = inject_stage(src, "VERTEX");
            let fs = inject_stage(src, "FRAGMENT");
            let program = gl
                .compile_program(&vs, &fs, &attribs)
                .map_err(|e| format!("{} (passe {i}) : {e}", pass_sources[i].path.display()))?;
            programs.push(program);
        }

        // Textures LUT.
        let mut luts = Vec::new();
        if let Some(list) = map.get("textures") {
            for name in list.split(';') {
                let name = name.trim();
                if name.is_empty() {
                    continue;
                }
                let file = match map.get(name) {
                    Some(f) => f,
                    None => continue,
                };
                let path = base_dir.join(file);
                let (w, h, rgba) = load_image_rgba(sdl, &path)?;
                let linear = parse_bool(&map, &format!("{name}_linear"), true);
                let mipmap = parse_bool(&map, &format!("{name}_mipmap"), false);
                let wrap = map
                    .get(&format!("{name}_wrap_mode"))
                    .map(|s| parse_wrap(s))
                    .unwrap_or(GL_CLAMP_TO_EDGE as i32);
                let mut tex = 0u32;
                unsafe {
                    (gl.fns.glGenTextures)(1, &mut tex);
                    (gl.fns.glBindTexture)(GL_TEXTURE_2D, tex);
                    (gl.fns.glPixelStorei)(GL_UNPACK_ALIGNMENT, 1);
                    (gl.fns.glTexParameteri)(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, wrap);
                    (gl.fns.glTexParameteri)(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, wrap);
                    let mag = if linear { GL_LINEAR } else { GL_NEAREST };
                    let min = if mipmap {
                        GL_LINEAR_MIPMAP_LINEAR
                    } else if linear {
                        GL_LINEAR
                    } else {
                        GL_NEAREST
                    };
                    (gl.fns.glTexParameteri)(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, mag as i32);
                    (gl.fns.glTexParameteri)(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, min as i32);
                    if !mipmap {
                        (gl.fns.glTexParameteri)(GL_TEXTURE_2D, GL_TEXTURE_MAX_LEVEL, 0);
                    }
                    (gl.fns.glTexImage2D)(
                        GL_TEXTURE_2D,
                        0,
                        GL_RGBA8 as i32,
                        w,
                        h,
                        0,
                        GL_RGBA,
                        GL_UNSIGNED_BYTE,
                        rgba.as_ptr() as *const c_void,
                    );
                    if mipmap {
                        (gl.fns.glGenerateMipmap)(GL_TEXTURE_2D);
                    }
                }
                luts.push(LutTexture {
                    name: name.to_string(),
                    tex,
                });
            }
        }

        let scales: Vec<ScaleSpec> = pass_sources.iter().map(|p| p.scale.clone()).collect();
        let mut passes = Vec::with_capacity(count);
        for (i, program) in programs.into_iter().enumerate() {
            let uniforms = gl.active_uniforms(program);
            let ps = &pass_sources[i];
            passes.push(ShaderPass {
                program,
                uniforms,
                alias: ps.alias.clone(),
                filter_linear: ps.filter_linear,
                wrap: ps.wrap,
                srgb: ps.srgb,
                fbo: 0,
                tex: 0,
                out_w: 0,
                out_h: 0,
                in_w: 0,
                in_h: 0,
            });
        }
        let mut quad_vao = 0u32;
        let mut quad_vbo = 0u32;
        unsafe {
            (gl.fns.glGenVertexArrays)(1, &mut quad_vao);
            (gl.fns.glGenBuffers)(1, &mut quad_vbo);
            (gl.fns.glBindVertexArray)(quad_vao);
            (gl.fns.glBindBuffer)(GL_ARRAY_BUFFER, quad_vbo);
            let stride = 12 * 4;
            (gl.fns.glEnableVertexAttribArray)(0);
            (gl.fns.glVertexAttribPointer)(0, 4, GL_FLOAT, 0, stride, std::ptr::null());
            (gl.fns.glEnableVertexAttribArray)(1);
            (gl.fns.glVertexAttribPointer)(1, 4, GL_FLOAT, 0, stride, 16 as *const c_void);
            (gl.fns.glEnableVertexAttribArray)(2);
            (gl.fns.glVertexAttribPointer)(2, 4, GL_FLOAT, 0, stride, 32 as *const c_void);
            (gl.fns.glBindVertexArray)(0);
        }
        Ok(Self {
            passes,
            scales,
            luts,
            params,
            source_w: 0,
            source_h: 0,
            viewport_w: 0,
            viewport_h: 0,
            frame_count: 0,
            quad_vao,
            quad_vbo,
        })
    }

    fn delete_targets(&mut self, gl: &GlBackend) {
        for pass in &mut self.passes {
            if pass.fbo != 0 {
                unsafe { (gl.fns.glDeleteFramebuffers)(1, &pass.fbo) };
                pass.fbo = 0;
            }
            if pass.tex != 0 {
                unsafe { (gl.fns.glDeleteTextures)(1, &pass.tex) };
                pass.tex = 0;
            }
        }
    }

    fn ensure_targets(&mut self, gl: &GlBackend, src_w: i32, src_h: i32) -> Result<(), String> {
        let last = self.passes.len() - 1;
        let sizes =
            compute_pass_sizes(&self.scales, src_w, src_h, self.viewport_w, self.viewport_h);
        let mut changed = false;
        for (p, (in_w, in_h, out_w, out_h)) in self.passes.iter_mut().zip(sizes) {
            if p.in_w != in_w || p.in_h != in_h || p.out_w != out_w || p.out_h != out_h {
                p.in_w = in_w;
                p.in_h = in_h;
                p.out_w = out_w;
                p.out_h = out_h;
                changed = true;
            }
        }
        if changed {
            self.delete_targets(gl);
        }
        for pass in self.passes.iter_mut().take(last) {
            if pass.tex == 0 {
                let mut tex = 0u32;
                let mut fbo = 0u32;
                unsafe {
                    (gl.fns.glGenTextures)(1, &mut tex);
                    (gl.fns.glBindTexture)(GL_TEXTURE_2D, tex);
                    let internal = if pass.srgb { GL_SRGB8_ALPHA8 } else { GL_RGBA8 };
                    (gl.fns.glTexParameteri)(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, pass.wrap);
                    (gl.fns.glTexParameteri)(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, pass.wrap);
                    let filter = if pass.filter_linear {
                        GL_LINEAR
                    } else {
                        GL_NEAREST
                    };
                    (gl.fns.glTexParameteri)(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, filter as i32);
                    (gl.fns.glTexParameteri)(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, filter as i32);
                    (gl.fns.glTexParameteri)(GL_TEXTURE_2D, GL_TEXTURE_MAX_LEVEL, 0);
                    (gl.fns.glTexImage2D)(
                        GL_TEXTURE_2D,
                        0,
                        internal as i32,
                        pass.out_w,
                        pass.out_h,
                        0,
                        GL_RGBA,
                        GL_UNSIGNED_BYTE,
                        std::ptr::null(),
                    );
                    (gl.fns.glGenFramebuffers)(1, &mut fbo);
                    (gl.fns.glBindFramebuffer)(GL_FRAMEBUFFER, fbo);
                    (gl.fns.glFramebufferTexture2D)(
                        GL_FRAMEBUFFER,
                        GL_COLOR_ATTACHMENT0,
                        GL_TEXTURE_2D,
                        tex,
                        0,
                    );
                    let attachment = [GL_COLOR_ATTACHMENT0];
                    (gl.fns.glDrawBuffers)(1, attachment.as_ptr());
                    let status = (gl.fns.glCheckFramebufferStatus)(GL_FRAMEBUFFER);
                    (gl.fns.glBindFramebuffer)(GL_FRAMEBUFFER, 0);
                    if status != GL_FRAMEBUFFER_COMPLETE {
                        (gl.fns.glDeleteFramebuffers)(1, &fbo);
                        (gl.fns.glDeleteTextures)(1, &tex);
                        return Err(format!("framebuffer de passe incomplet (0x{status:04x})"));
                    }
                }
                pass.tex = tex;
                pass.fbo = fbo;
            }
        }
        Ok(())
    }

    fn sampler_for(
        &self,
        pass_idx: usize,
        name: &str,
        source_tex: u32,
        src_w: i32,
        src_h: i32,
    ) -> Option<(u32, i32, i32)> {
        if name == "Texture" || name == "Source" || name == "OrigTexture" {
            if pass_idx == 0 || name == "OrigTexture" {
                return Some((source_tex, src_w, src_h));
            }
            let p = &self.passes[pass_idx - 1];
            return Some((p.tex, p.out_w, p.out_h));
        }
        if let Some(lut) = self.luts.iter().find(|l| l.name == name) {
            return Some((lut.tex, 0, 0));
        }
        if let Some(rest) = name.strip_prefix("PassPrev") {
            if let Some(num) = rest.strip_suffix("Texture") {
                if let Ok(n) = num.parse::<usize>() {
                    if n >= 1 && pass_idx >= n {
                        let p = &self.passes[pass_idx - n];
                        return Some((p.tex, p.out_w, p.out_h));
                    }
                    return Some((source_tex, src_w, src_h));
                }
            }
        }
        if let Some(base) = name.strip_prefix("Pass") {
            if let Some(num) = base.strip_suffix("Texture") {
                if let Ok(n) = num.parse::<usize>() {
                    if n < self.passes.len() && n < pass_idx {
                        let p = &self.passes[n];
                        return Some((p.tex, p.out_w, p.out_h));
                    }
                }
            }
        }
        if let Some(alias_base) = name.strip_suffix("texture") {
            for p in &self.passes[..pass_idx.min(self.passes.len())] {
                if p.alias.as_deref() == Some(alias_base) {
                    return Some((p.tex, p.out_w, p.out_h));
                }
            }
        }
        None
    }

    fn alias_dims(&self, alias: &str, source_w: i32, source_h: i32) -> (i32, i32) {
        for p in &self.passes {
            if p.alias.as_deref() == Some(alias) {
                return (p.out_w, p.out_h);
            }
        }
        (source_w, source_h)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn render(
        &mut self,
        gl: &GlBackend,
        source_tex: u32,
        src_w: i32,
        src_h: i32,
        dest: FRect,
        win_w: i32,
        win_h: i32,
    ) -> Result<(), String> {
        let vp_w = dest.w.round().max(1.0) as i32;
        let vp_h = dest.h.round().max(1.0) as i32;
        if self.source_w != src_w
            || self.source_h != src_h
            || self.viewport_w != vp_w
            || self.viewport_h != vp_h
        {
            self.source_w = src_w;
            self.source_h = src_h;
            self.viewport_w = vp_w;
            self.viewport_h = vp_h;
        }
        self.ensure_targets(gl, src_w, src_h)?;
        self.frame_count = self.frame_count.wrapping_add(1);
        let last = self.passes.len() - 1;
        let dest_x = dest.x.round() as i32;
        let dest_y = dest.y.round() as i32;
        let identity: [f32; 16] = [
            1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ];
        for i in 0..self.passes.len() {
            let is_last = i == last;
            let (out_w, out_h, in_w, in_h) = {
                let p = &self.passes[i];
                (p.out_w, p.out_h, p.in_w, p.in_h)
            };
            let input_tex = if i == 0 {
                source_tex
            } else {
                self.passes[i - 1].tex
            };
            let pass = &self.passes[i];
            unsafe {
                if is_last {
                    (gl.fns.glBindFramebuffer)(GL_FRAMEBUFFER, 0);
                    let y_bottom = win_h - (dest_y + vp_h);
                    (gl.fns.glViewport)(dest_x, y_bottom, vp_w, vp_h);
                    (gl.fns.glDisable)(GL_FRAMEBUFFER_SRGB);
                } else {
                    (gl.fns.glBindFramebuffer)(GL_FRAMEBUFFER, pass.fbo);
                    (gl.fns.glViewport)(0, 0, out_w, out_h);
                    if pass.srgb {
                        (gl.fns.glEnable)(GL_FRAMEBUFFER_SRGB);
                    } else {
                        (gl.fns.glDisable)(GL_FRAMEBUFFER_SRGB);
                    }
                }
                (gl.fns.glDisable)(GL_BLEND);
                (gl.fns.glDisable)(GL_DEPTH_TEST);
                (gl.fns.glUseProgram)(pass.program);
                // Quad (triangle strip) : attributs VertexCoord/COLOR/TexCoord.
                let uv: [(f32, f32); 4] = if is_last {
                    // Dernière passe vers la fenêtre : v=0 en haut.
                    [(0.0, 1.0), (1.0, 1.0), (0.0, 0.0), (1.0, 0.0)]
                } else {
                    // Passe intermédiaire (FBO) : v=0 en bas de la texture
                    // (notre convention « ligne 0 = haut » stockée à t=0).
                    [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)]
                };
                let quad: [f32; 48] = [
                    -1.0, -1.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0, uv[0].0, uv[0].1, 0.0, 1.0, 1.0,
                    -1.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0, uv[1].0, uv[1].1, 0.0, 1.0, -1.0, 1.0, 0.0,
                    1.0, 1.0, 1.0, 1.0, 1.0, uv[2].0, uv[2].1, 0.0, 1.0, 1.0, 1.0, 0.0, 1.0, 1.0,
                    1.0, 1.0, 1.0, uv[3].0, uv[3].1, 0.0, 1.0,
                ];
                let mut unit = 0u32;
                for (name, loc, ty) in &pass.uniforms {
                    let loc = *loc;
                    if *ty == 0x8B5E || *ty == 0x8B5F || *ty == 0x8B60 || *ty == 0x8B62 {
                        // GL_SAMPLER_2D / CUBE / 3D / 2D_SHADOW
                        let sampled = if name == "Texture" {
                            Some((input_tex, in_w, in_h))
                        } else {
                            self.sampler_for(i, name, source_tex, src_w, src_h)
                        };
                        if let Some((tex, _, _)) = sampled {
                            if unit < 16 {
                                (gl.fns.glActiveTexture)(GL_TEXTURE0 + unit);
                                (gl.fns.glBindTexture)(GL_TEXTURE_2D, tex);
                                (gl.fns.glUniform1i)(loc, unit as i32);
                                unit += 1;
                            }
                        }
                        continue;
                    }
                    match name.as_str() {
                        "MVPMatrix" => {
                            (gl.fns.glUniformMatrix4fv)(loc, 1, 0, identity.as_ptr());
                        }
                        "TextureSize" => {
                            (gl.fns.glUniform2f)(loc, in_w as f32, in_h as f32);
                        }
                        "InputSize" => {
                            (gl.fns.glUniform2f)(loc, in_w as f32, in_h as f32);
                        }
                        "OrigInputSize" => {
                            (gl.fns.glUniform2f)(loc, src_w as f32, src_h as f32);
                        }
                        "OutputSize" => {
                            (gl.fns.glUniform2f)(loc, out_w as f32, out_h as f32);
                        }
                        "FinalViewportSize" => {
                            (gl.fns.glUniform2f)(loc, vp_w as f32, vp_h as f32);
                        }
                        "OrigTextureSize" => {
                            (gl.fns.glUniform2f)(loc, src_w as f32, src_h as f32);
                        }
                        "FrameCount" => {
                            (gl.fns.glUniform1i)(loc, self.frame_count as i32);
                        }
                        "FrameDirection" => {
                            (gl.fns.glUniform1i)(loc, 1);
                        }
                        _ => {
                            if let Some(rest) = name.strip_prefix("PassPrev") {
                                if let Some(num) = rest
                                    .strip_suffix("TextureSize")
                                    .or_else(|| rest.strip_suffix("InputSize"))
                                {
                                    if let Ok(n) = num.parse::<usize>() {
                                        if n >= 1 && i >= n {
                                            let p = &self.passes[i - n];
                                            (gl.fns.glUniform2f)(
                                                loc,
                                                p.out_w as f32,
                                                p.out_h as f32,
                                            );
                                        } else {
                                            (gl.fns.glUniform2f)(loc, src_w as f32, src_h as f32);
                                        }
                                        continue;
                                    }
                                }
                            }
                            if let Some(alias) = name.strip_suffix("texture_size") {
                                let (w, h) = self.alias_dims(alias, src_w, src_h);
                                (gl.fns.glUniform2f)(loc, w as f32, h as f32);
                                continue;
                            }
                            if let Some(alias) = name.strip_suffix("video_size") {
                                let (w, h) = self.alias_dims(alias, src_w, src_h);
                                (gl.fns.glUniform2f)(loc, w as f32, h as f32);
                                continue;
                            }
                            if let Some(v) = self.params.get(name) {
                                (gl.fns.glUniform1f)(loc, *v);
                            }
                        }
                    }
                }
                (gl.fns.glBindVertexArray)(self.quad_vao);
                (gl.fns.glBindBuffer)(GL_ARRAY_BUFFER, self.quad_vbo);
                (gl.fns.glBufferData)(
                    GL_ARRAY_BUFFER,
                    (quad.len() * 4) as isize,
                    quad.as_ptr() as *const c_void,
                    GL_DYNAMIC_DRAW,
                );
                (gl.fns.glDrawArrays)(GL_TRIANGLE_STRIP, 0, 4);
                (gl.fns.glBindVertexArray)(0);
            }
        }
        unsafe {
            (gl.fns.glBindFramebuffer)(GL_FRAMEBUFFER, 0);
            (gl.fns.glDisable)(GL_FRAMEBUFFER_SRGB);
            (gl.fns.glViewport)(0, 0, win_w.max(1), win_h.max(1));
        }
        Ok(())
    }

    pub(super) fn cleanup(&mut self, gl: &GlBackend) {
        self.delete_targets(gl);
        for pass in &self.passes {
            if pass.program != 0 {
                unsafe { (gl.fns.glDeleteProgram)(pass.program) };
            }
        }
        for lut in &self.luts {
            if lut.tex != 0 {
                unsafe { (gl.fns.glDeleteTextures)(1, &lut.tex) };
            }
        }
        if self.quad_vao != 0 {
            unsafe {
                (gl.fns.glDeleteVertexArrays)(1, &self.quad_vao);
                (gl.fns.glDeleteBuffers)(1, &self.quad_vbo);
            }
            self.quad_vao = 0;
        }
        self.passes.clear();
        self.luts.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sc(kind_x: &str, scale_x: f32, kind_y: &str, scale_y: f32) -> ScaleSpec {
        ScaleSpec {
            kind_x: kind_x.to_string(),
            scale_x,
            kind_y: kind_y.to_string(),
            scale_y,
        }
    }

    #[test]
    fn preset_parser_handles_comments_quotes_and_case() {
        let map = parse_preset(
            "# commentaire\nShaders = \"2\" # fin\nshader0 = \"a.glsl\"\nfilter_linear0 = \"true\"\n",
        );
        assert_eq!(map.get("shaders").map(String::as_str), Some("2"));
        assert_eq!(map.get("shader0").map(String::as_str), Some("a.glsl"));
        assert_eq!(map.get("filter_linear0").map(String::as_str), Some("true"));
        assert!(!map.contains_key("commentaire"));
        assert!(parse_bool(&map, "filter_linear0", false));
        assert!(parse_bool(&map, "absent", true));
    }

    #[test]
    fn parameters_use_pragma_defaults_and_preset_overrides() {
        let sources = vec![
            "#pragma parameter crt_gamma \"Simulated CRT Gamma\" 2.5 1.0 5.0 0.025".to_string(),
            "#pragma parameter mask_type \"Mask - Type\" 1.0 0.0 2.0 1.0".to_string(),
        ];
        let preset =
            parse_preset("parameters = \"crt_gamma\"\ncrt_gamma = \"3.25\"\nmask_type = \"2.0\"\n");
        let params = parse_parameters(&sources, &preset);
        assert_eq!(params.get("crt_gamma"), Some(&3.25));
        // Hors liste `parameters`, la valeur du preset n'écrase pas le défaut.
        assert_eq!(params.get("mask_type"), Some(&1.0));

        let preset_direct = parse_preset("mask_type = \"2.0\"\n");
        let params_direct = parse_parameters(&sources, &preset_direct);
        assert_eq!(params_direct.get("mask_type"), Some(&2.0));
        assert_eq!(params_direct.get("crt_gamma"), Some(&2.5));
    }

    #[test]
    fn wrap_mode_mapping() {
        assert_eq!(parse_wrap("repeat"), GL_REPEAT as i32);
        assert_eq!(parse_wrap("clamp_to_edge"), GL_CLAMP_TO_EDGE as i32);
        assert_eq!(parse_wrap("inconnu"), GL_CLAMP_TO_EDGE as i32);
    }

    #[test]
    fn pass_sizes_match_crt_royale_geometry() {
        // 12 passes, source 256x239, viewport 960x720 (4:3).
        let scales = vec![
            sc("source", 1.0, "source", 1.0),         // 0: linearize
            sc("source", 1.0, "viewport", 1.0),       // 1: vertical scanlines
            sc("absolute", 320.0, "absolute", 240.0), // 2: bloom approx
            sc("source", 1.0, "source", 1.0),         // 3: halation vertical
            sc("source", 1.0, "source", 1.0),         // 4: halation horizontal
            sc("absolute", 64.0, "viewport", 0.0625), // 5: mask resize vertical
            sc("viewport", 0.0625, "source", 1.0),    // 6: mask resize horizontal
            sc("viewport", 1.0, "viewport", 1.0),     // 7: masked scanlines
            sc("viewport", 1.0, "viewport", 1.0),     // 8: brightpass
            sc("source", 1.0, "source", 1.0),         // 9: bloom vertical
            sc("source", 1.0, "source", 1.0),         // 10: bloom horizontal
            sc("viewport", 1.0, "viewport", 1.0),     // 11: geometry/AA
        ];
        let sizes = compute_pass_sizes(&scales, 256, 239, 960, 720);
        assert_eq!(sizes[0], (256, 239, 256, 239));
        assert_eq!(sizes[1], (256, 239, 256, 720));
        assert_eq!(sizes[2], (256, 720, 320, 240));
        assert_eq!(sizes[3], (320, 240, 320, 240));
        assert_eq!(sizes[4], (320, 240, 320, 240));
        assert_eq!(sizes[5], (320, 240, 64, 45));
        assert_eq!(sizes[6], (64, 45, 60, 45));
        assert_eq!(sizes[7], (60, 45, 960, 720));
        assert_eq!(sizes[8], (960, 720, 960, 720));
        assert_eq!(sizes[9], (960, 720, 960, 720));
        assert_eq!(sizes[10], (960, 720, 960, 720));
        // La dernière passe est forcée sur le viewport final.
        assert_eq!(sizes[11], (960, 720, 960, 720));
    }

    #[test]
    fn original_scale_uses_source_dimensions() {
        let scales = vec![
            sc("original", 2.0, "original", 0.5),
            sc("viewport", 1.0, "viewport", 1.0),
        ];
        let sizes = compute_pass_sizes(&scales, 256, 224, 800, 600);
        assert_eq!(sizes[0], (256, 224, 512, 112));
        assert_eq!(sizes[1], (512, 112, 800, 600));
    }

    #[test]
    fn single_pass_preset_renders_to_viewport() {
        let scales = vec![sc("viewport", 1.0, "viewport", 1.0)];
        let sizes = compute_pass_sizes(&scales, 352, 224, 1280, 720);
        assert_eq!(sizes, vec![(352, 224, 1280, 720)]);
    }
}
