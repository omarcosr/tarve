// `state`: the vertex's draw state, nine float4 in `states` (clip, its radii and map, shape,
// inner, mask, its stops and mode), shared by every vertex of the draws that have it.
struct VSIn { float2 pos : POSITION; float2 uv : TEXCOORD0; float4 color : COLOR0; float mode : TEXCOORD1; float4 params : TEXCOORD2;
    float2 dev : TEXCOORD3; uint state : TEXCOORD4; };
struct PSIn { float4 pos : SV_POSITION; float2 uv : TEXCOORD0; float4 color : COLOR0; float mode : TEXCOORD1; float4 params : TEXCOORD2;
    float2 dev : TEXCOORD3; nointerpolation float4 clip : TEXCOORD4; nointerpolation float4 clipRadii : TEXCOORD5;
    nointerpolation float4 clipM0 : TEXCOORD6; nointerpolation float4 clipM1 : TEXCOORD7;
    // Rounded-rect modes: per-corner radii (top-left, top-right, bottom-right, bottom-left);
    // ring mode: border widths (top, right, bottom, left). Device pixels.
    nointerpolation float4 shape : TEXCOORD8; nointerpolation float4 inner : TEXCOORD9;
    // mask-image: an alpha ramp (linear: start, axis / length^2; radial: centre, 1 / radii |
    // t0, t1, alpha0, alpha1 | mode: 0 none, 1 linear, 2 radial, 3 conic: centre, start angle).
    nointerpolation float4 mask : TEXCOORD10; nointerpolation float4 maskStops : TEXCOORD11;
    nointerpolation float4 maskMode : TEXCOORD12; };
// Window NDC -> render-target NDC: identity, or one tile of a tiled MSAA frame.
cbuffer Target : register(b0) { float4 target; };
Buffer<float4> states : register(t2);
// Liquid glass: sigma, saturate, refraction, highlight | backdrop width, height, blurred backdrop bound
// (0 none, 1 full resolution, 2 half), magnify | backdrop region.
cbuffer Glass : register(b1) { float4 glassA; float4 glassB; float4 glassRegion; };
// Glass whose backdrop-filter has colour functions draws with ps_glass_filtered, which reads them
// here: its stages before the blur, after it, the share of the filtered backdrop shown, and the
// copy pixels per backdrop sample the stages before the blur run on | then the stages, rows R, G, B
// each (weights of R, G, B and a constant; paint.rs `BackdropStages`).
Buffer<float4> glassFilter : register(t3);
// `c` through `count` stages from row `first`, each clamped.
float3 glassStages(float3 c, int first, int count) {
    for (int s = 0; s < count; s++) {
        int r = first + s * 3;
        float4 a = glassFilter.Load(r), b = glassFilter.Load(r + 1), d = glassFilter.Load(r + 2);
        c = saturate(float3(dot(a.xyz, c), dot(b.xyz, c), dot(d.xyz, c)) + float3(a.w, b.w, d.w));
    }
    return c;
}
// Merged glass: shape count, bridge width | per shape: offset from the first one's
// centre, half size | corner radius, opacity. Shape 0 is the quad's own box.
cbuffer GlassShapes : register(b2) { float4 glassShapeInfo; float4 glassShapes[16]; };
PSIn vs_main(VSIn i) { PSIn o; o.pos=float4(i.pos*target.xy+target.zw,0,1); o.uv=i.uv; o.color=i.color; o.mode=i.mode; o.params=i.params;
    o.dev=i.dev; uint s=i.state*9; o.clip=states.Load(s); o.clipRadii=states.Load(s+1); o.clipM0=states.Load(s+2); o.clipM1=states.Load(s+3);
    o.shape=states.Load(s+4); o.inner=states.Load(s+5); o.mask=states.Load(s+6); o.maskStops=states.Load(s+7); o.maskMode=states.Load(s+8); return o; }
// Signed distance to a rounded rectangle (x0,y0,x1,y1) with per-corner radii
// (top-left, top-right, bottom-right, bottom-left); negative inside.
float sdRoundRect(float2 p, float4 rect, float4 radii) {
    float2 c=(rect.xy+rect.zw)*0.5; float2 h=(rect.zw-rect.xy)*0.5; float2 q=p-c;
    float r = q.x<0 ? (q.y<0 ? radii.x : radii.w) : (q.y<0 ? radii.y : radii.z);
    r=min(r,min(h.x,h.y)); float2 d=abs(q)-h+r;
    return min(max(d.x,d.y),0.0)+length(max(d,0.0))-r;
}
// How much of the device pixel centred on p a rounded rectangle covers: with square corners the
// share of its area, as the CPU renderer covers it (the distance field gives a corner pixel or
// one thinner than the box too much); with round ones from the distance field.
float boxCoverage(float2 p, float4 rect, float4 radii) {
    if (all(radii <= 0.0)) {
        float2 c = saturate(min(p + 0.5, rect.zw) - max(p - 0.5, rect.xy));
        return c.x * c.y;
    }
    return saturate(0.5 - sdRoundRect(p, rect, radii));
}
// How much of the pixel the antialiased clip keeps; 1 without one.
float clipCoverage(PSIn i) {
    if (i.clip.x > i.clip.z) return 1.0;
    if (all(i.clipM0 == float4(1, 0, 0, 1))) return boxCoverage(i.dev, i.clip, i.clipRadii);
    // Into the clip's own space when it is rotated; distances back in pixels.
    float2 p = float2(i.clipM0.x*i.dev.x + i.clipM0.z*i.dev.y + i.clipM1.x, i.clipM0.y*i.dev.x + i.clipM0.w*i.dev.y + i.clipM1.y);
    return saturate(0.5 - sdRoundRect(p, i.clip, i.clipRadii) * i.clipM1.z);
}
// mask-image alpha at the pixel; 1 without one.
float maskCoverage(PSIn i) {
    if (i.maskMode.x < 0.5) return 1.0;
    float2 d = i.dev - i.mask.xy;
    float t = i.maskMode.x > 2.5 ? frac((atan2(d.x, -d.y) - i.mask.z) / 6.2831853)
        : i.maskMode.x > 1.5 ? length(d * i.mask.zw) : dot(d, i.mask.zw);
    return lerp(i.maskStops.z, i.maskStops.w, saturate((t - i.maskStops.x) / (i.maskStops.y - i.maskStops.x)));
}
Texture2D tex0 : register(t0); SamplerState samp0 : register(s0);
// A video picture in NV12 (as the decoder makes it): luma in tex0, chroma in tex1,
// limited range; BT.709 (mode 11, HD) or BT.601 (mode 10, SD) to RGB here, so no
// conversion pass runs before the frame.
Texture2D tex1 : register(t1);
float4 nv12(PSIn i) {
    float y = (tex0.Sample(samp0, i.uv).r - 0.0627451) * 1.1643836;
    float2 c = tex1.Sample(samp0, i.uv).rg - 0.5019608;
    float3 rgb = i.mode > 10.5
        ? float3(y + 1.7927411*c.y, y - 0.2132486*c.x - 0.5329093*c.y, y + 2.1124018*c.x)
        : float3(y + 1.5960268*c.y, y - 0.3917623*c.x - 0.8129676*c.y, y + 2.0172321*c.x);
    return float4(saturate(rgb), 1.0) * i.color;
}
// Analytic gaussian-blurred rounded rectangle (Evan Wallace): exact along x
// via erf, integrated along y with four gaussian-weighted samples.
float2 erf2(float2 x) { float2 s=sign(x); float2 a=abs(x); x=1.0+(0.278393+(0.230389+0.078108*(a*a))*a)*a; x*=x; return s-s/(x*x); }
float gauss(float x, float sigma) { return exp(-(x*x)/(2.0*sigma*sigma))/(2.5066282746*sigma); }
float shadow_x(float x, float y, float sigma, float corner, float2 half_size) {
    float delta=min(half_size.y-corner-abs(y),0.0);
    float curved=half_size.x-corner+sqrt(max(0.0,corner*corner-delta*delta));
    float2 integral=0.5+0.5*erf2((x+float2(-curved,curved))*(0.7071067812/sigma));
    return integral.y-integral.x;
}
float rounded_box_shadow(float2 p, float4 params) {
    float2 half_size=params.xy; float corner=params.z; float sigma=params.w;
    float low=p.y-half_size.y; float high=p.y+half_size.y;
    float start=clamp(-3.0*sigma,low,high); float end=clamp(3.0*sigma,low,high);
    float step=(end-start)/4.0; float y=start+step*0.5; float value=0.0;
    [unroll] for (int k=0;k<4;k++) { value+=shadow_x(p.x,p.y-y,sigma,corner,half_size)*gauss(y,sigma)*step; y+=step; }
    return value;
}
// One pass of a separable gaussian over the bound backdrop copy (glassB.z: 1 at
// full resolution; 2 at half, for wide blurs: the horizontal pass reads the
// full-resolution copy and writes half-resolution pixels, the vertical one stays
// at half). Taps go in pairs through one bilinear fetch, placed between the two
// texels by their weights: half the reads. Reads stay inside the copied region.
float4 blurPass(float2 p, float2 dir, float sigma) {
    bool half = glassB.z > 1.5;
    bool fromFull = !half || dir.y == 0.0;
    float2 s = half && fromFull ? p * 2.0 : p;
    float4 bounds = fromFull ? glassRegion : glassRegion * 0.5;
    if (!fromFull) sigma *= 0.5;
    float2 size; tex0.GetDimensions(size.x, size.y);
    float2 lo = bounds.xy + 0.5; float2 hi = bounds.zw - 0.5;
    int r = (int)min(ceil(sigma*3.0), 96.0);
    float falloff = -1.0 / (2.0*sigma*sigma);
    float3 sum = tex0.SampleLevel(samp0, clamp(s, lo, hi) / size, 0).rgb; float wsum = 1.0;
    for (int k = 1; k <= r; k += 2) {
        float w0 = exp(k*k*falloff);
        float w1 = k + 1 <= r ? exp((k+1)*(k+1)*falloff) : 0.0;
        float w = w0 + w1; float offset = k + w1 / w;
        float2 a = clamp(s + dir*offset, lo, hi) / size;
        float2 b = clamp(s - dir*offset, lo, hi) / size;
        sum += (tex0.SampleLevel(samp0, a, 0).rgb + tex0.SampleLevel(samp0, b, 0).rgb) * w;
        wsum += 2.0 * w;
    }
    return float4(sum / wsum, 1.0);
}
// A bilinear read at `q` (copy pixels) of the backdrop through the `pre` stages, on samples `d`
// copy pixels apart, one per CSS px, as Vello's backdrop holds (glass.rs `gpu_scale`):
// each sample the texel under its centre, through the stages before any blend, as they clamp. At a
// fractional scale a texel straddling a CSS px edge blends both sides (CSS snaps that edge), and a
// brightening stage would clamp the blend white. Texels stay in [lo, hi].
float3 stagedSample(float2 q, float d, int2 lo, int2 hi, int pre) {
    float2 t = q / d - 0.5; float2 b = floor(t); float2 f = t - b;
    int2 b0 = clamp((int2)floor((b + 0.5) * d), lo, hi); int2 b1 = clamp((int2)floor((b + 1.5) * d), lo, hi);
    float3 c00 = glassStages(tex0.Load(int3(b0.x, b0.y, 0)).rgb, 1, pre);
    float3 c10 = glassStages(tex0.Load(int3(b1.x, b0.y, 0)).rgb, 1, pre);
    float3 c01 = glassStages(tex0.Load(int3(b0.x, b1.y, 0)).rgb, 1, pre);
    float3 c11 = glassStages(tex0.Load(int3(b1.x, b1.y, 0)).rgb, 1, pre);
    return lerp(lerp(c00, c10, f.x), lerp(c01, c11, f.x), f.y);
}
// The horizontal pass of a glass with stages before its blur (`ps_glass_filtered`): `blurPass`
// with each texel through them first.
float4 blurPassStaged(float2 p, float sigma) {
    bool half = glassB.z > 1.5;
    float2 s = half ? p * 2.0 : p;
    float2 lo = glassRegion.xy + 0.5; float2 hi = glassRegion.zw - 0.5;
    int2 tlo = (int2)glassRegion.xy; int2 thi = (int2)glassRegion.zw - 1;
    int r = (int)min(ceil(sigma*3.0), 96.0);
    float falloff = -1.0 / (2.0*sigma*sigma);
    float4 head = glassFilter.Load(0); int pre = (int)head.x; float d = head.w;
    float3 sum = stagedSample(clamp(s, lo, hi), d, tlo, thi, pre); float wsum = 1.0;
    for (int k = 1; k <= r; k += 2) {
        float w0 = exp(k*k*falloff);
        float w1 = k + 1 <= r ? exp((k+1)*(k+1)*falloff) : 0.0;
        float w = w0 + w1; float offset = k + w1 / w;
        sum += (stagedSample(clamp(s + float2(offset, 0), lo, hi), d, tlo, thi, pre)
            + stagedSample(clamp(s - float2(offset, 0), lo, hi), d, tlo, thi, pre)) * w;
        wsum += 2.0 * w;
    }
    return float4(sum / wsum, 1.0);
}
// The copied backdrop at a window pixel; reads stay inside the copied region (the
// rest of the scratch texture is stale).
float3 backdropAt(float2 q) {
    if (glassB.z > 1.5) {
        float2 size; tex0.GetDimensions(size.x, size.y);
        return tex0.SampleLevel(samp0, clamp(q * 0.5, glassRegion.xy * 0.5 + 0.5, glassRegion.zw * 0.5 - 0.5) / size, 0).rgb;
    }
    return tex0.Load(int3(clamp(q, glassRegion.xy, glassRegion.zw - 1.0), 0)).rgb;
}
// Distance to the glass surface: the quad's own box joined with the other shapes of a
// merged surface by the polynomial smooth minimum (C1, so the join is a fillet, never
// a crease): where two shapes are both within `blend` px of a point the union bulges by
// up to blend/4 there, so boxes bridge once within blend/2 of each other.
float sdGlass(float2 p, float4 box, float4 radii) {
    float d = sdRoundRect(p, box, radii);
    int n = (int)glassShapeInfo.x; float k = max(glassShapeInfo.y, 1e-3);
    for (int s = 1; s < n; s++) {
        float4 a = glassShapes[s*2]; float2 b = glassShapes[s*2+1].xy;
        // A fading shape shrinks away: its distance grows by what opacity it lost.
        float ds = sdRoundRect(p - a.xy, float4(-a.zw, a.zw), b.xxxx) + (1.0 - b.y) * (max(a.z, a.w) + k) * 1.05;
        float h = max(k - abs(d - ds), 0.0) / k;
        d = min(d, ds) - h*h*k*0.25;
    }
    return d;
}
// Liquid glass: a thick slab whose edge is a quarter-round. The flat part shows the
// backdrop slightly enlarged; over the curved edge the ray bends outward, pulling what
// lies past the edge into the rim, with a trace of dispersion. The curve also reflects:
// a Fresnel glow all round, a bright line at the edge and a window-like sheen top-left.
// `filtered`: the backdrop through the stages after the blur, a share of it shown (`glassFilter`).
float4 glassShade(PSIn i, bool filtered) {
    float2 half_size = i.params.xy; float corner = i.params.z; float opacity = i.params.w;
    float4 box = float4(-half_size, half_size); float4 radii = i.shape;
    float sd = sdGlass(i.uv, box, radii);
    float coverage = saturate(0.5 - sd);
    float2 n = float2(sdGlass(i.uv+float2(1,0), box, radii) - sdGlass(i.uv-float2(1,0), box, radii),
                      sdGlass(i.uv+float2(0,1), box, radii) - sdGlass(i.uv-float2(0,1), box, radii));
    n = n / max(length(n), 1e-4);
    // Width of the curved edge: the corner radius, at least 10 px, at most half the box.
    float band = clamp(max(corner, 10.0), 10.0, min(half_size.x, half_size.y));
    float t = saturate(1.0 + sd / band);                 // 0 on the flat part, 1 at the edge
    float curve = 1.0 - sqrt(max(0.0, 1.0 - t*t));       // height lost over a quarter-round
    float3 col; float alpha;
    if (glassB.z > 0.5) {
        float2 centre = i.pos.xy - i.uv;
        float2 q = centre + i.uv * (1.0 - glassB.w);
        // The sloped rim refracts toward the thick middle, as a real lens edge does: it shows the
        // inside of the box squeezed outward, never what lies past its edge (a neighbouring control).
        float2 bend = -n * min(glassA.z, band * 0.8) * curve;
        float3 c;
        c.r = backdropAt(q + bend * (1.0 + 0.05 * curve)).r;
        c.g = backdropAt(q + bend).g;
        c.b = backdropAt(q + bend * (1.0 - 0.05 * curve)).b;
        float luma = dot(c, float3(0.2126, 0.7152, 0.0722));
        c = lerp(luma.xxx, c, glassA.y);
        if (filtered) {
            float4 f = glassFilter.Load(0);
            c = glassStages(c, 1 + (int)f.x * 3, (int)f.y);
            // The tint over the backdrop, which shows `shown` of its filtered self over the frame.
            float ta = i.color.a;
            alpha = 1.0 - (1.0 - ta) * (1.0 - f.z);
            col = (i.color.rgb * ta + c * (1.0 - ta) * f.z) / max(alpha, 1e-4);
        } else { col = lerp(c, i.color.rgb, i.color.a); alpha = 1.0; }
    } else { col = i.color.rgb; alpha = i.color.a; }
    // The light comes from the top left; its reflection off the far side lights the bottom right.
    float2 light = float2(-0.55, -0.83);
    float facing = saturate(dot(n, light));
    float spec = max(facing, saturate(dot(n, -light)) * 0.6);
    float fresnel = pow(curve, 2.5);
    float reflect = glassA.w * fresnel * (0.04 + 0.30 * spec * spec);
    float rim = saturate(1.0 - abs(sd + 0.8) / 1.1) * glassA.w * (0.55 + 0.45 * spec);
    float2 u = i.uv / half_size;
    float sheen = saturate(1.0 - length(u - float2(-0.35, -0.75)) / 1.1);
    col += reflect + rim + glassA.w * 0.08 * sheen * sheen;
    return float4(col, alpha * opacity * coverage);
}
// A border whose sides differ: the rounded box minus the box inset by the border
// widths, each inner corner shrunk by its adjacent widths as CSS does. Coverage
// of the ring is the outer coverage less the inner one, exact at every edge.
float ringCoverage(PSIn i) {
    float4 box = float4(-i.params.xy, i.params.xy);
    float outer = saturate(0.5 - sdRoundRect(i.uv, box, i.shape));
    float4 w = i.inner; // top, right, bottom, left
    float4 hole = float4(box.x + w.w, box.y + w.x, box.z - w.y, box.w - w.z);
    if (hole.z <= hole.x || hole.w <= hole.y) return outer;
    float4 radii = max(i.shape - float4(max(w.x, w.w), max(w.x, w.y), max(w.z, w.y), max(w.z, w.w)), 0.0);
    float innerCoverage = saturate(0.5 - sdRoundRect(i.uv, hole, radii));
    return max(outer - innerCoverage, 0.0);
}
float4 shade(PSIn i) {
    if (i.mode < 0.5) return i.color;
    // A premultiplied picture (a canvas's bitmap): filtered premultiplied, as browsers scale
    // one, so a transparent neighbour darkens no edge; straight alpha for the blend.
    if (i.mode > 11.5) {
        float4 picture = tex0.Sample(samp0, i.uv);
        return float4(picture.rgb / max(picture.a, 1e-6), picture.a) * i.color;
    }
    if (i.mode > 9.5) return nv12(i);
    if (i.mode > 8.5) return float4(i.color.rgb, i.color.a*ringCoverage(i));
    if (i.mode > 7.5) return glassShade(i, false);
    if (i.mode > 6.5) return blurPass(i.pos.xy, float2(0,1), glassA.x);
    if (i.mode > 5.5) return blurPass(i.pos.xy, float2(1,0), glassA.x);
    // A solid rounded rectangle (circle, pill): uv is the offset from its centre in pixels;
    // params = half size, shape = corner radii.
    if (i.mode > 4.5) return float4(i.color.rgb, i.color.a*boxCoverage(i.uv, float4(-i.params.xy, i.params.xy), i.shape));
    if (i.mode > 2.5) {
        float coverage=saturate(rounded_box_shadow(i.uv,i.params));
        if (i.mode > 3.5) coverage=1.0-coverage;
        // An outer shadow never shows through its own box: inner holds that box
        // (relative to the shadow centre), shape its radii; x0 > x1 when there is none.
        if (i.inner.x < i.inner.z) coverage*=saturate(0.5+sdRoundRect(i.uv, i.inner, i.shape));
        return float4(i.color.rgb, i.color.a*coverage);
    }
    float4 sample = tex0.Sample(samp0, i.uv);
    if (i.mode < 1.5) return sample * i.color;
    return float4(i.color.rgb, i.color.a * sample.r);
}
// ClearType glyphs: tex0 holds coverage per colour channel. Dual-source blending
// weights each channel of the destination by its own coverage (the second output).
struct ClearTypeOut { float4 color : SV_Target0; float4 coverage : SV_Target1; };
ClearTypeOut ps_cleartype(PSIn i) {
    float3 coverage = tex0.Sample(samp0, i.uv).rgb;
    float a = i.color.a * clipCoverage(i) * maskCoverage(i);
    ClearTypeOut o;
    o.coverage = float4(coverage * a, dot(coverage, 1.0 / 3.0) * a);
    o.color = float4(i.color.rgb * o.coverage.rgb, o.coverage.a);
    return o;
}
float4 ps_main(PSIn i) : SV_TARGET {
    float4 c = shade(i);
    c.a *= clipCoverage(i) * maskCoverage(i);
    // Zero alpha blends to the destination unchanged: skip the blend (the corners of an SDF
    // quad, most of a large shadow's). Mode 0 also draws the stencil clips, whose pixels
    // must count whatever their alpha.
    if (i.mode > 0.5 && c.a <= 0.0) discard;
    return c;
}
// The passes of a glass whose backdrop-filter has colour functions (modes 6 to 8): its own
// shader, so glass without them pays nothing for them.
float4 ps_glass_filtered(PSIn i) : SV_TARGET {
    float4 c;
    if (i.mode > 7.5) c = glassShade(i, true);
    else if (i.mode > 6.5) c = blurPass(i.pos.xy, float2(0,1), glassA.x);
    else c = blurPassStaged(i.pos.xy, glassA.x);
    c.a *= clipCoverage(i) * maskCoverage(i);
    if (c.a <= 0.0) discard;
    return c;
}
