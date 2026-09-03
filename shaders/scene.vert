#version 450

layout(location = 0) flat out int object_kind;
layout(location = 1) flat out vec3 surface_normal;

layout(push_constant) uniform RenderParameters {
    float aspect_ratio;
} render_parameters;

const vec2 background_positions[6] = vec2[](
    vec2(-1.0, -1.0),
    vec2( 1.0,  1.0),
    vec2( 1.0, -1.0),
    vec2(-1.0, -1.0),
    vec2(-1.0,  1.0),
    vec2( 1.0,  1.0)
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

const vec3 cube_face_normals[6] = vec3[](
    vec3( 0.0,  0.0, -1.0),
    vec3( 0.0,  0.0,  1.0),
    vec3(-1.0,  0.0,  0.0),
    vec3( 1.0,  0.0,  0.0),
    vec3( 0.0, -1.0,  0.0),
    vec3( 0.0,  1.0,  0.0)
);

vec3 rotate_cube(vec3 vector)
{
    const float yaw = radians(35.0);
    const float pitch = radians(-25.0);
    vec3 yawed = vec3(
        cos(yaw) * vector.x + sin(yaw) * vector.z,
        vector.y,
        -sin(yaw) * vector.x + cos(yaw) * vector.z
    );
    return vec3(
        yawed.x,
        cos(pitch) * yawed.y - sin(pitch) * yawed.z,
        sin(pitch) * yawed.y + cos(pitch) * yawed.z
    );
}

void main()
{
    if (gl_VertexIndex < 6) {
        gl_Position = vec4(background_positions[gl_VertexIndex], 1.0, 1.0);
        object_kind = 0;
        surface_normal = vec3(0.0);
        return;
    }

    int cube_vertex_index = gl_VertexIndex - 6;
    vec3 position = cube_corners[cube_corner_indices[cube_vertex_index]];
    vec3 rotated = rotate_cube(position);

    float perspective_scale = 1.4 / (rotated.z + 4.0);
    vec2 viewport_scale = render_parameters.aspect_ratio >= 1.0
        ? vec2(1.0 / render_parameters.aspect_ratio, 1.0)
        : vec2(1.0, render_parameters.aspect_ratio);
    gl_Position = vec4(rotated.xy * perspective_scale * viewport_scale, 0.5, 1.0);
    object_kind = 1;
    surface_normal = rotate_cube(cube_face_normals[cube_vertex_index / 6]);
}
