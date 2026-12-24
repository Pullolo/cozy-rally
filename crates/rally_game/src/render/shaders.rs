//! GLSL ES 1.00 shader sources (desktop GL + GLES2 compatible).
//!
//! World shader conventions:
//! * vertex colour alpha < 255 in OPAQUE meshes = wind-sway weight (see `mesh::sway`)
//! * alpha output depends on `params3.y` (out mode): 0 = opaque to screen (1.0),
//!   1 = opaque to the HDR-ish scene target (alpha = bloom/emissive mask), 2 = blended (real alpha)
//! * the world, sky and water programs exist twice: the plain sources (Low..High) and `*_MAX`
//!   with `MAXQ` defined (Quality::Max). Everything extra sits in `#ifdef MAXQ`, so the plain
//!   programs stay exactly as cheap as they were

/// Precision header for fragment shaders: highp where available (needed for shadow depth).
macro_rules! frag_header {
    () => {
        "#version 100\n#ifdef GL_FRAGMENT_PRECISION_HIGH\nprecision highp float;\n#else\nprecision mediump float;\n#endif\n"
    };
}

/// Shared wind function (vertex shaders)
macro_rules! wind_fn {
    () => {
        r#"
vec3 wind_offset(vec3 w, float weight, float t) {
    float ph = dot(w.xz, vec2(0.13, 0.09));
    float gust = 0.65 + 0.35 * sin(t * 0.45 + w.x * 0.011 + w.z * 0.007);
    float a = sin(t * 1.9 + ph) + 0.35 * sin(t * 4.3 + ph * 2.7);
    float b = cos(t * 1.5 + ph * 1.3) * 0.6 + 0.25 * sin(t * 3.7 + ph * 1.9);
    return vec3(a * 0.9 + 0.5, -abs(a) * 0.15, b) * weight * gust * 0.11;
}
"#
    };
}

macro_rules! world_vs {
    ($def:expr) => {
        concat!(
    "#version 100\n",
    $def,
    r#"
attribute vec3 in_pos;
attribute vec3 in_normal;
attribute vec4 in_color;
uniform mat4 view_proj;
uniform mat4 model;
uniform mat4 shadow_mat;
uniform vec4 params;   // x fog density, y unlit, z time, w rim
uniform vec4 params2;  // x gloss, y sway enabled, z shadow strength, w ao top (local y, 0 = off)
uniform vec4 params3;  // x depth bias, y out mode, z shadow texel (uv), w ao bottom (local y)
uniform vec4 params4;  // x shadow texel (world m), y shadow depth bias
varying vec4 v_color;
varying vec3 v_normal;
varying vec3 v_world;
varying vec3 v_shadow;
varying float v_ao;
#ifdef MAXQ
varying vec3 v_local;
varying float v_sway;
#endif
"#,
    wind_fn!(),
    r#"
void main() {
    vec4 c = in_color / 255.0;
    vec4 w = model * vec4(in_pos, 1.0);
#ifdef MAXQ
    v_local = in_pos;
    v_sway = params2.y > 0.5 && in_color.a < 254.5 ? (255.0 - in_color.a) / 200.0 : 0.0;
#endif
    vec3 n = normalize((model * vec4(in_normal, 0.0)).xyz);
    if (params2.y > 0.5) {
        if (in_color.a < 254.5) {
            float weight = (255.0 - in_color.a) / 200.0;
            w.xyz += wind_offset(w.xyz, weight, params.z);
            // foliage: bend normals towards the sky so thin blades/leaves light softly
            n = normalize(mix(n, vec3(0.0, 1.0, 0.0), 0.35 + 0.45 * weight));
        }
        c.a = 1.0;
    }
    v_world = w.xyz;
    v_normal = n;
    v_color = c;
    v_ao = 1.0;
    if (params2.w != 0.0) {
        float t = clamp((in_pos.y - params3.w) / (params2.w - params3.w), 0.0, 1.0);
        v_ao = mix(0.62, 1.0, t * (2.0 - t));
    }
    if (params2.z > 0.0) {
        // normal-offset to fight acne, scaled by shadow texel size
        vec3 off = n * params4.x * 2.0;
        vec4 s = shadow_mat * vec4(w.xyz + off, 1.0);
        v_shadow = s.xyz * 0.5 + 0.5;
    } else {
        v_shadow = vec3(0.0);
    }
    gl_Position = view_proj * w;
    gl_Position.z -= params3.x * gl_Position.w;
}
"#
        )
    };
}

pub const WORLD_VS: &str = world_vs!("");
pub const WORLD_VS_MAX: &str = world_vs!("#define MAXQ 1\n");

macro_rules! world_fs {
    ($def:expr) => {
        concat!(
    frag_header!(),
    $def,
    r#"
varying vec4 v_color;
varying vec3 v_normal;
varying vec3 v_world;
varying vec3 v_shadow;
varying float v_ao;
#ifdef MAXQ
// samplers are `lowp` by default, and some drivers then hand depth over as half floats
// (steps of 1/2048: 12 cm in the shadow map, whole rows of the screen in the scene depth)
uniform highp sampler2D shadow_map;
#else
uniform sampler2D shadow_map;
#endif
uniform vec3 sun_dir;
uniform vec3 sun_color;
uniform vec3 sky_amb;
uniform vec3 ground_amb;
uniform vec3 fog_color;
uniform vec3 fog_sun;
uniform vec3 cam_pos;
uniform vec4 tint;
uniform vec4 params;
uniform vec4 params2;
uniform vec4 params3;
uniform vec4 params4;
uniform vec4 params5; // x snow cover, y wetness, z lightning flash, w overcast
uniform vec4 params6; // x light count, y night
uniform vec4 light_pos[10]; // xyz position, w range
uniform vec4 light_dir[10]; // xyz direction, w cos outer
uniform vec4 light_col[10]; // rgb colour * intensity, w cos inner

float unpack_depth(vec4 c) {
    return dot(c, vec4(1.0, 1.0 / 255.0, 1.0 / 65025.0, 1.0 / 16581375.0));
}

float shadow_tap(vec2 uv, float z) {
    return step(z, unpack_depth(texture2D(shadow_map, uv)));
}

// 4x4 texel box filter evaluated with bilinear weights from a 5x5 tap grid: soft, stable edges
float shadow_pcf(vec3 sc, float slope) {
    float texel = params3.z;
    float size = 1.0 / texel;
    vec2 t = sc.xy * size - 0.5;
    vec2 f = fract(t);
    vec2 base = (floor(t) + 0.5) * texel;
    float z = sc.z - params4.y * slope;
    float sum = 0.0;
    for (int j = 0; j < 5; j++) {
        float wy = j == 0 ? 1.0 - f.y : (j == 4 ? f.y : 1.0);
        for (int i = 0; i < 5; i++) {
            float wx = i == 0 ? 1.0 - f.x : (i == 4 ? f.x : 1.0);
            sum += wx * wy * shadow_tap(base + vec2(float(i) - 2.0, float(j) - 2.0) * texel, z);
        }
    }
    return sum / 16.0;
}

// 2x2 bilinear-weighted compare (4 taps): cheap filter for distant fragments
float shadow_bilinear(vec3 sc, float slope) {
    float texel = params3.z;
    vec2 t = sc.xy / texel - 0.5;
    vec2 f = fract(t);
    vec2 base = (floor(t) + 0.5) * texel;
    float z = sc.z - params4.y * slope;
    float a = shadow_tap(base, z);
    float b = shadow_tap(base + vec2(texel, 0.0), z);
    float c = shadow_tap(base + vec2(0.0, texel), z);
    float e = shadow_tap(base + vec2(texel, texel), z);
    return mix(mix(a, b, f.x), mix(c, e, f.x), f.y);
}

#ifdef MAXQ
varying vec3 v_local;
varying float v_sway;
uniform highp sampler2D shadow_far;
uniform sampler2D noise_tex; // r fbm, g fine grain, b cell distance (pebbles), a cell id
uniform mat4 shadow_mat;
uniform mat4 shadow_mat2;
uniform vec4 sky_a; // rgb zenith, w cloud shadow strength
uniform vec4 sky_b; // rgb horizon, w material (1 ground, 2 road, 3 plants & props, 4 paint, 5 glass)
uniform vec4 maxp;  // x far shadow texel (uv), y far shadow bias, z far shadow strength, w near texel (m)

vec2 vogel(float i, float n, float rot) {
    float r = sqrt((i + 0.5) / n);
    float a = i * 2.39996323 + rot;
    return vec2(cos(a), sin(a)) * r;
}

// Contact-hardening sun shadow: crisp where things touch the ground, softer the further the
// caster is away. The receiver plane keeps wide filters free of acne on slopes.
float shadow_soft(vec3 sc, float slope, vec3 n) {
    float texel = params3.z;
    float per_m = texel / maxp.w; // uv per metre
    // thin things that move in the wind (flags, leaves) would shade themselves
    float z = sc.z - params4.y * slope - (v_sway > 0.02 ? 0.00045 : 0.0);
    float rot = fract(52.9829189 * fract(dot(gl_FragCoord.xy, vec2(0.06711056, 0.00583715)))) * 6.2831853;
    float w_min = 0.035;
    // grain and map texels disappear in grass and gravel, but smooth paint would look dirty
    if (sky_b.w > 3.5 && sky_b.w < 4.5) { rot = 0.6; w_min = 0.085; }
    vec3 r0 = vec3(shadow_mat[0][0], shadow_mat[1][0], shadow_mat[2][0]);
    vec3 r1 = vec3(shadow_mat[0][1], shadow_mat[1][1], shadow_mat[2][1]);
    vec3 r2 = vec3(shadow_mat[0][2], shadow_mat[1][2], shadow_mat[2][2]);
    vec3 nl = vec3(dot(r0, n) / dot(r0, r0), dot(r1, n) / dot(r1, r1), dot(r2, n) / dot(r2, r2));
    vec2 grad = abs(nl.z) > 1e-4 ? -nl.xy / nl.z : vec2(0.0);
    float gmax = 0.0046 / (0.5 * per_m); // never more than ~2.4 m of depth over half a metre
    float gl = length(grad);
    // Faces the sun only grazes: the slope is steeper than the filter may follow, so allow for
    // the depth it can't follow (over the filter, and over one texel), or they speckle.
    float cut = max(min(gl, gmax * 40.0) - gmax, 0.0);
    if (gl > gmax) { grad *= gmax / gl; }
    // The blocker search and the filter share one offset: with two, neighbours disagree.
    z -= clamp(gl * texel * 0.8 - params4.y * slope, 0.0, 0.0025) + min(cut * 0.55 * per_m, 0.004);
    float bsum = 0.0;
    float bn = 0.0;
    // the first look is straight at the sun and the rest crowd around it: spread evenly they miss
    // small casters (a lamp, a mirror) half the time, and the shadow breaks up into dots
    for (int i = 0; i < 9; i++) {
        float k = float(i) / 8.0;
        float a = float(i) * 2.39996323 + rot;
        vec2 o = vec2(cos(a), sin(a)) * k * mix(k, 1.0, 0.4) * 0.55 * per_m;
        float d = unpack_depth(texture2D(shadow_map, sc.xy + o));
        if (d < z + dot(grad, o)) { bsum += d; bn += 1.0; }
    }
    if (bn < 0.5) { return 1.0; }
    float gap = max(z - bsum / bn, 0.0) * 520.0; // metres from the caster to here
    float w = clamp(gap * 0.045, w_min, 0.36) * per_m;
    float sum = 0.0;
    for (int i = 0; i < 24; i++) {
        vec2 o = vogel(float(i), 24.0, rot) * w;
        sum += step(z + dot(grad, o), unpack_depth(texture2D(shadow_map, sc.xy + o)));
    }
    // a caster only one look has found is a guess: let it count in part
    return mix(1.0, sum / 24.0, min(bn / 2.5, 1.0));
}

// Far cascade: everything beyond the near map, one bilinear compare
float shadow_far_tap(vec3 world, vec3 n, float slope) {
    vec4 s = shadow_mat2 * vec4(world + n * 0.45, 1.0);
    vec3 sc = s.xyz * 0.5 + 0.5;
    vec2 edge = min(sc.xy, 1.0 - sc.xy);
    float inside = clamp(min(edge.x, edge.y) * 10.0, 0.0, 1.0);
    if (inside <= 0.0 || sc.z >= 1.0) { return 1.0; }
    vec2 t = sc.xy / maxp.x - 0.5;
    vec2 f = fract(t);
    vec2 base = (floor(t) + 0.5) * maxp.x;
    float z = sc.z - maxp.y * slope;
    float a = step(z, unpack_depth(texture2D(shadow_far, base)));
    float b = step(z, unpack_depth(texture2D(shadow_far, base + vec2(maxp.x, 0.0))));
    float c = step(z, unpack_depth(texture2D(shadow_far, base + vec2(0.0, maxp.x))));
    float e = step(z, unpack_depth(texture2D(shadow_far, base + maxp.x)));
    return mix(1.0, mix(mix(a, b, f.x), mix(c, e, f.x), f.y), inside);
}

// The sky, clouds and ground as a glossy surface mirrors them
vec3 env_color(vec3 r) {
    float day = 1.0 - params6.y;
    float y = r.y;
    vec3 sky = mix(sky_b.rgb, sky_a.rgb, pow(clamp(y, 0.0, 1.0), 0.55));
    float c = texture2D(noise_tex, r.xz / (abs(y) + 0.3) * 0.085 + params.z * vec2(0.0009, 0.0004)).r;
    sky = mix(sky, mix(vec3(0.16), vec3(1.0, 0.99, 0.97), day), smoothstep(0.52, 0.72, c) * 0.7 * smoothstep(0.02, 0.22, y) * (1.0 - params5.w * 0.6));
    sky += sun_color * pow(max(dot(r, sun_dir), 0.0), 48.0) * 0.8 * (1.0 - params5.w);
    vec3 ground = ground_amb * 0.62 + sun_color * 0.07;
    return mix(ground, sky, smoothstep(-0.10, 0.06, y));
}
#endif

vec3 soft_clip(vec3 c) {
    // gentle highlight shoulder so bright surfaces (snow, sand) keep their shading
    vec3 x = max(c - 0.78, 0.0);
    return min(c, 0.78) + x / (1.0 + x * 4.5);
}

void main() {
    vec3 n = normalize(v_normal);
    vec3 base = v_color.rgb * tint.rgb;
    bool road = params4.z > 0.5;
    float wet_gloss = 0.0;
#ifdef MAXQ
    float mat = sky_b.w;
    float cam_d = length(cam_pos - v_world);
    float glitter = 0.0;
    if (mat > 0.5 && mat < 2.5 && params.y < 0.5) {
        // ground and road: grain that fades into the flat low-poly colour with distance
        // (the noise is mip-mapped, so it never shimmers)
        float near = 1.0 - smoothstep(14.0, 75.0, cam_d);
        vec2 q = v_world.xz;
        vec2 q2 = vec2(q.x * 0.79 - q.y * 0.61, q.x * 0.61 + q.y * 0.79); // turned, so tiles never line up
        vec4 n1 = texture2D(noise_tex, q * 0.021);
        vec4 n2 = texture2D(noise_tex, q2 * 0.17);
        float lo = min(base.r, min(base.g, base.b));
        float hi = max(base.r, max(base.g, base.b));
        float sat = (hi - lo) / max(hi, 1e-3);
        float white = smoothstep(0.62, 0.80, lo);
        // broad, soft tone changes that break up large flat areas
        base *= 1.0 + (n1.r - 0.5) * 0.26 * (1.0 - 0.75 * white);
        // little bumps in the light
        float e = 0.006;
        vec2 bump = vec2(texture2D(noise_tex, q2 * 0.17 + vec2(e, 0.0)).r - n2.r, texture2D(noise_tex, q2 * 0.17 + vec2(0.0, e)).r - n2.r);
        if (mat < 1.5 && params4.z > 0.5) {
            // no grass on the water of the rice fields
            near *= 1.0 - smoothstep(0.25, 0.6, (1.0 - v_color.a) / 0.8);
        }
        if (mat < 1.5) {
            float blades = (texture2D(noise_tex, q * 0.23).g + texture2D(noise_tex, q2 * 0.41).g) * 0.5;
            base *= 1.0 + ((blades - 0.5) * 0.75 + (n2.r - 0.5) * 0.24) * near * (1.0 - 0.8 * white);
            // sunny yellow-green tips against cooler roots
            base = mix(base, base * vec3(1.10, 1.03, 0.80), clamp((blades - 0.48) * 3.0, 0.0, 1.0) * near * step(base.r, base.g) * (1.0 - white));
            n = normalize(n - vec3(bump.x, 0.0, bump.y) * 2.6 * near);
        } else {
            // tarmac: fine grit; gravel and dirt: small stones pressed into the surface
            float grit = texture2D(noise_tex, q2 * 0.62).g;
            float loose = smoothstep(0.14, 0.30, sat) * (1.0 - white);
            vec4 peb = texture2D(noise_tex, q * 0.19);
            // only some cells hold a stone; the rest is packed earth
            float stone = smoothstep(0.22, 0.55, peb.b) * smoothstep(0.62, 0.70, peb.a);
            float st = stone * (peb.a * 1.6 - 1.22) + (n2.r - 0.5) * 0.16;
            base *= 1.0 + mix((grit - 0.5) * 0.36, st + (grit - 0.5) * 0.30, loose) * near;
            n = normalize(n - vec3(bump.x, 0.0, bump.y) * mix(0.7, 1.8, loose) * near);
        }
        if (white > 0.0) {
            // snow crystals catching the sun as the camera moves
            vec4 g = texture2D(noise_tex, q * 0.37);
            float tw = fract(g.a * 17.0 + dot(normalize(cam_pos - v_world), vec3(7.0, 9.0, 5.0)));
            glitter = white * smoothstep(0.80, 0.98, g.b) * smoothstep(0.86, 1.0, tw) * near;
        }
    }
    if (mat > 2.5 && mat < 3.5 && v_sway > 0.02 && params.y < 0.5) {
        // leaves: dappled light and dark clumps over the big low-poly crowns
        float l1 = texture2D(noise_tex, v_world.xz * 0.23 + v_world.y * 0.17).r;
        vec4 l2 = texture2D(noise_tex, vec2(v_world.x * 0.105 + v_world.z * 0.083, v_world.y * 0.125 - v_world.z * 0.05));
        float near = 1.0 - smoothstep(25.0, 110.0, cam_d);
        // (flags, cloth and blossom sway too, but stay plain)
        float leafy = smoothstep(-0.10, 0.05, base.g - max(base.r, base.b));
        base *= 1.0 + ((l1 - 0.5) * 0.30 + ((l2.b - 0.45) * 0.26 + (l2.a - 0.5) * 0.22) * near) * (0.12 + 0.88 * leafy);
    }
#endif
    if (params.y < 0.5) {
        // fresh snow settles on upward faces (roads get a thinner, packed layer)
        if (params5.x > 0.0) {
            float up = smoothstep(0.45, 0.92, v_normal.y);
            base = mix(base, vec3(0.94, 0.96, 1.0), params5.x * up * (road ? 0.45 : 0.85));
        }
        // rain: everything darker and a little shiny (roads carry baked wetness/puddles;
        // y > 1.5 = time-based weather, roads are baked dry and get wet here)
        float wet = params5.y;
        bool wet_roads = wet > 1.5;
        if (wet_roads) { wet -= 2.0; }
        if (wet > 0.0 && !road) {
            base *= 1.0 - 0.2 * wet;
            wet_gloss = wet * 0.3 * smoothstep(0.3, 0.9, v_normal.y);
        }
        if (wet > 0.0 && road && wet_roads) {
            base *= 1.0 - 0.32 * wet;
            wet_gloss = wet * 0.55;
        }
    }
    vec3 to_cam = cam_pos - v_world;
    float dist = length(to_cam);
    vec3 view = to_cam / max(dist, 1e-4);
    // two-sided lighting for thin geometry, but keep authored normals (grass = up) intact
    if (!gl_FrontFacing && dot(n, view) < 0.0) { n = -n; }
    float d = dot(n, sun_dir);
    float wrap = clamp((d + 0.25) / 1.25, 0.0, 1.0);
    wrap = mix(wrap, smoothstep(0.15, 0.6, wrap), 0.35);
    float sh = 1.0;
    if (params2.z > 0.0 && wrap > 0.0) {
        vec3 sc = v_shadow;
        vec2 edge = min(sc.xy, 1.0 - sc.xy);
        float inside = clamp(min(edge.x, edge.y) * 14.0, 0.0, 1.0);
        if (inside > 0.0 && sc.z < 1.0) {
            float slope = 1.0 + 3.0 * (1.0 - clamp(d, 0.0, 1.0));
            // full soft filter up close; far away a 2x2 bilinear tap is indistinguishable
            float s;
#ifdef MAXQ
            if (dist < 70.0) {
                s = shadow_soft(sc, slope, normalize(v_normal)) * smoothstep(-0.03, 0.09, d);
            } else {
                s = shadow_bilinear(sc, slope * 1.5);
            }
            float outer = inside < 0.999 && maxp.z > 0.0 ? shadow_far_tap(v_world, v_normal, slope) : 1.0;
            sh = mix(1.0, mix(outer, s, inside), params2.z);
        } else if (maxp.z > 0.0) {
            float slope = 1.0 + 3.0 * (1.0 - clamp(d, 0.0, 1.0));
            sh = mix(1.0, shadow_far_tap(v_world, v_normal, slope), params2.z);
        }
#else
            if (dist < 45.0) {
                s = shadow_pcf(sc, slope);
            } else {
                s = shadow_bilinear(sc, slope * 1.5);
            }
            sh = mix(1.0, s, inside * params2.z);
        }
#endif
    }
#ifdef MAXQ
    // cloud shadows sailing over the land
    if (sky_a.w > 0.0) {
        float cl = texture2D(noise_tex, v_world.xz * 0.00115 + params.z * vec2(0.0016, 0.0009)).r;
        sh *= 1.0 - sky_a.w * smoothstep(0.50, 0.66, cl);
    }
#endif
    // faces turned away from the sun count as shadowed so the terminator matches cast shadows
    float direct = wrap * sh;
    float hemi = n.y * 0.5 + 0.5;
    vec3 amb = mix(ground_amb, sky_amb, hemi) * mix(0.7, 1.12, hemi) * v_ao;
    // shadowed areas pick up a gentle cool sky tint, never black
    amb *= mix(vec3(1.02, 1.04, 1.13), vec3(1.0), sh);
    // soft sky fill from the side opposite the sun lifts self-shadowed faces
    vec3 fill_dir = normalize(vec3(-sun_dir.x, 0.35, -sun_dir.z));
    float fill = max(dot(n, fill_dir), 0.0) * 0.22;
    vec3 lit = base * (amb + sky_amb * fill * v_ao + sun_color * direct * 0.85 * mix(1.0, v_ao, 0.5));
#ifdef MAXQ
    if (mat > 2.5 && mat < 3.5 && v_sway > 0.02) {
        // sunlight glowing through leaves when you look towards the sun
        float back = pow(clamp(dot(-view, sun_dir) * 0.5 + 0.5, 0.0, 1.0), 4.0);
        float thin = clamp(v_sway * 1.6, 0.25, 1.0);
        lit += base * vec3(1.05, 1.12, 0.62) * sun_color * back * thin * (0.18 + 0.42 * sh);
    }
#endif
    // specular glint (car paint, water-ish props)
    float spec = 0.0;
    float gloss = max(params2.x, wet_gloss);
    if (road) {
        gloss = (1.0 - v_color.a) * 1.25;
    }
    if (gloss > 0.0) {
        vec3 h = normalize(sun_dir + view);
        float nh = max(dot(n, h), 0.0);
        spec = pow(nh, 24.0 + gloss * 90.0) * gloss * sh * step(0.0, d);
        float fres = pow(1.0 - clamp(dot(n, view), 0.0, 1.0), 4.0);
#ifdef MAXQ
        float ndv = clamp(dot(n, view), 0.0, 1.0);
        vec3 rn = n;
        if (road) {
            // wet roads and flooded paddies ripple a little
            vec2 rp = v_world.xz * 0.22 + params.z * vec2(0.012, 0.017);
            float r0 = texture2D(noise_tex, rp).r;
            rn = normalize(n + vec3(texture2D(noise_tex, rp + vec2(0.01, 0.0)).r - r0, 0.0, texture2D(noise_tex, rp + vec2(0.0, 0.01)).r - r0) * 0.9);
        }
        vec3 env = env_color(reflect(-view, rn));
        float occ = 0.35 + 0.65 * sh;
        if (mat > 3.5 && mat < 4.5) {
            // clear-coated paint: a soft mirror of the sky, a tight sun glint, fine flakes
            float f0 = 0.055 + 0.70 * pow(1.0 - ndv, 5.0);
            vec2 fl = v_local.xz * 9.0 + v_local.y * 7.0;
            float flake = texture2D(noise_tex, fl).g;
            lit *= 1.0 + (flake - 0.5) * 0.10;
            lit = mix(lit, env, clamp(f0 * gloss * 1.35, 0.0, 0.85) * occ);
            lit += sun_color * (pow(nh, 420.0) * 1.6 + spec * 0.7) * sh * step(0.0, d);
            spec = max(spec, pow(nh, 420.0) * sh);
        } else if (mat > 4.5) {
            float f0 = 0.10 + 0.80 * pow(1.0 - ndv, 4.0);
            lit = mix(lit, env, clamp(f0, 0.0, 0.9)) + sun_color * pow(nh, 300.0) * 1.8 * sh;
        } else {
            float f0 = 0.03 + 0.92 * pow(1.0 - ndv, 4.0);
            lit = mix(lit, env, clamp(f0 * smoothstep(0.12, 0.75, gloss), 0.0, 0.92));
            lit += sun_color * spec * 1.4;
        }
#else
        lit += sun_color * spec * 1.4 + sky_amb * fres * gloss * 0.35;
#endif
    }
#ifdef MAXQ
    if (glitter > 0.0) {
        lit += sun_color * glitter * sh * 0.9;
        spec = max(spec, glitter * sh);
    }
#endif
    // headlights (night): soft-edged cones, smooth distance falloff, wrapped diffuse for the
    // low-poly faces and a glint on glossy paint and the rubbered / wet road
    if (params6.x > 0.5) {
        vec3 lamp = vec3(0.0);
        vec3 lamp_spec = vec3(0.0);
        for (int i = 0; i < 10; i++) {
            if (float(i) >= params6.x) { break; }
            vec3 L = light_pos[i].xyz - v_world;
            float ld = length(L);
            vec3 l = L / max(ld, 1e-3);
            float cone = smoothstep(light_dir[i].w, light_col[i].w, dot(-l, light_dir[i].xyz));
            float fall = clamp(1.0 - ld / light_pos[i].w, 0.0, 1.0);
            fall *= fall;
            // no blinding hot spot right in front of the bumper
            fall *= smoothstep(0.0, 3.0, ld);
            float ndl = clamp(dot(n, l) * 0.7 + 0.3, 0.0, 1.0);
            vec3 c = light_col[i].rgb * cone * fall;
            lamp += c * ndl;
            if (gloss > 0.0) {
                vec3 hl = normalize(l + view);
                lamp_spec += c * pow(max(dot(n, hl), 0.0), 20.0 + gloss * 80.0) * gloss;
            }
        }
        // a car right in front of the lamps stays coloured instead of burning out to white
        float peak = max(max(lamp.r, lamp.g), max(lamp.b, 1e-3));
        lamp *= min((1.1 + (peak - 1.1) * 0.3) / peak, 1.0);
        lamp_spec /= 1.0 + 2.0 * max(max(lamp_spec.r, lamp_spec.g), lamp_spec.b);
        lit += base * lamp * v_ao + lamp_spec * 1.2;
    }
    float rim = pow(1.0 - clamp(dot(n, view), 0.0, 1.0), 3.0) * params.w;
    lit += rim * mix(sky_amb, sun_color, 0.6) * 0.3 * (0.5 + 0.5 * sh);
    lit = soft_clip(lit);
    vec3 col = mix(lit, base, params.y);
    // aerial perspective: fog warms up towards the sun
    float f = 1.0 - exp(-pow(dist * params.x, 1.5));
    if (params4.w > 0.0) { f = min(f, params4.w); }
    float toward_sun = pow(max(dot(-view, sun_dir), 0.0), 6.0);
    vec3 fogc = mix(fog_color, fog_sun, toward_sun);
    col = mix(col, fogc, clamp(f, 0.0, 1.0));
    float a = 1.0;
    if (params3.y > 1.5) {
        a = v_color.a * tint.a;
#ifdef MAXQ
        // glass turns into a mirror at grazing angles
        if (mat > 4.5) { a = clamp(a + 0.6 * pow(1.0 - clamp(dot(n, view), 0.0, 1.0), 3.0) + spec, 0.0, 1.0); }
#endif
    } else if (params3.y > 0.5) {
        float emissive = params.y * clamp((max(tint.r, max(tint.g, tint.b)) - 1.0) * 2.5, 0.0, 1.0);
        a = clamp(emissive + max(spec - 0.15, 0.0) * 0.5, 0.0, 1.0) * (1.0 - f);
    }
    gl_FragColor = vec4(col, a);
}
"#
        )
    };
}

pub const WORLD_FS: &str = world_fs!("");
pub const WORLD_FS_MAX: &str = world_fs!("#define MAXQ 1\n");

/// Shadow-map depth pass: packs ortho depth into RGBA8 (portable, no depth textures needed).
pub const SHADOW_VS: &str = concat!(
    "#version 100\n",
    r#"
attribute vec3 in_pos;
attribute vec3 in_normal;
attribute vec4 in_color;
uniform mat4 view_proj;
uniform mat4 model;
uniform vec4 params; // z time, y sway enabled
varying float v_depth;
"#,
    wind_fn!(),
    r#"
void main() {
    vec4 w = model * vec4(in_pos, 1.0);
    if (params.y > 0.5 && in_color.a < 254.5) {
        w.xyz += wind_offset(w.xyz, (255.0 - in_color.a) / 200.0, params.z);
    }
    gl_Position = view_proj * w;
    v_depth = gl_Position.z * 0.5 + 0.5;
}
"#
);

pub const SHADOW_FS: &str = concat!(
    frag_header!(),
    r#"
varying float v_depth;
void main() {
    vec4 enc = vec4(1.0, 255.0, 65025.0, 16581375.0) * clamp(v_depth, 0.0, 0.99999);
    enc = fract(enc);
    enc -= enc.yzww * vec4(1.0 / 255.0, 1.0 / 255.0, 1.0 / 255.0, 0.0);
    gl_FragColor = enc;
}
"#
);

/// Sky dome: per-pixel gradient, sun disc + glow, soft horizon haze.
pub const SKY_VS: &str = r#"#version 100
attribute vec3 in_pos;
attribute vec3 in_normal;
attribute vec4 in_color;
uniform mat4 view_proj;
uniform mat4 model;
varying vec3 v_dir;
void main() {
    v_dir = in_pos;
    vec4 p = view_proj * (model * vec4(in_pos, 1.0));
    gl_Position = p.xyww; // at the far plane
    gl_Position.z = p.w * 0.99999;
}
"#;

macro_rules! sky_fs {
    ($def:expr) => {
        concat!(
    frag_header!(),
    $def,
    r#"
varying vec3 v_dir;
uniform vec3 sky_top;
uniform vec3 sky_horizon;
uniform vec3 fog_color;
uniform vec3 sun_dir;
uniform vec3 sun_color;
uniform vec4 params; // x out mode, y sun size, z glow strength, w time
uniform vec4 params2; // x overcast, y lightning flash, z precipitation, w night
uniform vec4 params3; // x aurora, y fair-weather cloud cover (MAXQ)

#ifdef MAXQ
uniform sampler2D noise_tex;
// the big shapes; the fine frizz is looked up once per pixel, or it would tear between steps
float cloud_field(vec2 p) {
    return texture2D(noise_tex, p).r * 0.62 + texture2D(noise_tex, p * 2.3 + 0.37).r * 0.38;
}
// Fair-weather cumulus: a flat-based layer whose tops swell with a noise field. The view ray is
// followed up through the layer to where it enters a cloud, so the puffs have real sides, lit
// from the sun's side. rgb premultiplied, a cover.
vec4 cumulus(vec3 d, vec3 light, vec3 dark, float cover, float time) {
    const float TALL = 0.40;
    float inv = 1.0 / (d.y + 0.045);
    vec2 drift = time * vec2(0.00055, 0.00022);
    vec2 sun2 = normalize(sun_dir.xz + 1e-4) * 0.018;
    float th = mix(0.66, 0.44, cover);
    vec2 p0 = d.xz * inv * 0.050 + drift;
    float frizz = (texture2D(noise_tex, p0 * 6.1 + 0.71).r - 0.5) * 0.13 + (texture2D(noise_tex, p0 * 14.0 + 0.13).r - 0.5) * 0.05;
    th -= frizz;
    float alpha = 0.0;
    vec3 best = vec3(0.0); // field, plane position
    float bk = 0.0;
    float pk = 0.0;
    float pd = -1.0;
    for (int i = 0; i < 36; i++) {
        float k = float(i) / 35.0;
        vec2 p = d.xz * ((1.0 + TALL * k) * inv) * 0.050 + drift;
        float f = cloud_field(p) - th;
        float top = smoothstep(0.0, 0.19, f);
        float dd = top - k;
        if (dd > 0.0 && pd < 0.0 && i > 0) {
            // between two steps: where exactly the ray goes in
            k = mix(pk, k, pd / (pd - dd));
            p = d.xz * ((1.0 + TALL * k) * inv) * 0.050 + drift;
            f = cloud_field(p) - th;
            top = smoothstep(0.0, 0.19, f);
        }
        float a = smoothstep(-0.16, 0.0, dd) * smoothstep(0.0, 0.34, top);
        if (a > alpha) {
            alpha = a;
            best = vec3(f, p);
            bk = k;
        }
        if (dd > 0.0 && a > 0.97) { break; }
        pk = k;
        pd = dd;
    }
    if (alpha < 0.004) { return vec4(0.0); }
    float shade = cloud_field(best.yz + sun2) - th - best.x; // thicker towards the sun = in shade
    float l = clamp(0.44 + 0.56 * bk - shade * 4.2 - smoothstep(0.05, 0.30, best.x) * (1.0 - bk) * 0.22 + frizz * 0.8, 0.0, 1.0);
    return vec4(mix(dark, light, l) * alpha, alpha);
}
#endif

float hash(vec2 p) { return fract(sin(dot(p, vec2(127.1, 311.7))) * 43758.5453); }
float vnoise(vec2 p) {
    vec2 i = floor(p);
    vec2 f = fract(p);
    f = f * f * (3.0 - 2.0 * f);
    return mix(mix(hash(i), hash(i + vec2(1.0, 0.0)), f.x), mix(hash(i + vec2(0.0, 1.0)), hash(i + vec2(1.0, 1.0)), f.x), f.y);
}

void main() {
    vec3 d = normalize(v_dir);
    float y = d.y;
    float t = pow(clamp(y, 0.0, 1.0), 0.55);
    vec3 col = mix(sky_horizon, sky_top, t);
    // warm band right at the horizon, cool haze below it
    col = mix(col, fog_color, smoothstep(0.06, -0.04, y));
    float s = max(dot(d, sun_dir), 0.0);
    float glow = pow(s, 10.0) * 0.16 + pow(s, 64.0) * 0.3;
    col += sun_color * glow * params.z * vec3(1.0, 0.92, 0.8);
    float night = params2.w;
    // the moon is a little bigger than the sun disc, pale and softly mottled
    float size = params.y * (1.0 + 0.6 * night);
    float disc = smoothstep(1.0 - size * 1.25, 1.0 - size, s) * params.z;
    vec3 disc_col = mix(vec3(1.0, 0.98, 0.9), vec3(0.90, 0.93, 1.0) * (0.86 + 0.14 * vnoise(d.xz * 700.0 + d.y * 300.0)), night);
    if (night > 0.01 && y > 0.0) {
        // stars on a grid projected onto a dome; a few bright ones twinkle
        vec2 g = d.xz / (y + 0.3) * 60.0;
        vec2 cell = floor(g);
        float h = hash(cell);
        vec2 off = vec2(hash(cell + 1.7), hash(cell + 3.1)) - 0.5;
        float r = length(fract(g) - 0.5 - off * 0.6);
        float bright = clamp((h - 0.975) / 0.025, 0.0, 1.0);
        float tw = 0.65 + 0.35 * sin(params.w * (1.5 + h * 3.0) + h * 90.0);
        float star = step(0.975, h) * smoothstep(0.09 + 0.06 * bright, 0.0, r) * (0.35 + bright * 0.9) * tw;
        // a faint milky way band of dust and tiny stars
        float band = exp(-pow(dot(d, normalize(vec3(0.55, 0.25, -0.8))) * 3.2, 2.0));
        float dust = vnoise(d.xz / (y + 0.3) * 9.0) * 0.6 + vnoise(d.xz / (y + 0.3) * 23.0) * 0.4;
        float fade = smoothstep(0.02, 0.28, y) * (1.0 - min(1.0, params2.x * 1.3));
        col += (vec3(0.85, 0.9, 1.0) * star + vec3(0.10, 0.11, 0.18) * band * dust) * fade * night;
        // northern lights: slow green curtains with a violet hem, rays converging overhead
        float au = params3.x * night;
        if (au > 0.01) {
            vec2 p = d.xz / (y + 0.12);
            float tt = params.w * 0.04;
            float a = 0.0;
            for (int k = 0; k < 2; k++) {
                float fk = float(k);
                float centre = sin(p.x * 0.32 + fk * 2.3 + tt) * 0.8 + fk * 1.4 - 0.9 + 0.7 * vnoise(vec2(p.x * 0.9 + tt * 2.0, fk * 7.0));
                float dist = p.y - centre;
                // sharp lower edge, long soft fade upwards (like real curtains)
                float curtain = exp(-dist * dist * (dist < 0.0 ? 18.0 : 2.2));
                float rays = 0.45 + 0.55 * vnoise(vec2(p.x * 7.0 + tt * 5.0, fk * 3.0));
                a += curtain * rays * (1.0 - 0.35 * fk);
            }
            vec3 ac = mix(vec3(0.22, 1.0, 0.55), vec3(0.72, 0.38, 0.95), smoothstep(0.3, 0.75, y));
            float afade = smoothstep(0.02, 0.22, y) * (1.0 - min(1.0, params2.x * 1.4));
            col += ac * a * afade * au * 0.6;
        }
    }
    float cl_a = 0.0;
#ifdef MAXQ
    if (y > 0.004 && params3.y > 0.0) {
        float fair = params3.y * (1.0 - smoothstep(0.35, 0.8, params2.x));
        vec3 tint = sun_color / max(max(sun_color.r, sun_color.g), max(sun_color.b, 1e-3));
        vec3 light = mix(vec3(1.0, 0.995, 0.98), tint, 0.55) * mix(1.02, 0.13, night);
        vec3 dark = mix(mix(sky_horizon, sky_top, 0.45), vec3(0.62, 0.66, 0.76), 0.45) * mix(0.96, 0.10 / 0.6, night);
        vec4 cu = cumulus(d, light, dark, params3.y, params.w);
        // silver lining round the sun, haze towards the horizon
        cu.rgb += light * pow(s, 9.0) * cu.a * (1.0 - cu.a) * 0.9 * (1.0 - night);
        float haze = 1.0 - exp(-y * 9.0);
        cu.rgb = mix(col * cu.a, cu.rgb, 0.25 + 0.75 * haze);
        cu *= smoothstep(0.004, 0.09, y) * smoothstep(0.0, 0.2, fair);
        // thin high streaks
        float ci = texture2D(noise_tex, d.xz / (y + 0.2) * vec2(0.028, 0.10) + params.w * 0.0002).r * 0.6 + texture2D(noise_tex, d.xz / (y + 0.2) * vec2(0.09, 0.31)).r * 0.4;
        col = mix(col, light, smoothstep(0.50, 0.85, ci) * 0.34 * smoothstep(0.05, 0.4, y) * (1.0 - night * 0.8) * smoothstep(0.0, 0.2, fair));
        col = col * (1.0 - cu.a) + cu.rgb;
        cl_a = cu.a;
    }
#endif
    col = mix(col, disc_col, disc * (1.0 - cl_a));
    // overcast / rain cloud deck: soft billows on a plane above, drifting with time
    float oc = params2.x;
    if (oc > 0.01 && y > -0.05) {
        vec2 uv = d.xz / (max(y, 0.0) + 0.09) * 0.55 + vec2(params.w * 0.012, params.w * 0.005);
        float n = vnoise(uv) * 0.5 + vnoise(uv * 2.1 + 3.7) * 0.28 + vnoise(uv * 4.3 - 1.3) * 0.14 + vnoise(uv * 8.9) * 0.08;
        float th = mix(0.78, 0.12, oc);
        float cover = smoothstep(th - 0.12, th + 0.22, n) * smoothstep(-0.05, 0.12, y);
        // lit tops, heavy grey bellies when it pours
        vec3 light = mix(vec3(0.93, 0.93, 0.94), vec3(0.66, 0.68, 0.72), params2.z);
        vec3 dark = mix(vec3(0.66, 0.68, 0.73), vec3(0.34, 0.36, 0.41), params2.z);
        vec3 cloud = mix(dark, light, smoothstep(0.35, 0.95, n));
        cloud = mix(cloud, sky_horizon, (1.0 - smoothstep(0.0, 0.3, y)) * 0.65);
        cloud *= mix(1.0, 0.09, night);
        cloud += vec3(0.55, 0.57, 0.68) * params2.y * (0.4 + 0.6 * n);
        col = mix(col, cloud, cover * min(1.0, 0.35 + oc));
    }
    col += vec3(0.25, 0.26, 0.32) * params2.y;
    float a = 1.0;
    if (params.x > 0.5) {
        a = clamp(disc + pow(s, 24.0) * 0.55, 0.0, 1.0) * (1.0 - cl_a * 0.85);
    }
    gl_FragColor = vec4(col, a);
}
"#
        )
    };
}

pub const SKY_FS: &str = sky_fs!("");
pub const SKY_FS_MAX: &str = sky_fs!("#define MAXQ 1\n");

/// Opaque stylised water: vertex waves, fresnel sky tint, depth colour, shoreline foam, sparkles.
/// Vertex colour alpha = water depth (0..4 m mapped to 0..255).
pub const WATER_VS: &str = r#"#version 100
attribute vec3 in_pos;
attribute vec3 in_normal;
attribute vec4 in_color;
uniform mat4 view_proj;
uniform vec4 params; // x fog, y out mode, z time, w wave amp
varying vec4 v_color;
varying vec3 v_world;
varying vec3 v_normal;
void main() {
    vec3 p = in_pos;
    float t = params.z;
    float depth = in_color.a / 255.0 * 4.0;
    float amp = params.w * clamp(depth * 0.8, 0.15, 1.0);
    float w1 = sin(p.x * 0.21 + t * 1.3) * cos(p.z * 0.17 + t * 0.9);
    float w2 = sin((p.x + p.z) * 0.37 - t * 1.9) * 0.5;
    p.y += (w1 + w2) * amp;
    // analytic normal
    float dx = 0.21 * cos(p.x * 0.21 + t * 1.3) * cos(p.z * 0.17 + t * 0.9) + 0.37 * 0.5 * cos((p.x + p.z) * 0.37 - t * 1.9);
    float dz = -0.17 * sin(p.x * 0.21 + t * 1.3) * sin(p.z * 0.17 + t * 0.9) + 0.37 * 0.5 * cos((p.x + p.z) * 0.37 - t * 1.9);
    v_normal = normalize(vec3(-dx * amp, 1.0, -dz * amp));
    v_world = p;
    v_color = in_color / 255.0;
    gl_Position = view_proj * vec4(p, 1.0);
}
"#;

macro_rules! water_fs {
    ($def:expr) => {
        concat!(
    frag_header!(),
    $def,
    r#"
varying vec4 v_color;
varying vec3 v_world;
varying vec3 v_normal;
uniform vec3 sun_dir;
uniform vec3 sun_color;
uniform vec3 sky_color;
uniform vec3 fog_color;
uniform vec3 fog_sun;
uniform vec3 cam_pos;
uniform vec3 shallow;
uniform vec4 params;
#ifdef MAXQ
uniform sampler2D reflection; // the scene mirrored in the water plane
uniform sampler2D noise_tex;
uniform vec4 refl; // xy viewport origin (px), zw 1 / viewport size (px); z = 0: no mirror image
#endif

float hash(vec2 p) { return fract(sin(dot(p, vec2(127.1, 311.7))) * 43758.5453); }
float vnoise(vec2 p) {
    vec2 i = floor(p);
    vec2 f = fract(p);
    f = f * f * (3.0 - 2.0 * f);
    return mix(mix(hash(i), hash(i + vec2(1.0, 0.0)), f.x), mix(hash(i + vec2(0.0, 1.0)), hash(i + vec2(1.0, 1.0)), f.x), f.y);
}

void main() {
    float t = params.z;
    float depth = v_color.a * 4.0;
    // small ripples perturb the normal
    vec2 q = v_world.xz;
    float r1 = vnoise(q * 0.55 + vec2(t * 0.35, t * 0.21));
    float r2 = vnoise(q * 1.3 - vec2(t * 0.27, -t * 0.4));
    vec3 n = normalize(v_normal + vec3(r1 - 0.5, 0.0, r2 - 0.5) * 0.22);
    vec3 to_cam = cam_pos - v_world;
    float dist = length(to_cam);
    vec3 v = to_cam / dist;
#ifdef MAXQ
    // two crossing trains of fine waves (mip-mapped, so far water calms down by itself)
    vec2 w1 = q * 0.075 + t * vec2(0.012, 0.008);
    vec2 w2 = q * vec2(0.19, 0.16) - t * vec2(0.017, -0.013);
    float h1 = texture2D(noise_tex, w1).r;
    float h2 = texture2D(noise_tex, w2).r;
    vec2 g1 = vec2(texture2D(noise_tex, w1 + vec2(0.006, 0.0)).r - h1, texture2D(noise_tex, w1 + vec2(0.0, 0.006)).r - h1);
    vec2 g2 = vec2(texture2D(noise_tex, w2 + vec2(0.006, 0.0)).r - h2, texture2D(noise_tex, w2 + vec2(0.0, 0.006)).r - h2);
    vec2 slope = (g1 * 1.5 + g2 * 1.2);
    n = normalize(vec3(v_normal.x * 0.6 - slope.x, 1.0, v_normal.z * 0.6 - slope.y));
#endif
    float ndv = clamp(dot(n, v), 0.0, 1.0);
    float fres = 0.08 + 0.72 * pow(1.0 - ndv, 4.0);
    vec3 deep = v_color.rgb;
    vec3 body = mix(shallow, deep, smoothstep(0.0, 2.6, depth));
#ifdef MAXQ
    // light dancing on the bottom of the shallows
    float ca = texture2D(noise_tex, q * 0.11 + slope * 0.4 + t * 0.006).b;
    float cb = texture2D(noise_tex, q * 0.13 - slope * 0.3 - t * 0.005).b;
    body *= 1.0 + pow(1.0 - min(ca, cb), 5.0) * 1.1 * smoothstep(2.6, 0.2, depth);
#endif
    vec3 lit = body * (0.62 + 0.45 * max(dot(n, sun_dir), 0.0) * sun_color);
    vec3 mirror = sky_color;
#ifdef MAXQ
    if (refl.z > 0.0) {
        vec2 uv = (gl_FragCoord.xy - refl.xy) * refl.zw;
        // ripples drag the mirror image about, mostly up and down, less far away
        uv += vec2(slope.x * 0.35, slope.y * 0.9 + abs(slope.x) * 0.25) * 0.55 / (1.0 + dist * 0.02);
        mirror = texture2D(reflection, clamp(uv, vec2(0.003), vec2(0.997))).rgb;
    }
    fres = 0.05 + 0.90 * pow(1.0 - ndv, 3.6);
    // the mirror fades out where the water is only a film over the sand
    fres *= smoothstep(0.0, 0.35, depth);
#endif
    vec3 col = mix(lit, mirror, fres);
    // sun sparkle
    vec3 h = normalize(sun_dir + v);
    float nh = max(dot(n, h), 0.0);
    float glint = pow(nh, 220.0) * 2.2;
    float sparkle = step(0.82, vnoise(q * 3.1 + t * 1.7)) * pow(nh, 30.0) * 0.9;
    float spec = glint + sparkle;
    col += sun_color * spec;
    // shoreline foam: animated band where the water gets shallow
    float band = 0.25 + 0.12 * sin(t * 1.4 + vnoise(q * 0.4) * 6.0);
    float foam = smoothstep(band + 0.25, band, depth) * smoothstep(0.35, 0.65, vnoise(q * 1.7 + vec2(t * 0.2, 0.0)) + 0.35);
    foam = max(foam, smoothstep(0.12, 0.0, depth));
    col = mix(col, vec3(0.97, 0.98, 1.0), foam * 0.85);
    float f = 1.0 - exp(-pow(dist * params.x, 1.5));
    float toward_sun = pow(max(dot(-v, sun_dir), 0.0), 6.0);
    col = mix(col, mix(fog_color, fog_sun, toward_sun), clamp(f, 0.0, 1.0));
    float a = 1.0;
    if (params.y > 0.5) {
        a = clamp(spec * 0.9, 0.0, 1.0) * (1.0 - f);
    }
    gl_FragColor = vec4(min(col, vec3(1.0)), a);
}
"#
        )
    };
}

pub const WATER_FS: &str = water_fs!("");
pub const WATER_FS_MAX: &str = water_fs!("#define MAXQ 1\n");

// ---------------------------------------------------------------- post-processing

pub const POST_VS: &str = r#"#version 100
attribute vec2 in_pos;
uniform vec4 rect; // source uv rect (x, y, w, h)
varying vec2 v_uv;
varying vec2 v_local;
varying vec2 v_radial;
void main() {
    v_local = in_pos;
    v_radial = (in_pos - 0.5) * rect.zw;
    v_uv = rect.xy + in_pos * rect.zw;
    gl_Position = vec4(in_pos * 2.0 - 1.0, 0.0, 1.0);
}
"#;

/// Bright pass + 4-tap box downsample: bloom source = colour * mask (alpha), plus a soft luma knee.
pub const BRIGHT_FS: &str = concat!(
    frag_header!(),
    r#"
varying vec2 v_uv;
varying vec2 v_local;
uniform sampler2D tex;
uniform vec4 texel; // xy = source texel size, z = luma threshold, w = luma knee strength
vec3 pick(vec2 uv) {
    vec4 c = texture2D(tex, uv);
    float l = dot(c.rgb, vec3(0.299, 0.587, 0.114));
    float k = clamp((l - texel.z) / (1.0 - texel.z), 0.0, 1.0);
    return c.rgb * max(c.a, k * k * texel.w);
}
void main() {
    vec2 o = texel.xy;
    vec3 c = pick(v_uv + vec2(-o.x, -o.y)) + pick(v_uv + vec2(o.x, -o.y)) + pick(v_uv + vec2(-o.x, o.y)) + pick(v_uv + vec2(o.x, o.y));
    gl_FragColor = vec4(c * 0.25, 1.0);
}
"#
);

/// Plain 4-tap box downsample
pub const DOWN_FS: &str = concat!(
    frag_header!(),
    r#"
varying vec2 v_uv;
varying vec2 v_local;
uniform sampler2D tex;
uniform vec4 texel;
void main() {
    vec2 o = texel.xy;
    vec3 c = texture2D(tex, v_uv + vec2(-o.x, -o.y)).rgb + texture2D(tex, v_uv + vec2(o.x, -o.y)).rgb + texture2D(tex, v_uv + vec2(-o.x, o.y)).rgb + texture2D(tex, v_uv + vec2(o.x, o.y)).rgb;
    gl_FragColor = vec4(c * 0.25, 1.0);
}
"#
);

/// 9-tap gaussian using linear filtering (5 fetches). texel.xy = direction * texel size
pub const BLUR_FS: &str = concat!(
    frag_header!(),
    r#"
varying vec2 v_uv;
varying vec2 v_local;
uniform sampler2D tex;
uniform vec4 texel;
void main() {
    vec2 d = texel.xy;
    vec3 c = texture2D(tex, v_uv).rgb * 0.2270270270;
    c += texture2D(tex, v_uv + d * 1.3846153846).rgb * 0.3162162162;
    c += texture2D(tex, v_uv - d * 1.3846153846).rgb * 0.3162162162;
    c += texture2D(tex, v_uv + d * 3.2307692308).rgb * 0.0702702703;
    c += texture2D(tex, v_uv - d * 3.2307692308).rgb * 0.0702702703;
    gl_FragColor = vec4(c, 1.0);
}
"#
);

/// Final composite: optional FXAA, bloom, cozy colour grading, vignette.
macro_rules! composite_fs {
    ($def:expr) => {
        concat!(
    frag_header!(),
    $def,
    r#"
varying vec2 v_uv;
varying vec2 v_local;
uniform sampler2D scene;
uniform sampler2D bloom1;
uniform sampler2D bloom2;
uniform vec4 texel;   // xy scene texel size, z fxaa on, w bloom strength
uniform vec3 lift;    // shadow tint
uniform vec3 gain;    // highlight tint
uniform vec4 grade;   // x saturation, y contrast, z vignette, w warmth
uniform vec4 extra;   // x aspect (w/h), y softness, z time, w exposure
uniform vec4 motion;  // x speed streak amount (0..1)
varying vec2 v_radial;
#ifdef MAXQ
uniform sampler2D occlusion; // ambient occlusion in r (1 = open)
uniform sampler2D shafts;    // sun shafts
uniform vec4 rect;
uniform vec4 sun;   // xy sun position in the viewport (0..1), z flare strength, w shaft strength
uniform vec4 sun_c; // rgb sun colour, w occlusion strength
#endif

float luma(vec3 c) { return dot(c, vec3(0.299, 0.587, 0.114)); }

vec3 fxaa(vec2 uv) {
    vec2 px = texel.xy;
    vec3 rgbNW = texture2D(scene, uv + vec2(-1.0, -1.0) * px).rgb;
    vec3 rgbNE = texture2D(scene, uv + vec2(1.0, -1.0) * px).rgb;
    vec3 rgbSW = texture2D(scene, uv + vec2(-1.0, 1.0) * px).rgb;
    vec3 rgbSE = texture2D(scene, uv + vec2(1.0, 1.0) * px).rgb;
    vec3 rgbM = texture2D(scene, uv).rgb;
    float lNW = luma(rgbNW);
    float lNE = luma(rgbNE);
    float lSW = luma(rgbSW);
    float lSE = luma(rgbSE);
    float lM = luma(rgbM);
    float lMin = min(lM, min(min(lNW, lNE), min(lSW, lSE)));
    float lMax = max(lM, max(max(lNW, lNE), max(lSW, lSE)));
    if (lMax - lMin < max(0.04, lMax * 0.1)) {
        return rgbM;
    }
    vec2 dir = vec2(-((lNW + lNE) - (lSW + lSE)), ((lNW + lSW) - (lNE + lSE)));
    float reduce = max((lNW + lNE + lSW + lSE) * 0.03125, 1.0 / 128.0);
    float rcp = 1.0 / (min(abs(dir.x), abs(dir.y)) + reduce);
    dir = clamp(dir * rcp, -8.0, 8.0) * px;
    vec3 a = 0.5 * (texture2D(scene, uv + dir * (1.0 / 3.0 - 0.5)).rgb + texture2D(scene, uv + dir * (2.0 / 3.0 - 0.5)).rgb);
    vec3 b = a * 0.5 + 0.25 * (texture2D(scene, uv - dir * 0.5).rgb + texture2D(scene, uv + dir * 0.5).rgb);
    float lB = luma(b);
    if (lB < lMin || lB > lMax) {
        return a;
    }
    return b;
}

void main() {
    vec3 c;
    if (texel.z > 0.5) {
        c = fxaa(v_uv);
    } else {
        c = texture2D(scene, v_uv).rgb;
    }
#ifdef MAXQ
    // crisp up fine detail a little (the blur of the resolve), then settle things in place
    // with ambient occlusion
    vec3 nb = texture2D(scene, v_uv + vec2(texel.x, 0.0)).rgb + texture2D(scene, v_uv - vec2(texel.x, 0.0)).rgb + texture2D(scene, v_uv + vec2(0.0, texel.y)).rgb + texture2D(scene, v_uv - vec2(0.0, texel.y)).rgb;
    c = clamp(c + (c - nb * 0.25) * 0.28, 0.0, 1.0);
    float ao = mix(1.0, texture2D(occlusion, v_uv).r, sun_c.w);
    c *= mix(vec3(0.42, 0.38, 0.50), vec3(1.0), ao);
#endif
    // speed streaks: gentle radial blur towards the edges at very high speed
    if (motion.x > 0.001) {
        vec2 p = v_local - 0.5;
        float edge = smoothstep(0.24, 0.7, length(p * vec2(extra.x, 1.0) / max(extra.x, 1.0) * 1.6)) * motion.x;
        if (edge > 0.002) {
            vec3 acc = c;
            for (int k = 1; k <= 6; k++) {
                acc += texture2D(scene, v_uv - v_radial * (0.0075 * float(k) * edge)).rgb;
            }
            c = mix(c, acc / 7.0, min(1.0, edge * 1.3));
        }
    }
    // bloom: a tight glow plus a wide, soft halation for a dreamy film-like feel
    vec3 b1 = texture2D(bloom1, v_uv).rgb;
    vec3 b2 = texture2D(bloom2, v_uv).rgb;
    c += (b1 * 0.7 + b2 * (0.6 + extra.y)) * texel.w;
#ifdef MAXQ
    // sun shafts, and a few soft lens ghosts while the sun itself is in view
    vec3 sh = texture2D(shafts, v_uv).rgb;
    c += sh * sun.w * (1.0 - c) * (1.0 - c * 0.4);
    float seen = 0.0;
    if (sun.z > 0.002) {
        // the sky writes its bloom mask into alpha: ~1 at an unhidden sun, 0 behind a tree
        vec2 su = rect.xy + clamp(sun.xy, 0.002, 0.998) * rect.zw;
        vec2 r = texel.xy * 5.0;
        seen = texture2D(scene, su).a * 0.4 + (texture2D(scene, su + r).a + texture2D(scene, su - r).a + texture2D(scene, su + vec2(r.x, -r.y)).a + texture2D(scene, su + vec2(-r.x, r.y)).a) * 0.15;
    }
    if (seen > 0.02) {
        vec2 asp = vec2(extra.x, 1.0);
        vec2 sp = sun.xy - 0.5;
        vec2 pp = v_local - 0.5;
        vec3 fl = vec3(0.0);
        fl += vec3(1.0, 0.72, 0.42) * smoothstep(0.085, 0.0, length((pp + sp * 0.35) * asp)) * 0.22;
        fl += vec3(0.55, 0.85, 1.0) * smoothstep(0.050, 0.035, length((pp + sp * 0.72) * asp)) * 0.09;
        fl += vec3(0.75, 1.0, 0.70) * smoothstep(0.125, 0.105, length((pp + sp * 1.18) * asp)) * 0.055;
        fl += vec3(1.0, 0.66, 0.78) * smoothstep(0.028, 0.0, length((pp - sp * 0.42) * asp)) * 0.18;
        float ring = length((pp - sp) * asp);
        fl += vec3(1.0, 0.86, 0.62) * smoothstep(0.035, 0.0, abs(ring - 0.24)) * 0.045;
        c += fl * sun_c.rgb * sun.z * seen;
    }
#endif
    c *= extra.w;
    // soft shoulder so bloom never clips harshly
    vec3 x = max(c - 0.9, 0.0);
    c = min(c, 0.9) + x / (1.0 + x * 6.0);
    // colour grading: lift/gain split toning, warmth, saturation, gentle contrast
    float l = luma(c);
    c = c * mix(lift, gain, smoothstep(0.05, 0.95, l));
    c += vec3(0.02, 0.006, -0.018) * grade.w;
    l = luma(c);
    c = mix(vec3(l), c, grade.x);
    c = (c - 0.5) * grade.y + 0.5;
    // vignette per viewport, tinted warm-lavender rather than black
    vec2 p = v_local - 0.5;
    float vig = clamp(1.0 - dot(p, p) * grade.z * 2.0, 0.0, 1.0);
    c *= mix(vec3(0.78, 0.7, 0.76), vec3(1.0), vig);
#ifdef MAXQ
    // half a step of noise hides the 8-bit banding of the sky and fog
    c += (fract(52.9829189 * fract(dot(gl_FragCoord.xy, vec2(0.06711056, 0.00583715)))) - 0.5) / 255.0;
#endif
    gl_FragColor = vec4(clamp(c, 0.0, 1.0), 1.0);
}
"#
        )
    };
}

pub const COMPOSITE_FS: &str = composite_fs!("");
pub const COMPOSITE_FS_MAX: &str = composite_fs!("#define MAXQ 1\n");

/// Ambient occlusion from the depth buffer (half resolution, Quality::Max). Output: r = how
/// open the point is, gb = packed view distance for the depth-aware blur.
pub const AO_FS: &str = concat!(
    frag_header!(),
    r#"
varying vec2 v_uv;
varying vec2 v_local;
uniform highp sampler2D tex; // depth (`highp`: see shadow_map)
uniform vec4 texel;    // xy depth texel (uv), zw near / far plane
uniform vec4 proj;     // xy tan(half fov) x / y, zw viewport size in uv
uniform vec4 bounds;   // the viewport's uv rect (min, max)

float view_z(vec2 uv) {
    float d = texture2D(tex, uv).r * 2.0 - 1.0;
    return 2.0 * texel.z * texel.w / (texel.w + texel.z - d * (texel.w - texel.z));
}
vec3 view_pos(vec2 uv) {
    // on the depth texel's own centre: anything else tilts flat ground into self-shading.
    // (This target is half size, so its pixels sit exactly on texel borders: the quarter
    // keeps rounding from choosing now one side, now the other.)
    uv = (floor(uv / texel.xy + 0.25) + 0.5) * texel.xy;
    float z = view_z(uv);
    vec2 ndc = (uv - bounds.xy) / proj.zw * 2.0 - 1.0;
    return vec3(ndc * proj.xy * z, -z);
}
void main() {
    vec2 uv = v_uv;
    vec3 p = view_pos(uv);
    float z = -p.z;
    vec2 pk = vec2(floor(z / 200.0 * 255.0) / 255.0, fract(z / 200.0 * 255.0));
    if (z > 160.0) {
        gl_FragColor = vec4(1.0, 1.0, 1.0, 1.0);
        return;
    }
    vec2 o = texel.xy * 2.0;
    vec3 l = p - view_pos(uv - vec2(o.x, 0.0));
    vec3 r = view_pos(uv + vec2(o.x, 0.0)) - p;
    vec3 b = p - view_pos(uv - vec2(0.0, o.y));
    vec3 t = view_pos(uv + vec2(0.0, o.y)) - p;
    vec3 dx = abs(l.z) < abs(r.z) ? l : r;
    vec3 dy = abs(b.z) < abs(t.z) ? b : t;
    vec3 n = normalize(cross(dx, dy));
    float radius = 1.1 + z * 0.02;               // metres
    float ruv = min(radius / (z * proj.y * 2.0) * proj.w, 0.09); // uv (vertical)
    float asp = proj.y / proj.x * proj.z / proj.w;
    float rot = fract(52.9829189 * fract(dot(gl_FragCoord.xy, vec2(0.06711056, 0.00583715)))) * 6.2831853;
    float sum = 0.0;
    for (int i = 0; i < 14; i++) {
        float k = (float(i) + 0.6) / 14.0;
        float a = float(i) * 2.39996323 + rot;
        vec2 q = clamp(uv + vec2(cos(a) * asp, sin(a)) * k * ruv, bounds.xy, bounds.zw);
        vec3 v = view_pos(q) - p;
        float vv = dot(v, v);
        // only what rises clearly above the surface: the creases of a low-poly road don't count
        float vn = dot(v, n) - 0.02 - z * 0.0016 - 0.06 * sqrt(vv);
        float fall = max(1.0 - vv / (radius * radius), 0.0);
        sum += fall * fall * max(vn, 0.0) / (vv + 0.02) * radius;
    }
    float ao = clamp(1.0 - sum * 0.24, 0.0, 1.0);
    ao = mix(ao, 1.0, smoothstep(60.0, 150.0, z));
    gl_FragColor = vec4(ao, pk, 1.0);
}
"#
);

/// Depth-aware blur of the occlusion. texel.xy = direction * texel size
pub const AO_BLUR_FS: &str = concat!(
    frag_header!(),
    r#"
varying vec2 v_uv;
varying vec2 v_local;
uniform sampler2D tex;
uniform vec4 texel;
float zof(vec4 c) { return c.g * 200.0 + c.b * 200.0 / 255.0; }
void main() {
    vec4 c = texture2D(tex, v_uv);
    float z = zof(c);
    float sum = c.r;
    float w = 1.0;
    for (int i = 1; i <= 3; i++) {
        vec4 a = texture2D(tex, v_uv + texel.xy * float(i));
        vec4 b = texture2D(tex, v_uv - texel.xy * float(i));
        float s = 0.35 + z * 0.05;
        float wa = max(1.0 - abs(zof(a) - z) / s, 0.0);
        float wb = max(1.0 - abs(zof(b) - z) / s, 0.0);
        sum += a.r * wa + b.r * wb;
        w += wa + wb;
    }
    gl_FragColor = vec4(sum / w, c.gba);
}
"#
);

/// Sun shafts (quarter resolution): how much open sky lies between a pixel and the sun
pub const SHAFTS_FS: &str = concat!(
    frag_header!(),
    r#"
varying vec2 v_uv;
varying vec2 v_local;
uniform highp sampler2D tex; // depth (`highp`: see shadow_map)
uniform vec4 texel;    // xy sun position (0..1 in the viewport), z aspect, w strength
uniform vec4 proj;     // rgb colour
uniform vec4 bounds;   // the viewport's uv rect (min, max)
void main() {
    vec2 step_ = (texel.xy - v_local) / 40.0;
    float jit = fract(52.9829189 * fract(dot(gl_FragCoord.xy, vec2(0.06711056, 0.00583715))));
    float sum = 0.0;
    float w = 1.0;
    vec2 p = v_local + step_ * jit;
    for (int i = 0; i < 40; i++) {
        vec2 q = clamp(p, 0.001, 0.999);
        float inside = step(abs(p.x - 0.5), 0.5) * step(abs(p.y - 0.5), 0.5);
        float open = step(0.99995, texture2D(tex, mix(bounds.xy, bounds.zw, q)).r) * inside;
        vec2 to = (p - texel.xy) * vec2(texel.z, 1.0);
        float near = exp(-dot(to, to) * 9.0);
        sum += open * near * w;
        w *= 0.972;
        p += step_;
    }
    vec2 off = (v_local - texel.xy) * vec2(texel.z, 1.0);
    float fade = exp(-dot(off, off) * 1.6);
    gl_FragColor = vec4(proj.rgb * (sum / 24.0) * fade * texel.w, 1.0);
}
"#
);
