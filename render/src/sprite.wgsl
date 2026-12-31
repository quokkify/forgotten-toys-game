// `Sampling` in Rust.
const UPRIGHT = 1u;
const DETAILED = 2u;

@group(0) @binding(0) var page: texture_2d<f32>;
@group(0) @binding(1) var linear: sampler;

struct Vertex {
    @builtin(position) position: vec4f,
    // In pixels of the page.
    @location(0) texel: vec2f,
    @location(1) tint: vec4f,
    @location(2) @interpolate(flat, either) sampling: u32,
    // The corners of what is drawn of the page.
    @location(3) @interpolate(flat, either) ends: vec4f,
}

@vertex
fn vertex(
    @builtin(vertex_index) index: u32,
    @location(0) upper: vec4f,
    @location(1) lower: vec4f,
    @location(2) section: vec4f,
    @location(3) tint: vec4f,
    @location(4) sampling: u32,
) -> Vertex {
    // The corners come clockwise and are drawn as a strip: 0, 1, 3, 2.
    let right = (index & 1u) == 1u;
    let bottom = index >= 2u;
    let ends = select(upper, lower.zwxy, bottom);
    let position = select(ends.xy, ends.zw, right);
    let part = vec2f(f32(right), f32(bottom));

    var out: Vertex;
    out.position = vec4f(position, 0.0, 1.0);
    out.texel = mix(section.xy, section.zw, part);
    out.tint = vec4f(tint.rgb * tint.a, tint.a);
    out.sampling = sampling;
    out.ends = section;
    return out;
}

@fragment
fn fragment(in: Vertex) -> @location(0) vec4f {
    let t = in.texel;
    // The way on the page for one pixel to the right and one down the screen.
    let right = dpdx(t);
    let down = dpdy(t);
    if in.sampling == DETAILED {
        return detailed(t, max(length(right), length(down)), in.ends) * in.tint;
    }
    // Whole pixels of the page, as if there were no filter.
    let sharp = floor(t) + 0.5;
    // The same, but where two pixels of the page meet, they are blended over the width of one
    // pixel of the screen. `w` is that width in pixels of the page. A plain nearest filter would
    // leave ragged edges that crawl as the floor turns, a plain linear one would blur it.
    let seam = floor(t + 0.5);
    let w = max(sqrt(right * right + down * down), vec2f(1e-4));
    let smoothed = seam + clamp((t - seam) / w, vec2f(-0.5), vec2f(0.5));
    return pick(select(smoothed, sharp, in.sampling == UPRIGHT), 0.0, in.ends) * in.tint;
}

// `r` is how many pixels of the page there are in one of the screen.
fn detailed(t: vec2f, r: f32, ends: vec4f) -> vec4f {
    // One sample from the level with pixels as large as those of the screen would be blurred as
    // soon as the two do not match. So these are four, about half a pixel of the screen apart,
    // from the level with pixels half as large.
    let level = max(log2(r) - 1.0, 0.0);
    // Two samples that are exactly one pixel of a level apart cancel out its finest pattern, which
    // would shimmer otherwise. Between two levels, the finer one is the one to look after.
    let part = fract(level);
    let apart = exp2(floor(level)) * (1.0 + part * part);
    // Pixels of the same size need no filter.
    let d = 0.5 * apart * clamp(3.0 * (r - 1.0), 0.0, 1.0);
    let sum = pick(t + vec2f(-d, -d), level, ends)
        + pick(t + vec2f(d, -d), level, ends)
        + pick(t + vec2f(-d, d), level, ends)
        + pick(t + vec2f(d, d), level, ends);
    return sum / 4.0;
}

fn pick(texel: vec2f, level: f32, ends: vec4f) -> vec4f {
    // The middle of a pixel at the edge of a turned sprite can be a little outside of it.
    let inside = clamp(texel, ends.xy + 0.5, ends.zw - 0.5);
    return textureSampleLevel(page, linear, inside / vec2f(textureDimensions(page)), level);
}
