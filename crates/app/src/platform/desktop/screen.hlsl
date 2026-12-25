// Turns a screen's picture upright. On an HDR screen it also converts it as Windows does for SDR apps.
cbuffer How : register(b0) { float turns; float white; float2 unused; };
Texture2D picture : register(t0);

float4 corner(uint id : SV_VertexID) : SV_Position {
    return float4(id == 1 ? 3 : -1, id == 2 ? -3 : 1, 0, 1);
}

float4 upright(float4 position : SV_Position) : SV_Target {
    uint2 size;
    picture.GetDimensions(size.x, size.y);
    uint2 at = (uint2)position.xy, last = size - 1;
    if (turns == 1) at = uint2(at.y, last.y - at.x);
    else if (turns == 2) at = last - at;
    else if (turns == 3) at = uint2(last.x - at.y, at.x);
    float3 color = picture.Load(int3(at, 0)).rgb;
    if (white > 0) {
        color = saturate(color / white);
        color = color <= 0.0031308 ? color * 12.92 : 1.055 * pow(color, 1 / 2.4) - 0.055;
    }
    return float4(color, 1);
}
