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
        physical_page_capacity: capacity,
        request_capacity: requests,
        bytes_per_page: 1,
    })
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
    let slot = c.physical_slot(fine);
    assert!(c.publish(&[f]));
    assert_eq!(c.physical_slot(fine), slot);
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
    assert_eq!(table[0].parent_slot, Some(table[1].physical_slot));
    assert_eq!(table[1].child_slots[0], Some(table[0].physical_slot));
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
        let slots: std::collections::BTreeSet<_> = table.iter().map(|p| p.physical_slot).collect();
        assert_eq!(slots.len(), table.len());
    }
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
        .map(|p| (p.key, p.physical_slot))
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
            .map(|p| (p.key, p.physical_slot))
            .collect::<Vec<_>>()
    );
    assert!(
        elapsed < Duration::from_millis(500),
        "Rejected batches rebuilt the full cache: {elapsed:?}"
    );
}
