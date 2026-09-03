#version 450

layout(location = 0) in vec2 screen_position;
layout(location = 0) out vec4 fragment_colour;

layout(set = 0, binding = 0, std430) readonly buffer VoxelBuffer {
    uint voxels[];
};

layout(push_constant) uniform RenderParameters {
    vec4 camera_position;
    float camera_yaw_radians;
    float camera_pitch_radians;
    float aspect_ratio;
    float vertical_fov_degrees;
    ivec4 volume_origin_and_edge;
} render_parameters;

const float voxel_edge_length = 1.0 / 16.0;
const float maximum_float = 3.402823466e+38;

bool intersect_axis(float origin,
                    float direction,
                    float lower_bound,
                    float upper_bound,
                    int axis,
                    inout float entry,
                    inout float exit,
                    inout ivec3 entry_normal)
{
    if (abs(direction) < 1.0e-8) {
        return origin >= lower_bound && origin < upper_bound;
    }

    float first = (lower_bound - origin) / direction;
    float second = (upper_bound - origin) / direction;
    float axis_entry = min(first, second);
    float axis_exit = max(first, second);
    if (axis_entry > entry) {
        entry = axis_entry;
        entry_normal = ivec3(0);
        entry_normal[axis] = direction > 0.0 ? -1 : 1;
    }
    exit = min(exit, axis_exit);
    return entry <= exit;
}

bool intersect_volume(vec3 ray_origin,
                      vec3 ray_direction,
                      vec3 lower_bound,
                      vec3 upper_bound,
                      out float entry,
                      out float exit,
                      out ivec3 entry_normal)
{
    entry = -maximum_float;
    exit = maximum_float;
    entry_normal = ivec3(0);
    for (int axis = 0; axis < 3; ++axis) {
        if (!intersect_axis(ray_origin[axis],
                            ray_direction[axis],
                            lower_bound[axis],
                            upper_bound[axis],
                            axis,
                            entry,
                            exit,
                            entry_normal)) {
            return false;
        }
    }

    entry = max(entry, 0.0);
    if (entry == 0.0) {
        entry_normal = ivec3(0);
    }
    return exit > entry;
}

bool voxel_is_solid(ivec3 voxel, ivec3 volume_origin, int volume_edge)
{
    ivec3 local = voxel - volume_origin;
    int index = local.x + local.y * volume_edge
        + local.z * volume_edge * volume_edge;
    return voxels[index] != 0;
}

bool trace_voxels(vec3 ray_origin, vec3 ray_direction, out ivec3 surface_normal)
{
    ivec3 volume_origin = render_parameters.volume_origin_and_edge.xyz;
    int volume_edge = render_parameters.volume_origin_and_edge.w;
    ivec3 volume_end = volume_origin + ivec3(volume_edge);

    float entry;
    float exit;
    if (!intersect_volume(ray_origin,
                          ray_direction,
                          vec3(volume_origin),
                          vec3(volume_end),
                          entry,
                          exit,
                          surface_normal)) {
        return false;
    }

    vec3 entry_position = ray_origin + ray_direction * entry;
    ivec3 step = ivec3(sign(ray_direction));
    ivec3 voxel = ivec3(floor(entry_position));
    for (int axis = 0; axis < 3; ++axis) {
        if (step[axis] < 0
            && abs(entry_position[axis] - float(voxel[axis])) < 1.0e-5) {
            --voxel[axis];
        }
    }
    voxel = clamp(voxel, volume_origin, volume_end - ivec3(1));

    vec3 t_max;
    vec3 t_delta;
    for (int axis = 0; axis < 3; ++axis) {
        if (step[axis] == 0) {
            t_max[axis] = maximum_float;
            t_delta[axis] = maximum_float;
            continue;
        }

        int next_boundary = voxel[axis] + (step[axis] > 0 ? 1 : 0);
        t_max[axis] = (float(next_boundary) - ray_origin[axis]) / ray_direction[axis];
        t_delta[axis] = abs(1.0 / ray_direction[axis]);
    }

    for (int visited = 0; visited < volume_edge * 3; ++visited) {
        if (voxel_is_solid(voxel, volume_origin, volume_edge)) {
            return true;
        }

        int axis;
        if (t_max.x < t_max.y) {
            axis = t_max.x < t_max.z ? 0 : 2;
        } else {
            axis = t_max.y < t_max.z ? 1 : 2;
        }

        if (t_max[axis] > exit) {
            return false;
        }
        voxel[axis] += step[axis];
        surface_normal = ivec3(0);
        surface_normal[axis] = -step[axis];
        t_max[axis] += t_delta[axis];

        if (any(lessThan(voxel, volume_origin))
            || any(greaterThanEqual(voxel, volume_end))) {
            return false;
        }
    }
    return false;
}

void main()
{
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

    float projection_scale = tan(radians(render_parameters.vertical_fov_degrees) * 0.5);
    vec3 ray_direction = normalize(
        camera_forward
        + screen_position.x * render_parameters.aspect_ratio * projection_scale * camera_right
        + screen_position.y * projection_scale * camera_down
    );
    vec3 ray_origin = render_parameters.camera_position.xyz / voxel_edge_length;

    ivec3 surface_normal;
    if (!trace_voxels(ray_origin, ray_direction, surface_normal)) {
        fragment_colour = vec4(0.0, 0.0, 0.0, 1.0);
        return;
    }

    const vec3 direction_to_light = normalize(vec3(-0.6, -0.8, -1.0));
    const float ambient_light = 0.18;
    float diffuse_light = max(dot(vec3(surface_normal), direction_to_light), 0.0);
    float brightness = ambient_light + (1.0 - ambient_light) * diffuse_light;
    fragment_colour = vec4(vec3(brightness), 1.0);
}
