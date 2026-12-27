struct Vertex {
    @builtin(position) position: vec4<f32>,
    @location(0) offset: vec2<f32>,
}

@vertex fn vs(@builtin(vertex_index) vertex: u32, @builtin(instance_index) corner: u32) -> Vertex {
    let uv = vec2<f32>(f32((vertex << 1u) & 2u), f32(vertex & 2u));
    let center = vec2<f32>(1.0 - f32(corner & 1u), 1.0 - f32(corner >> 1u));
    return Vertex(vec4<f32>(uv * vec2<f32>(2., -2.) + vec2<f32>(-1., 1.), 0., 1.), uv - center);
}

@fragment fn fs(input: Vertex) -> @location(0) vec4<f32> {
    let radius = length(input.offset);
    let coverage = clamp((1.0 - radius) / fwidth(radius) + 0.5, 0.0, 1.0);
    return vec4<f32>(0.0, 0.0, 0.0, coverage);
}
