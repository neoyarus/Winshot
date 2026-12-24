// egui's own shader: gamma-space blending, with noise below one level to hide gradient steps.
cbuffer Screen : register(b0) { float2 size; float2 unused; };
struct Pixel { float4 position : SV_Position; float2 uv : TEXCOORD0; float4 color : COLOR0; };

Pixel vertex(float2 position : POSITION, float2 uv : TEXCOORD0, float4 color : COLOR0) {
    Pixel pixel;
    pixel.position = float4(2 * position.x / size.x - 1, 1 - 2 * position.y / size.y, 0, 1);
    pixel.uv = uv;
    pixel.color = color;
    return pixel;
}

Texture2D picture : register(t0);
SamplerState reading : register(s0);
float4 pixel(Pixel input) : SV_Target {
    float4 color = input.color * picture.Sample(reading, input.uv);
    float noise = frac(52.9829189 * frac(dot(input.position.xy, float2(0.06711056, 0.00583715))));
    return float4(color.rgb + (noise - 0.5) * 0.95 / 255, color.a);
}
