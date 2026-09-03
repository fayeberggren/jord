#version 450

layout(location = 0) flat in int object_kind;
layout(location = 1) flat in vec3 surface_normal;
layout(location = 0) out vec4 fragment_colour;

void main()
{
    if (object_kind == 0) {
        fragment_colour = vec4(0.0, 0.0, 0.0, 1.0);
        return;
    }

    const vec3 direction_to_light = normalize(vec3(-0.6, -0.8, -1.0));
    const float ambient_light = 0.18;
    float diffuse_light = max(dot(normalize(surface_normal), direction_to_light), 0.0);
    float brightness = ambient_light + (1.0 - ambient_light) * diffuse_light;
    fragment_colour = vec4(vec3(brightness), 1.0);
}
