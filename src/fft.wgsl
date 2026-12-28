// Aperture convolution. Each vec4 holds two complex numbers, so one transform
// carries all four channels (the aperture is real, channels never mix).
struct Params {
    dims: vec2u,     // transform size
    n: u32,          // length along the active axis
    ns: u32,         // Stockham sub-transform size
    axis: u32,
    radix: u32,
    sign: f32,       // -1 forward, +1 inverse
    scale: f32,
    src_org: vec2i,  // load: tile origin in the source texture
    dst_org: vec2i,  // store: tile origin in the output texture
    lo: vec2i,       // store: valid range inside the tile
    hi: vec2i,
}

@group(0) @binding(0) var<uniform> p: Params;
@group(0) @binding(1) var<storage, read_write> a: array<vec4f>;
@group(0) @binding(2) var<storage, read_write> b: array<vec4f>;
@group(0) @binding(3) var src: texture_2d<f32>;
@group(0) @binding(4) var dst: texture_storage_2d<rgba16float, write>;

fn cmul(v: vec4f, w: vec2f) -> vec4f {
    return vec4f(v.x * w.x - v.y * w.y, v.x * w.y + v.y * w.x,
                 v.z * w.x - v.w * w.y, v.z * w.y + v.w * w.x);
}

fn at(line: u32, i: u32) -> u32 {
    if (p.axis == 0u) { return line * p.dims.x + i; }
    return i * p.dims.x + line;
}

@compute @workgroup_size(8, 8)
fn fft(@builtin(global_invocation_id) gid: vec3u) {
    let j = gid.x;
    let line = gid.y;
    let m = p.n / p.radix;
    let k = j % p.ns;
    let ang = p.sign * 6.283185307179586 * f32(k) / f32(p.ns * p.radix);
    let out = (j / p.ns) * p.ns * p.radix + k;
    let v0 = a[at(line, j)];
    let v1 = cmul(a[at(line, j + m)], vec2f(cos(ang), sin(ang)));
    if (p.radix == 2u) {
        b[at(line, out)] = v0 + v1;
        b[at(line, out + p.ns)] = v0 - v1;
        return;
    }
    let v2 = cmul(a[at(line, j + 2u * m)], vec2f(cos(2.0 * ang), sin(2.0 * ang)));
    let v3 = cmul(a[at(line, j + 3u * m)], vec2f(cos(3.0 * ang), sin(3.0 * ang)));
    let s0 = v0 + v2;
    let d0 = v0 - v2;
    let s1 = v1 + v3;
    let d1 = cmul(v1 - v3, vec2f(0.0, p.sign));
    b[at(line, out)] = s0 + s1;
    b[at(line, out + p.ns)] = d0 + d1;
    b[at(line, out + 2u * p.ns)] = s0 - s1;
    b[at(line, out + 3u * p.ns)] = d0 - d1;
}

@compute @workgroup_size(8, 8)
fn load(@builtin(global_invocation_id) gid: vec3u) {
    let q = vec2i(gid.xy) + p.src_org;
    var c = vec4f(0.0);
    if (all(q >= vec2i(0)) && all(q < vec2i(textureDimensions(src)))) {
        c = textureLoad(src, q, 0);
    }
    b[gid.y * p.dims.x + gid.x] = c;
}

// a: image spectrum (in place), b: aperture spectrum in .xy
@compute @workgroup_size(8, 8)
fn multiply(@builtin(global_invocation_id) gid: vec3u) {
    let i = gid.y * p.dims.x + gid.x;
    a[i] = cmul(a[i], b[i].xy * p.scale);
}

@compute @workgroup_size(8, 8)
fn store(@builtin(global_invocation_id) gid: vec3u) {
    let id = vec2i(gid.xy);
    if (any(id < p.lo) || any(id >= p.hi)) { return; }
    let q = id + p.dst_org;
    if (any(q < vec2i(0)) || any(q >= vec2i(textureDimensions(dst)))) { return; }
    textureStore(dst, q, max(a[gid.y * p.dims.x + gid.x], vec4f(0.0)));
}
