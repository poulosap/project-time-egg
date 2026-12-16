// The Direct3D renderer's only shaders (see src/d3d.rs). Each draw is one rectangle: a DS
// screen (or the text overlay, or the stylus pointer) placed in the window. Compiled with the
// Windows SDK's fxc into screen_vs.cso / screen_ps.cso, which the program embeds:
//   fxc /nologo /T vs_4_0 /E vs /Fo screen_vs.cso screen.hlsl
//   fxc /nologo /T ps_4_0 /E ps /Fo screen_ps.cso screen.hlsl
cbuffer Rect : register(b0) {
    float4 dst;   // x, y, width, height in clip space (height negative: down)
    float4 src;   // u, v, width, height in the texture
    float4 color; // for a solid shape or text: the colour
    float4 mode;  // x: 0 = picture, 1 = solid colour, 2 = text (texture red = coverage); y: opacity
};
Texture2D tex : register(t0);
SamplerState smp : register(s0);

struct V {
    float4 pos : SV_Position;
    float2 uv : TEXCOORD0;
};

V vs(uint id : SV_VertexID) {
    float2 c = float2(id & 1, id >> 1);
    V o;
    o.pos = float4(dst.xy + c * dst.zw, 0, 1);
    o.uv = src.xy + c * src.zw;
    return o;
}

float4 ps(V i) : SV_Target {
    float4 t = tex.Sample(smp, i.uv);
    if (mode.x > 1.5) {
        return float4(color.rgb, t.r * mode.y);
    }
    if (mode.x > 0.5) {
        return float4(color.rgb, mode.y);
    }
    // The DS picture: its colours exactly as given (no alpha in the source).
    return float4(t.rgb, mode.y);
}
