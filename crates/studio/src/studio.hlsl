// Coordinates are in pixels, with centres at half-integers. Colors are premultiplied.
cbuffer Draw : register(b0) {
    float4 args[18];
};

Texture2D<float4> source : register(t0);
Texture2D<float4> artwork : register(t1);
Texture2D<float4> planes[3] : register(t0);
// Nothing is bound here: Direct3D's default is linear and clamps.
SamplerState linear_clamp : register(s0);

float4 vertex(uint id : SV_VertexID) : SV_Position {
    return float4(id == 1 ? 3 : -1, id == 2 ? -3 : 1, 0, 1);
}

float cover(float distance) {
    return saturate(0.5 - distance);
}

float rounded(float2 p, float4 rect, float radius) {
    float2 d = abs(p - rect.xy) - rect.zw + radius;
    return length(max(d, 0)) + min(max(d.x, d.y), 0) - radius;
}

float4 sample_video(float2 p) {
    float2 uv = (args[2].xy + (p - args[1].xy) * args[2].zw) * args[4].xy;
    return source.SampleLevel(linear_clamp, uv, 0);
}

float4 compose(float4 pixel : SV_Position) : SV_Target {
    if (args[0].w != 0) {
        return source.Load(int3(int2(pixel.xy), 0));
    }
    float4 sum = 0;
    for (uint i = 0; i < (uint)args[0].x; ++i) {
        float4 step = args[6 + i];
        float2 p = (pixel.xy - step.yz) / step.x;
        float d = args[0].y != 0 ? rounded(p, args[3], args[1].z) * step.x : -1e6;
        float c = cover(d);
        float4 video = 0;
        [branch] if (c > 0) {
            float o = step.w;
            if (o > 0) {
                video = (sample_video(p + float2(-o, -o)) + sample_video(p + float2(o, -o))
                       + sample_video(p + float2(-o, o)) + sample_video(p + float2(o, o))) * 0.25;
            } else {
                video = sample_video(p);
            }
            if (args[0].z != 0) {
                float half_line = args[1].w * step.x / 2;
                video = lerp(video, 1, cover(abs(d + half_line) - half_line) * 0.22);
            }
        }
        [branch] if (c < 1) {
            video = lerp(artwork.SampleLevel(linear_clamp, p * args[4].zw, 0), video, c);
        }
        sum += video;
    }
    return float4(sum.rgb / args[0].x, 1);
}

float4 quad(float4 pixel : SV_Position) : SV_Target {
    float c = cover(rounded(pixel.xy, args[0], args[1].x)) * args[1].y;
    float2 p = (pixel.xy - args[2].xy) * args[2].zw;
    if (args[1].z != 0) {
        p.x = args[1].w - p.x;
    }
    return source.SampleLevel(linear_clamp, (args[3].xy + p) * args[3].zw, 0) * c;
}

float4 shape(float4 pixel : SV_Position) : SV_Target {
    if (args[2].x == 0) {
        return args[1] * cover(rounded(pixel.xy, args[0], args[2].y));
    }
    float d = length(pixel.xy - args[0].xy) - args[0].z;
    if (args[2].x == 2) {
        return float4(0, 0, 0, saturate(d / args[0].w) * args[2].y);
    }
    if (args[0].w >= 0) {
        d = abs(d) - args[0].w;
    }
    return args[1] * cover(d);
}

static const float2 arrow[7] = {
    float2(0, 0), float2(0, 17), float2(4, 13.2), float2(6.9, 19.8),
    float2(9.6, 18.6), float2(6.8, 12.2), float2(12.4, 12.2)
};

float arrow_distance(float2 p) {
    float nearest = 1e6;
    bool inside = false;
    float2 previous = arrow[6];
    [unroll] for (uint i = 0; i < 7; ++i) {
        float2 e = previous - arrow[i];
        float2 w = p - arrow[i];
        nearest = min(nearest, length(w - e * saturate(dot(w, e) / dot(e, e))));
        if ((arrow[i].y > p.y) != (previous.y > p.y) && p.x < e.x * w.y / e.y + arrow[i].x) {
            inside = !inside;
        }
        previous = arrow[i];
    }
    return inside ? -nearest : nearest;
}

float4 pointer_color(float2 p, float scale) {
    if (args[0].y == 3) {
        float2 q = p + args[2].xy;
        if (any(q < 0) || any(q >= args[2].zw)) return 0;
        return source.SampleLevel(linear_clamp, q / args[2].zw, 0);
    }
    if (args[0].y == 1) {
        float d = length(p);
        float white = cover((d - 7) * scale);
        return float4(20.0 / 255, 20.0 / 255, 20.0 / 255, 1) * (0.92 * cover((d - 5) * scale))
             + white * (1 - 0.92 * cover((d - 5) * scale));
    }
    if (args[0].y == 2) {
        return cover((abs(length(p) - 5.7) - 1.3) * scale);
    }
    float d = arrow_distance(p) * scale;
    float outline = cover(d - 0.9 * scale);
    float white = cover(d + 0.1 * scale);
    return float4(white, white, white, white + outline * (1 - white));
}

float4 pointer(float4 pixel : SV_Position) : SV_Target {
    float4 sum = 0;
    for (uint i = 0; i < (uint)args[0].x; ++i) {
        float2 d = pixel.xy - args[6 + i].xy;
        if (max(abs(d.x), abs(d.y)) <= args[1].z) {
            float2 p = float2(d.x * args[1].y - d.y * args[1].x,
                              d.x * args[1].x + d.y * args[1].y);
            sum += pointer_color(p / args[0].z, args[0].z) * args[0].w;
        }
    }
    return sum;
}

float4 reduce(float4 pixel : SV_Position) : SV_Target {
    int2 first = int2(args[0].xy) + int2(pixel.xy) * (int)args[1].x;
    int2 end = min(first + (int)args[1].x, int2(args[0].zw));
    float4 sum = 0;
    for (int y = first.y; y < end.y; ++y) {
        for (int x = first.x; x < end.x; ++x) {
            sum += source.Load(int3(x, y, 0));
        }
    }
    return sum / ((end.x - first.x) * (end.y - first.y));
}

float4 box_blur(float4 pixel : SV_Position) : SV_Target {
    int2 p = int2(pixel.xy);
    int radius = (int)args[0].x;
    int2 axis = int2(args[0].yz);
    float4 sum = 0;
    for (int i = -radius; i <= radius; ++i) {
        int2 q = clamp(p + axis * i, int2(0, 0), int2(args[1].xy) - 1);
        sum += source.Load(int3(q, 0));
    }
    return sum / (2 * radius + 1);
}

float4 mask(float4 pixel : SV_Position) : SV_Target {
    if (args[1].x == 0) return float4(0, 0, 0, args[1].y);
    float2 p = pixel.xy - args[0].xy;
    if (args[1].z > 0) {
        p = (floor(p / args[1].z) + 0.5) * args[1].z;
    }
    p = clamp(p / args[1].x, 0.5, args[0].zw - 0.5);
    return float4(source.SampleLevel(linear_clamp, p * args[2].xy, 0).rgb, 1) * args[1].y;
}

// A row of four-channel render-target texels holds the encoder's packed RGB bytes.
float4 pack_rgb(float4 pixel : SV_Position) : SV_Target {
    uint i = (uint)pixel.x;
    uint lane = i % 3;
    uint x = i / 3 * 4 + lane;
    float3 a = source.Load(int3(x, (uint)pixel.y, 0)).rgb;
    float3 b = source.Load(int3(x + 1, (uint)pixel.y, 0)).rgb;
    if (lane == 0) return float4(a, b.r);
    if (lane == 1) return float4(a.gb, b.rg);
    return float4(a.b, b);
}

// The weights of swscale's bicubic filter.
float2 cubic(float2 x) {
    x = abs(x);
    return x < 1 ? (1.4 * x - 2.4) * x * x + 1 : x < 2 ? ((3 - 0.6 * x) * x - 4.8) * x + 2.4 : 0;
}

// A plane's value around `at`. Shrinking by `ratio` averages that many more pixels, as swscale does,
// which keeps small text readable.
float resample(Texture2D<float4> plane, float2 at, float2 ratio, bool second = false) {
    float2 size;
    plane.GetDimensions(size.x, size.y);
    float2 reach = max(ratio, 1);
    float2 first = ceil(at - 2 * reach - 0.5);
    float2 sum = 0;
    [loop] for (float y = first.y; y < at.y + 2 * reach.y; y += 2) {
        float2 rows = cubic((float2(0.5, 1.5) + y - at.y) / reach.y);
        [loop] for (float x = first.x; x < at.x + 2 * reach.x; x += 2) {
            float2 columns = cubic((float2(0.5, 1.5) + x - at.x) / reach.x);
            // The order in which a gather returns its four pixels.
            float4 weight = columns.xyyx * rows.yyxx;
            float2 uv = (float2(x, y) + 1) / size;
            float4 pixels = second ? plane.GatherGreen(linear_clamp, uv)
                                   : plane.GatherRed(linear_clamp, uv);
            sum += float2(dot(pixels, weight), dot(weight, 1));
        }
    }
    return sum.x / sum.y;
}

float4 convert(float4 pixel : SV_Position) : SV_Target {
    float2 ratio = args[0].xy;
    float2 at = pixel.xy * ratio;
    float y = (resample(planes[0], at, ratio) * 255 - 16) / 219;
    float u = resample(planes[1], at / 2, ratio / 2) - 128.0 / 255;
    // The graphics card's decoder puts both colors into one texture.
    float v;
    [branch] if (args[0].z != 0) {
        v = resample(planes[1], at / 2, ratio / 2, true);
    } else {
        v = resample(planes[2], at / 2, ratio / 2);
    }
    v -= 128.0 / 255;
    return float4(y + args[1].x * v, y - args[1].y * u - args[1].z * v, y + args[1].w * u, 1);
}
