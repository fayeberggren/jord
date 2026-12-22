#version 450
#extension GL_GOOGLE_include_directive : require

// Pass 2, SMAABlendingWeightCalculationPS with zero subsample indices: finds
// the ends of the line each edge belongs to and looks up the area it covers.
// Red and green weigh the two sides of the top edge, blue and alpha those of
// the left edge.

#include "smaa/common.glsl"

layout(set = 0, binding = 0) uniform sampler2D edges_texture;
layout(set = 0, binding = 1) uniform sampler2D area_texture;
layout(set = 0, binding = 2) uniform sampler2D search_texture;

layout(location = 0) in vec2 texcoord;
layout(location = 0) out vec4 weights;

const float area_max_distance = 16.0;
const float area_max_distance_diag = 20.0;
const vec2 area_pixel_size = 1.0 / vec2(160.0, 560.0);
const vec2 search_size = vec2(66.0, 33.0);
const vec2 search_packed_size = vec2(64.0, 16.0); // The texture is cropped.

vec2 edges_at(vec2 coord)
{
    return textureLod(edges_texture, coord, 0.0).rg;
}

// Recovers two binary edges from one bilinear fetch between two pixels in a row:
// the top edge of the pixel weighing 0.75 and the left edge of the one weighing
// 0.25.
vec2 decode_diag_bilinear(vec2 e)
{
    e.r = e.r * abs(5.0 * e.r - 5.0 * 0.75);
    return round(e);
}

// Returns the distance walked and whether the line still continues there.
// O(smaa_max_search_steps_diag).
vec2 search_diag_1(vec2 coord, vec2 direction, out vec2 e)
{
    float steps = -1.0;
    float continues = 1.0;
    while (steps < float(smaa_max_search_steps_diag - 1) && continues > 0.9) {
        coord += rt_metrics.xy * direction;
        steps += 1.0;
        e = edges_at(coord);
        continues = dot(e, vec2(0.5, 0.5));
    }
    return vec2(steps, continues);
}

// As search_diag_1, for the diagonals whose left edge lies one pixel to the
// right of the top edge. O(smaa_max_search_steps_diag).
vec2 search_diag_2(vec2 coord, vec2 direction, out vec2 e)
{
    coord.x += 0.25 * rt_metrics.x;
    float steps = -1.0;
    float continues = 1.0;
    while (steps < float(smaa_max_search_steps_diag - 1) && continues > 0.9) {
        coord += rt_metrics.xy * direction;
        steps += 1.0;
        e = decode_diag_bilinear(edges_at(coord));
        continues = dot(e, vec2(0.5, 0.5));
    }
    return vec2(steps, continues);
}

vec2 area_diag(vec2 dist, vec2 e)
{
    vec2 coord = area_max_distance_diag * e + dist;
    coord = area_pixel_size * coord + 0.5 * area_pixel_size;
    coord.x += 0.5; // Diagonal areas are in the right half.
    return textureLod(area_texture, coord, 0.0).rg;
}

// O(smaa_max_search_steps_diag).
vec2 diag_weights(vec2 e)
{
    vec2 diag = vec2(0.0, 0.0);
    vec4 d; // x, y: distances to both ends; z, w: whether the line goes on there.
    vec2 end;

    // Diagonals rising to the right.
    if (e.r > 0.0) {
        d.xz = search_diag_1(texcoord, vec2(-1.0, 1.0), end);
        d.x += float(end.y > 0.9);
    } else {
        d.xz = vec2(0.0, 0.0);
    }
    d.yw = search_diag_1(texcoord, vec2(1.0, -1.0), end);

    if (d.x + d.y > 2.0) {
        vec4 coords = vec4(-d.x + 0.25, d.x, d.y, -d.y - 0.25) * rt_metrics.xyxy + texcoord.xyxy;
        vec4 c;
        c.yx = decode_diag_bilinear(
            textureLodOffset(edges_texture, coords.xy, 0.0, ivec2(-1, 0)).rg);
        c.wz = decode_diag_bilinear(
            textureLodOffset(edges_texture, coords.zw, 0.0, ivec2(1, 0)).rg);

        // A line whose end was not found has no crossing edge there.
        vec2 crossing = mix(2.0 * c.xz + c.yw, vec2(0.0, 0.0), greaterThanEqual(d.zw, vec2(0.9)));
        diag += area_diag(d.xy, crossing);
    }

    // Diagonals falling to the right.
    d.xz = search_diag_2(texcoord, vec2(-1.0, -1.0), end);
    if (textureLodOffset(edges_texture, texcoord, 0.0, ivec2(1, 0)).r > 0.0) {
        d.yw = search_diag_2(texcoord, vec2(1.0, 1.0), end);
        d.y += float(end.y > 0.9);
    } else {
        d.yw = vec2(0.0, 0.0);
    }

    if (d.x + d.y > 2.0) {
        vec4 coords = vec4(-d.x, -d.x, d.y, d.y) * rt_metrics.xyxy + texcoord.xyxy;
        vec4 c;
        c.x = textureLodOffset(edges_texture, coords.xy, 0.0, ivec2(-1, 0)).g;
        c.y = textureLodOffset(edges_texture, coords.xy, 0.0, ivec2(0, -1)).r;
        c.zw = textureLodOffset(edges_texture, coords.zw, 0.0, ivec2(1, 0)).gr;

        vec2 crossing = mix(2.0 * c.xz + c.yw, vec2(0.0, 0.0), greaterThanEqual(d.zw, vec2(0.9)));
        diag += area_diag(d.xy, crossing).gr;
    }

    return diag;
}

// Pixels to take back from a search that overshot its line's end, from the last
// bilinear fetch. half_offset selects the left/up (0.0) or right/down (0.5) half
// of the vertically flipped lookup texture.
float search_correction(vec2 e, float half_offset)
{
    vec2 scale = search_size * vec2(0.5, -1.0) + vec2(-1.0, 1.0);
    vec2 bias = search_size * vec2(half_offset, 1.0) + vec2(0.5, -0.5);
    float search_length =
        textureLod(search_texture, (scale * e + bias) / search_packed_size, 0.0).r;
    return 3.25 - (255.0 / 127.0) * search_length;
}

// The four searches sample a quarter pixel off centre along the line and an
// eighth across it, so that one bilinear fetch tells four edges apart. With both
// edges along the line active it returns at least 0.875, with one missing at
// most 0.78125; 0.8281 lies halfway. Each search is O(smaa_max_search_steps).
float search_x_left(vec2 coord, float end)
{
    vec2 e = vec2(0.0, 1.0);
    while (coord.x > end && e.g > 0.8281 && e.r == 0.0) {
        e = edges_at(coord);
        coord.x -= 2.0 * rt_metrics.x;
    }
    return coord.x + rt_metrics.x * search_correction(e, 0.0);
}

float search_x_right(vec2 coord, float end)
{
    vec2 e = vec2(0.0, 1.0);
    while (coord.x < end && e.g > 0.8281 && e.r == 0.0) {
        e = edges_at(coord);
        coord.x += 2.0 * rt_metrics.x;
    }
    return coord.x - rt_metrics.x * search_correction(e, 0.5);
}

float search_y_up(vec2 coord, float end)
{
    vec2 e = vec2(1.0, 0.0);
    while (coord.y > end && e.r > 0.8281 && e.g == 0.0) {
        e = edges_at(coord);
        coord.y -= 2.0 * rt_metrics.y;
    }
    return coord.y + rt_metrics.y * search_correction(e.gr, 0.0);
}

float search_y_down(vec2 coord, float end)
{
    vec2 e = vec2(1.0, 0.0);
    while (coord.y < end && e.r > 0.8281 && e.g == 0.0) {
        e = edges_at(coord);
        coord.y += 2.0 * rt_metrics.y;
    }
    return coord.y - rt_metrics.y * search_correction(e.gr, 0.5);
}

vec2 area(vec2 dist, float e1, float e2)
{
    // Rounding removes the imprecision of bilinear filtering. The texture is
    // compressed quadratically, hence the root.
    vec2 coord = area_max_distance * round(4.0 * vec2(e1, e2)) + sqrt(dist);
    return textureLod(area_texture, area_pixel_size * coord + 0.5 * area_pixel_size, 0.0).rg;
}

// Halved when both ends are equally near, as in the middle of a line.
vec2 corner_rounding(vec2 d)
{
    vec2 nearest = step(d.xy, d.yx);
    return (1.0 - smaa_corner_rounding) * nearest / (nearest.x + nearest.y);
}

vec2 horizontal_corner_factor(vec4 ends, vec2 d)
{
    vec2 rounding = corner_rounding(d);
    vec2 factor = vec2(1.0, 1.0);
    factor.x -= rounding.x * textureLodOffset(edges_texture, ends.xy, 0.0, ivec2(0, 1)).r;
    factor.x -= rounding.y * textureLodOffset(edges_texture, ends.zw, 0.0, ivec2(1, 1)).r;
    factor.y -= rounding.x * textureLodOffset(edges_texture, ends.xy, 0.0, ivec2(0, -2)).r;
    factor.y -= rounding.y * textureLodOffset(edges_texture, ends.zw, 0.0, ivec2(1, -2)).r;
    return clamp(factor, 0.0, 1.0);
}

vec2 vertical_corner_factor(vec4 ends, vec2 d)
{
    vec2 rounding = corner_rounding(d);
    vec2 factor = vec2(1.0, 1.0);
    factor.x -= rounding.x * textureLodOffset(edges_texture, ends.xy, 0.0, ivec2(1, 0)).g;
    factor.x -= rounding.y * textureLodOffset(edges_texture, ends.zw, 0.0, ivec2(1, 1)).g;
    factor.y -= rounding.x * textureLodOffset(edges_texture, ends.xy, 0.0, ivec2(-2, 0)).g;
    factor.y -= rounding.y * textureLodOffset(edges_texture, ends.zw, 0.0, ivec2(-2, 1)).g;
    return clamp(factor, 0.0, 1.0);
}

void main()
{
    weights = vec4(0.0, 0.0, 0.0, 0.0);

    vec2 pixcoord = texcoord * rt_metrics.zw;
    vec2 e = edges_at(texcoord);

    // Search starts, and the furthest each search may go.
    vec4 start_x = rt_metrics.xyxy * vec4(-0.25, -0.125, 1.25, -0.125) + texcoord.xyxy;
    vec4 start_y = rt_metrics.xyxy * vec4(-0.125, -0.25, -0.125, 1.25) + texcoord.xyxy;
    vec4 limits = rt_metrics.xxyy * vec4(-2.0, 2.0, -2.0, 2.0) * float(smaa_max_search_steps)
        + vec4(start_x.xz, start_y.yw);

    if (e.g > 0.0) {
        // A diagonal has both a top and a left edge, so looking for it at the
        // top edge is enough, and it replaces the orthogonal patterns.
        weights.rg = diag_weights(e);

        if (weights.r == -weights.g) {
            float left = search_x_left(start_x.xy, limits.x);
            float right = search_x_right(start_x.zw, limits.y);
            vec2 d = abs(round(rt_metrics.zz * vec2(left, right) - pixcoord.xx));

            // Sampling the crossing edges a quarter pixel up tells which of the
            // two is active.
            float e1 = edges_at(vec2(left, start_y.y)).r;
            float e2 = textureLodOffset(
                edges_texture, vec2(right, start_y.y), 0.0, ivec2(1, 0)).r;

            weights.rg = area(d, e1, e2)
                * horizontal_corner_factor(vec4(left, texcoord.y, right, texcoord.y), d);
        } else {
            e.r = 0.0;
        }
    }

    if (e.r > 0.0) {
        float top = search_y_up(start_y.xy, limits.z);
        float bottom = search_y_down(start_y.zw, limits.w);
        vec2 d = abs(round(rt_metrics.ww * vec2(top, bottom) - pixcoord.yy));

        float e1 = edges_at(vec2(start_x.x, top)).g;
        float e2 = textureLodOffset(
            edges_texture, vec2(start_x.x, bottom), 0.0, ivec2(0, 1)).g;

        weights.ba = area(d, e1, e2)
            * vertical_corner_factor(vec4(texcoord.x, top, texcoord.x, bottom), d);
    }
}
