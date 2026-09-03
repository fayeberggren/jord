#version 450

layout(location = 0) flat out int object_kind;

layout(push_constant) uniform RenderParameters {
    float aspect_ratio;
} render_parameters;

const vec2 background_positions[6] = vec2[](
    vec2(-1.0, -1.0),
    vec2( 1.0, -1.0),
    vec2( 1.0,  1.0),
    vec2(-1.0, -1.0),
    vec2( 1.0,  1.0),
    vec2(-1.0,  1.0)
);

const vec3 cube_corners[8] = vec3[](
    vec3(-1.0, -1.0, -1.0),
    vec3( 1.0, -1.0, -1.0),
    vec3( 1.0,  1.0, -1.0),
    vec3(-1.0,  1.0, -1.0),
    vec3(-1.0, -1.0,  1.0),
    vec3( 1.0, -1.0,  1.0),
    vec3( 1.0,  1.0,  1.0),
    vec3(-1.0,  1.0,  1.0)
);

const int cube_corner_indices[36] = int[](
    0, 2, 1, 0, 3, 2,
    4, 5, 6, 4, 6, 7,
    0, 4, 7, 0, 7, 3,
    1, 2, 6, 1, 6, 5,
    0, 1, 5, 0, 5, 4,
    3, 7, 6, 3, 6, 2
);

void main()
{
    if (gl_VertexIndex < 6) {
        gl_Position = vec4(background_positions[gl_VertexIndex], 1.0, 1.0);
        object_kind = 0;
        return;
    }

    vec3 position = cube_corners[cube_corner_indices[gl_VertexIndex - 6]];

    const float yaw = radians(35.0);
    const float pitch = radians(-25.0);
    vec3 yawed = vec3(
        cos(yaw) * position.x + sin(yaw) * position.z,
        position.y,
        -sin(yaw) * position.x + cos(yaw) * position.z
    );
    vec3 rotated = vec3(
        yawed.x,
        cos(pitch) * yawed.y - sin(pitch) * yawed.z,
        sin(pitch) * yawed.y + cos(pitch) * yawed.z
    );

    float perspective_scale = 1.4 / (rotated.z + 4.0);
    vec2 viewport_scale = render_parameters.aspect_ratio >= 1.0
        ? vec2(1.0 / render_parameters.aspect_ratio, 1.0)
        : vec2(1.0, render_parameters.aspect_ratio);
    gl_Position = vec4(rotated.xy * perspective_scale * viewport_scale, 0.5, 1.0);
    object_kind = 1;
}
