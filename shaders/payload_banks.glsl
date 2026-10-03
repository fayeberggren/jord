#ifndef JORD_UNBANKED_PAYLOADS
#extension GL_EXT_nonuniform_qualifier : require

layout(set = 0, binding = 9, std430) readonly buffer PayloadBankStarts {
    uint starts[16];
} payload_bank_starts;

layout(set = 0, binding = 0, std430)
#ifndef JORD_PAYLOAD_WRITABLE
readonly
#endif
buffer PayloadBank {
    uint words[];
} payload_banks[16];
#else
layout(set = 0, binding = 0, std430)
#ifndef JORD_PAYLOAD_WRITABLE
readonly
#endif
buffer PagePool {
    uint words[];
} page_pool;
#endif

#ifdef JORD_BANKED_ORIGINAL_POOL
layout(set = 0, binding = 5, std430) readonly buffer OriginalPagePool {
    uint words[];
} original_page_pool;
#endif

uvec2 payload_address(uint flags)
{
#ifndef JORD_UNBANKED_PAYLOADS
    uint bank = (flags >> 16u) & 15u;
    return uvec2(bank, payload_bank_starts.starts[bank]);
#else
    return uvec2(0u);
#endif
}

uint payload_word(uvec2 address, uint global_word)
{
#ifdef JORD_BANKED_ORIGINAL_POOL
    if (selected_render_mode == 6u && address.x == 0xffffffffu) {
        return original_page_pool.words[global_word];
    }
#endif
#ifndef JORD_UNBANKED_PAYLOADS
    uint local_word = global_word - address.y;
    return payload_banks[nonuniformEXT(address.x)].words[local_word];
#else
    return page_pool.words[global_word];
#endif
}

#ifdef JORD_PAYLOAD_WRITABLE
void payload_store(uvec2 address, uint global_word, uint value)
{
#ifndef JORD_UNBANKED_PAYLOADS
    uint local_word = global_word - address.y;
    payload_banks[nonuniformEXT(address.x)].words[local_word] = value;
#else
    page_pool.words[global_word] = value;
#endif
}
#endif
