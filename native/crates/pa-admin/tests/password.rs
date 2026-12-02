//! EDITORS-24: the generator draws 12 characters of the documented alphabet, uniformly.

use pa_admin::{PASSWORD_ALPHABET, gen_password};
use std::collections::HashMap;

#[test]
fn editors_24_alphabet_is_the_documented_one() {
    assert_eq!(
        PASSWORD_ALPHABET,
        "ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnpqrstuvwxyz23456789"
    );
    for c in ['0', 'O', '1', 'l', 'I', 'o'] {
        assert!(!PASSWORD_ALPHABET.contains(c), "{c} is ambiguous");
    }
}

#[test]
fn editors_24_twelve_characters_from_the_alphabet() {
    for _ in 0..2000 {
        let p = gen_password();
        assert_eq!(p.chars().count(), 12);
        assert!(p.chars().all(|c| PASSWORD_ALPHABET.contains(c)), "{p}");
    }
}

#[test]
fn editors_24_chi_square_sanity_over_1e5_samples() {
    // 8334 passwords x 12 = 100 008 characters.
    let mut counts: HashMap<char, f64> = HashMap::new();
    let n = 8334;
    for _ in 0..n {
        for c in gen_password().chars() {
            *counts.entry(c).or_default() += 1.0;
        }
    }
    let total = f64::from(n) * 12.0;
    let k = PASSWORD_ALPHABET.chars().count() as f64;
    let expected = total / k;
    let chi: f64 = PASSWORD_ALPHABET
        .chars()
        .map(|c| {
            let o = counts.get(&c).copied().unwrap_or(0.0);
            (o - expected).powi(2) / expected
        })
        .sum();
    // 55 degrees of freedom: the 99.99th percentile is about 100. The TS's `byte % 56` bias would
    // give a statistic in the thousands over this many samples.
    assert!(chi < 110.0, "chi-square {chi}");
    assert_eq!(counts.len() as f64, k, "every character appears");
}

#[test]
fn editors_24_two_passwords_differ() {
    assert_ne!(gen_password(), gen_password());
}
