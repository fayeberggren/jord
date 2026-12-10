const uint trace_record_capacity_limit = 1048576u;
const uint trace_replay_workgroup_size = 64u;

// Explicit words keep the host ABI independent of GLSL bool and vec3 padding.
struct TraceHitWords {
    uvec4 flags;
    uvec4 scalars;
    uvec4 normal;
};

struct TraceRecord {
    vec4 origin_and_minimum;
    vec4 direction_and_maximum;
    vec4 logical_interval_and_page_interval;
    uvec4 metadata;
    TraceHitWords expected;
};

layout(set = 0, binding = 5, std430) buffer TraceRecords {
    TraceRecord records[];
} trace_records;

layout(set = 0, binding = 6, std430) buffer TraceControl {
    // attempted records, record overflow, invalid records, allocated capacity
    uvec4 header;
    // uniform, height samples, DDA, reserved
    uvec4 queue_count;
    uvec4 queue_overflow;
    // Three VkDispatchIndirectCommand values start at byte 48.
    uint dispatch_words[9];
} trace_control;

layout(set = 0, binding = 7, std430) buffer TraceQueues {
    uint record_indices[];
} trace_queues;

layout(set = 0, binding = 8, std430) buffer TraceOutputs {
    TraceHitWords hits[];
} trace_outputs;

uint trace_capacity()
{
    return min(trace_control.header.w, trace_record_capacity_limit);
}

uint trace_record_count()
{
    return min(trace_control.header.x, trace_capacity());
}

uint trace_page_kind(PageEntry page)
{
    return (page.data.z & page_flag_uniform) != 0u ? 0u
        : ((page.data.z & page_flag_height_samples) != 0u ? 1u : 2u);
}

bool trace_record_valid(TraceRecord record)
{
    return record.metadata.x < render_parameters.page_count && record.metadata.y <= 1u;
}

TraceHitWords trace_hit_words(Hit hit)
{
    return TraceHitWords(
        uvec4(uint(hit.hit), uint(hit.incomplete), uint(hit.unsafe_approximation), hit.lod),
        uvec4(floatBitsToUint(hit.distance), floatBitsToUint(hit.coverage),
              floatBitsToUint(hit.error_radius), hit.page_index),
        uvec4(floatBitsToUint(hit.normal), 0u));
}

Ray trace_record_ray(TraceRecord record)
{
    vec2 origin_xz = record.origin_and_minimum.xz;
    float pad = voxel_edge_length + max(abs(origin_xz.x), abs(origin_xz.y)) * 0.05;
    return Ray(record.origin_and_minimum.xyz, record.direction_and_maximum.xyz,
               record.origin_and_minimum.w, record.direction_and_maximum.w,
               record.logical_interval_and_page_interval.xy, pad,
               record.metadata.y != 0u);
}
