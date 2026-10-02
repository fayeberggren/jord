use jord::{
    camera::Camera,
    gpu_data::{GpuPageEntry, bytes, layout},
    residency::{PagePayload, ParentLink, PayloadMove, ResidencyConfig, ResidentPageDescription},
    streaming::PageStreamer,
    voxel_hierarchy::PageKey,
    world::World,
};

fn packed_pages(count: usize) -> Vec<ResidentPageDescription> {
    (0..count)
        .map(|index| ResidentPageDescription {
            key: PageKey {
                lod: 0,
                x: index as i64,
                y: 0,
                z: if [0, 1, 5, 6, 10].contains(&index) {
                    4_000 + index as i64
                } else if [7, 8, 11, 12, 15].contains(&index) {
                    2_000 + index as i64
                } else {
                    0
                },
            },
            payload: PagePayload::PackedColumns,
            revision: 1,
            child_revisions: [0; 8],
            parent: ParentLink::default(),
        })
        .collect()
}

fn full_page(x: i64) -> ResidentPageDescription {
    ResidentPageDescription {
        key: PageKey {
            lod: 1,
            x,
            y: 0,
            z: 0,
        },
        payload: PagePayload::ColumnMasks,
        revision: 1,
        child_revisions: [1; 8],
        parent: ParentLink::default(),
    }
}

fn streamer(slab_count: usize) -> PageStreamer {
    let capacity = slab_count * layout::PACKED_PAGES_PER_SLAB;
    PageStreamer::new(
        World::default(),
        ResidencyConfig {
            resident_page_capacity: capacity,
            payload_slab_capacity: slab_count,
            request_capacity: capacity * 8,
        },
        capacity,
    )
}

fn publish_table(stream: &mut PageStreamer, camera: &Camera) -> Vec<GpuPageEntry> {
    stream.roots = stream
        .residency
        .page_table()
        .iter()
        .map(|page| page.key)
        .collect();
    stream.page_table(camera)
}

#[test]
fn warmed_geometry_uses_relocated_payload_without_changing_page_identity() {
    let mut stream = streamer(3);
    let pages = packed_pages(15);
    assert!(stream.residency.publish(&pages));
    let camera = Camera::new(40.0, 0.0);
    let survivor = pages[2].key;
    let before_table = publish_table(&mut stream, &camera);
    let before_index = stream
        .gpu_keys
        .iter()
        .position(|key| *key == survivor)
        .unwrap();
    let mut before = before_table[before_index];
    let before_slot = stream.residency.resident_slot(survivor).unwrap();
    let before_offset = stream.residency.payload_word_offset(survivor).unwrap();
    assert_eq!(before.data[0], before_offset.word());
    assert_ne!(before.data[2] & layout::PAGE_FLAG_PACKED_COLUMNS as u32, 0);
    assert!(stream.residency.take_payload_moves().is_empty());

    assert!(stream.residency.publish(&[full_page(0)]));
    let movements = stream.residency.take_payload_moves();
    assert_eq!(movements.len(), 1);
    assert_eq!(movements[0].len(), 3);
    let after_source = stream
        .residency
        .page_table()
        .into_iter()
        .find(|page| page.key == survivor)
        .unwrap();
    assert_eq!(after_source.resident_slot, before_slot);
    assert_eq!(after_source.revision, pages[2].revision);
    assert_ne!(after_source.payload_word_offset, before_offset);

    let after_table = publish_table(&mut stream, &camera);
    let after_index = stream
        .gpu_keys
        .iter()
        .position(|key| *key == survivor)
        .unwrap();
    let after = after_table[after_index];
    assert_eq!(after.data[0], after_source.payload_word_offset.word());
    before.data[0] = after.data[0];
    assert_eq!(
        bytes(&[before]),
        bytes(&[after]),
        "Only the payload address changed"
    );
}

fn apply_moves(memory: &mut [u32], batches: &[Vec<PayloadMove>]) {
    for batch in batches {
        let previous = memory.to_vec();
        for movement in batch {
            let source = movement.source_word as usize;
            let destination = movement.destination_word as usize;
            let count = movement.word_count as usize;
            memory[destination..destination + count]
                .copy_from_slice(&previous[source..source + count]);
        }
    }
}

#[test]
fn ordered_publication_moves_preserve_survivors_before_new_payload_generation() {
    let mut stream = streamer(5);
    let pages = packed_pages(25);
    assert!(stream.residency.publish(&pages));
    let mut memory = vec![0; 5 * layout::PAGE_WORD_COUNT];
    for (index, page) in pages.iter().enumerate() {
        let offset = stream
            .residency
            .payload_word_offset(page.key)
            .unwrap()
            .word() as usize;
        memory[offset..offset + layout::PACKED_PAGE_WORD_COUNT].fill(index as u32 + 1);
    }
    assert!(stream.residency.take_payload_moves().is_empty());

    let new_pages = [full_page(0), full_page(1)];
    assert!(stream.residency.publish(&new_pages[..1]));
    assert!(stream.residency.publish(&new_pages[1..]));
    let movements = stream.residency.take_payload_moves();
    assert_eq!(movements.len(), 2);
    assert!(
        movements[0].iter().any(|first| {
            movements[1]
                .iter()
                .any(|second| first.destination_word == second.source_word)
        }),
        "The fixture must exercise a real inter-publication copy chain"
    );
    assert!(stream.residency.take_payload_moves().is_empty());

    let mut reversed_memory = memory.clone();
    apply_moves(
        &mut reversed_memory,
        &[movements[1].clone(), movements[0].clone()],
    );
    apply_moves(&mut memory, &movements);
    for (index, page) in new_pages.iter().enumerate() {
        let offset = stream
            .residency
            .payload_word_offset(page.key)
            .unwrap()
            .word() as usize;
        memory[offset..offset + layout::PAGE_WORD_COUNT].fill(100 + index as u32);
    }
    let mut checked = 0;
    let mut reversed_would_corrupt = false;
    for (index, page) in pages.iter().enumerate() {
        let Some(offset) = stream.residency.payload_word_offset(page.key) else {
            continue;
        };
        let range = offset.word() as usize..offset.word() as usize + layout::PACKED_PAGE_WORD_COUNT;
        assert!(
            memory[range.clone()]
                .iter()
                .all(|word| *word == index as u32 + 1)
        );
        reversed_would_corrupt |= reversed_memory[range]
            .iter()
            .any(|word| *word != index as u32 + 1);
        checked += 1;
    }
    assert_eq!(checked, 15);
    assert!(
        reversed_would_corrupt,
        "Reversing the batches must break this fixture"
    );

    let table = publish_table(&mut stream, &Camera::new(40.0, 0.0));
    for (key, page) in stream.gpu_keys.iter().zip(table) {
        assert_eq!(
            page.data[0],
            stream.residency.payload_word_offset(*key).unwrap().word()
        );
    }
}
