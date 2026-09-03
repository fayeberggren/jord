#version 450

layout(location = 0) flat out int object_kind;
layout(location = 1) flat out vec3 surface_normal;

layout(push_constant) uniform RenderParameters {
    vec4 camera_position;
    float camera_yaw_radians;
    float camera_pitch_radians;
    float aspect_ratio;
    float vertical_fov_degrees;
    ivec4 chunk_position_and_edge;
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
const float voxel_edge_length = 1.0 / 16.0;

const int quad_corner_indices[6] = int[](0, 1, 2, 0, 2, 3);
const ivec2 quad_corners[4] = ivec2[](
    ivec2(0, 0),
    ivec2(1, 0),
    ivec2(1, 1),
    ivec2(0, 1)
);

const ivec3 face_u_axes[6] = ivec3[](
    ivec3(0, 1, 0),
    ivec3(1, 0, 0),
    ivec3(0, 0, 1),
    ivec3(0, 1, 0),
    ivec3(1, 0, 0),
    ivec3(0, 0, 1)
);

const ivec3 face_v_axes[6] = ivec3[](
    ivec3(1, 0, 0),
    ivec3(0, 1, 0),
    ivec3(0, 1, 0),
    ivec3(0, 0, 1),
    ivec3(0, 0, 1),
    ivec3(1, 0, 0)
);

const ivec3 face_normals[6] = ivec3[](
    ivec3( 0,  0, -1),
    ivec3( 0,  0,  1),
    ivec3(-1,  0,  0),
    ivec3( 1,  0,  0),
    ivec3( 0, -1,  0),
    ivec3( 0,  1,  0)
);

void main()
{
    if (gl_VertexIndex < 6) {
        gl_Position = vec4(background_positions[gl_VertexIndex], 0.0, 1.0);
        object_kind = 0;
        surface_normal = vec3(0.0);
        return;
    }

    int chunk_edge_voxels = render_parameters.chunk_position_and_edge.w;
    int face_index = gl_InstanceIndex / (chunk_edge_voxels * chunk_edge_voxels);
    int face_voxel_index = gl_InstanceIndex % (chunk_edge_voxels * chunk_edge_voxels);
    int face_u = face_voxel_index % chunk_edge_voxels;
    int face_v = face_voxel_index / chunk_edge_voxels;
    ivec2 corner = quad_corners[quad_corner_indices[gl_VertexIndex - 6]];
    ivec3 face_origin = max(face_normals[face_index], ivec3(0)) * chunk_edge_voxels;
    ivec3 position_in_voxels = render_parameters.chunk_position_and_edge.xyz * chunk_edge_voxels
        + face_origin
        + face_u_axes[face_index] * (face_u + corner.x)
        + face_v_axes[face_index] * (face_v + corner.y);
    vec3 position = vec3(position_in_voxels) * voxel_edge_length;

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

    vec3 camera_relative_position = position - render_parameters.camera_position.xyz;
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
    surface_normal = vec3(face_normals[face_index]);
}
