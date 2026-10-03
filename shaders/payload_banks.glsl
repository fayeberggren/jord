#ifdef JORD_BANKED_ARRAY
#extension GL_EXT_nonuniform_qualifier : require
#endif

layout(set = 0, binding = 9, std430) readonly buffer PayloadBankStarts {
    uint starts[16];
} payload_bank_starts;

#ifdef JORD_BANKED_ORIGINAL_POOL
layout(set = 0, binding = 5, std430) readonly buffer OriginalPagePool {
    uint words[];
} original_page_pool;
#endif

#ifdef JORD_BANKED_ARRAY
layout(set = 0, binding = 0, std430) readonly buffer PayloadBank {
    uint words[];
} payload_banks[16];
#else
layout(set = 0, binding = 0, std430) readonly buffer PayloadBank0 {
    uint words[];
} payload_bank_0;
layout(set = 0, binding = 10, std430) readonly buffer PayloadBank1 {
    uint words[];
} payload_bank_1;
layout(set = 0, binding = 11, std430) readonly buffer PayloadBank2 {
    uint words[];
} payload_bank_2;
layout(set = 0, binding = 12, std430) readonly buffer PayloadBank3 {
    uint words[];
} payload_bank_3;
layout(set = 0, binding = 13, std430) readonly buffer PayloadBank4 {
    uint words[];
} payload_bank_4;
layout(set = 0, binding = 14, std430) readonly buffer PayloadBank5 {
    uint words[];
} payload_bank_5;
layout(set = 0, binding = 15, std430) readonly buffer PayloadBank6 {
    uint words[];
} payload_bank_6;
layout(set = 0, binding = 16, std430) readonly buffer PayloadBank7 {
    uint words[];
} payload_bank_7;
layout(set = 0, binding = 17, std430) readonly buffer PayloadBank8 {
    uint words[];
} payload_bank_8;
layout(set = 0, binding = 18, std430) readonly buffer PayloadBank9 {
    uint words[];
} payload_bank_9;
layout(set = 0, binding = 19, std430) readonly buffer PayloadBank10 {
    uint words[];
} payload_bank_10;
layout(set = 0, binding = 20, std430) readonly buffer PayloadBank11 {
    uint words[];
} payload_bank_11;
layout(set = 0, binding = 21, std430) readonly buffer PayloadBank12 {
    uint words[];
} payload_bank_12;
layout(set = 0, binding = 22, std430) readonly buffer PayloadBank13 {
    uint words[];
} payload_bank_13;
layout(set = 0, binding = 23, std430) readonly buffer PayloadBank14 {
    uint words[];
} payload_bank_14;
layout(set = 0, binding = 24, std430) readonly buffer PayloadBank15 {
    uint words[];
} payload_bank_15;
#endif

uint payload_word(uvec2 address, uint global_word)
{
#ifdef JORD_BANKED_ORIGINAL_POOL
    if (selected_render_mode == 6u && address.x == 0xffffffffu) {
        return original_page_pool.words[global_word];
    }
#endif
    uint local_word = global_word - address.y;
#ifdef JORD_BANKED_ARRAY
    return payload_banks[nonuniformEXT(address.x)].words[local_word];
#else
    switch (address.x) {
    case 0u: return payload_bank_0.words[local_word];
    case 1u: return payload_bank_1.words[local_word];
    case 2u: return payload_bank_2.words[local_word];
    case 3u: return payload_bank_3.words[local_word];
    case 4u: return payload_bank_4.words[local_word];
    case 5u: return payload_bank_5.words[local_word];
    case 6u: return payload_bank_6.words[local_word];
    case 7u: return payload_bank_7.words[local_word];
    case 8u: return payload_bank_8.words[local_word];
    case 9u: return payload_bank_9.words[local_word];
    case 10u: return payload_bank_10.words[local_word];
    case 11u: return payload_bank_11.words[local_word];
    case 12u: return payload_bank_12.words[local_word];
    case 13u: return payload_bank_13.words[local_word];
    case 14u: return payload_bank_14.words[local_word];
    default: return payload_bank_15.words[local_word];
    }
#endif
}
