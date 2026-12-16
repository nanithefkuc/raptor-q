//! The prime helpers' documented results, including the sub-2 totality
//! convention and trial-division boundaries.

use raptor_q::internals::{is_prime, smallest_prime_at_least};

#[test]
fn prime_classification_matches_independent_reasoning() {
    // Below 2 the helper is total and false (the doc's 0/1 convention).
    assert!(!is_prime(0));
    assert!(!is_prime(1));
    // The even prime and its even neighbors.
    assert!(is_prime(2));
    assert!(!is_prime(4));
    assert!(!is_prime(1 << 17));
    // Odd primes the trial loop must survive past every candidate divisor.
    assert!(is_prime(3));
    assert!(is_prime(97));
    assert!(is_prime(65_521));
    // Odd composites: perfect square at the divisor boundary and beyond.
    assert!(!is_prime(9));
    assert!(!is_prime(25));
    assert!(!is_prime(56403)); // digit sum 18: divisible by 3
}

#[test]
fn smallest_prime_at_least_rolls_composites_forward() {
    assert_eq!(smallest_prime_at_least(0), 2);
    assert_eq!(smallest_prime_at_least(1), 2);
    assert_eq!(smallest_prime_at_least(2), 2);
    assert_eq!(smallest_prime_at_least(3), 3);
    assert_eq!(smallest_prime_at_least(4), 5);
    assert_eq!(smallest_prime_at_least(6), 7);
    assert_eq!(smallest_prime_at_least(8), 11); // 9 = 3^2, 10 even
    assert_eq!(smallest_prime_at_least(14), 17); // 15 = 3*5, 16 even
    assert_eq!(smallest_prime_at_least(24), 29); // 25, 27 composite; 26, 28 even
    assert_eq!(smallest_prime_at_least(65_521), 65_521);
}
