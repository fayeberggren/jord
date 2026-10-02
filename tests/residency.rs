use jord::{residency::*, voxel_hierarchy::*};
use std::time::{Duration, Instant};
fn key(lod: u32, x: i64, y: i64, z: i64) -> PageKey {
    PageKey { lod, x, y, z }
}
fn description(
    key: PageKey,
    revision: u64,
    children: [u64; 8],
    parent: Option<(PageKey, u8)>,
) -> ResidentPageDescription {
    ResidentPageDescription {
        key,
        payload: PagePayload::ColumnMasks,
        revision,
        child_revisions: children,
        parent: parent.map_or(ParentLink::default(), |(p, i)| ParentLink {
            parent: Some(p),
            child_ordinal: i,
        }),
    }
}
fn cache(capacity: usize, requests: usize) -> ResidencyCache {
    ResidencyCache::new(ResidencyConfig {
        resident_page_capacity: capacity,
        payload_slab_capacity: capacity,
        request_capacity: requests,
    })
}

fn weighted_cache(capacity: usize, slabs: usize) -> ResidencyCache {
    ResidencyCache::new(ResidencyConfig {
        resident_page_capacity: capacity,
        payload_slab_capacity: slabs,
        request_capacity: capacity,
    })
}

fn stored_page(key: PageKey, payload: PagePayload) -> ResidentPageDescription {
    ResidentPageDescription {
        payload,
        ..description(key, 1, [0; 8], None)
    }
}

#[test]
fn packed_residency_exceeds_slab_count_but_protected_full_pages_respect_bytes() {
    let mut c = weighted_cache(5, 1);
    let full: Vec<_> = (0..3)
        .map(|x| stored_page(key(0, x, 0, 0), PagePayload::ColumnMasks))
        .collect();
    assert!(!c.publish(&full));
    assert_eq!(c.resident_count(), 0);
    let packed: Vec<_> = (0..5)
        .map(|x| stored_page(key(0, x, 0, 0), PagePayload::PackedColumns))
        .collect();
    assert!(c.publish(&packed));
    assert_eq!(c.resident_count(), 5);
    assert_eq!(c.pool_byte_budget(), jord::gpu_data::PAGE_BYTES);
    let offsets: std::collections::BTreeSet<_> = packed
        .iter()
        .map(|p| c.payload_word_offset(p.key).unwrap().word())
        .collect();
    assert_eq!(offsets.len(), packed.len());
    assert!(c.publish(&[full[0]]));
    assert_eq!(c.resident_count(), 1);
    assert_eq!(c.revision(full[0].key), Some(1));
}

#[test]
fn byte_pressure_evicts_before_metadata_capacity_and_fast_insert_reuses_holes() {
    let mut c = weighted_cache(10, 2);
    let packed: Vec<_> = (0..8)
        .map(|x| stored_page(key(0, x, 0, 0), PagePayload::PackedColumns))
        .collect();
    assert!(c.publish(&packed));
    let mut full = stored_page(key(0, -1, 0, 0), PagePayload::ColumnMasks);
    assert!(c.publish(&[full]));
    assert_eq!(c.resident_count(), 6);
    assert!(!c.contains(packed[5].key));
    assert!(!c.contains(packed[6].key));
    assert!(!c.contains(packed[7].key));
    assert_eq!(c.resident_slot(full.key), Some(5));
    for (slot, page) in packed[..5].iter().enumerate() {
        assert_eq!(c.resident_slot(page.key), Some(slot));
    }
    full.payload = PagePayload::PackedColumns;
    full.revision = 2;
    assert!(c.publish(&[full]));
    let new = stored_page(key(0, 32, 0, 0), PagePayload::PackedColumns);
    assert!(c.publish(&[new]));
    assert_eq!(c.resident_slot(new.key), Some(6));
    assert_eq!(c.resident_slot(full.key), Some(5));
    let slots: std::collections::BTreeSet<_> =
        c.page_table().iter().map(|p| p.resident_slot).collect();
    assert_eq!(slots.len(), c.resident_count());

    // Spare payload units must admit a low-ranked packed page without eviction.
    let far = stored_page(key(0, 10000, 0, 0), PagePayload::PackedColumns);
    assert_eq!(c.admit(&[far]), vec![far.key]);
}

#[test]
fn fragmented_payloads_keep_ordered_move_batches_until_drain() {
    let mut c = weighted_cache(15, 3);
    let packed: Vec<_> = (0..3)
        .flat_map(|y| (0..5).map(move |z| stored_page(key(0, 0, y, z), PagePayload::PackedColumns)))
        .collect();
    assert!(c.publish(&packed));
    assert!(c.take_payload_moves().is_empty());
    let before = c.page_table();
    let mut full = stored_page(key(0, 0, 3, 0), PagePayload::ColumnMasks);
    assert!(c.publish(&[full]));
    assert_eq!(c.resident_count(), 11);
    let first_moves: Vec<_> = before
        .iter()
        .filter_map(|page| {
            let next = c.payload_word_offset(page.key)?;
            (next != page.payload_word_offset)
                .then_some((page.payload_word_offset.word(), next.word()))
        })
        .collect();
    assert!(
        !first_moves.is_empty(),
        "Fragmented slabs must relocate surviving packed pages"
    );

    let mut invalid = stored_page(key(0, 8, 0, 0), PagePayload::ColumnMasks);
    invalid.parent = ParentLink {
        parent: Some(key(1, 4, 0, 0)),
        child_ordinal: 0,
    };
    assert!(!c.publish(&[invalid]));
    c.begin_frame(ResidencyFocus::default());
    full.payload = PagePayload::PackedColumns;
    full.revision = 2;
    assert!(c.publish(&[full]));
    let mut promoted = packed[0];
    promoted.payload = PagePayload::ColumnMasks;
    promoted.revision = 2;
    assert!(c.publish(&[promoted]));
    let batches = c.take_payload_moves();
    assert_eq!(batches.len(), 2);
    assert_eq!(batches[0].len(), first_moves.len());
    for (source, destination) in first_moves {
        assert!(
            batches[0]
                .iter()
                .any(|movement| movement.source_word == source
                    && movement.destination_word == destination)
        );
    }
    for batch in &batches {
        for source in batch {
            for destination in batch {
                assert!(
                    source.source_word + source.word_count <= destination.destination_word
                        || destination.destination_word + destination.word_count
                            <= source.source_word
                );
            }
        }
    }
    assert!(c.take_payload_moves().is_empty());
    assert!(c.page_table_is_revision_consistent());
}

#[test]
fn storage_revision_failures_preserve_payloads_and_parent_metadata_slots() {
    let mut c = weighted_cache(5, 2);
    let root = key(1, 0, 0, 0);
    let child = key(0, 0, 0, 0);
    let mut parent = description(root, 1, [1; 8], None);
    let mut fine = description(child, 1, [0; 8], Some((root, 0)));
    fine.payload = PagePayload::PackedColumns;
    assert!(c.publish(&[fine, parent]));
    let snapshot = |c: &ResidencyCache| {
        c.page_table()
            .iter()
            .map(|p| {
                (
                    p.key,
                    p.revision,
                    p.resident_slot,
                    p.payload_word_offset,
                    p.parent_slot,
                    p.child_slots,
                )
            })
            .collect::<Vec<_>>()
    };
    let before = snapshot(&c);
    fine.payload = PagePayload::ColumnMasks;
    fine.revision = 2;
    assert!(!c.publish(&[fine]));
    assert_eq!(snapshot(&c), before);
    assert!(c.take_payload_moves().is_empty());
    parent.revision = 2;
    parent.child_revisions[0] = 2;
    assert!(c.publish(&[fine, parent]));
    let after = c.page_table();
    for page in &after {
        let old = before.iter().find(|old| old.0 == page.key).unwrap();
        assert_eq!(page.resident_slot, old.2);
        assert_eq!(page.parent_slot, old.4);
        assert_eq!(page.child_slots, old.5);
    }
    assert_eq!(c.revision(child), Some(2));
    assert!(c.page_table_is_revision_consistent());
    let before = snapshot(&c);
    let extra = stored_page(key(0, 10, 0, 0), PagePayload::ColumnMasks);
    assert!(!c.publish(&[fine, parent, extra]));
    assert_eq!(snapshot(&c), before);
}

#[test]
#[ignore = "bounded full-size cache timing; run with --release --ignored --nocapture"]
fn resident_frame_maintenance_cost() {
    let pages: Vec<_> = (0..201_148)
        .map(|x| description(key(0, x, 0, 0), 1, [0; 8], None))
        .collect();
    let mut c = cache(pages.len(), pages.len());
    assert!(c.publish(&pages));
    let mut begin = Vec::new();
    let mut touch = Vec::new();
    for _ in 0..12 {
        let started = Instant::now();
        c.begin_frame(ResidencyFocus::default());
        begin.push(started.elapsed().as_secs_f64() * 1000.0);
        let started = Instant::now();
        for page in &pages {
            c.touch(page.key);
        }
        touch.push(started.elapsed().as_secs_f64() * 1000.0);
    }
    begin.sort_by(f64::total_cmp);
    touch.sort_by(f64::total_cmp);
    eprintln!(
        "Resident frame maintenance: begin median {:.3} ms, touch median {:.3} ms, {} pages",
        (begin[5] + begin[6]) * 0.5,
        (touch[5] + touch[6]) * 0.5,
        pages.len()
    );
}

#[test]
#[ignore = "bounded full-size cache timing; run with --release --ignored --nocapture"]
fn resident_hierarchy_page_table_cost() {
    let count = 201_148;
    let mut pages = vec![description(key(6, -1, 0, -1), 1, [1; 8], None)];
    let mut next_parent = 0;
    while pages.len() < count {
        let parent = pages[next_parent].key;
        assert!(parent.lod > 0);
        for (ordinal, child) in child_page_keys(parent).into_iter().enumerate() {
            if pages.len() == count {
                break;
            }
            pages.push(description(child, 1, [1; 8], Some((parent, ordinal as u8))));
        }
        next_parent += 1;
    }
    let mut c = cache(count, count);
    assert!(c.publish(&pages));
    let mut times = Vec::new();
    for _ in 0..12 {
        let started = Instant::now();
        let table = std::hint::black_box(c.page_table());
        times.push(started.elapsed().as_secs_f64() * 1000.0);
        assert_eq!(table.len(), count);
        assert_eq!(
            table.iter().filter(|p| p.parent_slot.is_some()).count(),
            count - 1
        );
    }
    times.sort_by(f64::total_cmp);
    eprintln!(
        "Resident hierarchy page table: median {:.3} ms, {} pages",
        (times[5] + times[6]) * 0.5,
        count
    );
}
#[test]
fn publication_links_slots_and_atomic_revision_changes() {
    let mut c = cache(3, 2);
    let root = key(2, 0, 0, 0);
    let child = key(1, 0, 0, 0);
    let fine = key(0, 0, 0, 0);
    let mut expected = [0; 8];
    expected[0] = 1;
    assert!(c.publish(&[description(root, 1, expected, None)]));
    assert!(c.publish(&[description(child, 1, expected, Some((root, 0)))]));
    let f = description(fine, 1, [0; 8], Some((child, 0)));
    assert!(c.publish(&[f]));
    let slot = c.resident_slot(fine);
    assert!(c.publish(&[f]));
    assert_eq!(c.resident_slot(fine), slot);
    assert_eq!(c.resident_count(), 3);
    expected[1] = 1;
    let sibling = key(1, 1, 0, 0);
    assert!(c.publish(&[
        description(root, 1, expected, None),
        description(sibling, 1, [0; 8], Some((root, 1)))
    ]));
    assert!(!c.contains(fine) && c.contains(root) && c.contains(child));
    assert_eq!(c.best_resident_ancestor(fine), Some(child));
    let mut c = cache(4, 4);
    let parent = key(1, -1, 0, 0);
    let child = key(0, -2, 0, 0);
    let mut expected = [0; 8];
    expected[0] = 1;
    assert!(c.publish(&[
        description(parent, 1, expected, None),
        description(child, 1, [0; 8], Some((parent, 0)))
    ]));
    expected[0] = 3;
    assert!(!c.publish(&[description(parent, 3, expected, None)]));
    assert!(c.page_table_is_revision_consistent());
    assert!(c.publish(&[
        description(parent, 3, expected, None),
        description(child, 3, [0; 8], Some((parent, 0)))
    ]));
    let table = c.page_table();
    assert_eq!(
        table.iter().map(|p| p.key).collect::<Vec<_>>(),
        [child, parent]
    );
    assert_eq!(table[0].parent_slot, Some(table[1].resident_slot));
    assert_eq!(table[1].child_slots[0], Some(table[0].resident_slot));
    assert!(c.page_table_is_revision_consistent());
}
#[test]
fn bounded_requests_retain_order_across_batches() {
    let mut c = cache(3, 2);
    c.begin_frame(ResidencyFocus::default());
    for x in [0, 0, 2, 3] {
        c.submit_request(key(0, x, 0, 0));
    }
    assert_eq!(c.request_count(), 2);
    assert_eq!(
        c.take_generation_jobs(2),
        [key(0, 0, 0, 0), key(0, 2, 0, 0)]
    );
    let mut c = cache(8, 8);
    c.begin_frame(ResidencyFocus::default());
    for x in 1..=6 {
        c.submit_request(key(0, x, 0, 0));
    }
    assert_eq!(
        c.take_generation_jobs(2),
        [key(0, 1, 0, 0), key(0, 2, 0, 0)]
    );
    c.submit_request(key(0, 0, 0, 0));
    assert_eq!(
        c.take_generation_jobs(2),
        [key(0, 0, 0, 0), key(0, 3, 0, 0)]
    );
    assert_eq!(
        c.take_generation_jobs(8),
        [key(0, 4, 0, 0), key(0, 5, 0, 0), key(0, 6, 0, 0)]
    );
    assert_eq!(c.request_count(), 0);
    c.submit_request(key(0, 100, 0, 0));
    c.submit_request(key(0, 2, 0, 0));
    assert_eq!(c.take_generation_jobs(2)[0].x, 2);
}
#[test]
fn radial_admission_stability_and_finer_ties() {
    let root = key(3, 0, 0, 0);
    let children = child_page_keys(root);
    let initial = [
        description(root, 1, [1; 8], None),
        description(children[0], 1, [1; 8], Some((root, 0))),
        description(children[1], 1, [0; 8], Some((root, 1))),
    ];
    let far = [description(children[5], 1, [0; 8], Some((root, 5)))];
    let mut c = cache(3, 8);
    c.begin_frame(ResidencyFocus::default());
    assert!(c.publish(&initial));
    assert!(c.admit(&far).is_empty());
    c.touch(children[5]);
    assert!(c.admit(&far).is_empty());
    assert!(c.contains(children[0]));
    c.begin_frame(ResidencyFocus {
        voxel_x: 128.0,
        voxel_z: 128.0,
    });
    assert_eq!(c.admit(&far), [children[5]]);
    assert!(!c.contains(children[0]));
    let mut c = cache(2, 8);
    c.begin_frame(ResidencyFocus::default());
    assert!(c.publish(&initial[..2]));
    assert!(
        c.admit(&[description(children[2], 1, [0; 8], Some((root, 2)))])
            .is_empty()
    );
    assert!(c.contains(children[0]));
    let mut c = cache(3, 8);
    c.begin_frame(ResidencyFocus {
        voxel_x: 128.0,
        voxel_z: 128.0,
    });
    assert!(c.publish(&initial));
    for i in [0, 1, 5] {
        c.touch(children[i]);
    }
    assert_eq!(c.admit(&far), [children[5]]);
    assert!(!c.contains(children[0]));
    let mut c = cache(3, 8);
    c.begin_frame(ResidencyFocus {
        voxel_x: 64.0,
        voxel_z: 0.0,
    });
    assert!(c.publish(&initial));
    c.touch(children[0]);
    c.touch(children[1]);
    let finer = child_page_keys(children[0])[1];
    assert_eq!(
        c.admit(&[description(finer, 1, [0; 8], Some((children[0], 1)))]),
        [finer]
    );
    assert!(!c.contains(children[1]));
}
#[test]
fn full_cache_batches_and_incremental_link_validation() {
    let mut c = cache(3807, 8192);
    let initial: Vec<_> = (0..3807)
        .map(|x| description(key(MAXIMUM_LOD, x, 0, 0), 1, [0; 8], None))
        .collect();
    assert!(c.publish(&initial));
    let replacements: Vec<_> = (3807..3866)
        .map(|x| description(key(MAXIMUM_LOD, x, 0, 0), 1, [0; 8], None))
        .collect();
    let start = Instant::now();
    assert!(c.publish(&replacements));
    assert!(start.elapsed() < Duration::from_secs(1));
    let mut c = cache(96, 96);
    let mut catalogue = vec![description(key(3, 0, 0, 0), 1, [1; 8], None)];
    let mut index = 0;
    while index < catalogue.len() {
        let parent = catalogue[index].key;
        if parent.lod > 0 {
            for (i, k) in child_page_keys(parent).into_iter().enumerate() {
                catalogue.push(description(k, 1, [1; 8], Some((parent, i as u8))));
            }
        }
        index += 1;
    }
    assert!(c.publish(&catalogue[..73]));
    let mut random = 0x4923a71u32;
    for _ in 0..512 {
        random = random.wrapping_mul(1664525).wrapping_add(1013904223);
        c.begin_frame(ResidencyFocus {
            voxel_x: (random & 127) as f64,
            voxel_z: ((random >> 8) & 127) as f64,
        });
        let mut candidate = catalogue[random as usize % catalogue.len()];
        if random & 8 != 0 {
            candidate.revision = 2;
            candidate.child_revisions = [2; 8];
        }
        if random & 1 != 0 {
            c.publish(&[candidate]);
        } else {
            c.admit(&[candidate]);
        }
        assert!(c.page_table_is_revision_consistent());
        assert!(c.resident_count() <= 96);
        let table = c.page_table();
        let slots: std::collections::BTreeSet<_> = table.iter().map(|p| p.resident_slot).collect();
        assert_eq!(slots.len(), table.len());
    }
}

#[test]
#[ignore = "bounded full-size cache timing; run with --release --ignored --nocapture"]
fn byte_pressure_replacement_cost() {
    let parent_count = 60_000;
    let mut c = weighted_cache(parent_count * 9, parent_count * 9 / 5);
    let mut initial = Vec::with_capacity(parent_count * 5);
    for x in 0..parent_count as i64 {
        let parent = key(1, x, 0, 0);
        initial.push(description(parent, 1, [1; 8], None));
        for (ordinal, child) in child_page_keys(parent).into_iter().enumerate().take(4) {
            initial.push(ResidentPageDescription {
                payload: PagePayload::PackedColumns,
                ..description(child, 1, [0; 8], Some((parent, ordinal as u8)))
            });
        }
    }
    assert!(c.publish(&initial));
    c.begin_frame(ResidencyFocus::default());
    let mut times = Vec::new();
    for batch in 0..12 {
        let incoming: Vec<_> = (batch * 64..(batch + 1) * 64)
            .map(|index| {
                let parent = key(1, index / 4, 0, 0);
                let ordinal = index as usize % 4 + 4;
                ResidentPageDescription {
                    payload: PagePayload::PackedColumns,
                    ..description(
                        child_page_keys(parent)[ordinal],
                        1,
                        [0; 8],
                        Some((parent, ordinal as u8)),
                    )
                }
            })
            .collect();
        let started = Instant::now();
        assert_eq!(c.admit(&incoming).len(), incoming.len());
        times.push(started.elapsed().as_secs_f64() * 1000.0);
        assert_eq!(c.resident_count(), initial.len());
    }
    assert!(c.page_table_is_revision_consistent());
    times.sort_by(f64::total_cmp);
    eprintln!(
        "Byte-pressure residency: 64-page batches into {} pages, median {:.3} ms",
        initial.len(),
        (times[5] + times[6]) * 0.5,
    );
}

#[test]
#[ignore = "bounded full-size cache timing; run with --release --ignored --nocapture"]
fn growing_cache_publication_cost() {
    let mut c = cache(101800, 65536);
    let initial: Vec<_> = (0..98000)
        .map(|x| description(key(MAXIMUM_LOD, x, 0, 0), 1, [0; 8], None))
        .collect();
    assert!(c.publish(&initial));
    let mut times = Vec::new();
    for batch in 0..32 {
        let additions: Vec<_> = (0..64)
            .map(|i| {
                description(
                    key(MAXIMUM_LOD, 98000 + batch * 64 + i, 0, 0),
                    1,
                    [0; 8],
                    None,
                )
            })
            .collect();
        let start = Instant::now();
        assert_eq!(c.admit(&additions).len(), additions.len());
        times.push(start.elapsed().as_secs_f64() * 1000.0);
    }
    times.sort_by(f64::total_cmp);
    eprintln!(
        "Growing residency: 64-page batches into 98000-page cache, median {:.3} ms, p95 {:.3} ms",
        (times[15] + times[16]) * 0.5,
        times[30]
    );
    assert_eq!(c.resident_count(), 100048);
    assert!(c.page_table_is_revision_consistent());
}

#[test]
#[ignore = "bounded full-size cache timing; run with --release --ignored --nocapture"]
fn rejected_full_cache_batches_leave_residency_unchanged() {
    let mut c = cache(101800, 65536);
    let mut initial = Vec::new();
    for x in 0..10400 {
        let parent = key(1, x, 0, 0);
        initial.push(description(parent, 1, [1; 8], None));
        for (i, child) in child_page_keys(parent).into_iter().enumerate() {
            initial.push(description(child, 1, [0; 8], Some((parent, i as u8))));
        }
    }
    for x in (200000..208192).chain(-8..0) {
        initial.push(description(key(1, x, 0, 0), 1, [1; 8], None));
    }
    assert_eq!(initial.len(), 101800);
    assert!(c.publish(&initial));
    // Match streaming's batches of missing children with resident parents.
    // All requested children are farther away than the retained fine leaves.
    let before: Vec<_> = c
        .page_table()
        .iter()
        .map(|p| (p.key, p.resident_slot))
        .collect();
    let start = Instant::now();
    for batch in 0..32 {
        let requests: Vec<_> = (0..256)
            .flat_map(|i| {
                let parent = key(1, 200000 + batch * 256 + i, 0, 0);
                child_page_keys(parent)
                    .into_iter()
                    .enumerate()
                    .map(move |(i, child)| description(child, 1, [0; 8], Some((parent, i as u8))))
            })
            .collect();
        assert!(c.admit(&requests).is_empty());
    }
    let elapsed = start.elapsed();
    eprintln!("32 rejected 2048-page batches at 101800 residents: {elapsed:?}");
    assert_eq!(
        before,
        c.page_table()
            .iter()
            .map(|p| (p.key, p.resident_slot))
            .collect::<Vec<_>>()
    );
    assert!(
        elapsed < Duration::from_millis(500),
        "Rejected batches rebuilt the full cache: {elapsed:?}"
    );
}
