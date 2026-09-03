#version 450

layout(location = 0) flat out int object_kind;
layout(location = 1) flat out vec3 surface_normal;

layout(push_constant) uniform RenderParameters {
    vec4 camera_position;
    float camera_yaw_radians;
    float camera_pitch_radians;
    float aspect_ratio;
    float vertical_fov_degrees;
} render_parameters;

const vec2 background_positions[6] = vec2[](
    vec2(-1.0, -1.0),
    vec2( 1.0,  1.0),
    vec2( 1.0, -1.0),
    vec2(-1.0, -1.0),
    vec2(-1.0,  1.0),
    vec2( 1.0,  1.0)
);

const float near_plane = 0.05;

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
        gl_Position = vec4(background_positions[gl_VertexIndex], 0.0, 1.0);
        object_kind = 0;
        surface_normal = vec3(0.0);
        return;
    }

    int cube_vertex_index = gl_VertexIndex - 6;
    vec3 position = cube_corners[cube_corner_indices[cube_vertex_index]];
    vec3 rotated = rotate_cube(position);

    float yaw_sine = sin(render_parameters.camera_yaw_radians);
    float yaw_cosine = cos(render_parameters.camera_yaw_radians);
    float pitch_sine = sin(render_parameters.camera_pitch_radians);
    float pitch_cosine = cos(render_parameters.camera_pitch_radians);
    vec3 camera_right = vec3(yaw_cosine, 0.0, -yaw_sine);
    vec3 camera_forward = vec3(
        yaw_sine * pitch_cosine,
        -pitch_sine,
        yaw_cosine * pitch_cosine
    );
    vec3 camera_down = cross(camera_forward, camera_right);

    vec3 camera_relative_position = rotated - render_parameters.camera_position.xyz;
    vec3 view_position = vec3(
        dot(camera_relative_position, camera_right),
        dot(camera_relative_position, camera_down),
        dot(camera_relative_position, camera_forward)
    );
    float perspective_scale = 1.0 / tan(radians(render_parameters.vertical_fov_degrees) * 0.5);
    gl_Position = vec4(
        view_position.x * perspective_scale / render_parameters.aspect_ratio,
        view_position.y * perspective_scale,
        near_plane,
        view_position.z
    );
    object_kind = 1;
    surface_normal = rotate_cube(cube_face_normals[cube_vertex_index / 6]);
}
