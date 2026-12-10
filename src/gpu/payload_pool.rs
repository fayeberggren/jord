use super::{Buffer, BufferMemory, DeviceContext, Result};
use crate::gpu_data::{PAGE_BYTES, layout};
use ash::vk;
use std::sync::Arc;

pub(super) const BANK_COUNT: usize = 16;
pub(super) const BANK_SHIFT: u32 = 16;
pub(super) const BANK_MASK: u32 = 15 << BANK_SHIFT;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct BankRange {
    start_word: u32,
    end_word: u32,
}

struct PayloadBank {
    range: BankRange,
    buffer: Buffer,
}

/// Banks cover consecutive whole slabs without changing existing word addresses.
pub(super) struct PayloadPool {
    banks: Vec<PayloadBank>,
    starts: Buffer,
    dummy: Buffer,
}

impl PayloadPool {
    pub(super) fn new(context: Arc<DeviceContext>, slabs: usize) -> Result<Self> {
        let bytes = slabs
            .checked_mul(PAGE_BYTES)
            .ok_or("Payload bank size overflows usize")?;
        plan_append(
            0,
            0,
            bytes,
            context.properties.limits.max_storage_buffer_range,
        )?;
        let mut banks = Vec::new();
        banks.try_reserve_exact(BANK_COUNT)?;
        let bank = Buffer::new(Arc::clone(&context), bytes, BufferMemory::Device)?;
        let starts = Buffer::new(Arc::clone(&context), BANK_COUNT * 4, BufferMemory::Upload)?;
        let dummy = Buffer::new(context, 4, BufferMemory::Upload)?;
        let mut pool = Self {
            banks,
            starts,
            dummy,
        };
        pool.append(bank)?;
        Ok(pool)
    }

    pub(super) fn slab_capacity(&self) -> usize {
        self.end_word() as usize / layout::PAGE_WORD_COUNT
    }

    pub(super) fn byte_len(&self) -> usize {
        self.end_word() as usize * 4
    }

    pub(super) fn bank_count(&self) -> usize {
        self.banks.len()
    }

    #[cfg(test)]
    pub(super) fn bank(&self, index: usize) -> &Buffer {
        &self.banks[index].buffer
    }

    pub(super) fn resolve(&self, global_word: u32, count: usize) -> Result<(vk::Buffer, u64)> {
        let index = self.bank_index(global_word)?;
        let bank = &self.banks[index];
        let offset = resolve_range(bank.range, global_word, count)?;
        Ok((bank.buffer.handle, offset))
    }

    pub(super) fn encode_flags(&self, global_word: u32, flags: u32) -> Result<u32> {
        self.encode_range(global_word, flags, payload_word_count(flags))
    }

    pub(super) fn encode_generation_flags(&self, global_word: u32, flags: u32) -> Result<u32> {
        self.encode_range(global_word, flags, generation_word_count(flags))
    }

    fn encode_range(&self, global_word: u32, flags: u32, count: usize) -> Result<u32> {
        let index = self.bank_index(global_word)?;
        resolve_range(self.banks[index].range, global_word, count)?;
        Ok(encode_bank(flags, index))
    }

    /// The rendering owner must finish GPU use before updating the starts mapping.
    /// Failed preflight drops the supplied buffer without changing active ranges.
    pub(super) fn append(&mut self, buffer: Buffer) -> Result<()> {
        if !Arc::ptr_eq(&self.starts.context, &buffer.context) {
            return Err("Payload bank belongs to another device context".into());
        }
        let range = plan_append(
            self.end_word(),
            self.banks.len(),
            buffer.size,
            self.starts
                .context
                .properties
                .limits
                .max_storage_buffer_range,
        )?;
        let index = self.banks.len();
        // Construction reserves every bank slot. Neither this push nor the
        // fixed-size mapping write can allocate or fail after preflight.
        self.banks.push(PayloadBank { range, buffer });
        self.starts.write(index * 4, &[range.start_word]);
        Ok(())
    }

    pub(super) fn descriptors(&self) -> [vk::DescriptorBufferInfo; BANK_COUNT] {
        std::array::from_fn(|index| {
            let buffer = self
                .banks
                .get(index)
                .map_or(&self.dummy, |bank| &bank.buffer);
            vk::DescriptorBufferInfo::default()
                .buffer(buffer.handle)
                .range(buffer.size as u64)
        })
    }

    pub(super) fn starts_descriptor(&self) -> vk::DescriptorBufferInfo {
        vk::DescriptorBufferInfo::default()
            .buffer(self.starts.handle)
            .range(self.starts.size as u64)
    }

    pub(super) fn single_bank_end_word(&self) -> Option<u32> {
        (self.banks.len() == 1).then(|| self.banks[0].range.end_word)
    }

    pub(super) fn validate_single_bank_entry(end_word: u32, global_word: u32, flags: u32) -> Result<()> {
        let count = payload_word_count(flags);
        if global_word > end_word || count > (end_word - global_word) as usize {
            return Err("Payload word range crosses its bank boundary".into());
        }
        Ok(())
    }

    fn end_word(&self) -> u32 {
        self.banks.last().map_or(0, |bank| bank.range.end_word)
    }

    fn bank_index(&self, global_word: u32) -> Result<usize> {
        if self.banks.len() == 1 {
            return Ok(0);
        }
        self.banks
            .partition_point(|bank| bank.range.start_word <= global_word)
            .checked_sub(1)
            .ok_or_else(|| "Payload word has no active bank".into())
    }
}

fn plan_append(
    end_word: u32,
    bank_count: usize,
    bytes: usize,
    storage_limit: u32,
) -> Result<BankRange> {
    if bank_count >= BANK_COUNT {
        return Err("Payload bank descriptor capacity is exhausted".into());
    }
    if bytes == 0
        || !bytes.is_multiple_of(PAGE_BYTES)
        || !(end_word as usize).is_multiple_of(layout::PAGE_WORD_COUNT)
    {
        return Err("Payload bank ranges must contain whole slabs".into());
    }
    if bytes as u64 > u64::from(storage_limit) {
        return Err("Payload bank exceeds the storage-buffer range limit".into());
    }
    let word_count = u32::try_from(bytes / 4)
        .map_err(|_| "Payload bank exceeds the 32-bit word address space")?;
    let new_end = end_word
        .checked_add(word_count)
        .ok_or("Payload pool exceeds the 32-bit word address space")?;
    (new_end as usize)
        .checked_mul(4)
        .ok_or("Payload pool byte size overflows usize")?;
    Ok(BankRange {
        start_word: end_word,
        end_word: new_end,
    })
}

fn resolve_range(range: BankRange, global_word: u32, count: usize) -> Result<u64> {
    if global_word < range.start_word
        || global_word > range.end_word
        || count > (range.end_word - global_word) as usize
    {
        return Err("Payload word range crosses its bank boundary".into());
    }
    Ok(u64::from(global_word - range.start_word) * 4)
}

fn payload_word_count(flags: u32) -> usize {
    // Only empty pages skip payload reads; uniform pages read border voxels for face coverage.
    if flags & (1 << 1) != 0 {
        0
    } else {
        generation_word_count(flags)
    }
}

fn generation_word_count(flags: u32) -> usize {
    if flags & layout::PAGE_FLAG_PACKED_COLUMNS as u32 != 0 {
        layout::PACKED_PAGE_WORD_COUNT
    } else {
        layout::PAGE_WORD_COUNT
    }
}

fn encode_bank(flags: u32, bank: usize) -> u32 {
    (flags & !BANK_MASK) | ((bank as u32) << BANK_SHIFT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generation_writes_payloads_even_when_render_flags_skip_them() {
        assert_eq!(payload_word_count(1 << 1), 0);
        assert_eq!(payload_word_count(1 << 2), layout::PAGE_WORD_COUNT);
        assert_eq!(
            payload_word_count((1 << 2) | layout::PAGE_FLAG_PACKED_COLUMNS as u32),
            layout::PACKED_PAGE_WORD_COUNT
        );
        for flags in [1 << 1, 1 << 2] {
            assert_eq!(generation_word_count(flags), layout::PAGE_WORD_COUNT);
            assert_eq!(
                generation_word_count(flags | layout::PAGE_FLAG_PACKED_COLUMNS as u32),
                layout::PACKED_PAGE_WORD_COUNT
            );
        }
    }

    #[test]
    fn whole_slab_banks_preserve_full_and_all_five_packed_offsets() {
        let first = plan_append(0, 0, 2 * PAGE_BYTES, u32::MAX).unwrap();
        let second = plan_append(first.end_word, 1, 3 * PAGE_BYTES, u32::MAX).unwrap();
        assert_eq!(second.start_word, 2 * layout::PAGE_WORD_COUNT as u32);
        for (range, slabs) in [(first, 2), (second, 3)] {
            for slab in 0..slabs {
                let base = range.start_word + (slab * layout::PAGE_WORD_COUNT) as u32;
                assert_eq!(
                    resolve_range(range, base, layout::PAGE_WORD_COUNT).unwrap(),
                    (slab * PAGE_BYTES) as u64,
                );
                for position in 0..layout::PACKED_PAGES_PER_SLAB {
                    let packed = base + (position * layout::PACKED_PAGE_WORD_COUNT) as u32;
                    assert_eq!(
                        resolve_range(range, packed, layout::PACKED_PAGE_WORD_COUNT).unwrap(),
                        (slab * PAGE_BYTES + position * layout::PACKED_PAGE_WORD_COUNT * 4) as u64,
                    );
                }
            }
        }
        assert!(resolve_range(first, first.end_word - 1, 2).is_err());
        assert!(resolve_range(second, second.start_word - 1, 1).is_err());
        assert!(resolve_range(second, second.end_word, 1).is_err());
        assert!(resolve_range(second, second.start_word, usize::MAX).is_err());
        assert_eq!(
            resolve_range(second, second.end_word, 0).unwrap(),
            3 * PAGE_BYTES as u64,
        );
    }

    #[test]
    fn append_limit_applies_to_each_bank_and_global_words_separately() {
        let bank_slabs = u32::MAX as usize / PAGE_BYTES;
        let bank_bytes = bank_slabs * PAGE_BYTES;
        let mut end = 0;
        for bank in 0..4 {
            let range = plan_append(end, bank, bank_bytes, u32::MAX).unwrap();
            end = range.end_word;
        }
        assert_eq!(end as usize / layout::PAGE_WORD_COUNT, bank_slabs * 4);
        assert!(end as u64 * 4 > u32::MAX as u64);
        assert!(plan_append(end, 4, PAGE_BYTES, u32::MAX).is_err());
        assert!(plan_append(0, 0, bank_bytes + PAGE_BYTES, u32::MAX).is_err());
    }

    #[test]
    fn invalid_append_preflight_preserves_the_existing_range() {
        let range = plan_append(0, 0, 2 * PAGE_BYTES, u32::MAX).unwrap();
        let original = range;
        for (count, bytes, limit) in [
            (1, 0, u32::MAX),
            (1, PAGE_BYTES - 4, u32::MAX),
            (1, PAGE_BYTES + 4, u32::MAX),
            (1, PAGE_BYTES, PAGE_BYTES as u32 - 1),
            (BANK_COUNT, PAGE_BYTES, u32::MAX),
            (1, usize::MAX, u32::MAX),
        ] {
            assert!(plan_append(range.end_word, count, bytes, limit).is_err());
            assert_eq!(range, original);
            assert_eq!(resolve_range(range, 0, layout::PAGE_WORD_COUNT).unwrap(), 0,);
        }
        assert!(plan_append(range.end_word + 1, 1, PAGE_BYTES, u32::MAX).is_err());
    }

    #[test]
    fn payload_span_and_bank_encoding_preserve_other_flags() {
        let packed = layout::PAGE_FLAG_PACKED_COLUMNS as u32;
        assert_eq!(payload_word_count(0), layout::PAGE_WORD_COUNT);
        assert_eq!(payload_word_count(packed), layout::PACKED_PAGE_WORD_COUNT);
        assert_eq!(payload_word_count(1 << 1), 0);
        assert_eq!(
            payload_word_count((1 << 2) | packed),
            layout::PACKED_PAGE_WORD_COUNT
        );
        let flags = (1 << 31) | packed | BANK_MASK | 1;
        let encoded = encode_bank(flags, 3);
        assert_eq!(encoded & BANK_MASK, 3 << BANK_SHIFT);
        assert_eq!(encoded & !BANK_MASK, flags & !BANK_MASK);
        assert_eq!(encode_bank(encoded, 0) & BANK_MASK, 0);
    }
}
