//! `bandwidth_for_chip`: table lookups, most specific name first.

use harness_core::hardware::bandwidth_for_chip;

#[test]
fn apple_specific_names_win_over_base_chip() {
    let cases = [
        ("Apple M1", 68.0),
        ("Apple M1 Pro", 200.0),
        ("Apple M1 Max", 400.0),
        ("Apple M1 Ultra", 800.0),
        ("Apple M2", 100.0),
        ("Apple M2 Pro", 200.0),
        ("Apple M2 Max", 400.0),
        ("Apple M2 Ultra", 800.0),
        ("Apple M3", 100.0),
        ("Apple M3 Pro", 150.0),
        ("Apple M3 Max", 400.0),
        ("Apple M3 Ultra", 819.0),
        ("Apple M4", 120.0),
        ("Apple M4 Pro", 273.0),
        ("Apple M4 Max", 546.0),
        ("Apple M5", 153.0),
        ("Apple M5 Pro", 307.0),
        ("Apple M5 Max", 614.0),
    ];
    for (chip, bw) in cases {
        assert_eq!(bandwidth_for_chip(chip), Some(bw), "{chip}");
    }
}

#[test]
fn discrete_cards() {
    let cases = [
        ("NVIDIA GeForce RTX 2080 Ti", 616.0),
        ("NVIDIA GeForce RTX 3060", 360.0),
        ("NVIDIA GeForce RTX 3070", 448.0),
        ("NVIDIA GeForce RTX 3080", 760.0),
        ("NVIDIA GeForce RTX 3090", 936.0),
        ("NVIDIA GeForce RTX 4060", 272.0),
        ("NVIDIA GeForce RTX 4070", 504.0),
        ("NVIDIA GeForce RTX 4080", 717.0),
        ("NVIDIA GeForce RTX 4090", 1008.0),
        ("NVIDIA GeForce RTX 5090", 1792.0),
        ("AMD Radeon RX 6800", 512.0),
        ("AMD Radeon RX 6800 XT", 512.0),
        ("AMD Radeon RX 7900 XT", 800.0),
        ("AMD Radeon RX 7900 XTX", 960.0),
        ("Navi 31 [Radeon RX 7900 XTX]", 960.0),
        ("AMD Radeon RX 9070 XT", 640.0),
    ];
    for (card, bw) in cases {
        assert_eq!(bandwidth_for_chip(card), Some(bw), "{card}");
    }
}

#[test]
fn whole_words_only_and_unknowns() {
    // Case does not matter.
    assert_eq!(bandwidth_for_chip("apple m4 pro"), Some(273.0));
    // "M1" must not match inside other tokens.
    assert_eq!(bandwidth_for_chip("Apple M10"), None);
    assert_eq!(bandwidth_for_chip("AMD Radeon RX 6800M"), None);
    // Laptop parts have narrower buses than the desktop card of the same number.
    assert_eq!(bandwidth_for_chip("NVIDIA GeForce RTX 4090 Laptop GPU"), None);
    assert_eq!(bandwidth_for_chip("AMD Ryzen 9 7950X"), None);
    assert_eq!(bandwidth_for_chip("Intel(R) Core(TM) i9-9980HK CPU @ 2.40GHz"), None);
    assert_eq!(bandwidth_for_chip(""), None);
}
