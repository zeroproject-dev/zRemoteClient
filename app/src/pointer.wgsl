// A six-vertex quad over the same viewport and scissor as the RDP desktop.
struct Vertex {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
}
@group(0) @binding(0) var sprite: texture_2d<f32>;
@group(0) @binding(1) var<uniform> rect: vec4<f32>;

@vertex fn vs(@builtin(vertex_index) index: u32) -> Vertex {
    let corner = array<u32, 6>(0u, 1u, 2u, 2u, 1u, 3u)[index];
    let uv = vec2<f32>(f32(corner & 1u), f32(corner >> 1u));
    let p = rect.xy + uv * rect.zw;
    return Vertex(vec4<f32>(p * vec2<f32>(2., -2.) + vec2<f32>(-1., 1.), 0., 1.), uv);
}

@fragment fn fs(v: Vertex) -> @location(0) vec4<f32> {
    let pixel = vec2<i32>(v.uv * vec2<f32>(textureDimensions(sprite)));
    return textureLoad(sprite, pixel, 0);
}
