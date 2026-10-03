use jord::{
    camera::Camera,
    residency::{PagePayload, ParentLink, ResidencyConfig, ResidentPageDescription},
    streaming::PageStreamer,
    voxel_hierarchy::{PageKey, child_page_keys},
    voxel_traversal::logical_bounds_in_metres,
    world::World,
    world_coordinates::{HorizontalAnchor, Vec3d},
};

fn test_config(capacity: usize) -> ResidencyConfig {
    ResidencyConfig {
        resident_page_capacity: capacity,
        payload_slab_capacity: capacity,
        request_capacity: capacity * 8,
    }
}

#[test]
fn current_root_reachability_matches_uploaded_parent_walk_during_streaming() {
    use jord::gpu_data::{INVALID_PAGE, layout::PAGE_FLAG_CURRENT_ROOT_REACHABLE};
    let mut stream = PageStreamer::new(World::default(), test_config(512), 64);
    let mut camera = Camera::new(600.0, 0.0);
    let mut feedback = Vec::new();
    let mut checked_descendants = 0;
    for [x, z] in [
        [-96.25, 32.125],
        [-96.125, 32.0],
        [-96.125, 32.0],
        [512.0, -256.0],
        [512.125, -256.0625],
        [-512.0, 256.0],
    ] {
        camera.position[0] = x;
        camera.position[2] = z;
        stream.prepare(&camera, &feedback, false, 64).unwrap();
        let table = stream.page_table(&camera);
        for (start, page) in table.iter().enumerate() {
            let mut ancestor = start as u32;
            let mut expected = false;
            for _ in 0..=30 {
                if ancestor == INVALID_PAGE {
                    break;
                }
                let current = &table[ancestor as usize];
                if current.data[2] & 1 != 0 {
                    expected = true;
                    break;
                }
                ancestor = current.data[3];
            }
            assert_eq!(
                page.data[2] & PAGE_FLAG_CURRENT_ROOT_REACHABLE as u32 != 0,
                expected,
                "Page {} with parent {}",
                start,
                page.data[3],
            );
            checked_descendants += usize::from(expected && page.data[2] & 1 == 0);
        }
        feedback = table
            .iter()
            .map(|page| (1 << 31) | if page.data[1] > 0 { 255 } else { 0 })
            .collect();
    }
    assert!(checked_descendants > 0);
}

#[test]
#[ignore = "bounded full-size table timing; run with --release --ignored --nocapture"]
fn warm_streaming_page_table_cost() {
    streaming_page_table_cost(false);
}

#[test]
#[ignore = "bounded full-size moving table timing; run with --release --ignored --nocapture"]
fn moving_streaming_page_table_cost() {
    streaming_page_table_cost(true);
}

#[test]
#[ignore = "bounded partial table timing; run with --release --ignored --nocapture"]
fn partial_streaming_page_table_cost() {
    const CAPACITY: usize = 1_005_740;
    const SAMPLES: usize = 24;
    let world = World::default();
    let seed = world.world_seed();
    let roots: Vec<_> = (-2..2)
        .flat_map(|x| {
            [-1, 0].map(move |z| PageKey {
                lod: 19,
                x,
                y: 0,
                z,
            })
        })
        .collect();
    let pages: Vec<_> = roots
        .iter()
        .map(|&key| ResidentPageDescription {
            payload: PagePayload::ProceduralHeights { seed },
            key,
            revision: 1,
            child_revisions: [1; 8],
            parent: ParentLink::default(),
        })
        .collect();
    let mut stream = PageStreamer::new(
        world,
        ResidencyConfig {
            resident_page_capacity: CAPACITY,
            // Residency requires five potential logical slots per configured slab.
            // Only the eight independent root payloads below are live.
            payload_slab_capacity: CAPACITY.div_ceil(jord::gpu_data::layout::PACKED_PAGES_PER_SLAB),
            request_capacity: CAPACITY * 8,
        },
        8,
    );
    assert!(stream.residency.publish(&pages));
    assert_eq!(stream.residency.take_payload_builds().len(), 8);
    stream.roots = roots;
    let snapshot = |table: &[jord::residency::PageTableEntry]| {
        table
            .iter()
            .map(|page| {
                (
                    page.key,
                    page.revision,
                    page.resident_slot,
                    page.payload_word_offset.word(),
                    page.parent_slot,
                    page.child_slots,
                )
            })
            .collect::<Vec<_>>()
    };
    let expected_residency = snapshot(&stream.residency.page_table());
    for moving in [false, true] {
        let mut camera = Camera::new(40.0, 0.0);
        let mut poses = Vec::with_capacity(SAMPLES);
        let mut expected = Vec::with_capacity(SAMPLES);
        for _ in 0..SAMPLES {
            if moving {
                camera.position[0] += 0.125;
                camera.position[2] -= 0.0625;
            }
            poses.push(camera);
            expected.push(jord::gpu_data::bytes(&stream.page_table(&camera)).to_vec());
        }
        let baseline = Camera::new(40.0, 0.0);
        for _ in 0..SAMPLES {
            std::hint::black_box(stream.page_table(&baseline));
            std::hint::black_box(stream.residency.page_table());
        }
        let mut streaming_times = Vec::with_capacity(SAMPLES);
        let mut residency_times = Vec::with_capacity(SAMPLES);
        for (camera, expected) in poses.iter().zip(&expected) {
            let start = std::time::Instant::now();
            let table = std::hint::black_box(stream.page_table(camera));
            streaming_times.push(start.elapsed().as_secs_f64() * 1000.0);
            assert_eq!(table.len(), 8);
            assert_eq!(jord::gpu_data::bytes(&table), expected);

            let start = std::time::Instant::now();
            let table = std::hint::black_box(stream.residency.page_table());
            residency_times.push(start.elapsed().as_secs_f64() * 1000.0);
            assert_eq!(snapshot(&table), expected_residency);
        }
        streaming_times.sort_by(f64::total_cmp);
        residency_times.sort_by(f64::total_cmp);
        eprintln!(
            "Partial {} tables: streaming median {:.6} ms, residency median {:.6} ms, 8 LOD19 roots, {} resident capacity, {} samples",
            if moving { "moving" } else { "warm" },
            (streaming_times[SAMPLES / 2 - 1] + streaming_times[SAMPLES / 2]) * 0.5,
            (residency_times[SAMPLES / 2 - 1] + residency_times[SAMPLES / 2]) * 0.5,
            CAPACITY,
            SAMPLES,
        );
    }
}

fn streaming_page_table_cost(moving: bool) {
    let count = 201_148;
    let roots = [-1, 0]
        .into_iter()
        .flat_map(|x| [-1, 0].map(|z| PageKey { lod: 6, x, y: 0, z }))
        .collect::<Vec<_>>();
    let mut pages: Vec<_> = roots
        .iter()
        .map(|&key| ResidentPageDescription {
            payload: PagePayload::ColumnMasks,
            key,
            revision: 1,
            child_revisions: [1; 8],
            parent: ParentLink::default(),
        })
        .collect();
    let mut next_parent = 0;
    while pages.len() < count {
        let parent = pages[next_parent].key;
        for (ordinal, key) in child_page_keys(parent).into_iter().enumerate() {
            if pages.len() == count {
                break;
            }
            pages.push(ResidentPageDescription {
                payload: PagePayload::ColumnMasks,
                key,
                revision: 1,
                child_revisions: [1; 8],
                parent: ParentLink {
                    parent: Some(parent),
                    child_ordinal: ordinal as u8,
                },
            });
        }
        next_parent += 1;
    }
    let mut stream = PageStreamer::new(World::default(), test_config(count), 2048);
    assert!(stream.residency.publish(&pages));
    stream.roots = roots;
    let mut camera = Camera::new(40.0, 0.0);
    std::hint::black_box(stream.page_table(&camera));
    let mut times = Vec::new();
    for _ in 0..12 {
        if moving {
            camera.position[0] += 0.125;
            camera.position[2] -= 0.0625;
        }
        let start = std::time::Instant::now();
        let table = std::hint::black_box(stream.page_table(&camera));
        times.push(start.elapsed().as_secs_f64() * 1000.0);
        assert_eq!(table.len(), count);
    }
    times.sort_by(f64::total_cmp);
    eprintln!(
        "{} streaming page table: median {:.3} ms, {} pages",
        if moving { "Moving" } else { "Warm" },
        (times[5] + times[6]) * 0.5,
        count
    );
}

#[test]
fn generation_jobs_and_render_table_agree_on_page_storage() {
    let mut stream = PageStreamer::new(World::default(), test_config(512), 64);
    let camera = Camera::new(40.0, 0.0);
    let mut feedback = Vec::new();
    for _ in 0..8 {
        let builds = stream.prepare(&camera, &feedback, false, 64).unwrap();
        let table = stream.page_table(&camera);
        let offsets: std::collections::BTreeSet<_> =
            builds.jobs.iter().map(|job| job.page[1]).collect();
        assert_eq!(
            offsets.len(),
            builds.jobs.len(),
            "Each payload has exactly one writer"
        );
        for job in &builds.jobs {
            let aliases: Vec<_> = table.iter().filter(|p| p.data[0] == job.page[1]).collect();
            assert!(!aliases.is_empty());
            for page in aliases {
                let table_flags =
                    1 | jord::gpu_data::layout::PAGE_FLAG_CURRENT_ROOT_REACHABLE as u32;
                assert_eq!(
                    job.page[0],
                    page.data[2] & !table_flags,
                    "Page flags differ"
                );
                assert_eq!(job.page[2], page.data[1], "Page LOD differs");
            }
        }
        feedback = table
            .iter()
            .map(|p| if p.data[1] > 0 { 255 } else { 0 })
            .collect();
    }
}

#[test]
fn procedural_height_roots_generate_each_horizontal_tile_once() {
    let mut stream = PageStreamer::new(World::default(), test_config(512), 64);
    let camera = Camera::new(40.0, 0.0);
    let builds = stream.prepare(&camera, &[], false, 64).unwrap();
    let tiles: std::collections::BTreeSet<_> = stream
        .roots
        .iter()
        .map(|key| (key.lod, key.x, key.z))
        .collect();
    assert!(
        tiles.len() < stream.roots.len(),
        "Exercise vertical height aliases"
    );
    assert_eq!(builds.jobs.len(), tiles.len());
    let mut offsets = std::collections::BTreeMap::new();
    for key in &stream.roots {
        let offset = stream.residency.payload_word_offset(*key).unwrap();
        if let Some(previous) = offsets.insert((key.lod, key.x, key.z), offset) {
            assert_eq!(offset, previous);
        }
    }
    for job in &builds.jobs {
        assert_eq!(job.origin_y_revision, [0; 4]);
        assert_eq!(job.edits[1], 0);
        assert_eq!(job.edits[2], stream.world.world_seed());
    }
}

#[test]
fn edited_roots_detach_and_rejoin_shared_heights_without_regeneration() {
    use jord::{
        voxel_hierarchy::page_bounds,
        world::{Voxel, VoxelCoordinate},
    };
    let mut stream = PageStreamer::new(World::default(), test_config(512), 64);
    let camera = Camera::new(40.0, 0.0);
    stream.prepare(&camera, &[], false, 64).unwrap();
    let key = *stream.roots.iter().find(|key| key.y == 0).unwrap();
    let alias = *stream
        .roots
        .iter()
        .find(|candidate| {
            candidate.lod == key.lod
                && candidate.x == key.x
                && candidate.z == key.z
                && candidate.y != key.y
        })
        .unwrap();
    let original_offset = stream.residency.payload_word_offset(key).unwrap();
    assert_eq!(
        Some(original_offset),
        stream.residency.payload_word_offset(alias)
    );
    let minimum = page_bounds(key).minimum;
    let edited = VoxelCoordinate {
        x: minimum.x + 8,
        y: minimum.y + 8,
        z: minimum.z + 8,
    };
    let original_voxel = stream.world.voxel_at(edited);
    let replacement = if original_voxel == Voxel::Solid {
        Voxel::Air
    } else {
        Voxel::Solid
    };
    assert!(
        std::sync::Arc::get_mut(&mut stream.world)
            .unwrap()
            .set_voxel(edited, replacement)
    );
    let feedback = vec![0; stream.page_table(&camera).len()];
    let changed = stream.prepare(&camera, &feedback, false, 64).unwrap();
    assert!(changed.table_changed);
    assert_eq!(changed.jobs.len(), 1);
    assert_eq!(changed.edits.len(), 1);
    assert_ne!(
        stream.residency.payload_word_offset(key),
        Some(original_offset)
    );
    assert_eq!(
        stream.residency.payload_word_offset(alias),
        Some(original_offset)
    );
    assert_eq!(
        changed.jobs[0].page[0] & jord::gpu_data::layout::PAGE_FLAG_HEIGHT_SAMPLES as u32,
        0
    );
    let changed_revision = stream.residency.revision(key).unwrap();

    assert!(
        std::sync::Arc::get_mut(&mut stream.world)
            .unwrap()
            .set_voxel(edited, original_voxel)
    );
    let feedback = vec![0; stream.page_table(&camera).len()];
    let restored = stream.prepare(&camera, &feedback, false, 64).unwrap();
    assert!(restored.table_changed);
    assert!(restored.jobs.is_empty());
    assert!(restored.edits.is_empty());
    assert_eq!(
        stream.residency.payload_word_offset(key),
        Some(original_offset)
    );
    assert!(stream.residency.revision(key).unwrap() > changed_revision);
}

#[test]
fn shared_height_jobs_ignore_edits_at_their_canonical_y() {
    use jord::world::{Voxel, VoxelCoordinate};
    let mut world = World::default();
    let edit = VoxelCoordinate { x: 8, y: 8, z: 8 };
    let value = if world.voxel_at(edit) == Voxel::Solid {
        Voxel::Air
    } else {
        Voxel::Solid
    };
    assert!(world.set_voxel(edit, value));
    let mut stream = PageStreamer::new(world, test_config(512), 64);
    let builds = stream
        .prepare(&Camera::new(40.0, 0.0), &[], false, 64)
        .unwrap();
    let mut canonical_overlap = false;
    for job in &builds.jobs {
        if job.page[0] & jord::gpu_data::layout::PAGE_FLAG_HEIGHT_SAMPLES as u32 == 0 {
            continue;
        }
        assert_eq!(job.origin_y_revision, [0; 4]);
        assert_eq!(job.edits[1], 0);
        canonical_overlap |= job.origin_xz == [0; 4];
    }
    assert!(
        canonical_overlap,
        "An unedited vertical alias must share the edited tile's X/Z"
    );
    assert_eq!(builds.edits.len(), 1);
}

#[test]
fn uploaded_parent_ordinals_match_links_after_refinement_and_reanchoring() {
    let mut stream = PageStreamer::new(World::default(), test_config(512), 64);
    let mut camera = Camera::new(600.0, 0.0);
    let mut feedback = Vec::new();
    let mut checked = 0;
    for frame in 0..12 {
        camera.position[0] = -96.25 + frame as f64 * 0.125;
        stream.prepare(&camera, &feedback, false, 64).unwrap();
        let table = stream.page_table(&camera);
        for (parent_index, parent) in table.iter().enumerate() {
            for (ordinal, child_index) in parent
                .child_indices_0_to_3
                .iter()
                .chain(&parent.child_indices_4_to_7)
                .enumerate()
            {
                if *child_index == u32::MAX {
                    continue;
                }
                let child = &table[*child_index as usize];
                assert_eq!(child.data[3] as usize, parent_index);
                assert_eq!(child.metrics[3].to_bits() as usize, ordinal);
                checked += 1;
            }
        }
        feedback = table
            .iter()
            .map(|p| (1 << 31) | if p.data[1] > 0 { 255 } else { 0 })
            .collect();
    }
    assert!(checked > 100);
}

#[test]
fn refinement_respects_the_current_generation_budget() {
    let camera = Camera::new(600.0, 0.0);
    let mut stream = PageStreamer::new(World::default(), test_config(4096), 64);
    stream.prepare(&camera, &[], false, 64).unwrap();
    for limit in [1, 7, 0, 32, 2] {
        let table = stream.page_table(&camera);
        let feedback: Vec<_> = table
            .iter()
            .map(|p| (1 << 31) | if p.data[1] > 0 { 255 } else { 0 })
            .collect();
        let builds = stream.prepare(&camera, &feedback, false, limit).unwrap();
        assert!(builds.jobs.len() <= limit);
        if limit == 0 {
            assert!(builds.jobs.is_empty());
            assert!(!builds.table_changed);
        } else {
            assert!(
                builds.table_changed,
                "Budget admits either a new payload or a cached alias"
            );
        }
        assert!(stream.residency.page_table_is_revision_consistent());
    }
}

#[test]
fn default_view_does_not_allocate_an_outer_ring_of_roots() {
    let mut stream = PageStreamer::new(World::default(), test_config(4096), 64);
    let camera = Camera::new(40.0, -15.0f32.to_radians());
    let builds = stream.prepare(&camera, &[], false, 64).unwrap();
    eprintln!("Default root pages: {}", stream.roots.len());
    assert_eq!(stream.roots.len(), 8);
    assert_eq!(builds.jobs.len(), 4);
}

#[test]
fn selected_roots_cover_visible_points_across_horizons_and_signed_boundaries() {
    let mut checked = 0;
    for [x, z] in [
        [96.0, -160.0],
        [0.0, 0.0],
        [-0.0625, 0.0625],
        [131072.0, -131072.0],
        [-131072.0625, 131071.9375],
        [9e12, -7e12],
    ] {
        for observer in [-15.0, -2.0, 0.0, 1.7, 40.0, 1000.0, 10000.0] {
            let mut stream = PageStreamer::new(World::default(), test_config(4096), 64);
            let mut camera = Camera::new(observer, 0.0);
            camera.position = [x, observer, z];
            stream.prepare(&camera, &[], false, 64).unwrap();
            let [floor, ceiling] = stream.surface_elevation_range().map(f64::from);
            let radius = stream.coordinates.planet_radius();
            let anchor = HorizontalAnchor { x, z };
            let bounds: Vec<_> = stream
                .roots
                .iter()
                .copied()
                .map(logical_bounds_in_metres)
                .collect();
            assert!(bounds.len() <= 64);
            for surface in [floor + 0.0625, -2.0, 0.0, ceiling - 0.0625] {
                // Independent tangent-sphere reference, not the production selector.
                let horizon = radius
                    * (((radius + floor) / (radius + observer)).acos()
                        + ((radius + floor) / (radius + surface)).acos());
                for fraction in [0.0, 0.5, 0.999999, 1.0] {
                    for bearing in 0..64 {
                        let angle = bearing as f64 * std::f64::consts::TAU / 64.0;
                        let p = Vec3d::new(
                            x + angle.cos() * horizon * fraction,
                            surface,
                            z + angle.sin() * horizon * fraction,
                        );
                        // Confirm that the straight sight line does not enter the
                        // solid inner sphere, including a tangential horizon ray.
                        let origin = Vec3d::new(0.0, radius + observer, 0.0);
                        let target =
                            stream.coordinates.map(anchor, p) + Vec3d::new(0.0, radius, 0.0);
                        let delta = target - origin;
                        let t = (-origin.dot(delta) / delta.dot(delta)).clamp(0.0, 1.0);
                        if t.is_finite() {
                            assert!((origin + delta * t).length() >= radius + floor - 0.01);
                        }
                        assert!(
                            bounds.iter().any(|b| p.x >= b.minimum.x
                                && p.x < b.maximum.x
                                && p.y >= b.minimum.y
                                && p.y < b.maximum.y
                                && p.z >= b.minimum.z
                                && p.z < b.maximum.z),
                            "Visible point {p:?} missing at camera {:?}",
                            camera.position
                        );
                        checked += 1;
                    }
                }
            }
        }
    }
    assert_eq!(checked, 43008);
}
