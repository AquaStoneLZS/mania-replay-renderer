// FFmpeg raw NV12: limited-range BT.601 luma, then interleaved U/V at
// half resolution. Each invocation owns a 4x2 tile (three packed words).
@group(0) @binding(0) var rgba: texture_2d<f32>;
@group(0) @binding(1) var<storage, read_write> nv12: array<u32>;

fn luma(rgb: vec3f) -> f32 {
    return (16.0 + 219.0 * dot(rgb, vec3f(0.299, 0.587, 0.114))) / 255.0;
}

fn chroma(rgb: vec3f) -> vec2f {
    let u = dot(rgb, vec3f(-0.168736, -0.331264, 0.5));
    let v = dot(rgb, vec3f(0.5, -0.418688, -0.081312));
    return (vec2f(128.0) + 224.0 * vec2f(u, v)) / 255.0;
}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3u) {
    let size = textureDimensions(rgba);
    let p = id.xy * vec2u(4, 2);
    if any(p >= size) { return; }
    let a = textureLoad(rgba, p, 0).rgb;
    let b = textureLoad(rgba, p + vec2u(1, 0), 0).rgb;
    let c = textureLoad(rgba, p + vec2u(2, 0), 0).rgb;
    let d = textureLoad(rgba, p + vec2u(3, 0), 0).rgb;
    let e = textureLoad(rgba, p + vec2u(0, 1), 0).rgb;
    let f = textureLoad(rgba, p + vec2u(1, 1), 0).rgb;
    let g = textureLoad(rgba, p + vec2u(2, 1), 0).rgb;
    let h = textureLoad(rgba, p + vec2u(3, 1), 0).rgb;
    let stride = size.x / 4u;
    let y = p.y * stride + id.x;
    nv12[y] = pack4x8unorm(vec4f(luma(a), luma(b), luma(c), luma(d)));
    nv12[y + stride] = pack4x8unorm(vec4f(luma(e), luma(f), luma(g), luma(h)));
    let left = chroma((a + b + e + f) * 0.25);
    let right = chroma((c + d + g + h) * 0.25);
    nv12[(size.y + id.y) * stride + id.x] = pack4x8unorm(vec4f(left, right));
}
