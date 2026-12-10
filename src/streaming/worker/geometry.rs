use super::reanchor_page;
use crate::{
    fast_hash::{FastBuildHasher, FastHashMap, FastHashSet},
    gpu_data::GpuPageEntry,
    voxel_hierarchy::PageKey,
    voxel_traversal::logical_bounds_in_metres,
    world_coordinates::{HorizontalAnchor, HorizontalTangentFrame, Vec3d, WorldCoordinateSystem},
};
use std::{sync::Arc, thread};

const MINIMUM_PAGES_PER_WORKER: usize = 16_384;

pub(crate) struct ReanchorGeometry {
    pub keys: Arc<[PageKey]>,
    pub radius: f64,
    chunks: Option<Vec<GeometryChunk>>,
    chunk_size: usize,
}

struct GeometryChunk {
    columns: Vec<Column>,
    pages: Vec<Page>,
}

struct Column {
    minimum: [f64; 2],
    centre: [f64; 2],
}

struct Page {
    column: u32,
    elevation: f64,
}

struct AnchoredColumn {
    frame: HorizontalTangentFrame,
    axes: [[f32; 3]; 3],
    minimum: [f32; 2],
}

fn workers(count: usize) -> usize {
    let maximum = if count < 2 * MINIMUM_PAGES_PER_WORKER {
        1
    } else {
        thread::available_parallelism().map_or(1, |count| count.get().min(4))
    };
    (count / MINIMUM_PAGES_PER_WORKER).clamp(1, maximum)
}

impl ReanchorGeometry {
    /// Time complexity: O(N / T) expected across `T = workers(N)` threads for `N = keys.len()`.
    pub fn new(keys: &[PageKey], radius: f64) -> Self {
        let chunk_size = keys.len().div_ceil(workers(keys.len())).max(1);
        // The measured grouped loop loses on tables without Y aliases. Sampling
        // contiguous windows across the table preserves adjacent Y-siblings while
        // still covering all LODs in sorted tables.
        let beneficial = keys.len() >= 2 * MINIMUM_PAGES_PER_WORKER && {
            const WINDOWS: usize = 4;
            const WINDOW: usize = 1024;
            let mut distinct =
                FastHashSet::with_capacity_and_hasher(WINDOWS * WINDOW, FastBuildHasher);
            let mut seen = 0usize;
            let stride = (keys.len() - WINDOW) / (WINDOWS - 1);
            for w in 0..WINDOWS {
                let start = w * stride;
                for key in &keys[start..start + WINDOW] {
                    distinct.insert((key.lod, key.x, key.z));
                    seen += 1;
                }
            }
            distinct.len() <= seen / 2
        };
        let chunks = beneficial
            .then(|| {
                let slices: Vec<_> = keys.chunks(chunk_size).collect();
                if slices.len() <= 1 {
                    slices.into_iter().map(GeometryChunk::new).collect::<Vec<_>>()
                } else {
                    thread::scope(|scope| {
                        let mut handles = Vec::with_capacity(slices.len() - 1);
                        for &slice in &slices[1..] {
                            handles.push(scope.spawn(move || GeometryChunk::new(slice)));
                        }
                        let mut built = Vec::with_capacity(slices.len());
                        built.push(GeometryChunk::new(slices[0]));
                        for handle in handles {
                            built.push(handle.join().unwrap());
                        }
                        built
                    })
                }
            })
            .filter(|chunks| {
                chunks
                    .iter()
                    .map(|chunk| chunk.columns.len())
                    .sum::<usize>()
                    <= keys.len() / 2
            });
        Self {
            keys: Arc::from(keys),
            radius,
            chunks,
            chunk_size,
        }
    }

    pub fn planet_radius(&self) -> f64 {
        self.radius
    }

    pub fn matches(&self, keys: &[PageKey], radius: f64) -> bool {
        self.radius == radius && self.keys.as_ref() == keys
    }

    pub fn reanchor(&self, entries: &mut [GpuPageEntry], anchor: HorizontalAnchor) {
        assert_eq!(entries.len(), self.keys.len());
        let coordinates = WorldCoordinateSystem::new(self.radius);
        thread::scope(|scope| {
            let mut chunks = entries.chunks_mut(self.chunk_size).enumerate();
            let Some((index, caller_entries)) = chunks.next() else {
                return;
            };
            for (index, entries) in chunks {
                let coordinates = &coordinates;
                scope.spawn(move || self.reanchor_chunk(index, entries, coordinates, anchor));
            }
            self.reanchor_chunk(index, caller_entries, &coordinates, anchor);
        });
    }

    fn reanchor_chunk(
        &self,
        index: usize,
        entries: &mut [GpuPageEntry],
        coordinates: &WorldCoordinateSystem,
        anchor: HorizontalAnchor,
    ) {
        if let Some(chunks) = &self.chunks {
            chunks[index].reanchor(entries, coordinates, anchor);
        } else {
            let start = index * self.chunk_size;
            let end = start + entries.len();
            for (entry, key) in entries.iter_mut().zip(&self.keys[start..end]) {
                reanchor_page(entry, *key, coordinates, anchor);
            }
        }
    }

    #[cfg(test)]
    pub fn plan_bytes(&self) -> usize {
        self.chunks.as_ref().map_or(0, |chunks| {
            chunks
                .iter()
                .map(|chunk| {
                    chunk.columns.capacity() * std::mem::size_of::<Column>()
                        + chunk.pages.capacity() * std::mem::size_of::<Page>()
                })
                .sum()
        })
    }

    #[cfg(test)]
    pub fn without_groups(&self) -> Self {
        Self {
            keys: Arc::clone(&self.keys),
            radius: self.radius,
            chunks: None,
            chunk_size: self.chunk_size,
        }
    }

    #[cfg(test)]
    pub fn scratch_bytes(&self) -> usize {
        self.chunks.as_ref().map_or(0, |chunks| {
            chunks
                .iter()
                .map(|chunk| chunk.columns.len())
                .sum::<usize>()
                * std::mem::size_of::<AnchoredColumn>()
        })
    }
}

impl GeometryChunk {
    fn new(keys: &[PageKey]) -> Self {
        let mut columns = Vec::with_capacity(keys.len() / 2);
        let mut pages = Vec::with_capacity(keys.len());
        let mut indices =
            FastHashMap::with_capacity_and_hasher(keys.len() / 2, FastBuildHasher);
        for key in keys {
            let bounds = logical_bounds_in_metres(*key);
            let centre = (bounds.minimum + bounds.maximum) * 0.5;
            let column = *indices.entry((key.lod, key.x, key.z)).or_insert_with(|| {
                let index = u32::try_from(columns.len()).expect("GPU page indices fit in u32");
                columns.push(Column {
                    minimum: [bounds.minimum.x, bounds.minimum.z],
                    centre: [centre.x, centre.z],
                });
                index
            });
            pages.push(Page {
                column,
                elevation: centre.y,
            });
        }
        Self { columns, pages }
    }

    fn reanchor(
        &self,
        entries: &mut [GpuPageEntry],
        coordinates: &WorldCoordinateSystem,
        anchor: HorizontalAnchor,
    ) {
        let vec3 = |v: Vec3d| [v.x as f32, v.y as f32, v.z as f32];
        let columns: Vec<_> = self
            .columns
            .iter()
            .map(|column| {
                let frame = coordinates.horizontal_tangent_frame(
                    anchor,
                    column.centre[0],
                    column.centre[1],
                );
                AnchoredColumn {
                    frame,
                    axes: [vec3(frame.x_axis), vec3(frame.y_axis), vec3(frame.z_axis)],
                    minimum: [
                        (column.minimum[0] - anchor.x) as f32,
                        (column.minimum[1] - anchor.z) as f32,
                    ],
                }
            })
            .collect();
        for (entry, page) in entries.iter_mut().zip(&self.pages) {
            let column = &columns[page.column as usize];
            entry.centre_and_curvature_error[..3]
                .copy_from_slice(&vec3(column.frame.centre_at_elevation(page.elevation)));
            entry.x_axis_and_half_extent[..3].copy_from_slice(&column.axes[0]);
            entry.y_axis_and_half_extent[..3].copy_from_slice(&column.axes[1]);
            entry.z_axis_and_half_extent[..3].copy_from_slice(&column.axes[2]);
            entry.logical_bounds[..2].copy_from_slice(&column.minimum);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{gpu_data::bytes, world_coordinates::EARTH_MEAN_RADIUS};

    fn alias_keys(count: usize) -> Vec<PageKey> {
        (0..count)
            .map(|i| PageKey {
                lod: (i % 4) as u32,
                x: if i % 2 == 0 {
                    -1_000_000_000
                } else {
                    1_000_000_000
                },
                y: i as i64 - count as i64 / 2,
                z: (i % 8) as i64 - 4,
            })
            .collect()
    }

    #[test]
    fn grouped_reanchoring_preserves_all_page_bytes_at_arbitrary_radius() {
        let mut keys = alias_keys(32_769);
        for lod in [0, 30] {
            let edge = crate::voxel_hierarchy::page_edge_voxels(lod);
            let minimum = i64::MIN.div_euclid(edge);
            let maximum = (i64::MAX - edge).div_euclid(edge);
            for x in [minimum, maximum] {
                for z in [minimum, maximum] {
                    for y in [minimum, maximum] {
                        keys.push(PageKey { lod, x, y, z });
                    }
                }
            }
        }
        let seed = GpuPageEntry {
            centre_and_curvature_error: [1.0; 4],
            x_axis_and_half_extent: [2.0; 4],
            y_axis_and_half_extent: [3.0; 4],
            z_axis_and_half_extent: [4.0; 4],
            metrics: [f32::from_bits(0x12345678); 4],
            logical_bounds: [5.0; 4],
            data: [0x89abcdef; 4],
            child_indices_0_to_3: [1, 2, 3, 4],
            child_indices_4_to_7: [5, 6, 7, 8],
        };
        for radius in [0.125, 97.25, EARTH_MEAN_RADIUS, 1e15] {
            let geometry = ReanchorGeometry::new(&keys, radius);
            assert!(geometry.chunks.is_some());
            let coordinates = WorldCoordinateSystem::new(radius);
            let centre = (logical_bounds_in_metres(keys[0]).minimum
                + logical_bounds_in_metres(keys[0]).maximum)
                * 0.5;
            let mut anchors = vec![
                HorizontalAnchor::default(),
                HorizontalAnchor {
                    x: centre.x,
                    z: centre.z,
                },
                HorizontalAnchor { x: -1e12, z: 1e12 },
                HorizontalAnchor { x: 1e12, z: -1e12 },
                HorizontalAnchor {
                    x: -0.0625,
                    z: 0.0625,
                },
            ];
            for key in &keys[keys.len() - 16..] {
                let bounds = logical_bounds_in_metres(*key);
                let centre = (bounds.minimum + bounds.maximum) * 0.5;
                anchors.push(HorizontalAnchor {
                    x: centre.x,
                    z: centre.z,
                });
            }
            for anchor in anchors {
                let mut expected = vec![seed; keys.len()];
                let mut actual = expected.clone();
                for (entry, key) in expected.iter_mut().zip(&keys) {
                    reanchor_page(entry, *key, &coordinates, anchor);
                }
                geometry.reanchor(&mut actual, anchor);
                assert_eq!(bytes(&actual), bytes(&expected));
            }
        }
    }

    #[test]
    fn plans_require_exact_key_order_and_radius_and_skip_nonalias_tables() {
        let mut keys = alias_keys(32_769);
        let geometry = ReanchorGeometry::new(&keys, EARTH_MEAN_RADIUS);
        assert!(geometry.matches(&keys, EARTH_MEAN_RADIUS));
        assert!(!geometry.matches(&keys, 1.0));
        keys.swap(0, 1);
        assert!(!geometry.matches(&keys, EARTH_MEAN_RADIUS));
        keys[0].y += 1;
        assert!(!geometry.matches(&keys, EARTH_MEAN_RADIUS));
        assert!(
            ReanchorGeometry::new(&keys[..8192], EARTH_MEAN_RADIUS)
                .chunks
                .is_none()
        );
        for (i, key) in keys.iter_mut().enumerate() {
            key.x = i as i64;
        }
        let unique = ReanchorGeometry::new(&keys, EARTH_MEAN_RADIUS);
        assert!(unique.chunks.is_none());
        let coordinates = WorldCoordinateSystem::default();
        let anchor = HorizontalAnchor { x: 1e12, z: -1e12 };
        let mut expected = vec![GpuPageEntry::default(); keys.len()];
        let mut actual = expected.clone();
        for (entry, key) in expected.iter_mut().zip(&keys) {
            reanchor_page(entry, *key, &coordinates, anchor);
        }
        unique.reanchor(&mut actual, anchor);
        assert_eq!(bytes(&actual), bytes(&expected));
    }
}
