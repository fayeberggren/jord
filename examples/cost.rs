use jord::{
    globe::Face,
    shape::Shape,
    terrain::{BLOCK_EDGE, Block, Terrain},
};
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let level: u32 = a[2].parse().unwrap();
    let count: i64 = a[3].parse().unwrap();
    let shape = Shape::of([1.2, 0.75, 1.05]).0;
    let terrain = if a[1] == "round" {
        Terrain::new(7, 264_600.0)
    } else {
        Terrain::irregular(7, 264_600.0, shape)
    };
    let last = (terrain.globe().edge >> level) / BLOCK_EDGE as i64;
    let mut heights = vec![0.0; BLOCK_EDGE * BLOCK_EDGE];
    let mut sum = 0.0;
    for i in 0..count {
        let position = [i * 7919 % last, i * 104_729 % last];
        terrain.heights(
            Block {
                face: Face::of([0.0, 1.0, 0.0]),
                level,
                position,
            },
            &mut heights,
        );
        sum += heights[5];
    }
    println!("{sum}");
}
