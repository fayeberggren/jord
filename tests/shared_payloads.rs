use jord::{
    residency::{
        PagePayload, ParentLink, ResidencyCache, ResidencyConfig, ResidentPageDescription,
    },
    voxel_hierarchy::PageKey,
};
use std::collections::BTreeSet;

const SEED: u32 = 0x1234_5678;

fn cache(capacity: usize, slabs: usize) -> ResidencyCache {
    ResidencyCache::new(ResidencyConfig {
        resident_page_capacity: capacity,
        payload_slab_capacity: slabs,
        request_capacity: capacity,
    })
}

fn key(lod: u32, x: i64, y: i64, z: i64) -> PageKey {
    PageKey { lod, x, y, z }
}

fn page(key: PageKey, payload: PagePayload, revision: u64) -> ResidentPageDescription {
    ResidentPageDescription {
        key,
        payload,
        revision,
        child_revisions: [0; 8],
        parent: ParentLink::default(),
    }
}

fn height(key: PageKey) -> ResidentPageDescription {
    page(key, PagePayload::ProceduralHeights { seed: SEED }, 1)
}

fn snapshot(cache: &ResidencyCache) -> Vec<(PageKey, u64, usize, u32)> {
    cache
        .page_table()
        .into_iter()
        .map(|p| {
            (
                p.key,
                p.revision,
                p.resident_slot,
                p.payload_word_offset.word(),
            )
        })
        .collect()
}

#[test]
fn coarse_height_pages_share_payload_across_y_and_logical_revision() {
    let mut cache = cache(10, 2);
    let pages = [0, 1].map(|y| {
        page(
            key(1, -1, y, -1),
            PagePayload::ProceduralHeights { seed: SEED },
            y as u64 + 1,
        )
    });
    assert!(cache.publish(&pages));
    assert_eq!(cache.resident_count(), 2);
    assert_ne!(
        cache.resident_slot(pages[0].key),
        cache.resident_slot(pages[1].key)
    );
    assert_eq!(
        cache.payload_word_offset(pages[0].key),
        cache.payload_word_offset(pages[1].key),
        "Coarse heights depend on X/Z, LOD and seed, not page Y or logical revision"
    );
    assert_eq!(cache.pending_payload_build_count(), 1);
    let builds = cache.take_payload_builds();
    assert_eq!(builds.len(), 1);
    assert_eq!(builds[0].key, key(1, -1, 0, -1));
    assert_eq!(builds[0].payload, pages[0].payload);
    assert_eq!(builds[0].revision, 0);
    assert_eq!(
        Some(builds[0].payload_word_offset),
        cache.payload_word_offset(pages[0].key)
    );
    assert_eq!(cache.pending_payload_build_count(), 0);
    assert!(cache.take_payload_builds().is_empty());
    let revised = ResidentPageDescription {
        revision: 10,
        ..pages[1]
    };
    assert!(cache.publish(&[revised]));
    assert_eq!(cache.revision(pages[0].key), Some(pages[0].revision));
    assert_eq!(cache.revision(revised.key), Some(10));
    assert_eq!(cache.pending_payload_build_count(), 0);
    assert!(cache.take_payload_builds().is_empty());
}

#[test]
fn shared_heights_charge_one_slab_and_admit_aliases_without_payload_headroom() {
    let mut cache = cache(5, 1);
    let pages = [-2, -1, 0, 1, 2].map(|y| height(key(1, 3, y, -7)));
    assert!(cache.publish(&pages[..1]));
    assert_eq!(cache.take_payload_builds().len(), 1);
    assert_eq!(
        cache.admit(&pages[1..]),
        pages[1..].iter().map(|p| p.key).collect::<Vec<_>>()
    );
    assert_eq!(cache.resident_count(), 5);
    let offsets: BTreeSet<_> = cache
        .page_table()
        .iter()
        .map(|p| p.payload_word_offset.word())
        .collect();
    assert_eq!(offsets.len(), 1);
    assert_eq!(cache.pending_payload_build_count(), 0);
    assert!(cache.take_payload_builds().is_empty());
}

#[test]
fn seed_lod_and_both_signed_horizontal_words_distinguish_height_payloads() {
    let mut cache = cache(10, 5);
    let first = height(key(1, -1, 1, -2));
    let pages = [
        first,
        height(key(1, -1, 2, -2)),
        page(
            key(1, -1, 3, -2),
            PagePayload::ProceduralHeights { seed: SEED + 1 },
            1,
        ),
        height(key(1, (1i64 << 32) - 1, 1, -2)),
        height(key(1, -1, 1, -(1i64 << 32) - 2)),
        height(key(2, -1, 1, -2)),
    ];
    assert!(cache.publish(&pages));
    let offsets: Vec<_> = pages
        .iter()
        .map(|p| cache.payload_word_offset(p.key).unwrap().word())
        .collect();
    assert_eq!(offsets[0], offsets[1]);
    assert_eq!(offsets.iter().copied().collect::<BTreeSet<_>>().len(), 5);
    assert_eq!(cache.pending_payload_build_count(), 5);
    let builds = cache.take_payload_builds();
    assert_eq!(builds.len(), 5);
    assert!(
        builds
            .iter()
            .all(|build| build.key.y == 0 && build.revision == 0)
    );
    for p in pages {
        let canonical = PageKey { y: 0, ..p.key };
        assert_eq!(
            builds
                .iter()
                .filter(|build| build.key == canonical && build.payload == p.payload)
                .count(),
            1
        );
    }
}

#[test]
fn private_packed_columns_and_edited_masks_do_not_share_by_horizontal_key() {
    let mut cache = cache(10, 3);
    let pages = [
        page(key(0, -1, 0, -1), PagePayload::PackedColumns, 7),
        page(key(0, -1, 1, -1), PagePayload::PackedColumns, 8),
        page(key(1, -1, 0, -1), PagePayload::ColumnMasks, 9),
        page(key(1, -1, 1, -1), PagePayload::ColumnMasks, 10),
    ];
    assert!(cache.publish(&pages));
    let offsets: BTreeSet<_> = cache
        .page_table()
        .iter()
        .map(|p| p.payload_word_offset.word())
        .collect();
    assert_eq!(offsets.len(), pages.len());
    let builds = cache.take_payload_builds();
    assert_eq!(builds.len(), pages.len());
    for p in pages {
        let build = builds.iter().find(|build| build.key == p.key).unwrap();
        assert_eq!(build.payload, p.payload);
        assert_eq!(build.revision, p.revision);
        assert_eq!(
            Some(build.payload_word_offset),
            cache.payload_word_offset(p.key)
        );
    }
}

#[test]
fn editing_one_owner_detaches_its_payload_and_reverting_reuses_shared_heights() {
    let mut cache = cache(10, 2);
    let first = height(key(1, 2, 1, -3));
    let second = height(key(1, 2, 2, -3));
    assert!(cache.publish(&[first, second]));
    let original = cache.payload_word_offset(first.key).unwrap();
    let slots = [
        cache.resident_slot(first.key),
        cache.resident_slot(second.key),
    ];
    assert_eq!(cache.take_payload_builds().len(), 1);

    let edited = page(first.key, PagePayload::ColumnMasks, 2);
    assert!(cache.publish(&[edited]));
    assert_ne!(cache.payload_word_offset(first.key), Some(original));
    assert_eq!(cache.payload_word_offset(second.key), Some(original));
    assert_eq!(cache.resident_slot(first.key), slots[0]);
    assert_eq!(cache.resident_slot(second.key), slots[1]);
    let builds = cache.take_payload_builds();
    assert_eq!(builds.len(), 1);
    assert_eq!(builds[0].key, edited.key);
    assert_eq!(builds[0].payload, PagePayload::ColumnMasks);
    assert_eq!(builds[0].revision, 2);

    let reverted = ResidentPageDescription {
        revision: 3,
        ..first
    };
    assert!(cache.publish(&[reverted]));
    assert_eq!(cache.revision(first.key), Some(3));
    assert_eq!(cache.payload_word_offset(first.key), Some(original));
    assert_eq!(cache.payload_word_offset(second.key), Some(original));
    assert_eq!(cache.pending_payload_build_count(), 0);
    assert!(cache.take_payload_builds().is_empty());
}

#[test]
fn shared_payload_survives_creator_eviction_and_logical_slot_reuse() {
    let mut cache = cache(2, 2);
    let creator = height(key(1, 100, 2, 0));
    let survivor = height(key(1, 100, 1, 0));
    assert!(cache.publish(&[creator]));
    let creator_slot = cache.resident_slot(creator.key).unwrap();
    let original = cache.payload_word_offset(creator.key).unwrap();
    assert!(cache.publish(&[survivor]));

    let replacement = height(key(1, 0, 0, 0));
    assert!(cache.publish(&[replacement]));
    assert!(!cache.contains(creator.key));
    assert!(cache.contains(survivor.key));
    assert_eq!(cache.resident_slot(replacement.key), Some(creator_slot));
    assert_eq!(cache.payload_word_offset(survivor.key), Some(original));
    assert_ne!(cache.payload_word_offset(replacement.key), Some(original));
    let builds = cache.take_payload_builds();
    assert_eq!(builds.len(), 2);
    let shared = builds
        .iter()
        .find(|build| {
            build.key
                == PageKey {
                    y: 0,
                    ..survivor.key
                }
        })
        .unwrap();
    assert_eq!(shared.payload_word_offset, original);
    assert_eq!(shared.revision, 0);
    assert!(cache.page_table_is_revision_consistent());

    let next = height(key(1, -1, 0, 0));
    assert!(cache.publish(&[next]));
    assert!(!cache.contains(survivor.key));
    assert!(cache.contains(replacement.key));
    assert_eq!(cache.payload_word_offset(next.key), Some(original));
    let builds = cache.take_payload_builds();
    assert_eq!(builds.len(), 1);
    assert_eq!(builds[0].key, next.key);
    assert_eq!(builds[0].payload_word_offset, original);
}

#[test]
fn failed_transactions_preserve_shared_offsets_references_and_pending_builds() {
    let mut cache = cache(10, 2);
    let first = height(key(1, 0, 0, 0));
    let second = height(key(1, 0, 1, 0));
    assert!(cache.publish(&[first, second]));
    let before = snapshot(&cache);
    let edited = page(first.key, PagePayload::ColumnMasks, 2);
    let mut invalid = height(key(1, 5, 0, 0));
    invalid.parent = ParentLink {
        parent: Some(invalid.key.parent()),
        child_ordinal: invalid.key.child_ordinal() as u8,
    };
    assert!(!cache.publish(&[edited, invalid]));
    assert_eq!(snapshot(&cache), before);
    assert_eq!(cache.pending_payload_build_count(), 1);
    assert!(cache.take_payload_moves().is_empty());

    let third = height(key(1, 1, 0, 0));
    let fourth = height(key(1, 2, 0, 0));
    assert!(!cache.publish(&[first, second, third, fourth]));
    assert_eq!(snapshot(&cache), before);
    assert_eq!(cache.pending_payload_build_count(), 1);
    assert!(cache.take_payload_moves().is_empty());
    let builds = cache.take_payload_builds();
    assert_eq!(builds.len(), 1);
    assert_eq!(builds[0].key, first.key);
    assert_eq!(builds[0].payload_word_offset.word(), before[0].3);

    assert!(cache.publish(&[edited]));
    assert_ne!(
        cache.payload_word_offset(first.key),
        cache.payload_word_offset(second.key)
    );
    assert_eq!(cache.take_payload_builds().len(), 1);
}

#[test]
fn pending_builds_follow_final_payload_identity_and_private_revision() {
    let mut cache = cache(10, 2);
    let first = height(key(1, 0, 1, 0));
    let second = height(key(1, 0, 2, 0));
    assert!(cache.publish(&[first, second]));
    assert_eq!(cache.pending_payload_build_count(), 1);

    let edited = page(first.key, PagePayload::ColumnMasks, 2);
    assert!(cache.publish(&[edited]));
    assert_eq!(cache.pending_payload_build_count(), 2);
    let edited_again = ResidentPageDescription {
        revision: 3,
        ..edited
    };
    assert!(cache.publish(&[edited_again]));
    assert_eq!(cache.pending_payload_build_count(), 2);
    let builds = cache.take_payload_builds();
    assert_eq!(builds.len(), 2);
    let private = builds.iter().find(|build| build.key == first.key).unwrap();
    assert_eq!(private.payload, PagePayload::ColumnMasks);
    assert_eq!(private.revision, 3);
    assert_eq!(
        Some(private.payload_word_offset),
        cache.payload_word_offset(first.key)
    );

    let reverted = ResidentPageDescription {
        revision: 4,
        ..first
    };
    assert!(cache.publish(&[edited_again, reverted]));
    assert_eq!(cache.revision(first.key), Some(4));
    assert_eq!(
        cache.payload_word_offset(first.key),
        cache.payload_word_offset(second.key)
    );
    assert_eq!(cache.pending_payload_build_count(), 0);
    assert!(cache.take_payload_builds().is_empty());
}

#[test]
fn pending_build_for_evicted_last_owner_cannot_target_reused_storage() {
    let mut cache = cache(1, 1);
    let first = height(key(1, 100, 1, 0));
    let second = height(key(1, 0, 1, 0));
    assert!(cache.publish(&[first]));
    let original = cache.payload_word_offset(first.key).unwrap();
    assert_eq!(cache.pending_payload_build_count(), 1);
    assert!(cache.publish(&[second]));
    assert!(!cache.contains(first.key));
    assert_eq!(cache.payload_word_offset(second.key), Some(original));
    assert_eq!(cache.pending_payload_build_count(), 1);
    let builds = cache.take_payload_builds();
    assert_eq!(builds.len(), 1);
    assert_eq!(builds[0].key, PageKey { y: 0, ..second.key });
    assert_eq!(builds[0].payload_word_offset, original);
}

#[test]
fn reverting_before_publication_discards_the_pending_private_build() {
    let mut cache = cache(10, 2);
    let first = height(key(1, 0, 1, 0));
    let second = height(key(1, 0, 2, 0));
    assert!(cache.publish(&[first, second]));
    let original = cache.payload_word_offset(first.key).unwrap();
    assert_eq!(cache.take_payload_builds().len(), 1);
    let edited = page(first.key, PagePayload::ColumnMasks, 2);
    assert!(cache.publish(&[edited]));
    assert_eq!(cache.pending_payload_build_count(), 1);
    let reverted = ResidentPageDescription {
        revision: 3,
        ..first
    };
    assert!(cache.publish(&[reverted]));
    assert_eq!(cache.payload_word_offset(first.key), Some(original));
    assert_eq!(cache.payload_word_offset(second.key), Some(original));
    assert_eq!(cache.pending_payload_build_count(), 0);
    assert!(cache.take_payload_builds().is_empty());
}

#[test]
fn table_revision_tracks_committed_metadata_without_requiring_generation() {
    let mut cache = cache(2, 2);
    let initial_revision = cache.table_revision();
    let first = height(key(1, 100, 1, 0));
    let second = height(key(1, 100, 2, 0));
    assert!(cache.publish(&[first]));
    assert_eq!(cache.table_revision(), initial_revision + 1);
    assert_eq!(cache.take_payload_builds().len(), 1);

    assert!(cache.publish(&[second]));
    let shared_revision = cache.table_revision();
    assert_eq!(shared_revision, initial_revision + 2);
    assert_eq!(cache.pending_payload_build_count(), 0);
    assert_eq!(cache.resident_count(), 2);
    assert!(cache.publish(&[first, second]));
    assert!(cache.publish(&[]));
    cache.begin_frame(Default::default());
    cache.touch(first.key);
    cache.touch(second.key);
    assert_eq!(cache.table_revision(), shared_revision);

    let rejected = height(key(1, 1_000, 1, 0));
    assert!(cache.admit(&[rejected]).is_empty());
    assert_eq!(cache.table_revision(), shared_revision);
    let mut invalid = height(key(1, 0, 1, 0));
    invalid.parent = ParentLink {
        parent: Some(invalid.key.parent()),
        child_ordinal: invalid.key.child_ordinal() as u8,
    };
    assert!(!cache.publish(&[invalid]));
    assert_eq!(cache.table_revision(), shared_revision);

    let replacement = height(key(1, 0, 1, 0));
    assert!(cache.publish(&[replacement]));
    assert_eq!(cache.resident_count(), 2);
    assert!(cache.contains(replacement.key));
    assert_eq!(cache.table_revision(), shared_revision + 1);
}
