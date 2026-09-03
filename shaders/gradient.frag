#version 450

layout(location = 0) in vec2 texture_coordinate;
layout(location = 0) out vec4 fragment_colour;

vec3 hue_to_rgb(float hue)
{
    vec3 channel = mod(hue * 6.0 + vec3(0.0, 4.0, 2.0), 6.0);
    return clamp(abs(channel - 3.0) - 1.0, 0.0, 1.0);
}

void main()
{
    float hue = texture_coordinate.x;
    float saturation = 0.82;
    float lightness = mix(0.22, 0.78, texture_coordinate.y);
    float chroma = (1.0 - abs(2.0 * lightness - 1.0)) * saturation;
    vec3 rgb = (hue_to_rgb(hue) - 0.5) * chroma + lightness;

    fragment_colour = vec4(rgb, 1.0);
}
