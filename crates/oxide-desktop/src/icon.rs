//! The Oxide ring, drawn in code: the colours steel takes as its oxide layer grows.

const TEMPER: [[f32; 3]; 6] = [
    [240.0, 207.0, 122.0], // straw
    [207.0, 138.0, 63.0],  // bronze
    [147.0, 80.0, 143.0],  // purple
    [61.0, 109.0, 176.0],  // blue
    [143.0, 195.0, 214.0], // pale blue
    [240.0, 207.0, 122.0],
];

/// RGBA pixels of an `n`×`n` ring with soft edges.
pub fn ring(n: u32) -> Vec<u8> {
    let half = n as f32 / 2.0;
    let (outer, inner) = (half - 0.5, half * 0.52);
    let mut out = Vec::with_capacity((n * n * 4) as usize);
    for y in 0..n {
        for x in 0..n {
            let (dx, dy) = (x as f32 + 0.5 - half, y as f32 + 0.5 - half);
            let d = dx.hypot(dy);
            // Clockwise from the top, 0 to 1 around the ring.
            let turn = dx.atan2(-dy).rem_euclid(std::f32::consts::TAU) / std::f32::consts::TAU;
            let at = turn * (TEMPER.len() - 1) as f32;
            let i = (at as usize).min(TEMPER.len() - 2);
            let mix = |c: usize| (TEMPER[i][c] + (TEMPER[i + 1][c] - TEMPER[i][c]) * (at - i as f32)) as u8;
            let alpha = (outer - d + 0.5).min(d - inner + 0.5).clamp(0.0, 1.0);
            out.extend_from_slice(&[mix(0), mix(1), mix(2), (alpha * 255.0) as u8]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ring_is_hollow_and_solid_where_it_should_be() {
        let px = ring(32);
        assert_eq!(px.len(), 32 * 32 * 4);
        let alpha = |x: usize, y: usize| px[(y * 32 + x) * 4 + 3];
        assert_eq!((alpha(0, 0), alpha(16, 16)), (0, 0));
        assert_eq!(alpha(16, 4), 255);
    }
}
