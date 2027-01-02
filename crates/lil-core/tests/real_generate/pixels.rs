//! The pictures themselves: compared by their pixels, never by their files.

use std::path::Path;

use image::RgbaImage;
use lil_testkit::files::write_file;
use lil_testkit::{TestEnv, png};

/// The pixels of the PNG `file`.
pub fn picture(file: &Path) -> RgbaImage {
    let name = file.display();
    let bytes = std::fs::read(file).unwrap_or_else(|e| panic!("{name}: {e}"));
    let read = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png);
    read.unwrap_or_else(|e| panic!("{name} is no PNG: {e}"))
        .into_rgba8()
}

/// The mean difference of the values of two pictures of one size, from 0 (the same) to 255.
pub fn difference(a: &RgbaImage, b: &RgbaImage) -> f64 {
    assert_eq!(a.dimensions(), b.dimensions());
    let sum: u64 = a
        .iter()
        .zip(b.iter())
        .map(|(a, b)| u64::from(a.abs_diff(*b)))
        .sum();
    #[allow(clippy::cast_precision_loss)]
    let mean = sum as f64 / a.len() as f64;
    mean
}

/// What the comparison is made of: two files that differ only in the graph written into them are one
/// picture, and one value of one pixel makes two.
#[test] // spec: QA-063
fn pictures_are_compared_by_their_pixels() {
    let env = TestEnv::new();
    let mut pixels = vec![200_u8; 4 * 4 * 4];
    let plain = png::rgba(4, 4, &pixels);
    pixels[5] += 1;
    let saved = [
        png::with_text(&plain, "prompt", "one job"),
        png::with_text(&plain, "prompt", "another job"),
        png::rgba(4, 4, &pixels),
    ];
    assert_ne!(saved[0], saved[1]);
    let [one, same, other] = [0, 1, 2].map(|n| {
        let file = env.root().join(format!("{n}.png"));
        write_file(&file, &saved[n]);
        picture(&file)
    });
    assert!(one == same);
    assert!(one != other);
    assert!(difference(&one, &same) == 0.0);
    assert!(difference(&one, &other) > 0.0);
}
