use std::array::from_fn;

/// Eight rows of eight samples.
pub(crate) type Block = [[f32; 8]; 8];
type Lane = [f32; 8];

// cos(k * pi / 16) / 2
const C: [f32; 8] = [
    0.5,
    0.490_392_64,
    0.461_939_77,
    0.415_734_8,
    0.353_553_4,
    0.277_785_1,
    0.191_341_71,
    0.097_545_16,
];

fn add(a: &Lane, b: &Lane) -> Lane {
    from_fn(|i| a[i] + b[i])
}

fn sub(a: &Lane, b: &Lane) -> Lane {
    from_fn(|i| a[i] - b[i])
}

fn mix(a: &Lane, ka: f32, b: &Lane, kb: f32) -> Lane {
    from_fn(|i| a[i] * ka + b[i] * kb)
}

fn transpose(block: &Block) -> Block {
    from_fn(|y| from_fn(|x| block[x][y]))
}

fn forward_columns(x: &Block) -> Block {
    let sums: [Lane; 4] = from_fn(|i| add(&x[i], &x[7 - i]));
    let odd: [Lane; 4] = from_fn(|i| sub(&x[i], &x[7 - i]));
    let (a0, a3) = (add(&sums[0], &sums[3]), sub(&sums[0], &sums[3]));
    let (a1, a2) = (add(&sums[1], &sums[2]), sub(&sums[1], &sums[2]));
    let turn = |k: [f32; 4]| -> Lane {
        add(
            &mix(&odd[0], k[0], &odd[1], k[1]),
            &mix(&odd[2], k[2], &odd[3], k[3]),
        )
    };
    [
        mix(&a0, C[4], &a1, C[4]),
        turn([C[1], C[3], C[5], C[7]]),
        mix(&a3, C[2], &a2, C[6]),
        turn([C[3], -C[7], -C[1], -C[5]]),
        mix(&a0, C[4], &a1, -C[4]),
        turn([C[5], -C[1], C[7], C[3]]),
        mix(&a3, C[6], &a2, -C[2]),
        turn([C[7], -C[5], C[3], -C[1]]),
    ]
}

fn inverse_columns(x: &Block) -> Block {
    let (e0, e1) = (
        mix(&x[0], C[4], &x[4], C[4]),
        mix(&x[0], C[4], &x[4], -C[4]),
    );
    let (e2, e3) = (
        mix(&x[2], C[2], &x[6], C[6]),
        mix(&x[2], C[6], &x[6], -C[2]),
    );
    let even = [add(&e0, &e2), add(&e1, &e3), sub(&e1, &e3), sub(&e0, &e2)];
    let turn = |k: [f32; 4]| -> Lane {
        add(
            &mix(&x[1], k[0], &x[3], k[1]),
            &mix(&x[5], k[2], &x[7], k[3]),
        )
    };
    let odd = [
        turn([C[1], C[3], C[5], C[7]]),
        turn([C[3], -C[7], -C[1], -C[5]]),
        turn([C[5], -C[1], C[7], C[3]]),
        turn([C[7], -C[5], C[3], -C[1]]),
    ];
    from_fn(|i| {
        if i < 4 {
            add(&even[i], &odd[i])
        } else {
            sub(&even[7 - i], &odd[7 - i])
        }
    })
}

/// The first coefficient is eight times the average.
pub(crate) fn forward(samples: &Block) -> Block {
    transpose(&forward_columns(&transpose(&forward_columns(samples))))
}

pub(crate) fn inverse(coefficients: &Block) -> Block {
    transpose(&inverse_columns(&transpose(&inverse_columns(coefficients))))
}

#[cfg(test)]
mod tests {
    use std::array::from_fn;

    use super::{Block, forward, inverse};

    #[test]
    fn the_first_coefficient_is_eight_times_the_average() {
        let out = forward(&[[10.0; 8]; 8]);
        assert!((out[0][0] - 80.0).abs() < 0.001);
        assert!(out.iter().flatten().skip(1).all(|c| c.abs() < 0.001));
    }

    #[test]
    fn a_wave_across_the_block_is_one_coefficient_in_the_first_row() {
        let wave = |x: usize| (f32::from(u8::try_from(2 * x + 1).unwrap()) * 0.589_048_6).cos();
        let out = forward(&from_fn(|_| from_fn(wave)));
        for (y, row) in out.iter().enumerate() {
            for (x, c) in row.iter().enumerate() {
                let expected = if (y, x) == (0, 3) { 5.656_854 } else { 0.0 };
                assert!((c - expected).abs() < 0.001, "{y} {x}: {c}");
            }
        }
    }

    #[test]
    fn a_block_comes_back() {
        let mut seed = 7_u32;
        let block: Block = from_fn(|_| {
            from_fn(|_| {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                f32::from(seed.to_be_bytes()[1]) - 128.0
            })
        });
        let back = inverse(&forward(&block));
        for (a, b) in block.iter().flatten().zip(back.iter().flatten()) {
            assert!((a - b).abs() < 0.01);
        }
    }
}
