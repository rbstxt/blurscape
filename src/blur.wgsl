// Every pass works on premultiplied RGBA. Object space is the pixel grid of
// the tight render; p.org is the object-space position of the output corner.
struct Params {
    org: vec2f,      // gather: output origin in object space
    center: vec2f,   // gather: fixed point in object space
    size: vec2f,     // gather: object size
    dir: vec2f,      // line: tap step, gauss: axis, field: angle direction
    amount: f32,     // zoom strength / spin radians / field length / sigma / weight / dither
    boost: f32,      // prep: highlight gain
    taps: i32,
    mode: i32,
    offset: vec2i,   // prep: where the object lands in the destination
    y0: u32,         // first row of this dispatch
    smooth_: u32,
}

@group(0) @binding(0) var<uniform> p: Params;
@group(0) @binding(1) var src: texture_2d<f32>;
@group(0) @binding(2) var samp: sampler;
@group(0) @binding(3) var dst: texture_storage_2d<rgba16float, write>;
@group(0) @binding(4) var acc: texture_2d<f32>;
@group(0) @binding(5) var<storage, read_write> pixels: array<u32>;

const PI = 3.14159265358979;

@compute @workgroup_size(8, 8)
fn prep(@builtin(global_invocation_id) gid: vec3u) {
    let id = vec2i(gid.xy) + vec2i(0, i32(p.y0));
    let q = id - p.offset;
    var c = vec4f(0.0);
    if (all(q >= vec2i(0)) && all(q < vec2i(textureDimensions(src)))) {
        c = textureLoad(src, q, 0);
        if (p.boost > 0.0) {
            let luma = dot(c.rgb, vec3f(0.299, 0.587, 0.114));
            c = vec4f(c.rgb * (1.0 + p.boost * smoothstep(0.6, 1.0, luma)), c.a);
        }
        c = vec4f(c.rgb * c.a, c.a);
    }
    textureStore(dst, id, c);
}

// Evenly spaced taps along a direction: one stage of a factored box filter.
@compute @workgroup_size(8, 8)
fn line(@builtin(global_invocation_id) gid: vec3u) {
    let id = vec2i(gid.xy) + vec2i(0, i32(p.y0));
    let inv = 1.0 / vec2f(textureDimensions(src));
    let pos = vec2f(id) + 0.5 - p.dir * (f32(p.taps - 1) * 0.5);
    var sum = vec4f(0.0);
    for (var k = 0; k < p.taps; k++) {
        sum += textureSampleLevel(src, samp, (pos + p.dir * f32(k)) * inv, 0.0);
    }
    textureStore(dst, id, sum / f32(p.taps));
}

@compute @workgroup_size(8, 8)
fn gauss(@builtin(global_invocation_id) gid: vec3u) {
    let id = vec2i(gid.xy) + vec2i(0, i32(p.y0));
    let inv = 1.0 / vec2f(textureDimensions(src));
    var sum = vec4f(0.0);
    var total = 0.0;
    for (var k = -p.taps; k <= p.taps; k++) {
        let x = f32(k) / p.amount;
        let w = exp(-0.5 * x * x);
        sum += textureSampleLevel(src, samp, (vec2f(id) + 0.5 + p.dir * f32(k)) * inv, 0.0) * w;
        total += w;
    }
    textureStore(dst, id, sum / total);
}

fn field(q: vec2f) -> vec2f {
    let d = q - p.center;
    let r = d / max(length(d), 1e-6);
    let t = vec2f(-r.y, r.x);
    switch p.mode {
        case 2: { return r; }
        case 3: { return t; }
        case 4: { return normalize(r + 0.9 * t + vec2f(1e-9, 0.0)); }
        default: {
            let lambda = max(p.size.x, p.size.y) / 4.0;
            let phase = 2.0 * PI * dot(q, p.dir) / lambda;
            return normalize(p.dir + vec2f(-p.dir.y, p.dir.x) * 0.8 * sin(phase));
        }
    }
}

// mode 0 zoom, 1 spin, 2 radial, 3 tangential, 4 swirl, 5 wave.
// src carries a one pixel transparent border, hence the +1 below.
@compute @workgroup_size(8, 8)
fn gather(@builtin(global_invocation_id) gid: vec3u) {
    let id = vec2i(gid.xy) + vec2i(0, i32(p.y0));
    let inv = 1.0 / vec2f(textureDimensions(src));
    let q = vec2f(id) + 0.5 + p.org;
    let d = q - p.center;
    var f = vec2f(0.0);
    if (p.mode >= 2) { f = field(q); }
    var sum = vec4f(0.0);
    var total = 0.0;
    for (var k = 0; k < p.taps; k++) {
        let t = f32(k) / f32(p.taps - 1);
        var s: vec2f;
        var w = 1.0;
        if (p.mode == 0) {
            s = p.center + d / (1.0 + p.amount * t);
            if (p.smooth_ == 1u) { let c = cos(t * PI * 0.5); w = c * c; }
        } else {
            if (p.smooth_ == 1u) { w = 1.0 - abs(2.0 * t - 1.0); }
            if (p.mode == 1) {
                let a = p.amount * (t - 0.5);
                let c = cos(a);
                let n = sin(a);
                s = p.center + vec2f(c * d.x - n * d.y, n * d.x + c * d.y);
            } else {
                s = q + f * (p.amount * (t - 0.5));
            }
        }
        sum += textureSampleLevel(src, samp, (s + 1.0) * inv, 0.0) * w;
        total += w;
    }
    textureStore(dst, id, sum / max(total, 1e-6));
}

@compute @workgroup_size(8, 8)
fn accumulate(@builtin(global_invocation_id) gid: vec3u) {
    let id = vec2i(gid.xy) + vec2i(0, i32(p.y0));
    textureStore(dst, id, textureLoad(acc, id, 0) + textureLoad(src, id, 0) * p.amount);
}

// Bayer 8x8 rank by bit interleaving, centred on zero.
fn bayer(id: vec2u) -> f32 {
    let x = id.x & 7u;
    let y = id.y & 7u;
    let q = x ^ y;
    let v = ((q & 1u) << 5u) | ((y & 1u) << 4u) | ((q & 2u) << 2u)
          | ((y & 2u) << 1u) | ((q & 4u) >> 1u) | ((y & 4u) >> 2u);
    return f32(v) / 64.0 - 0.5;
}

@compute @workgroup_size(8, 8)
fn finish(@builtin(global_invocation_id) gid: vec3u) {
    let id = vec2u(gid.x, gid.y + p.y0);
    let dim = textureDimensions(src);
    if (any(id >= dim)) { return; }
    let c = textureLoad(src, vec2i(id), 0);
    var rgb = vec3f(0.0);
    if (c.a > 1e-6) { rgb = clamp(c.rgb / c.a, vec3f(0.0), vec3f(1.0)) * 255.0; }
    rgb += bayer(id) * 2.0 * p.amount;
    pixels[id.y * dim.x + id.x] = pack4x8unorm(vec4f(rgb / 255.0, c.a));
}
