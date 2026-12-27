struct Vertex {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
}
@vertex fn vs(@builtin(vertex_index) i: u32) -> Vertex {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return Vertex(vec4<f32>(uv * vec2<f32>(2., -2.) + vec2<f32>(-1., 1.), 0., 1.), uv);
}

@group(0) @binding(0) var desktop: texture_2d<f32>;
@fragment fn fs(v: Vertex) -> @location(0) vec4<f32> {
    let coords = vec2<i32>(v.uv * vec2<f32>(textureDimensions(desktop)));
    return textureLoad(desktop, coords, 0);
}
