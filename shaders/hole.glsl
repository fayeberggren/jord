// How a black hole bends the light that passes it, and the gas that glows around it. Lengths are in
// radii of the hole.
#ifndef HOLE_GLSL
#define HOLE_GLSL
#include "world.glsl"

const float pi = 3.14159265;
// In metres.
const float parsec = 3.0856776e16;
// Nothing goes around a hole closer than that for long. Match src/hole.rs.
const float last_orbit = 3.0;
// What is that far out has a formula, as in src/lens.rs.
const float hole_far = 0.01;
const float hole_step = 0.1;
const int most_hole_steps = 100;

// The direction of a view ray along the axes that count for stars, of length one. O(1).
vec3 star_ray(vec2 place)
{
    vec2 aside = (place - 0.5 * frame.image) * frame.pixel * frame.pixel;
    return normalize(frame.star_axes[2] + aside.x * frame.star_axes[0]
        + aside.y * frame.star_axes[1]);
}
// Whether the light of a view ray passes so close to the hole that it is bent by more than an angle.
// O(1).
bool is_bent_by(vec3 ray, float angle)
{
    float ring = frame.hole.ring;
    if (ring == 0.0) {
        return false;
    }
    vec3 to_hole = frame.hole.way;
    return atan(length(cross(ray, to_hole)), dot(ray, to_hole)) * angle < ring * ring;
}

// What a view ray has met on its way past the hole.
struct Passage {
    vec3 beyond;             // Where it leads at last.
    float left;              // How much of what lies there can be seen,
    vec3 light;              // and the light of the disc in front of it.
};

// The light of a black body at a temperature in kelvins, relative to white light at 6500. Match
// src/lens.rs.
vec3 glowing(float temperature)
{
    const vec3 waves = vec3(23550.0, 26160.0, 30940.0);
    return (exp(waves / 6500.0) - 1.0) / (exp(min(waves / max(temperature, 100.0), 80.0)) - 1.0);
}
float hashed(uvec2 place)
{
    place = place * 1664525u + 1013904223u;
    place.x += place.y * 1664525u;
    place.y += place.x * 1664525u;
    place ^= place >> 16;
    place.x += place.y * 1664525u;
    return float(place.x >> 8) / 16777216.0;
}
// Random numbers from -1 to 1 for whole places, and smooth between them. The second axis closes on
// itself after `around` of them.
float smooth_noise(vec2 place, int around)
{
    ivec2 whole = ivec2(floor(place));
    vec2 share = place - vec2(whole);
    share *= share * (3.0 - 2.0 * share);
    ivec2 rows = ivec2(whole.y, whole.y + 1);
    rows -= around * ivec2(floor(vec2(rows) / float(around)));
    uvec4 at = uvec4(uvec2(whole.x + 4096, whole.x + 4097), uvec2(rows));
    float low = mix(hashed(at.xz), hashed(at.yz), share.x);
    float high = mix(hashed(at.xw), hashed(at.yw), share.x);
    return 2.0 * mix(low, high, share.y) - 1.0;
}
// How much more or less gas there is at a place in the disc: what is further in overtakes what is
// further out, so everything is drawn out into streaks that trail behind.
float streaks(float radius, float turn, float pixel)
{
    float sum = 0.0;
    float place = log(radius);
    float strength = 0.6;
    float fine = 5.0;
    int around = 3;
    for (int i = 0; i < 4; ++i) {
        // Streaks that are thinner than a pixel do not show.
        float shown = clamp(2.0 - 2.0 * fine * pixel / radius, 0.0, 1.0);
        float behind = turn / (2.0 * pi) + 0.9 * place;
        sum += strength * shown * smooth_noise(vec2(fine * place, float(around) * behind), around);
        strength *= 0.65;
        fine *= 2.3;
        around *= 2;
    }
    return sum;
}
// Adds what a view ray meets where it crosses the disc: `place` leads there, u is the reciprocal of its
// distance, and `turning` how fast the ray turns around the disc's axis for its distance across.
void meet_disc(inout Passage passage, vec3 place, float u, float turning)
{
    float radius = 1.0 / u;
    vec3 axis = frame.hole.axis;
    if (radius < 0.7 * frame.hole.inner || radius > frame.hole.outer) {
        return;
    }
    vec3 along = normalize(abs(axis.y) < 0.9 ? vec3(axis.z, 0.0, -axis.x) : vec3(0.0, -axis.z, axis.y));
    float turn = atan(dot(place, cross(axis, along)), dot(place, along));
    float density = streaks(radius, turn, frame.pixel * frame.hole.distance);
    // The gas ends inside where nothing holds it up, or where it gets hot and thin.
    float amount = smoothstep(0.85, 1.25, radius * (1.0 + 0.15 * density) / frame.hole.inner)
        * smoothstep(1.0, 0.6, radius / frame.hole.outer);
    float heat = frame.hole.heat * pow(radius, -0.75)
        * pow(max(1.0 - sqrt(last_orbit / radius), 0.0), 0.25) * (1.0 + 0.16 * density);
    // The side that comes closer is hotter and brighter, and light loses energy on its way out.
    float speed = sqrt(0.5 * u * u * u);
    float shift = sqrt(1.0 - 1.5 * u) / (sqrt(1.0 - 1.0 / frame.hole.distance)
        * (1.0 + speed * turning));
    vec3 light = glowing(heat * shift);
    float most = max(light.r, max(light.g, light.b));
    // Shown as eyes see it that are used to the brightest part.
    light *= pow(min(most / frame.hole.brightest, 1.0), 0.42) / max(most, 1e-30);
    passage.light += passage.left * amount * light;
    passage.left *= 1.0 - amount;
}

// Follows a view ray past the hole, and through its disc if it has one that is to be seen. As `swept` in
// src/lens.rs. O(steps).
Passage pass_hole(vec3 ray, bool has_disc)
{
    vec3 to_hole = frame.hole.way;
    float distance = frame.hole.distance;
    Passage passage = Passage(ray, 1.0, vec3(0.0));
    // No light gets out.
    if (distance <= 1.0) {
        passage.left = 0.0;
        return passage;
    }
    vec3 beside = ray - dot(ray, to_hole) * to_hole;
    float sine = max(length(beside), 1e-6);
    beside /= sine;
    float u = 1.0 / distance;
    float slope = u * sqrt(1.0 - u) * dot(ray, to_hole) / sine;
    // The ray turns from the way to the camera towards that way beside it, and meets the disc's plane
    // once in each half turn.
    vec3 axis = frame.hole.axis;
    float next = atan(dot(to_hole, axis), dot(beside, axis));
    next += next <= 0.0 ? pi : 0.0;
    float turning = dot(cross(beside, to_hole), axis) / sqrt(slope * slope + u * u * (1.0 - u));
    float turned = 0.0;
    bool is_far = u * u + slope * slope < hole_far * hole_far;
    for (int i = 0; !is_far && !(slope <= 0.0 && u < hole_far); ++i) {
        if (u >= 1.0 || i == most_hole_steps) {
            passage.left = 0.0;
            return passage;
        }
        float way = min(hole_step, 0.3 * max(u, 0.1) / abs(slope));
        vec2 a = vec2(slope, (1.5 * u - 1.0) * u);
        vec2 at = vec2(u, slope) + 0.5 * way * a;
        vec2 b = vec2(at.y, (1.5 * at.x - 1.0) * at.x);
        at = vec2(u, slope) + 0.5 * way * b;
        vec2 c = vec2(at.y, (1.5 * at.x - 1.0) * at.x);
        at = vec2(u, slope) + way * c;
        vec2 d = vec2(at.y, (1.5 * at.x - 1.0) * at.x);
        vec2 change = way / 6.0 * (a + 2.0 * (b + c) + d);
        if (has_disc && next <= turned + way) {
            float share = (next - turned) / way;
            float left = 1.0 - share;
            float there = u + share * share * (3.0 - 2.0 * share) * change.x
                + share * left * way * (left * slope - share * (slope + change.y));
            if (there > 0.0) {
                meet_disc(passage, beside * sin(next) - to_hole * cos(next), there, turning);
            }
            next += pi;
            if (passage.left < 0.005) {
                passage.left = 0.0;
                return passage;
            }
        }
        u += change.x;
        slope += change.y;
        turned += way;
    }
    // The rest of the way.
    float square = u * u + slope * slope;
    float angle = atan(u, -slope);
    angle += angle < 0.0 ? 2.0 * pi : 0.0;
    float away = 1.0 - cos(angle);
    angle = atan(u - 0.5 * square * away * away, -slope - square * sin(angle) * away);
    angle += angle < 0.0 ? 2.0 * pi : 0.0;
    if (has_disc && next < turned + angle) {
        float left = turned + angle - next;
        float there = sqrt(square) * sin(left) + 0.5 * square * (1.0 - cos(left)) * (1.0 - cos(left));
        meet_disc(passage, beside * sin(next) - to_hole * cos(next), there, turning);
    }
    turned += angle;
    passage.beyond = beside * sin(turned) - to_hole * cos(turned);
    return passage;
}
// The direction from which the light of a view ray comes that is so many radians wide. O(steps).
vec3 bent(vec3 ray, float pixel)
{
    if (!is_bent_by(ray, 0.3 * pixel)) {
        return ray;
    }
    Passage passage = pass_hole(ray, false);
    return passage.beyond;
}

// Where the light of something appears that is so many parsecs away: beside the hole on the same side,
// or on the other side. `gain` is how much more of it arrives than without the hole. O(1).
vec3 image_of(vec3 way, float parsecs, bool is_other, out float gain)
{
    gain = is_other ? 0.0 : 1.0;
    float behind = 1.0 - frame.hole.distance * frame.hole.radius / parsec / parsecs;
    if (frame.hole.ring == 0.0 || behind <= 0.0) {
        return way;
    }
    vec3 to_hole = frame.hole.way;
    float far = length(way);
    vec3 aside = way - dot(way, to_hole) * to_hole;
    float across = max(length(aside), 1e-9 * far);
    float angle = atan(across, dot(way, to_hole));
    float ring = frame.hole.ring * sqrt(behind);
    // Far beside it, the light is bent by less than a pixel, and the other image is too faint.
    float weak = ring / angle;
    if (is_other ? weak < 0.1 : weak * ring < 0.2 * frame.pixel) {
        return way;
    }
    float place = asinh(0.5 / weak);
    float entry = (is_other ? -place : place) / frame.hole.last_image * 0.5 + 0.5;
    entry = clamp(entry * float(image_count - 1), 0.0, float(image_count) - 1.001);
    int index = int(entry);
    float before = frame.hole.images[index];
    float after = frame.hole.images[index + 1];
    float seen = min(ring * exp(mix(before, after, entry - float(index))), pi);
    float rate = (after - before) * float(image_count - 1) / (2.0 * frame.hole.last_image);
    // By how much a small patch of the sky is stretched, both ways.
    gain = sin(seen) / sin(angle) * seen * rate / (2.0 * ring * cosh(place));
    gain = clamp(gain, 0.0, 1e4);
    vec3 side = (is_other ? -aside : aside) / across;
    return far * (cos(seen) * to_hole + sin(seen) * side);
}
#endif
