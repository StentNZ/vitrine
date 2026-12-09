//! Decoder for per-triangle multi-material painting.
//!
//! Bambu Studio / OrcaSlicer (`paint_color`) and PrusaSlicer
//! (`slic3rpe:mmu_segmentation`) store, per triangle, a serialised subdivision
//! tree ("TriangleSelector"). The hex string is read from the last character to
//! the first, one nibble per character:
//!
//! * low 2 bits = number of split sides; `0` means a leaf, otherwise the node has
//!   `sides + 1` children that follow depth-first;
//! * for a leaf, the upper 2 bits are the state (extruder number, `0` = not
//!   painted); `0b11` means "3 or more" and the next nibble adds to 3.
//!
//! We do not subdivide geometry for display; instead each triangle takes the
//! state covering most of its area (children split their parent evenly).

/// Deepest subdivision accepted; real files stay well below this.
const MAX_DEPTH: u32 = 32;

/// Returns the dominant extruder state of a painted triangle, `0` when
/// unpainted or when the encoding is invalid.
pub(crate) fn dominant_state(encoded: &str) -> u8 {
    let mut nibbles = encoded.bytes().rev().map(|c| match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'A'..=b'F' => Some(c - b'A' + 10),
        b'a'..=b'f' => Some(c - b'a' + 10),
        _ => None,
    });
    // Area share per state; states are small integers (extruders 0..=18 in practice).
    let mut area = [0f32; 32];
    if walk(&mut nibbles, 1.0, 0, &mut area).is_none() {
        return 0;
    }
    // `max_by` keeps the last of equal maxima, so ties favour painted (non-zero) states.
    let (state, share) = area
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(b.1))
        .unwrap_or((0, &0.0));
    if *share > 0.0 { state as u8 } else { 0 }
}

fn walk(
    nibbles: &mut impl Iterator<Item = Option<u8>>,
    share: f32,
    depth: u32,
    area: &mut [f32; 32],
) -> Option<()> {
    if depth > MAX_DEPTH {
        return None;
    }
    let code = nibbles.next()??;
    let split_sides = code & 0b11;
    if split_sides == 0 {
        let mut state = code >> 2;
        if state == 0b11 {
            state = 3 + nibbles.next()??;
        }
        *area.get_mut(usize::from(state))? += share;
        return Some(());
    }
    let children = split_sides + 1;
    let child_share = share / f32::from(children);
    for _ in 0..children {
        walk(nibbles, child_share, depth + 1, area)?;
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::dominant_state;

    #[test]
    fn whole_triangle_states() {
        assert_eq!(dominant_state(""), 0);
        assert_eq!(dominant_state("0"), 0);
        assert_eq!(dominant_state("4"), 1);
        assert_eq!(dominant_state("8"), 2);
        assert_eq!(dominant_state("0C"), 3);
        assert_eq!(dominant_state("1C"), 4);
        assert_eq!(dominant_state("fc"), 18);
    }

    #[test]
    fn subdivided_triangle_takes_majority() {
        // Root split into 4 (nibble 3); children: 1, 2, 2, 2 -> extruder 2 dominates.
        // Read right-to-left: "3", then "4", "8", "8", "8".
        assert_eq!(dominant_state("88843"), 2);
        // Children: unpainted, nested split (0,0,1,0), unpainted, unpainted -> unpainted wins.
        assert_eq!(dominant_state("000400303"), 0);
        // Two halves (split 1 side): extruder 3 vs unpainted; ties favour the painted state.
        assert_eq!(dominant_state("00C1"), 3);
    }

    #[test]
    fn invalid_input_is_unpainted() {
        assert_eq!(dominant_state("3"), 0, "truncated: children missing");
        assert_eq!(dominant_state("4x"), 0, "non-hex");
        assert_eq!(dominant_state(&"3".repeat(200)), 0, "too deep");
    }
}
