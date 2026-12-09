//! OpenGL rendering of the model. The only module allowed to use `unsafe`:
//! every `glow` call is `unsafe` because the driver cannot be checked by Rust.
//!
//! Invariant for all methods taking `&self`/`&mut self`: the caller has made the
//! GL context current (on Linux: the `GtkGLArea`'s, true inside its
//! `render`/`realize`/`unrealize` handlers; on Windows: the window's, made
//! current by `win.rs` before every call), and that is the context the
//! resources were created in.
#![allow(unsafe_code)]

#[cfg(not(windows))]
use std::ffi::c_void;
#[cfg(not(windows))]
use std::sync::OnceLock;

use glam::Mat4;
use glow::HasContext;

use crate::mesh::Vertex;

const SAMPLES: i32 = 4;

/// Resolves GL entry points through libepoxy, which GTK itself uses, so we get
/// the same dispatch (EGL or GLX, desktop GL or GLES) as the `GtkGLArea` context.
#[cfg(not(windows))]
fn load_gl() -> Result<glow::Context, String> {
    static EPOXY: OnceLock<Result<libloading::Library, String>> = OnceLock::new();
    let lib = EPOXY
        .get_or_init(|| {
            // SAFETY: libepoxy is a plain C library already loaded into the process
            // by GTK; loading it again only bumps its reference count and runs no
            // initialisers with preconditions.
            unsafe { libloading::Library::new("libepoxy.so.0") }.map_err(|e| e.to_string())
        })
        .as_ref()
        .map_err(Clone::clone)?;

    let loader = |name: &str| -> *const c_void {
        // libepoxy exports every GL function `glFoo` as a global function-pointer
        // variable `epoxy_glFoo`.
        let symbol = format!("epoxy_{name}");
        // SAFETY: the symbol, if present, is a `void *` variable that libepoxy
        // keeps valid for the lifetime of the library, which lives in a static.
        // We read the pointer it holds (a dispatch stub that resolves per context).
        unsafe {
            match lib.get::<*const *const c_void>(symbol.as_bytes()) {
                Ok(var) => **var,
                Err(_) => std::ptr::null(),
            }
        }
    };
    // SAFETY: the loader returns valid function pointers or null for unsupported
    // functions, as glow requires.
    Ok(unsafe { glow::Context::from_loader_function(loader) })
}

pub struct Renderer {
    gl: glow::Context,
    program: glow::Program,
    vao: glow::VertexArray,
    vbo: glow::Buffer,
    vertex_count: i32,
    u_mvp: Option<glow::UniformLocation>,
    u_model_view: Option<glow::UniformLocation>,
    msaa: Option<Msaa>,
}

/// Off-screen multisampled target; `GtkGLArea` itself has no MSAA.
struct Msaa {
    fbo: glow::Framebuffer,
    color: glow::Renderbuffer,
    depth: glow::Renderbuffer,
    size: (i32, i32),
}

impl std::fmt::Debug for Renderer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Renderer")
            .field("vertex_count", &self.vertex_count)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Frame {
    pub width: i32,
    pub height: i32,
    pub view: Mat4,
    pub projection: Mat4,
    pub background: [f32; 3],
}

impl Renderer {
    /// Compiles shaders. `gles` selects GLSL ES 3.00 instead of GLSL 3.30 core.
    #[cfg(not(windows))]
    pub fn new(gles: bool) -> Result<Self, String> {
        Self::with_context(load_gl()?, gles)
    }

    /// Like `new`, with GL entry points already resolved by the caller.
    pub fn with_context(gl: glow::Context, gles: bool) -> Result<Self, String> {
        // SAFETY: see module invariant; all handles are created here and owned by `Self`.
        unsafe {
            let header = if gles {
                "#version 300 es\nprecision highp float;\n"
            } else {
                "#version 330 core\n"
            };
            let program = link_program(&gl, header)?;
            let vao = gl.create_vertex_array()?;
            let vbo = gl.create_buffer()?;
            gl.bind_vertex_array(Some(vao));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
            let stride = size_of::<Vertex>() as i32;
            gl.enable_vertex_attrib_array(0);
            gl.vertex_attrib_pointer_f32(0, 3, glow::FLOAT, false, stride, 0);
            gl.enable_vertex_attrib_array(1);
            gl.vertex_attrib_pointer_f32(1, 3, glow::FLOAT, false, stride, 12);
            gl.enable_vertex_attrib_array(2);
            gl.vertex_attrib_pointer_f32(2, 4, glow::UNSIGNED_BYTE, true, stride, 24);
            gl.bind_vertex_array(None);

            Ok(Self {
                u_mvp: gl.get_uniform_location(program, "u_mvp"),
                u_model_view: gl.get_uniform_location(program, "u_model_view"),
                gl,
                program,
                vao,
                vbo,
                vertex_count: 0,
                msaa: None,
            })
        }
    }

    pub fn upload(&mut self, vertices: &[Vertex]) {
        let count = i32::try_from(vertices.len()).unwrap_or(i32::MAX);
        // SAFETY: see module invariant; the buffer is ours and `vertices` is plain data.
        unsafe {
            self.gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.vbo));
            self.gl.buffer_data_u8_slice(
                glow::ARRAY_BUFFER,
                bytemuck::cast_slice(vertices),
                glow::STATIC_DRAW,
            );
        }
        self.vertex_count = count;
    }

    pub fn draw(&mut self, frame: &Frame) {
        let (w, h) = (frame.width.max(1), frame.height.max(1));
        // SAFETY: see module invariant.
        unsafe {
            let gl = &self.gl;
            // GtkGLArea binds its own framebuffer before emitting `render`; on
            // Windows this is the window's default framebuffer (0).
            let target = gl.get_parameter_framebuffer(glow::DRAW_FRAMEBUFFER_BINDING);
            let msaa = self.ensure_msaa(w, h);
            if let Some(fbo) = msaa {
                self.gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
            }
            let gl = &self.gl;
            gl.viewport(0, 0, w, h);
            let [r, g, b] = frame.background;
            gl.clear_color(r, g, b, 1.0);
            gl.clear(glow::COLOR_BUFFER_BIT | glow::DEPTH_BUFFER_BIT);
            gl.enable(glow::DEPTH_TEST);
            gl.disable(glow::CULL_FACE); // meshes are not always closed

            if self.vertex_count > 0 {
                let model_view = frame.view;
                let mvp = frame.projection * model_view;
                gl.use_program(Some(self.program));
                gl.uniform_matrix_4_f32_slice(self.u_mvp.as_ref(), false, &mvp.to_cols_array());
                gl.uniform_matrix_4_f32_slice(
                    self.u_model_view.as_ref(),
                    false,
                    &model_view.to_cols_array(),
                );
                gl.bind_vertex_array(Some(self.vao));
                gl.draw_arrays(glow::TRIANGLES, 0, self.vertex_count);
                gl.bind_vertex_array(None);
            }

            if msaa.is_some() {
                gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, target);
                gl.blit_framebuffer(
                    0,
                    0,
                    w,
                    h,
                    0,
                    0,
                    w,
                    h,
                    glow::COLOR_BUFFER_BIT,
                    glow::NEAREST,
                );
                gl.bind_framebuffer(glow::FRAMEBUFFER, target);
            }
        }
    }

    /// (Re)creates the multisampled target for the given size. Returns `None`
    /// (render directly, without anti-aliasing) if the driver refuses.
    unsafe fn ensure_msaa(&mut self, w: i32, h: i32) -> Option<glow::Framebuffer> {
        if let Some(m) = &self.msaa
            && m.size == (w, h)
        {
            return Some(m.fbo);
        }
        if let Some(old) = self.msaa.take() {
            // SAFETY: forwarded caller contract.
            unsafe { old.delete(&self.gl) };
        }
        let gl = &self.gl;
        // SAFETY: forwarded caller contract; objects are deleted on failure.
        unsafe {
            let fbo = gl.create_framebuffer().ok()?;
            let color = gl.create_renderbuffer().ok()?;
            let depth = gl.create_renderbuffer().ok()?;
            gl.bind_renderbuffer(glow::RENDERBUFFER, Some(color));
            gl.renderbuffer_storage_multisample(glow::RENDERBUFFER, SAMPLES, glow::RGBA8, w, h);
            gl.bind_renderbuffer(glow::RENDERBUFFER, Some(depth));
            gl.renderbuffer_storage_multisample(
                glow::RENDERBUFFER,
                SAMPLES,
                glow::DEPTH_COMPONENT24,
                w,
                h,
            );
            gl.bind_renderbuffer(glow::RENDERBUFFER, None);
            let previous = gl.get_parameter_framebuffer(glow::FRAMEBUFFER_BINDING);
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
            gl.framebuffer_renderbuffer(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::RENDERBUFFER,
                Some(color),
            );
            gl.framebuffer_renderbuffer(
                glow::FRAMEBUFFER,
                glow::DEPTH_ATTACHMENT,
                glow::RENDERBUFFER,
                Some(depth),
            );
            let complete =
                gl.check_framebuffer_status(glow::FRAMEBUFFER) == glow::FRAMEBUFFER_COMPLETE;
            gl.bind_framebuffer(glow::FRAMEBUFFER, previous);
            let msaa = Msaa {
                fbo,
                color,
                depth,
                size: (w, h),
            };
            if !complete {
                log::warn!("multisampling unavailable, rendering without anti-aliasing");
                msaa.delete(gl);
                return None;
            }
            self.msaa = Some(msaa);
            Some(fbo)
        }
    }

    /// Frees GPU resources. Must be called while the context is still current
    /// (from `unrealize`); dropping without it leaks them until the context dies.
    pub fn destroy(mut self) {
        // SAFETY: see module invariant.
        unsafe {
            if let Some(m) = self.msaa.take() {
                m.delete(&self.gl);
            }
            self.gl.delete_buffer(self.vbo);
            self.gl.delete_vertex_array(self.vao);
            self.gl.delete_program(self.program);
        }
    }
}

impl Msaa {
    unsafe fn delete(self, gl: &glow::Context) {
        // SAFETY: forwarded caller contract.
        unsafe {
            gl.delete_framebuffer(self.fbo);
            gl.delete_renderbuffer(self.color);
            gl.delete_renderbuffer(self.depth);
        }
    }
}

const VERTEX_SHADER: &str = r"
layout(location = 0) in vec3 a_position;
layout(location = 1) in vec3 a_normal;
layout(location = 2) in vec4 a_color;
uniform mat4 u_mvp;
uniform mat4 u_model_view;
out vec3 v_normal;
out vec3 v_color;
void main() {
    gl_Position = u_mvp * vec4(a_position, 1.0);
    v_normal = mat3(u_model_view) * a_normal; // view space; no non-uniform scale
    v_color = a_color.rgb;
}
";

/// Headlight plus a key light from the upper left, two-sided so open or
/// inconsistently wound meshes still look solid.
const FRAGMENT_SHADER: &str = r"
in vec3 v_normal;
in vec3 v_color;
out vec4 frag_color;
void main() {
    vec3 n = normalize(v_normal);
    if (!gl_FrontFacing) n = -n;
    vec3 key = normalize(vec3(-0.45, 0.65, 0.6));
    float light = 0.32 + 0.38 * max(dot(n, vec3(0.0, 0.0, 1.0)), 0.0)
                       + 0.42 * max(dot(n, key), 0.0);
    frag_color = vec4(min(v_color * light, vec3(1.0)), 1.0);
}
";

unsafe fn link_program(gl: &glow::Context, header: &str) -> Result<glow::Program, String> {
    // SAFETY: forwarded caller contract; shaders are deleted once linked.
    unsafe {
        let program = gl.create_program()?;
        let mut shaders = Vec::new();
        for (kind, src) in [
            (glow::VERTEX_SHADER, VERTEX_SHADER),
            (glow::FRAGMENT_SHADER, FRAGMENT_SHADER),
        ] {
            let shader = gl.create_shader(kind)?;
            gl.shader_source(shader, &format!("{header}{src}"));
            gl.compile_shader(shader);
            if !gl.get_shader_compile_status(shader) {
                return Err(format!(
                    "shader compilation failed: {}",
                    gl.get_shader_info_log(shader)
                ));
            }
            gl.attach_shader(program, shader);
            shaders.push(shader);
        }
        gl.link_program(program);
        for shader in shaders {
            gl.detach_shader(program, shader);
            gl.delete_shader(shader);
        }
        if !gl.get_program_link_status(program) {
            return Err(format!(
                "shader linking failed: {}",
                gl.get_program_info_log(program)
            ));
        }
        Ok(program)
    }
}
