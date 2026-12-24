// WebGL (3.3): the objects and calls of WebGL 1 and 2 on the natives
// __c_gl (numbers only) and __c_glx, behind which the cognet-gl crate draws.
// It is put together when a page first asks for it. prelude.js calls this
// once.
globalThis.__c_webgl = (nat, page) => {
  "use strict";
  const { ID, Event, DOMException, dispatchEvent, isPicture } = page;
  let built = null;
  const build = () => (built ||= make());

  function make() {
    const gl = nat.gl, glx = nat.glx, ops = new Map(glx("names").map((n, i) => [n, i]));
    // Names and numbers, sixteen to the digit.
    const table = (t) => { const w = t.trim().split(/\s+/), o = {}; for (let i = 0; i < w.length; i += 2) o[w[i]] = parseInt(w[i + 1], 16); return o; };
    const ONE = table(`DEPTH_BUFFER_BIT 100 STENCIL_BUFFER_BIT 400 COLOR_BUFFER_BIT 4000 POINTS 0 LINES 1 LINE_LOOP 2 LINE_STRIP 3 TRIANGLES 4 TRIANGLE_STRIP 5 TRIANGLE_FAN 6 ZERO 0 ONE 1 SRC_COLOR 300 ONE_MINUS_SRC_COLOR 301 SRC_ALPHA 302 ONE_MINUS_SRC_ALPHA 303 DST_ALPHA 304 ONE_MINUS_DST_ALPHA 305 DST_COLOR 306 ONE_MINUS_DST_COLOR 307 SRC_ALPHA_SATURATE 308
      FUNC_ADD 8006 BLEND_EQUATION 8009 BLEND_EQUATION_RGB 8009 BLEND_EQUATION_ALPHA 883d FUNC_SUBTRACT 800a FUNC_REVERSE_SUBTRACT 800b BLEND_DST_RGB 80c8 BLEND_SRC_RGB 80c9 BLEND_DST_ALPHA 80ca BLEND_SRC_ALPHA 80cb CONSTANT_COLOR 8001 ONE_MINUS_CONSTANT_COLOR 8002 CONSTANT_ALPHA 8003 ONE_MINUS_CONSTANT_ALPHA 8004 BLEND_COLOR 8005
      ARRAY_BUFFER 8892 ELEMENT_ARRAY_BUFFER 8893 ARRAY_BUFFER_BINDING 8894 ELEMENT_ARRAY_BUFFER_BINDING 8895 STREAM_DRAW 88e0 STATIC_DRAW 88e4 DYNAMIC_DRAW 88e8 BUFFER_SIZE 8764 BUFFER_USAGE 8765 CURRENT_VERTEX_ATTRIB 8626 FRONT 404 BACK 405 FRONT_AND_BACK 408 TEXTURE_2D de1 CULL_FACE b44 BLEND be2 DITHER bd0 STENCIL_TEST b90 DEPTH_TEST b71 SCISSOR_TEST c11 POLYGON_OFFSET_FILL 8037 SAMPLE_ALPHA_TO_COVERAGE 809e SAMPLE_COVERAGE 80a0
      NO_ERROR 0 INVALID_ENUM 500 INVALID_VALUE 501 INVALID_OPERATION 502 OUT_OF_MEMORY 505 CW 900 CCW 901 LINE_WIDTH b21 ALIASED_POINT_SIZE_RANGE 846d ALIASED_LINE_WIDTH_RANGE 846e CULL_FACE_MODE b45 FRONT_FACE b46 DEPTH_RANGE b70 DEPTH_WRITEMASK b72 DEPTH_CLEAR_VALUE b73 DEPTH_FUNC b74 STENCIL_CLEAR_VALUE b91 STENCIL_FUNC b92 STENCIL_FAIL b94 STENCIL_PASS_DEPTH_FAIL b95 STENCIL_PASS_DEPTH_PASS b96 STENCIL_REF b97 STENCIL_VALUE_MASK b93 STENCIL_WRITEMASK b98
      STENCIL_BACK_FUNC 8800 STENCIL_BACK_FAIL 8801 STENCIL_BACK_PASS_DEPTH_FAIL 8802 STENCIL_BACK_PASS_DEPTH_PASS 8803 STENCIL_BACK_REF 8ca3 STENCIL_BACK_VALUE_MASK 8ca4 STENCIL_BACK_WRITEMASK 8ca5 VIEWPORT ba2 SCISSOR_BOX c10 COLOR_CLEAR_VALUE c22 COLOR_WRITEMASK c23 UNPACK_ALIGNMENT cf5 PACK_ALIGNMENT d05 MAX_TEXTURE_SIZE d33 MAX_VIEWPORT_DIMS d3a SUBPIXEL_BITS d50 RED_BITS d52 GREEN_BITS d53 BLUE_BITS d54 ALPHA_BITS d55 DEPTH_BITS d56 STENCIL_BITS d57 POLYGON_OFFSET_UNITS 2a00 POLYGON_OFFSET_FACTOR 8038
      TEXTURE_BINDING_2D 8069 SAMPLE_BUFFERS 80a8 SAMPLES 80a9 SAMPLE_COVERAGE_VALUE 80aa SAMPLE_COVERAGE_INVERT 80ab COMPRESSED_TEXTURE_FORMATS 86a3 DONT_CARE 1100 FASTEST 1101 NICEST 1102 GENERATE_MIPMAP_HINT 8192 BYTE 1400 UNSIGNED_BYTE 1401 SHORT 1402 UNSIGNED_SHORT 1403 INT 1404 UNSIGNED_INT 1405 FLOAT 1406 DEPTH_COMPONENT 1902 ALPHA 1906 RGB 1907 RGBA 1908 LUMINANCE 1909 LUMINANCE_ALPHA 190a UNSIGNED_SHORT_4_4_4_4 8033 UNSIGNED_SHORT_5_5_5_1 8034 UNSIGNED_SHORT_5_6_5 8363
      FRAGMENT_SHADER 8b30 VERTEX_SHADER 8b31 MAX_VERTEX_ATTRIBS 8869 MAX_VERTEX_UNIFORM_VECTORS 8dfb MAX_VARYING_VECTORS 8dfc MAX_COMBINED_TEXTURE_IMAGE_UNITS 8b4d MAX_VERTEX_TEXTURE_IMAGE_UNITS 8b4c MAX_TEXTURE_IMAGE_UNITS 8872 MAX_FRAGMENT_UNIFORM_VECTORS 8dfd SHADER_TYPE 8b4f DELETE_STATUS 8b80 LINK_STATUS 8b82 VALIDATE_STATUS 8b83 ATTACHED_SHADERS 8b85 ACTIVE_UNIFORMS 8b86 ACTIVE_ATTRIBUTES 8b89 SHADING_LANGUAGE_VERSION 8b8c CURRENT_PROGRAM 8b8d
      NEVER 200 LESS 201 EQUAL 202 LEQUAL 203 GREATER 204 NOTEQUAL 205 GEQUAL 206 ALWAYS 207 KEEP 1e00 REPLACE 1e01 INCR 1e02 DECR 1e03 INVERT 150a INCR_WRAP 8507 DECR_WRAP 8508 VENDOR 1f00 RENDERER 1f01 VERSION 1f02 NEAREST 2600 LINEAR 2601 NEAREST_MIPMAP_NEAREST 2700 LINEAR_MIPMAP_NEAREST 2701 NEAREST_MIPMAP_LINEAR 2702 LINEAR_MIPMAP_LINEAR 2703 TEXTURE_MAG_FILTER 2800 TEXTURE_MIN_FILTER 2801 TEXTURE_WRAP_S 2802 TEXTURE_WRAP_T 2803 TEXTURE 1702
      TEXTURE_CUBE_MAP 8513 TEXTURE_BINDING_CUBE_MAP 8514 TEXTURE_CUBE_MAP_POSITIVE_X 8515 TEXTURE_CUBE_MAP_NEGATIVE_X 8516 TEXTURE_CUBE_MAP_POSITIVE_Y 8517 TEXTURE_CUBE_MAP_NEGATIVE_Y 8518 TEXTURE_CUBE_MAP_POSITIVE_Z 8519 TEXTURE_CUBE_MAP_NEGATIVE_Z 851a MAX_CUBE_MAP_TEXTURE_SIZE 851c ${Array.from({ length: 32 }, (_, i) => `TEXTURE${i} ${(0x84c0 + i).toString(16)}`).join(" ")} ACTIVE_TEXTURE 84e0 REPEAT 2901 CLAMP_TO_EDGE 812f MIRRORED_REPEAT 8370
      FLOAT_VEC2 8b50 FLOAT_VEC3 8b51 FLOAT_VEC4 8b52 INT_VEC2 8b53 INT_VEC3 8b54 INT_VEC4 8b55 BOOL 8b56 BOOL_VEC2 8b57 BOOL_VEC3 8b58 BOOL_VEC4 8b59 FLOAT_MAT2 8b5a FLOAT_MAT3 8b5b FLOAT_MAT4 8b5c SAMPLER_2D 8b5e SAMPLER_CUBE 8b60 VERTEX_ATTRIB_ARRAY_ENABLED 8622 VERTEX_ATTRIB_ARRAY_SIZE 8623 VERTEX_ATTRIB_ARRAY_STRIDE 8624 VERTEX_ATTRIB_ARRAY_TYPE 8625 VERTEX_ATTRIB_ARRAY_NORMALIZED 886a VERTEX_ATTRIB_ARRAY_POINTER 8645 VERTEX_ATTRIB_ARRAY_BUFFER_BINDING 889f
      IMPLEMENTATION_COLOR_READ_TYPE 8b9a IMPLEMENTATION_COLOR_READ_FORMAT 8b9b COMPILE_STATUS 8b81 LOW_FLOAT 8df0 MEDIUM_FLOAT 8df1 HIGH_FLOAT 8df2 LOW_INT 8df3 MEDIUM_INT 8df4 HIGH_INT 8df5 FRAMEBUFFER 8d40 RENDERBUFFER 8d41 RGBA4 8056 RGB5_A1 8057 RGB565 8d62 DEPTH_COMPONENT16 81a5 STENCIL_INDEX8 8d48 DEPTH_STENCIL 84f9 RENDERBUFFER_WIDTH 8d42 RENDERBUFFER_HEIGHT 8d43 RENDERBUFFER_INTERNAL_FORMAT 8d44 RENDERBUFFER_RED_SIZE 8d50 RENDERBUFFER_GREEN_SIZE 8d51 RENDERBUFFER_BLUE_SIZE 8d52 RENDERBUFFER_ALPHA_SIZE 8d53 RENDERBUFFER_DEPTH_SIZE 8d54 RENDERBUFFER_STENCIL_SIZE 8d55
      FRAMEBUFFER_ATTACHMENT_OBJECT_TYPE 8cd0 FRAMEBUFFER_ATTACHMENT_OBJECT_NAME 8cd1 FRAMEBUFFER_ATTACHMENT_TEXTURE_LEVEL 8cd2 FRAMEBUFFER_ATTACHMENT_TEXTURE_CUBE_MAP_FACE 8cd3 COLOR_ATTACHMENT0 8ce0 DEPTH_ATTACHMENT 8d00 STENCIL_ATTACHMENT 8d20 DEPTH_STENCIL_ATTACHMENT 821a NONE 0 FRAMEBUFFER_COMPLETE 8cd5 FRAMEBUFFER_INCOMPLETE_ATTACHMENT 8cd6 FRAMEBUFFER_INCOMPLETE_MISSING_ATTACHMENT 8cd7 FRAMEBUFFER_INCOMPLETE_DIMENSIONS 8cd9 FRAMEBUFFER_UNSUPPORTED 8cdd FRAMEBUFFER_BINDING 8ca6 RENDERBUFFER_BINDING 8ca7 MAX_RENDERBUFFER_SIZE 84e8 INVALID_FRAMEBUFFER_OPERATION 506
      UNPACK_FLIP_Y_WEBGL 9240 UNPACK_PREMULTIPLY_ALPHA_WEBGL 9241 CONTEXT_LOST_WEBGL 9242 UNPACK_COLORSPACE_CONVERSION_WEBGL 9243 BROWSER_DEFAULT_WEBGL 9244`);
    const TWO = table(`READ_BUFFER c02 UNPACK_ROW_LENGTH cf2 UNPACK_SKIP_ROWS cf3 UNPACK_SKIP_PIXELS cf4 PACK_ROW_LENGTH d02 PACK_SKIP_ROWS d03 PACK_SKIP_PIXELS d04 COLOR 1800 DEPTH 1801 STENCIL 1802 RED 1903 RGB8 8051 RGBA8 8058 RGB10_A2 8059 TEXTURE_BINDING_3D 806a UNPACK_SKIP_IMAGES 806d UNPACK_IMAGE_HEIGHT 806e TEXTURE_3D 806f TEXTURE_WRAP_R 8072 MAX_3D_TEXTURE_SIZE 8073 UNSIGNED_INT_2_10_10_10_REV 8368 MAX_ELEMENTS_VERTICES 80e8 MAX_ELEMENTS_INDICES 80e9
      TEXTURE_MIN_LOD 813a TEXTURE_MAX_LOD 813b TEXTURE_BASE_LEVEL 813c TEXTURE_MAX_LEVEL 813d MIN 8007 MAX 8008 DEPTH_COMPONENT24 81a6 MAX_TEXTURE_LOD_BIAS 84fd TEXTURE_COMPARE_MODE 884c TEXTURE_COMPARE_FUNC 884d CURRENT_QUERY 8865 QUERY_RESULT 8866 QUERY_RESULT_AVAILABLE 8867 STREAM_READ 88e1 STREAM_COPY 88e2 STATIC_READ 88e5 STATIC_COPY 88e6 DYNAMIC_READ 88e9 DYNAMIC_COPY 88ea MAX_DRAW_BUFFERS 8824 ${Array.from({ length: 16 }, (_, i) => `DRAW_BUFFER${i} ${(0x8825 + i).toString(16)}`).join(" ")}
      MAX_FRAGMENT_UNIFORM_COMPONENTS 8b49 MAX_VERTEX_UNIFORM_COMPONENTS 8b4a SAMPLER_3D 8b5f SAMPLER_2D_SHADOW 8b62 FRAGMENT_SHADER_DERIVATIVE_HINT 8b8b PIXEL_PACK_BUFFER 88eb PIXEL_UNPACK_BUFFER 88ec PIXEL_PACK_BUFFER_BINDING 88ed PIXEL_UNPACK_BUFFER_BINDING 88ef FLOAT_MAT2x3 8b65 FLOAT_MAT2x4 8b66 FLOAT_MAT3x2 8b67 FLOAT_MAT3x4 8b68 FLOAT_MAT4x2 8b69 FLOAT_MAT4x3 8b6a SRGB 8c40 SRGB8 8c41 SRGB8_ALPHA8 8c43 COMPARE_REF_TO_TEXTURE 884e RGBA32F 8814 RGB32F 8815 RGBA16F 881a RGB16F 881b VERTEX_ATTRIB_ARRAY_INTEGER 88fd MAX_ARRAY_TEXTURE_LAYERS 88ff MIN_PROGRAM_TEXEL_OFFSET 8904 MAX_PROGRAM_TEXEL_OFFSET 8905 MAX_VARYING_COMPONENTS 8b4b
      TEXTURE_2D_ARRAY 8c1a TEXTURE_BINDING_2D_ARRAY 8c1d R11F_G11F_B10F 8c3a UNSIGNED_INT_10F_11F_11F_REV 8c3b RGB9_E5 8c3d UNSIGNED_INT_5_9_9_9_REV 8c3e TRANSFORM_FEEDBACK_BUFFER_MODE 8c7f MAX_TRANSFORM_FEEDBACK_SEPARATE_COMPONENTS 8c80 TRANSFORM_FEEDBACK_VARYINGS 8c83 TRANSFORM_FEEDBACK_BUFFER_START 8c84 TRANSFORM_FEEDBACK_BUFFER_SIZE 8c85 TRANSFORM_FEEDBACK_PRIMITIVES_WRITTEN 8c88 RASTERIZER_DISCARD 8c89 MAX_TRANSFORM_FEEDBACK_INTERLEAVED_COMPONENTS 8c8a MAX_TRANSFORM_FEEDBACK_SEPARATE_ATTRIBS 8c8b INTERLEAVED_ATTRIBS 8c8c SEPARATE_ATTRIBS 8c8d TRANSFORM_FEEDBACK_BUFFER 8c8e TRANSFORM_FEEDBACK_BUFFER_BINDING 8c8f
      RGBA32UI 8d70 RGB32UI 8d71 RGBA16UI 8d76 RGB16UI 8d77 RGBA8UI 8d7c RGB8UI 8d7d RGBA32I 8d82 RGB32I 8d83 RGBA16I 8d88 RGB16I 8d89 RGBA8I 8d8e RGB8I 8d8f RED_INTEGER 8d94 RGB_INTEGER 8d98 RGBA_INTEGER 8d99 SAMPLER_2D_ARRAY 8dc1 SAMPLER_2D_ARRAY_SHADOW 8dc4 SAMPLER_CUBE_SHADOW 8dc5 UNSIGNED_INT_VEC2 8dc6 UNSIGNED_INT_VEC3 8dc7 UNSIGNED_INT_VEC4 8dc8 INT_SAMPLER_2D 8dca INT_SAMPLER_3D 8dcb INT_SAMPLER_CUBE 8dcc INT_SAMPLER_2D_ARRAY 8dcf UNSIGNED_INT_SAMPLER_2D 8dd2 UNSIGNED_INT_SAMPLER_3D 8dd3 UNSIGNED_INT_SAMPLER_CUBE 8dd4 UNSIGNED_INT_SAMPLER_2D_ARRAY 8dd7
      DEPTH_COMPONENT32F 8cac DEPTH32F_STENCIL8 8cad FLOAT_32_UNSIGNED_INT_24_8_REV 8dad FRAMEBUFFER_ATTACHMENT_COLOR_ENCODING 8210 FRAMEBUFFER_ATTACHMENT_COMPONENT_TYPE 8211 FRAMEBUFFER_ATTACHMENT_RED_SIZE 8212 FRAMEBUFFER_ATTACHMENT_GREEN_SIZE 8213 FRAMEBUFFER_ATTACHMENT_BLUE_SIZE 8214 FRAMEBUFFER_ATTACHMENT_ALPHA_SIZE 8215 FRAMEBUFFER_ATTACHMENT_DEPTH_SIZE 8216 FRAMEBUFFER_ATTACHMENT_STENCIL_SIZE 8217 FRAMEBUFFER_DEFAULT 8218 UNSIGNED_INT_24_8 84fa DEPTH24_STENCIL8 88f0 UNSIGNED_NORMALIZED 8c17 DRAW_FRAMEBUFFER_BINDING 8ca6 READ_FRAMEBUFFER 8ca8 DRAW_FRAMEBUFFER 8ca9 READ_FRAMEBUFFER_BINDING 8caa RENDERBUFFER_SAMPLES 8cab
      FRAMEBUFFER_ATTACHMENT_TEXTURE_LAYER 8cd4 MAX_COLOR_ATTACHMENTS 8cdf ${Array.from({ length: 15 }, (_, i) => `COLOR_ATTACHMENT${i + 1} ${(0x8ce1 + i).toString(16)}`).join(" ")} FRAMEBUFFER_INCOMPLETE_MULTISAMPLE 8d56 MAX_SAMPLES 8d57 HALF_FLOAT 140b RG 8227 RG_INTEGER 8228 R8 8229 RG8 822b R16F 822d R32F 822e RG16F 822f RG32F 8230 R8I 8231 R8UI 8232 R16I 8233 R16UI 8234 R32I 8235 R32UI 8236 RG8I 8237 RG8UI 8238 RG16I 8239 RG16UI 823a RG32I 823b RG32UI 823c VERTEX_ARRAY_BINDING 85b5 R8_SNORM 8f94 RG8_SNORM 8f95 RGB8_SNORM 8f96 RGBA8_SNORM 8f97 SIGNED_NORMALIZED 8f9c
      COPY_READ_BUFFER 8f36 COPY_WRITE_BUFFER 8f37 COPY_READ_BUFFER_BINDING 8f36 COPY_WRITE_BUFFER_BINDING 8f37 UNIFORM_BUFFER 8a11 UNIFORM_BUFFER_BINDING 8a28 UNIFORM_BUFFER_START 8a29 UNIFORM_BUFFER_SIZE 8a2a MAX_VERTEX_UNIFORM_BLOCKS 8a2b MAX_FRAGMENT_UNIFORM_BLOCKS 8a2d MAX_COMBINED_UNIFORM_BLOCKS 8a2e MAX_UNIFORM_BUFFER_BINDINGS 8a2f MAX_UNIFORM_BLOCK_SIZE 8a30 MAX_COMBINED_VERTEX_UNIFORM_COMPONENTS 8a31 MAX_COMBINED_FRAGMENT_UNIFORM_COMPONENTS 8a33 UNIFORM_BUFFER_OFFSET_ALIGNMENT 8a34 ACTIVE_UNIFORM_BLOCKS 8a36 UNIFORM_TYPE 8a37 UNIFORM_SIZE 8a38 UNIFORM_BLOCK_INDEX 8a3a UNIFORM_OFFSET 8a3b UNIFORM_ARRAY_STRIDE 8a3c UNIFORM_MATRIX_STRIDE 8a3d UNIFORM_IS_ROW_MAJOR 8a3e UNIFORM_BLOCK_BINDING 8a3f UNIFORM_BLOCK_DATA_SIZE 8a40 UNIFORM_BLOCK_ACTIVE_UNIFORMS 8a42 UNIFORM_BLOCK_ACTIVE_UNIFORM_INDICES 8a43 UNIFORM_BLOCK_REFERENCED_BY_VERTEX_SHADER 8a44 UNIFORM_BLOCK_REFERENCED_BY_FRAGMENT_SHADER 8a46 INVALID_INDEX ffffffff
      MAX_VERTEX_OUTPUT_COMPONENTS 9122 MAX_FRAGMENT_INPUT_COMPONENTS 9125 MAX_SERVER_WAIT_TIMEOUT 9111 OBJECT_TYPE 9112 SYNC_CONDITION 9113 SYNC_STATUS 9114 SYNC_FLAGS 9115 SYNC_FENCE 9116 SYNC_GPU_COMMANDS_COMPLETE 9117 UNSIGNALED 9118 SIGNALED 9119 ALREADY_SIGNALED 911a TIMEOUT_EXPIRED 911b CONDITION_SATISFIED 911c WAIT_FAILED 911d SYNC_FLUSH_COMMANDS_BIT 1 VERTEX_ATTRIB_ARRAY_DIVISOR 88fe ANY_SAMPLES_PASSED 8c2f ANY_SAMPLES_PASSED_CONSERVATIVE 8d6a SAMPLER_BINDING 8919 RGB10_A2UI 906f INT_2_10_10_10_REV 8d9f TRANSFORM_FEEDBACK 8e22 TRANSFORM_FEEDBACK_PAUSED 8e23 TRANSFORM_FEEDBACK_ACTIVE 8e24 TRANSFORM_FEEDBACK_BINDING 8e25 TEXTURE_IMMUTABLE_FORMAT 912f TEXTURE_IMMUTABLE_LEVELS 82df MAX_ELEMENT_INDEX 8d6b MAX_CLIENT_WAIT_TIMEOUT_WEBGL 9247`);
    TWO.TIMEOUT_IGNORED = -1;

    // Things that only the browser makes. `N` is its number in cognet-gl.
    const N = Symbol(), OF = Symbol(), KEY = Symbol();
    const thing = (name) => ({ [name]: class { constructor(k) { if (k !== KEY) throw new TypeError("Illegal constructor"); } get [Symbol.toStringTag]() { return name; } } })[name];
    const kinds = {};
    for (const n of ["Buffer", "Texture", "Framebuffer", "Renderbuffer", "Shader", "Program", "UniformLocation", "ActiveInfo", "ShaderPrecisionFormat", "Sampler", "Query", "Sync", "TransformFeedback", "VertexArrayObject"]) kinds[n] = thing("WebGL" + n);
    const given = (kind, c, n, more) => { const o = new kinds[kind](KEY); Object.defineProperties(o, { [N]: { value: n, writable: true }, [OF]: { value: c } }); if (more) Object.assign(o[N], more); return o; };

    const S = Symbol();
    const begun = (c, k, canvas, id, o, two) => {
        if (k !== KEY) throw new TypeError("Illegal constructor");
        c[S] = { id, o, two, things: new Map(), bound: new Map(), units: new Map(), unit: 0, program: null, array: null, on: {}, shaders: new Map(), queries: new Map(), lost: false };
        Object.defineProperty(c, "canvas", { value: canvas, enumerable: true });
    };
    const call = (c, op, ...a) => gl(c[S].id, ops.get(op), ...a);
    const fail = (c, e) => call(c, "fail", e);
    const num = (o) => (o ? o[N] : 0);
    // Whether it may be used here: of this context, and not deleted.
    const mine = (c, o) => { if (o === null || o === undefined) return true; if (o[OF] !== c) { fail(c, 0x502); return false; } return true; };
    const need = (o, C, what) => { if (!(o instanceof C)) throw new TypeError(`${what} is not a ${C.name}`); };
    const viewOf = (d) => (d instanceof ArrayBuffer || (typeof SharedArrayBuffer === "function" && d instanceof SharedArrayBuffer) ? new Uint8Array(d) : new Uint8Array(d.buffer, d.byteOffset, d.byteLength));
    // `from` and `count` of a typed array's elements.
    const piece = (d, from = 0, count = 0) => { const s = d.BYTES_PER_ELEMENT || 1, v = viewOf(d); return from || count ? v.subarray(from * s, count ? (from + count) * s : undefined) : v; };
    const floats = (v) => (v instanceof Float32Array ? v : new Float32Array(v)), ints = (v) => (v instanceof Int32Array ? v : new Int32Array(v)), uints = (v) => (v instanceof Uint32Array ? v : new Uint32Array(v));

    const methods = {
      getContextAttributes() { return { ...this[S].o }; },
      isContextLost() { return this[S].lost || !!call(this, "tired"); },
      getError() { return call(this, "getError"); },
      finish() {}, flush() {}, hint() {}, validateProgram() {}, sampleCoverage() {},
      activeTexture(t) { this[S].unit = t - 0x84c0; call(this, "activeTexture", t); },
      attachShader(p, s) { if (!mine(this, p) || !mine(this, s)) return; const l = p.shaders ||= []; if (l.includes(s) || l.some((x) => x.kind === s.kind)) return fail(this, 0x502); l.push(s); call(this, "attachShader", p[N], s[N]); },
      detachShader(p, s) { const l = p.shaders || [], i = l.indexOf(s); if (i < 0) return fail(this, 0x502); l.splice(i, 1); call(this, "detachShader", p[N], s[N]); },
      getAttachedShaders(p) { return [...(p.shaders || [])]; },
      bindAttribLocation(p, i, name) { glx("bindAttrib", this[S].id, p[N], i, String(name)); },
      bindBuffer(t, b) { if (!mine(this, b)) return; if (t === 0x8893) arrayOf(this).elements = b; else this[S].bound.set(t, b || null); call(this, "bindBuffer", t, num(b)); },
      bindFramebuffer(t, f) { if (!mine(this, f)) return; if (t !== 0x8ca8) this[S].bound.set("draw", f || null); if (t !== 0x8ca9) this[S].bound.set("read", f || null); call(this, "bindFramebuffer", t, num(f)); },
      bindRenderbuffer(t, r) { if (!mine(this, r)) return; if (r) r.used = true; this[S].bound.set(t, r || null); call(this, "bindRenderbuffer", t, num(r)); },
      bindTexture(t, x) { if (!mine(this, x)) return; this[S].units.set(this[S].unit + ":" + t, x || null); if (x) x.target ??= t; call(this, "bindTexture", t, num(x)); },
      blendColor(...v) { call(this, "blendColor", ...v); },
      blendEquation(m) { call(this, "blendEquationSeparate", m, m); },
      blendEquationSeparate(a, b) { call(this, "blendEquationSeparate", a, b); },
      blendFunc(a, b) { call(this, "blendFuncSeparate", a, b, a, b); },
      blendFuncSeparate(a, b, c, d) { call(this, "blendFuncSeparate", a, b, c, d); },
      bufferData(t, d, usage, from, count) {
        if (d === null || d === undefined) return fail(this, 0x501);
        const b = t === 0x8893 ? arrayOf(this).elements : this[S].bound.get(t);
        if (b) b.usage = usage;
        if (typeof d === "number") { if (d < 0) return fail(this, 0x501); glx("bufferData", this[S].id, t, d, null); } else glx("bufferData", this[S].id, t, 0, piece(d, from, count));
      },
      bufferSubData(t, at, d, from, count) { if (at < 0) return fail(this, 0x501); glx("bufferPart", this[S].id, t, at, piece(d, from, count)); },
      checkFramebufferStatus(t) { return call(this, "checkFramebufferStatus", t); },
      clear(m) { call(this, "clear", m); },
      clearColor(r, g, b, a) { call(this, "clearColor", r, g, b, a); },
      clearDepth(d) { call(this, "clearDepth", d); },
      clearStencil(s) { call(this, "clearStencil", s); },
      colorMask(r, g, b, a) { call(this, "colorMask", !!r, !!g, !!b, !!a); },
      compileShader(s) { if (mine(this, s)) call(this, "compileShader", s[N]); },
      compressedTexImage2D() { fail(this, 0x500); }, compressedTexSubImage2D() { fail(this, 0x500); },
      copyTexImage2D(t, level, f, x, y, w, h) { call(this, "copyTexImage2D", t, level, f, x, y, w, h); },
      copyTexSubImage2D(t, level, dx, dy, x, y, w, h) { call(this, "copyTexSubImage", t, level, dx, dy, 0, x, y, w, h); },
      createShader(k) { const n = call(this, "createShader", k); return n ? Object.assign(keep(this, "Shader", n), { kind: k }) : null; },
      cullFace(m) { call(this, "cullFace", m); },
      depthFunc(f) { call(this, "depthFunc", f); },
      depthMask(m) { call(this, "depthMask", !!m); },
      depthRange(a, b) { call(this, "depthRange", a, b); },
      enable(c) { call(this, "enable", c, true); },
      disable(c) { call(this, "enable", c, false); },
      isEnabled(c) { return !!call(this, "isEnabled", c); },
      enableVertexAttribArray(i) { call(this, "enableVertexAttribArray", i, true); },
      disableVertexAttribArray(i) { call(this, "enableVertexAttribArray", i, false); },
      drawArrays(m, first, count) { call(this, "drawArrays", m, first, count, 1); },
      drawElements(m, count, type, at) { call(this, "drawElements", m, count, type, at, 1); },
      framebufferRenderbuffer(t, a, _, r) { if (mine(this, r)) call(this, "attach", t, a, false, num(r), 0, 0, 0); },
      framebufferTexture2D(t, a, side, x, level) { if (mine(this, x)) call(this, "attach", t, a, true, num(x), level, side, 0); },
      frontFace(m) { call(this, "frontFace", m); },
      generateMipmap(t) { call(this, "generateMipmap", t); },
      getActiveAttrib(p, i) { const a = glx("attribs", this[S].id, p[N]); return i * 3 < a.length ? info(this, a.slice(i * 3, i * 3 + 3)) : fail(this, 0x501) || null; },
      getActiveUniform(p, i) { const u = uniforms(this, p)[i]; return u ? info(this, [u.name, u.size, u.type]) : fail(this, 0x501) || null; },
      getAttribLocation(p, n) { return glx("attribLocation", this[S].id, p[N], String(n)); },
      getUniformLocation(p, n) { if (!mine(this, p)) return null; const i = glx("location", this[S].id, p[N], String(n)); return i < 0 ? null : Object.assign(given("UniformLocation", this, i), { p, links: p.links }); },
      getBufferParameter(t, w) { const b = t === 0x8893 ? arrayOf(this).elements : this[S].bound.get(t); return w === 0x8764 ? call(this, "bufferSize", t) : (b && b.usage) || 0x88e4; },
      getFramebufferAttachmentParameter(t, a, w) {
        const get = (i) => call(this, "attached", t, a, i), kind = get(0);
        if (w === 0x8cd0) return kind === 1 ? 0x8d41 : kind === 2 ? 0x1702 : 0;
        if (w === 0x8cd1) return this[S].things.get(get(1)) || null;
        return w === 0x8cd2 ? get(2) : w === 0x8cd3 ? get(3) && 0x8515 + get(3) : w === 0x8cd4 ? get(4) : w === 0x8210 ? 0x2601 : w === 0x8211 ? 0x8c17 : 8;
      },
      getProgramInfoLog(p) { return glx("programLog", this[S].id, p[N]); },
      getShaderInfoLog(s) { return glx("shaderLog", this[S].id, s[N]); },
      getShaderSource(s) { return glx("source", this[S].id, s[N]); },
      shaderSource(s, t) { if (mine(this, s)) glx("setSource", this[S].id, s[N], String(t)); },
      getProgramParameter(p, w) {
        switch (w) {
          case 0x8b80: return !!p.gone; case 0x8b82: return !!call(this, "programGood", p[N]); case 0x8b83: return true;
          case 0x8b85: return (p.shaders || []).length; case 0x8b89: return glx("attribs", this[S].id, p[N]).length / 3; case 0x8b86: return uniforms(this, p).length;
          case 0x8a36: return glx("blocks", this[S].id, p[N]).length / 5; case 0x8c83: return (p.sent || []).length; case 0x8c7f: return 0x8c8c;
          default: fail(this, 0x500); return null;
        }
      },
      getShaderParameter(s, w) { return w === 0x8b81 ? !!call(this, "shaderGood", s[N]) : w === 0x8b4f ? s.kind : w === 0x8b80 ? !!s.gone : (fail(this, 0x500), null); },
      getShaderPrecisionFormat(_, k) { const f = k < 0x8df3; return Object.assign(given("ShaderPrecisionFormat", this, 0), f ? { rangeMin: 127, rangeMax: 127, precision: 23 } : { rangeMin: 31, rangeMax: 30, precision: 0 }); },
      getRenderbufferParameter(_, w) { return call(this, "renderbufferState", w); },
      getTexParameter(t, w) { return call(this, "getTexParameter", t, w); },
      getUniform(p, l) {
        const { type } = uniforms(this, p).at === undefined ? {} : uniformAt(this, p, l), v = new Uint32Array(glx("getUniform", this[S].id, p[N], l[N]));
        const n = v.length, f = new Float32Array(v.buffer), i = new Int32Array(v.buffer);
        if (type === 0x8b56) return !!v[0];
        if (type >= 0x8b57 && type <= 0x8b59) return Array.from(v, Boolean);
        const a = type === 0x1406 || (type >= 0x8b50 && type <= 0x8b52) || (type >= 0x8b5a && type <= 0x8b5c) || (type >= 0x8b65 && type <= 0x8b6a) ? f : type === 0x1405 || (type >= 0x8dc6 && type <= 0x8dc8) ? v : i;
        return n === 1 ? a[0] : a;
      },
      getVertexAttrib(i, w) {
        if (w === 0x8626) return this[S].on[i] || new Float32Array([0, 0, 0, 1]);
        const k = { 0x8622: 0, 0x889f: 1, 0x8623: 2, 0x8625: 3, 0x886a: 4, 0x8624: 5, 0x88fd: 7, 0x88fe: 8 }[w], v = call(this, "attribState", i, k);
        return k === 1 ? this[S].things.get(v) || null : k === 0 || k === 4 || k === 7 ? !!v : v;
      },
      getVertexAttribOffset(i) { return call(this, "attribState", i, 6); },
      linkProgram(p) { if (!mine(this, p)) return; p.links = (p.links || 0) + 1; p.uniforms = null; call(this, "linkProgram", p[N]); },
      lineWidth(w) { call(this, "lineWidth", w); },
      pixelStorei(k, v) { call(this, "pixelStore", k, v); },
      polygonOffset(a, b) { call(this, "polygonOffset", a, b); },
      readPixels(x, y, w, h, f, t, d, from) {
        if (typeof d === "number") return glx("readToBuffer", this[S].id, x, y, w, h, f, t, d);
        if (!d) return fail(this, 0x501);
        const v = piece(d, from), b = glx("readPixels", this[S].id, x, y, w, h, f, t, v.length, v);
        if (b) v.set(b);
      },
      renderbufferStorage(_, f, w, h) { call(this, "renderbufferStorage", f, 1, w, h); },
      scissor(x, y, w, h) { call(this, "scissor", x, y, w, h); },
      viewport(x, y, w, h) { call(this, "viewport", x, y, w, h); },
      stencilFunc(f, r, m) { call(this, "stencilFuncSeparate", 0x408, f, r, m); },
      stencilFuncSeparate(s, f, r, m) { call(this, "stencilFuncSeparate", s, f, r, m); },
      stencilMask(m) { call(this, "stencilMaskSeparate", 0x408, m); },
      stencilMaskSeparate(s, m) { call(this, "stencilMaskSeparate", s, m); },
      stencilOp(a, b, c) { call(this, "stencilOpSeparate", 0x408, a, b, c); },
      stencilOpSeparate(s, a, b, c) { call(this, "stencilOpSeparate", s, a, b, c); },
      texParameteri(t, k, v) { call(this, "texParameter", t, k, v); },
      texParameterf(t, k, v) { call(this, "texParameter", t, k, v); },
      texImage2D(t, level, inner, ...a) {
        if (a.length <= 3) { const [f, ty, src] = a; return picture(this, src, (w, h, src) => glx("texSource", this[S].id, t, level, inner, w, h, 1, f, ty, ...src)); }
        const [w, h, , f, ty, d, from] = a;
        texImage(this, t, level, inner, w, h, 1, f, ty, d, from);
      },
      texSubImage2D(t, level, x, y, ...a) {
        if (a.length <= 3) { const [f, ty, src] = a; return picture(this, src, (w, h, src) => glx("texPartSource", this[S].id, t, level, x, y, 0, w, h, 1, f, ty, ...src)); }
        const [w, h, f, ty, d, from] = a;
        texPart(this, t, level, x, y, 0, w, h, 1, f, ty, d, from);
      },
      useProgram(p) { if (!mine(this, p)) return; this[S].program = p || null; call(this, "useProgram", num(p)); },
      vertexAttribPointer(i, size, t, normal, stride, at) { call(this, "vertexAttribPointer", i, size, t, !!normal, stride, at, false); },
      getSupportedExtensions() { return Object.keys(extensions).filter((k) => available(this, k)); },
      getExtension(name) {
        const k = Object.keys(extensions).find((k) => k.toLowerCase() === String(name).toLowerCase());
        if (!k || !available(this, k)) return null;
        return this[S].on["ext" + k] ||= extensions[k][1](this);
      },
      getParameter(w) { return parameter(this, w); },
    };
    const arrayOf = (c) => c[S].array || (c[S].noArray ||= { elements: null });
    const keep = (c, kind, n) => { const o = given(kind, c, n); c[S].things.set(n, o); return o; };
    const info = (c, [name, size, type]) => Object.assign(given("ActiveInfo", c, 0), { name, size, type });
    const uniforms = (c, p) => {
      if (p.uniforms) return p.uniforms;
      const flat = glx("uniforms", c[S].id, p[N]), all = [];
      for (let i = 0; i + 7 < flat.length; i += 8) { const [name, size, type, block, offset, step, lines, rows] = flat.slice(i, i + 8); all.push({ name: size > 1 || flat[i + 1] === -1 ? name + "[0]" : name, size: Math.max(size, 1), type, block, offset, step, lines, rows }); }
      return p.uniforms = all;
    };
    const uniformAt = (c, p, l) => { let i = l[N]; for (const u of uniforms(c, p)) { if (u.block >= 0) continue; if (i < u.size) return u; i -= u.size; } return {}; };
    // The pixels of an image, a canvas …
    function picture(c, src, f) {
      if (src === null || src === undefined) return fail(c, 0x501);
      const p = isPicture(src);
      if (!p) throw new TypeError("This is no picture WebGL can use");
      if (p.wait) return;
      if (p.dirty) throw new DOMException("The picture is from another site", "SecurityError");
      try { f(p.width, p.height, p.source); } finally { p.done(); }
    }
    const unpackBuffer = (c) => c[S].bound.get(0x88ec);
    function texImage(c, t, level, inner, w, h, d, f, ty, data, from) {
      if (typeof data === "number" && unpackBuffer(c)) return glx("texBuffer", c[S].id, t, level, inner, w, h, d, f, ty, data);
      glx("texImage", c[S].id, t, level, inner, w, h, d, f, ty, data ? piece(data, from) : null);
    }
    function texPart(c, t, level, x, y, z, w, h, d, f, ty, data, from) {
      if (typeof data === "number" && unpackBuffer(c)) return glx("texPartBuffer", c[S].id, t, level, x, y, z, w, h, d, f, ty, data);
      if (!data) return fail(c, 0x501);
      glx("texPart", c[S].id, t, level, x, y, z, w, h, d, f, ty, piece(data, from));
    }
    for (const [kind, name] of [["Buffer"], ["Texture"], ["Framebuffer"], ["Renderbuffer"], ["Program"], ["Sampler"], ["VertexArrayObject", "VertexArray"]].map(([a, b]) => [a, b || a])) {
      methods["create" + name] = function () { return keep(this, kind, call(this, "create" + name)); };
      methods["delete" + name] = function (o) {
        if (!o || !mine(this, o) || o.gone) return;
        o.gone = true;
        for (const m of [this[S].bound, this[S].units]) for (const [k, v] of m) if (v === o) m.set(k, null);
        if (this[S].array === o) this[S].array = null;
        call(this, "delete" + name, o[N]);
      };
      methods["is" + name] = function (o) { return o instanceof kinds[kind] && o[OF] === this && !o.gone; };
    }
    methods.deleteShader = function (s) { if (s && mine(this, s)) s.gone = true; };
    methods.isShader = function (o) { return o instanceof kinds.Shader && o[OF] === this && !o.gone; };
    // uniform1f … uniform4iv, and the matrices.
    const setting = (l, c) => { if (l === null || l === undefined) return false; need(l, kinds.UniformLocation, "The location"); if (l[OF] !== c || l.p !== c[S].program || l.links !== l.p.links) { fail(c, 0x502); return false; } return true; };
    const f1 = ops.get("uniform1f"), f2 = ops.get("uniform2f"), f3 = ops.get("uniform3f"), f4 = ops.get("uniform4f");
    methods.uniform1f = function (l, x) { if (setting(l, this)) gl(this[S].id, f1, l[N], x); };
    methods.uniform2f = function (l, x, y) { if (setting(l, this)) gl(this[S].id, f2, l[N], x, y); };
    methods.uniform3f = function (l, x, y, z) { if (setting(l, this)) gl(this[S].id, f3, l[N], x, y, z); };
    methods.uniform4f = function (l, x, y, z, w) { if (setting(l, this)) gl(this[S].id, f4, l[N], x, y, z, w); };
    for (let n = 1; n <= 4; n++) {
      methods[`uniform${n}i`] = function (l, ...v) { if (setting(l, this)) call(this, `uniform${n}i`, l[N], ...v.map(Number)); };
      methods[`uniform${n}fv`] = function (l, v, from, count) { if (setting(l, this)) glx("uniform", this[S].id, l[N], n, false, -1, piece(floats(v), from, count)); };
      methods[`uniform${n}iv`] = function (l, v, from, count) { if (setting(l, this)) glx("uniform", this[S].id, l[N], n, true, -1, piece(ints(v), from, count)); };
      methods[`vertexAttrib${n}f`] = function (i, ...v) { const a = [v[0], n > 1 ? v[1] : 0, n > 2 ? v[2] : 0, n > 3 ? v[3] : 1]; this[S].on[i] = new Float32Array(a); call(this, "vertexAttrib4f", i, ...a, false); };
      methods[`vertexAttrib${n}fv`] = function (i, v) { this[`vertexAttrib${n}f`](i, ...v); };
    }
    const matrix = (n) => function (l, rows, v, from, count) { if (setting(l, this)) glx("uniform", this[S].id, l[N], n, false, rows ? 1 : 0, piece(floats(v), from, count)); };
    methods.uniformMatrix2fv = matrix(4); methods.uniformMatrix3fv = matrix(9); methods.uniformMatrix4fv = matrix(16);

    const more = {
      copyBufferSubData(a, b, from, to, n) { call(this, "copyBufferSubData", a, b, from, to, n); },
      getBufferSubData(t, at, d, from, count) { const v = piece(d, from, count), b = glx("readBuffer", this[S].id, t, at, v.length); if (b) v.set(b); },
      bindBufferBase(t, i, b) { this.bindBufferRange(t, i, b, 0, 0); },
      bindBufferRange(t, i, b, from, n) { if (!mine(this, b)) return; this[S].bound.set(t, b || null); this[S].bound.set(t + ":" + i, { b, from, n }); call(this, "bindBufferRange", t, i, num(b), from, n); },
      getIndexedParameter(w, i) { const r = this[S].bound.get((w < 0x8b00 ? 0x8a11 : 0x8c8e) + ":" + i); return w === 0x8a28 || w === 0x8c8f ? (r ? r.b : null) : r ? (w & 1 ? r.from : r.n) : 0; },
      blitFramebuffer(...a) { call(this, "blitFramebuffer", ...a); },
      framebufferTextureLayer(t, a, x, level, layer) { if (mine(this, x)) call(this, "attach", t, a, true, num(x), level, 0, layer); },
      invalidateFramebuffer() {}, invalidateSubFramebuffer() {},
      readBuffer(b) { call(this, "readBuffer", b); },
      getInternalformatParameter(_, f, w) { return w === 0x80a9 ? new Int32Array([4]) : null; },
      renderbufferStorageMultisample(_, n, f, w, h) { call(this, "renderbufferStorage", f, n, w, h); },
      texStorage2D(t, n, f, w, h) { call(this, "texStorage", t, n, f, w, h, 1); },
      texStorage3D(t, n, f, w, h, d) { call(this, "texStorage", t, n, f, w, h, d); },
      texImage2D(t, level, inner, ...a) {
        // With a size, and then a picture.
        if (a.length === 6 && a[5] && typeof a[5] === "object" && !ArrayBuffer.isView(a[5])) return methods.texImage2D.call(this, t, level, inner, a[3], a[4], a[5]);
        return methods.texImage2D.call(this, t, level, inner, ...a);
      },
      texSubImage2D(t, level, x, y, ...a) {
        if (a.length === 5 && a[4] && typeof a[4] === "object" && !ArrayBuffer.isView(a[4])) return methods.texSubImage2D.call(this, t, level, x, y, a[2], a[3], a[4]);
        return methods.texSubImage2D.call(this, t, level, x, y, ...a);
      },
      texImage3D(t, level, inner, w, h, d, _, f, ty, data, from) { if (data && typeof data === "object" && !ArrayBuffer.isView(data)) return picture(this, data, (w2, h2, src) => glx("texSource", this[S].id, t, level, inner, w, h, d, f, ty, ...src)); texImage(this, t, level, inner, w, h, d, f, ty, data, from); },
      texSubImage3D(t, level, x, y, z, w, h, d, f, ty, data, from) { if (data && typeof data === "object" && !ArrayBuffer.isView(data)) return picture(this, data, (w2, h2, src) => glx("texPartSource", this[S].id, t, level, x, y, z, w, h, d, f, ty, ...src)); texPart(this, t, level, x, y, z, w, h, d, f, ty, data, from); },
      copyTexSubImage3D(t, level, dx, dy, dz, x, y, w, h) { call(this, "copyTexSubImage", t, level, dx, dy, dz, x, y, w, h); },
      compressedTexImage3D() { fail(this, 0x500); }, compressedTexSubImage3D() { fail(this, 0x500); },
      getFragDataLocation(p, n) { return glx("output", this[S].id, p[N], String(n)); },
      vertexAttribIPointer(i, size, t, stride, at) { call(this, "vertexAttribPointer", i, size, t, false, stride, at, true); },
      vertexAttribI4i(i, x, y, z, w) { this[S].on[i] = new Int32Array([x, y, z, w]); call(this, "vertexAttrib4f", i, x, y, z, w, true); },
      vertexAttribI4ui(i, x, y, z, w) { this[S].on[i] = new Uint32Array([x, y, z, w]); call(this, "vertexAttrib4f", i, x, y, z, w, true); },
      vertexAttribI4iv(i, v) { this.vertexAttribI4i(i, ...v); }, vertexAttribI4uiv(i, v) { this.vertexAttribI4ui(i, ...v); },
      vertexAttribDivisor(i, d) { call(this, "vertexAttribDivisor", i, d); },
      drawArraysInstanced(m, first, count, n) { call(this, "drawArrays", m, first, count, n); },
      drawElementsInstanced(m, count, type, at, n) { call(this, "drawElements", m, count, type, at, n); },
      drawRangeElements(m, _a, _b, count, type, at) { call(this, "drawElements", m, count, type, at, 1); },
      drawBuffers(l) { l = Array.from(l); if (!this[S].bound.get("draw")) return; for (let i = 0; i < 8; i++) call(this, "drawBuffer", i, l[i] || 0); },
      clearBufferfv(b, i, v, from = 0) { call(this, "clearBuffer", i, b === 0x1801 ? 2 : 0, v[from], v[from + 1] || 0, v[from + 2] || 0, v[from + 3] || 0); },
      clearBufferiv(b, i, v, from = 0) { call(this, "clearBuffer", i, b === 0x1802 ? 3 : 1, v[from], v[from + 1] || 0, v[from + 2] || 0, v[from + 3] || 0); },
      clearBufferuiv(b, i, v, from = 0) { call(this, "clearBuffer", i, 1, v[from], v[from + 1], v[from + 2], v[from + 3]); },
      clearBufferfi(_, i, d, s) { call(this, "clearBuffer", i, 4, d, s, 0, 0); },
      createQuery() { return Object.assign(given("Query", this, 0), { result: 0 }); }, deleteQuery(q) { if (q) q.gone = true; }, isQuery(q) { return q instanceof kinds.Query && !q.gone; },
      beginQuery(t, q) { this[S].queries.set(t, q); call(this, "anyDrawn"); },
      endQuery(t) { const q = this[S].queries.get(t); if (q) q.result = call(this, "anyDrawn"); this[S].queries.delete(t); },
      getQuery(t) { return this[S].queries.get(t) || null; },
      getQueryParameter(q, w) { return w === 0x8867 ? true : q.result; },
      bindSampler(u, s) { if (mine(this, s)) { this[S].units.set(u + ":sampler", s || null); call(this, "bindSampler", u, num(s)); } },
      samplerParameteri(s, k, v) { call(this, "samplerParameter", s[N], k, v); }, samplerParameterf(s, k, v) { call(this, "samplerParameter", s[N], k, v); },
      getSamplerParameter(s, k) { return call(this, "getSamplerParameter", s[N], k); },
      fenceSync() { return given("Sync", this, 0); }, isSync(s) { return s instanceof kinds.Sync && !s.gone; }, deleteSync(s) { if (s) s.gone = true; }, clientWaitSync() { return 0x911a; }, waitSync() {},
      getSyncParameter(_, w) { return { 0x9112: 0x9116, 0x9113: 0x9117, 0x9114: 0x9119, 0x9115: 0 }[w]; },
      createTransformFeedback() { return given("TransformFeedback", this, 0); }, deleteTransformFeedback(t) { if (t) t.gone = true; }, isTransformFeedback(t) { return t instanceof kinds.TransformFeedback && !t.gone; }, bindTransformFeedback() {},
      beginTransformFeedback() { fail(this, 0x502); }, endTransformFeedback() {}, pauseTransformFeedback() {}, resumeTransformFeedback() {}, transformFeedbackVaryings(p, l) { p.sent = Array.from(l); }, getTransformFeedbackVarying() { return null; },
      bindVertexArray(a) { if (!mine(this, a)) return; this[S].array = a || null; if (a) a.elements ??= null; call(this, "bindVertexArray", num(a)); },
      getUniformIndices(p, l) { const all = uniforms(this, p).map((u) => u.name); return Array.from(l, (n) => { const i = all.findIndex((x) => x === n || x === n + "[0]"); return i < 0 ? 0xffffffff : i; }); },
      getActiveUniforms(p, l, w) { const all = uniforms(this, p); return Array.from(l, (i) => { const u = all[i]; return { 0x8a37: u.type, 0x8a38: u.size, 0x8a3a: u.block, 0x8a3b: u.offset, 0x8a3c: u.step, 0x8a3d: u.lines, 0x8a3e: !!u.rows }[w]; }); },
      getUniformBlockIndex(p, n) { const b = glx("blocks", this[S].id, p[N]); for (let i = 0; i < b.length; i += 5) if (b[i] === String(n) || b[i] === n + "[0]") return i / 5; return 0xffffffff; },
      getActiveUniformBlockName(p, i) { return glx("blocks", this[S].id, p[N])[i * 5] ?? null; },
      getActiveUniformBlockParameter(p, i, w) {
        const b = glx("blocks", this[S].id, p[N]).slice(i * 5, i * 5 + 5), all = uniforms(this, p).flatMap((u, k) => (u.block === i ? [k] : []));
        return { 0x8a3f: b[4], 0x8a40: b[1], 0x8a42: all.length, 0x8a43: new Uint32Array(all), 0x8a44: b[2], 0x8a46: b[3] }[w];
      },
      uniformBlockBinding(p, i, b) { call(this, "uniformBlockBinding", p[N], i, b); },
    };
    for (let n = 1; n <= 4; n++) {
      more[`uniform${n}ui`] = function (l, ...v) { if (setting(l, this)) call(this, `uniform${n}i`, l[N], ...v.map(Number)); };
      more[`uniform${n}uiv`] = function (l, v, from, count) { if (setting(l, this)) glx("uniform", this[S].id, l[N], n, true, -1, piece(uints(v), from, count)); };
    }
    for (const [a, b] of [[2, 3], [2, 4], [3, 2], [3, 4], [4, 2], [4, 3]]) more[`uniformMatrix${a}x${b}fv`] = matrix(a * b);
    for (const k of ["createSampler", "deleteSampler", "isSampler", "createVertexArray", "deleteVertexArray", "isVertexArray"]) { more[k] = methods[k]; delete methods[k]; }

    const renamed = (c, o) => { const e = {}; for (const [k, f] of Object.entries(o)) e[k] = typeof f === "function" ? (...a) => f.apply(c, a) : f; return e; };
    // For which version (1, 2 or both), and what there is.
    const extensions = {
      ANGLE_instanced_arrays: [1, (c) => renamed(c, { VERTEX_ATTRIB_ARRAY_DIVISOR_ANGLE: 0x88fe, drawArraysInstancedANGLE: more.drawArraysInstanced, drawElementsInstancedANGLE: more.drawElementsInstanced, vertexAttribDivisorANGLE: more.vertexAttribDivisor })],
      OES_vertex_array_object: [1, (c) => renamed(c, { VERTEX_ARRAY_BINDING_OES: 0x85b5, createVertexArrayOES: more.createVertexArray, deleteVertexArrayOES: more.deleteVertexArray, isVertexArrayOES: more.isVertexArray, bindVertexArrayOES: more.bindVertexArray })],
      WEBGL_draw_buffers: [1, (c) => renamed(c, { MAX_COLOR_ATTACHMENTS_WEBGL: 0x8cdf, MAX_DRAW_BUFFERS_WEBGL: 0x8824, ...Object.fromEntries(Array.from({ length: 16 }, (_, i) => [[`COLOR_ATTACHMENT${i}_WEBGL`, 0x8ce0 + i], [`DRAW_BUFFER${i}_WEBGL`, 0x8825 + i]]).flat()), drawBuffersWEBGL: more.drawBuffers })],
      OES_element_index_uint: [1, () => ({})], OES_standard_derivatives: [1, () => ({ FRAGMENT_SHADER_DERIVATIVE_HINT_OES: 0x8b8b })], EXT_shader_texture_lod: [1, () => ({})], EXT_frag_depth: [1, () => ({})],
      EXT_blend_minmax: [1, () => ({ MIN_EXT: 0x8007, MAX_EXT: 0x8008 })], EXT_sRGB: [1, () => ({ SRGB_EXT: 0x8c40, SRGB_ALPHA_EXT: 0x8c42, SRGB8_ALPHA8_EXT: 0x8c43, FRAMEBUFFER_ATTACHMENT_COLOR_ENCODING_EXT: 0x8210 })],
      WEBGL_depth_texture: [1, () => ({ UNSIGNED_INT_24_8_WEBGL: 0x84fa })], OES_texture_float: [1, () => ({})], OES_texture_half_float: [1, () => ({ HALF_FLOAT_OES: 0x8d61 })], WEBGL_color_buffer_float: [1, () => ({ RGBA32F_EXT: 0x8814, FRAMEBUFFER_ATTACHMENT_COMPONENT_TYPE_EXT: 0x8211, UNSIGNED_NORMALIZED_EXT: 0x8c17 })],
      OES_texture_half_float_linear: [1, () => ({})], OES_texture_float_linear: [3, () => ({})], EXT_color_buffer_half_float: [3, () => ({ RGBA16F_EXT: 0x881a, RGB16F_EXT: 0x881b, FRAMEBUFFER_ATTACHMENT_COMPONENT_TYPE_EXT: 0x8211, UNSIGNED_NORMALIZED_EXT: 0x8c17 })],
      EXT_color_buffer_float: [2, () => ({})], EXT_float_blend: [3, () => ({})], EXT_texture_filter_anisotropic: [3, () => ({ TEXTURE_MAX_ANISOTROPY_EXT: 0x84fe, MAX_TEXTURE_MAX_ANISOTROPY_EXT: 0x84ff })],
      WEBGL_debug_renderer_info: [3, () => ({ UNMASKED_VENDOR_WEBGL: 0x9245, UNMASKED_RENDERER_WEBGL: 0x9246 })],
      WEBGL_debug_shaders: [3, (c) => renamed(c, { getTranslatedShaderSource: methods.getShaderSource })],
      WEBGL_lose_context: [3, (c) => ({
        loseContext() { if (c[S].lost) return; c[S].lost = true; page.later(() => dispatchEvent(c.canvas, new Event("webglcontextlost", { cancelable: true }))); },
        restoreContext() { if (!c[S].lost) return; c[S].lost = false; page.later(() => dispatchEvent(c.canvas, new Event("webglcontextrestored"))); },
      })],
    };
    const available = (c, k) => !!(extensions[k][0] & (c[S].two ? 2 : 1));

    const limits = { 0xd33: 8192, 0x851c: 8192, 0x84e8: 8192, 0x8869: 16, 0x8dfb: 1024, 0x8dfc: 16, 0x8b4d: 32, 0x8b4c: 16, 0x8872: 16, 0x8dfd: 1024, 0xd50: 8, 0x84ff: 16, 0x8073: 2048, 0x88ff: 2048, 0x8824: 8, 0x8cdf: 8, 0x8d57: 4, 0x8b49: 4096, 0x8b4a: 4096, 0x8b4b: 64, 0x9122: 64, 0x9125: 64, 0x8a2b: 12, 0x8a2d: 12, 0x8a2e: 24, 0x8a2f: 24, 0x8a30: 65536, 0x8a31: 53248, 0x8a33: 53248, 0x8a34: 256, 0x80e8: 1048576, 0x80e9: 1048576, 0x8d6b: 4294967294, 0x84fd: 16, 0x8904: -8, 0x8905: 7, 0x8c8a: 64, 0x8c8b: 4, 0x8c80: 4, 0x9111: 0, 0x9247: 0 };
    function parameter(c, w) {
      const s = c[S], many = (n, A) => A.from({ length: n }, (_, i) => call(c, "state", w, i));
      if (w in limits) return limits[w];
      switch (w) {
        case 0xba2: case 0xc10: return many(4, Int32Array);
        case 0xb70: return many(2, Float32Array);
        case 0xc22: case 0x8005: return many(4, Float32Array);
        case 0xc23: return many(4, Array).map(Boolean);
        case 0xb72: case 0x9240: case 0x9241: return !!call(c, "state", w, 0);
        case 0xd3a: return new Int32Array([8192, 8192]);
        case 0x846d: return new Float32Array([1, 1024]);
        case 0x846e: return new Float32Array([1, 1]);
        case 0x86a3: return new Uint32Array(0);
        case 0x1f00: return "WebKit"; case 0x1f01: return "WebKit WebGL"; case 0x9245: return "Cognet"; case 0x9246: return "Cognet, drawn by the processor";
        case 0x1f02: return s.two ? "WebGL 2.0 (Cognet)" : "WebGL 1.0 (Cognet)";
        case 0x8b8c: return s.two ? "WebGL GLSL ES 3.00 (Cognet)" : "WebGL GLSL ES 1.0 (Cognet)";
        case 0x8894: return s.bound.get(0x8892) || null; case 0x8895: return arrayOf(c).elements;
        case 0x8f36: case 0x8f37: return s.bound.get(w) || null; case 0x8a28: return s.bound.get(0x8a11) || null; case 0x88ed: return s.bound.get(0x88eb) || null; case 0x88ef: return s.bound.get(0x88ec) || null;
        case 0x8069: return s.units.get(s.unit + ":3553") || null; case 0x8514: return s.units.get(s.unit + ":34067") || null; case 0x806a: return s.units.get(s.unit + ":32879") || null; case 0x8c1d: return s.units.get(s.unit + ":35866") || null; case 0x8919: return s.units.get(s.unit + ":sampler") || null;
        case 0x8ca6: return s.bound.get("draw") || null; case 0x8caa: return s.bound.get("read") || null; case 0x8ca7: return s.bound.get(0x8d41) || null;
        case 0x8b8d: return s.program; case 0x85b5: return s.array; case 0x8e25: return null;
        case 0x80a8: return call(c, "state", 0x80a9, 0) ? 1 : 0; case 0x80aa: return 1; case 0x80ab: return false; case 0x8192: case 0x8b8b: return 0x1100; case 0x9243: return 0x9244;
        case 0xd52: case 0xd53: case 0xd54: return 8; case 0xd55: return s.o.alpha ? 8 : 0; case 0xd56: return s.o.depth ? 24 : 0; case 0xd57: return s.o.stencil ? 8 : 0;
        case 0x8b9a: return 0x1401; case 0x8b9b: return 0x1908;
        case 0xb44: case 0xbe2: case 0xbd0: case 0xb90: case 0xb71: case 0xc11: case 0x8037: case 0x809e: case 0x80a0: case 0x8c89: return !!call(c, "isEnabled", w);
      }
      const v = call(c, "state", w, 0);
      if (Number.isNaN(v)) { fail(c, 0x500); return null; }
      return v;
    }

    class WebGLRenderingContext { constructor(...a) { begun(this, ...a); } }
    class WebGL2RenderingContext { constructor(...a) { begun(this, ...a); } }
    const put = (C, o, enumerable) => { for (const [k, value] of Object.entries(o)) Object.defineProperty(C, k, typeof value === "function" ? { value, writable: true, configurable: true, enumerable: true } : { value, enumerable }); };
    for (const [C, constants, own] of [[WebGLRenderingContext, ONE, methods], [WebGL2RenderingContext, { ...ONE, ...TWO }, { ...methods, ...more }]]) {
      put(C, constants, true); put(C.prototype, constants, true); put(C.prototype, own);
      Object.defineProperties(C.prototype, {
        drawingBufferWidth: { get() { return Math.floor(glx("size", this[S].id) / 65536); }, enumerable: true, configurable: true }, drawingBufferHeight: { get() { return glx("size", this[S].id) % 65536; }, enumerable: true, configurable: true },
        drawingBufferColorSpace: { value: "srgb", writable: true, enumerable: true }, unpackColorSpace: { value: "srgb", writable: true, enumerable: true },
        [Symbol.toStringTag]: { value: C.name, configurable: true },
      });
    }
    return {
      begin(canvas, id, two, o = {}) {
        const on = (k, usual) => (o && o[k] !== undefined ? !!o[k] : usual);
        const a = { alpha: on("alpha", true), antialias: on("antialias", true), depth: on("depth", true), desynchronized: false, failIfMajorPerformanceCaveat: false, powerPreference: "default", premultipliedAlpha: on("premultipliedAlpha", true), preserveDrawingBuffer: on("preserveDrawingBuffer", false), stencil: on("stencil", false), xrCompatible: false };
        glx("new", id, two, a.alpha, a.depth, a.stencil, a.antialias, a.premultipliedAlpha, a.preserveDrawingBuffer);
        return new (two ? WebGL2RenderingContext : WebGLRenderingContext)(KEY, canvas, id, a, two);
      },
      api: { WebGLRenderingContext, WebGL2RenderingContext, ...Object.fromEntries(Object.entries(kinds).map(([k, C]) => ["WebGL" + k, C])) },
    };
  }

  const NAMES = ["WebGLRenderingContext", "WebGL2RenderingContext", ...["Buffer", "Texture", "Framebuffer", "Renderbuffer", "Shader", "Program", "UniformLocation", "ActiveInfo", "ShaderPrecisionFormat", "Sampler", "Query", "Sync", "TransformFeedback", "VertexArrayObject"].map((n) => "WebGL" + n)];
  return {
    names: NAMES,
    // Global names that make it all when they are looked at first.
    define(G) {
      for (const n of NAMES) Object.defineProperty(G, n, { get: () => { const value = build().api[n]; Object.defineProperty(G, n, { value, writable: true, configurable: true }); return value; }, set(value) { Object.defineProperty(G, n, { value, writable: true, configurable: true }); }, configurable: true });
      if (typeof G.WebGLContextEvent === "undefined") Object.defineProperty(G, "WebGLContextEvent", { value: class WebGLContextEvent extends Event { constructor(t, o) { super(t, o); this.statusMessage = (o && o.statusMessage) || ""; } }, writable: true, configurable: true });
    },
    // `getContext("webgl")`, if this is what is asked for.
    context(canvas, kind, o, { surface, S, N }) {
      const two = kind === "webgl2";
      if (!two && kind !== "webgl" && kind !== "experimental-webgl") return null;
      const id = surface(canvas), s = canvas[S], name = two ? "webgl2" : "webgl";
      if (!s.context) { s.kind = name; s.context = build().begin(canvas, id, two, o); }
      return s.kind === name ? s.context : null;
    },
  };
};
