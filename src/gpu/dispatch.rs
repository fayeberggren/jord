use super::Result;

pub(super) fn request_groups(page_count: u32, limits: [u32; 3]) -> Result<[u32; 3]> {
    if page_count == 0 {
        return Ok([0, 1, 1]);
    }
    let [maximum_x, maximum_y, maximum_z] = limits;
    if maximum_x == 0 || maximum_y == 0 || maximum_z == 0 {
        return Err("Request dispatch requires nonzero workgroup limits".into());
    }
    let groups = page_count.div_ceil(64);
    let y = groups.div_ceil(maximum_x);
    if y > maximum_y {
        return Err(format!(
            "Request dispatch needs {y} Y workgroups, device limit is {maximum_y}"
        )
        .into());
    }
    // Balance the row width after selecting the minimum row count. In
    // particular, one page past the X limit does not almost double the work.
    let x = groups.div_ceil(y);
    x.checked_mul(y)
        .ok_or("Request dispatch flattened workgroup count overflows u32")?;
    Ok([x, y, 1])
}

#[cfg(test)]
mod tests {
    use super::request_groups;

    #[test]
    fn request_dispatch_splits_one_page_past_the_x_limit() {
        let limits = [65_535, 65_535, 65_535];
        assert_eq!(request_groups(65_535 * 64, limits).unwrap(), [65_535, 1, 1]);
        assert_eq!(
            request_groups(65_535 * 64 + 1, limits).unwrap(),
            [32_768, 2, 1]
        );
    }

    #[test]
    fn request_dispatch_covers_every_page_once_and_only_pads_the_last_row() {
        let limits = [3, 5, 1];
        for page_count in [1, 63, 64, 65, 191, 192, 193, 639, 640, 641, 960] {
            let [x, y, z] = request_groups(page_count, limits).unwrap();
            assert!(x <= limits[0] && y <= limits[1] && z == 1);
            let invocations = x * y * 64;
            assert!(invocations >= page_count);
            assert!(invocations - page_count < x * 64);
            let indices: Vec<_> = (0..y)
                .flat_map(|row| (0..x * 64).map(move |column| column + row * x * 64))
                .filter(|index| *index < page_count)
                .collect();
            assert_eq!(indices, (0..page_count).collect::<Vec<_>>());
        }
    }

    #[test]
    fn request_dispatch_rejects_insufficient_or_zero_limits() {
        assert!(request_groups(961, [3, 5, 1]).is_err());
        for limits in [[0, 5, 1], [3, 0, 1], [3, 5, 0]] {
            assert!(request_groups(1, limits).is_err());
        }
        assert_eq!(request_groups(0, [0, 0, 0]).unwrap(), [0, 1, 1]);
    }

    #[test]
    fn request_dispatch_handles_large_counts_without_wrapping_page_indices() {
        assert_eq!(
            request_groups(u32::MAX - 63, [u32::MAX, u32::MAX, 1]).unwrap(),
            [67_108_863, 1, 1]
        );
        let [x, y, z] = request_groups(u32::MAX, [65_535, 65_535, 1]).unwrap();
        assert!(x <= 65_535 && y <= 65_535 && z == 1);
        let groups = u32::MAX.div_ceil(64);
        assert!(x * y >= groups);
        let last_group = groups - 1;
        assert_eq!(last_group.checked_mul(64).unwrap() + 62, u32::MAX - 1);
        assert_eq!(last_group.checked_mul(64).unwrap() + 63, u32::MAX);
        // Padded groups would wrap their first index. They must be rejected
        // by the shader's group-count guard before multiplying by 64.
        assert!(groups.checked_mul(64).is_none());
        assert!(x * y - groups < y);
    }
}
